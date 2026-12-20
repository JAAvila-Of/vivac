//! The operations that write. Every one goes through the redaction guard.
//!
//! All but one refuse outright when it finds something. The exception is the
//! session opening: it is written by a hook, with no author present to reword
//! anything, so it replaces the field with the name of the rule that refused
//! it and writes the seam anyway. Losing the seam would cost more than the
//! field is worth, and a refusal that is recorded is not a refusal in silence.
//!
//! Capture hangs off the seams of the work, never off a judgement of
//! relevance. That is the one thing actually measured: over 170 real minutes,
//! `push`/`pop` --which cannot be skipped without leaving the work half done--
//! were called nine times, and the operation that asked "is this worth
//! keeping?" was called zero times, under a protocol declared mandatory.

use crate::anchor::{self, Anchor};
use crate::event::{Against, Arm, Body, Event, Flag, Kind, NormOrigin, State, VivacKind};
use crate::failure::{Failure, R};
use crate::model::{fold, Node, Standing, Tree, NOTES_SINCE_CHILD_EVERY};
use crate::outcome::{self, Outcome};
use crate::params;
use crate::store::Store;
use crate::{id, redact};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Whose thread the context answers from, decided by the caller because
/// only the caller knows where the command was run.
pub enum Whose<'a> {
    /// What `store::locate` answered for the folder the command ran in.
    Resolved(&'a crate::store::Located),
    /// No resolution to go on: another project's tree read from outside,
    /// or a test. Answers as the founding lane, which is what every tree
    /// that exists today is, and never writes from anywhere else.
    Founding,
    /// The caller already decided which lane this is, and signs with it
    /// outright: `setup`, declaring a lane from its own `repos::scan`
    /// rather than from what the log already says. `t594`:
    /// without this, the only way to have `setup` sign as the lane it
    /// just planned was to build with `Founding` and overwrite `lane`,
    /// `tree` and `store` by hand afterwards -- an invariant that held
    /// only because someone remembered to keep the three assignments in
    /// step with `finish`. Never pending, and exempt from §6.9
    /// (`lock_for_write`): a folder the caller already named outright has
    /// nothing left for that refusal to protect, and `setup` is precisely
    /// the command §6.9's own message sends you to.
    ///
    /// Carries the lane's own folder alongside its id: a lane `setup`
    /// declares outright is not always the tree's own root -- a lane
    /// joined from elsewhere keeps its repositories relative to where it
    /// was joined from, not to the tree it joined. A first declaration
    /// never reads this back (`resolve_whose`'s own doc), but a
    /// redeclaration does, once the lane already has repositories in
    /// `tree.lanes` for `where_to_write` to look up.
    Declared(String, PathBuf),
}

/// A linked worktree that is nobody's lane yet. It becomes one the first
/// time anything writes from it, and not before: a worktree the harness
/// created and will throw away should not leave a lane behind for having
/// been looked at.
pub struct PendingLane {
    /// The worktree's own root, where its `.vivac/lane` goes.
    pub dir: PathBuf,
    /// The folder's name, **raw**: the redaction guard runs in `emit`
    /// instead of here (`t594`), because only there does
    /// the id that `lane::name_for` decorates the fallback with already
    /// exist. Never written to disk unguarded -- `emit` is the only
    /// reader, and it never forwards this without checking it first.
    pub name: String,
    /// Always `{ path: ".", root }`: a worktree is one repository, itself.
    /// `root` is the root commit **the lane that holds this repository
    /// already declared**, never asked of git again -- the datum is in the
    /// log, and this runs on the write path.
    pub repo: crate::event::Repo,
}

/// The view a pending lane's own `Ctx` reads from until it joins: a key
/// that can never be a real lane's (`lane::MAIN`, or a ULID `lane::new_id`
/// mints), so `Tree::state` and everything built on it answers empty
/// rather than as whatever `main` happens to hold. `t594` §2.3, rule 3:
/// "its stack is empty, its focus does not exist and the brief has no
/// HERE" is exactly what `Tree::for_lane` already gives a lane nobody
/// wrote to; this only has to pick a key nobody ever will.
const PENDING_VIEW: &str = "";

pub struct Ctx {
    pub store: Store,
    /// The lane this context runs as: `Some(lane::MAIN)` for a tree's own
    /// folder, the lane's own id for any other, and `None` for a linked
    /// worktree that has not joined the tree yet (`pending_lane` is what
    /// tells the two apart -- the founding lane is never `None`, `t594`
    /// §2.3). Set by every constructor, and applied to `store` there too:
    /// the store is what signs every event, so a `Ctx` and the events it
    /// writes never disagree about whose thread they are.
    pub lane: Option<String>,
    /// The folder this lane's declared repositories are relative to:
    /// `Located.lane_dir` for a lane resolved from a folder, the store's
    /// own root for the founding lane, and whatever folder the caller
    /// named alongside it for a lane it already named outright (`setup`,
    /// `--join`) -- its own folder when that is not the tree's root
    /// either. Set once at construction, and updated only where a
    /// pending lane joins inside `emit` -- never re-resolved from a
    /// folder, and never asked of git. `where_to_write` is the only
    /// reader (`t594` tramo 4, task 3).
    pub lane_dir: PathBuf,
    /// The real working directory, when this context answers for another
    /// folder (`Located::visited`). Read only by the anchors of a stop.
    pub visited: Option<PathBuf>,
    pub tree: Tree,
    pub anchor: Box<dyn Anchor>,
    /// The log's fingerprint taken **before** it was read: a write that
    /// lands between that read and `lock_for_write` changes it, and a
    /// write that landed just before is folded in anyway and only costs
    /// one needless reload.
    pub seen: (u64, Option<std::time::SystemTime>),
    /// What the last `emit` wrote, so a caller keeping a resident tree
    /// never has to read the log back to learn where its own writes
    /// landed (`f599`).
    pub wrote: Option<crate::store::Appended>,
    /// The write lock, once `lock_for_write` has taken it. `None` until
    /// then, and set back to `None` by `unlock`.
    pub lock: Option<crate::store::WriteLock>,
    /// A linked worktree decided (`resolve_whose`) to be nobody's lane yet.
    /// Read and cleared inside `emit`, which mints the id, writes the
    /// file and declares it in the very same append -- and nowhere
    /// earlier: `lock_for_write` runs before an operation knows whether
    /// it has anything to write at all, and joining there left a lane
    /// file and a `lane.declared` behind a command that changed nothing
    /// (`t594`).
    pending_lane: Option<PendingLane>,
    /// Whether the caller already decided this lane (`Whose::Declared`)
    /// rather than it being resolved from a folder. §6.9's refusal
    /// (`lock_for_write`) exists for a folder that resolved to `main` on
    /// its own; it does not apply here, because the one caller that ever
    /// sets this is `setup`, the command §6.9's own message names as the
    /// way out (`t594`).
    caller_declared: bool,
    /// Whether `lane` is only a fallback -- no `.vivac/lane` file backs it
    /// up -- rather than read off one that actually names it.
    ///
    /// §6.9's own sentence is about the first case: "a folder that holds
    /// the tree, has no lane file of its own and answers as `main` only
    /// because nothing said otherwise". The check below used to ask a
    /// narrower question than that sentence -- whether `lane` spelled
    /// `main`, not whether anything was actually read -- and the two only
    /// ever agreed because, until `relocate` (`t594` §4.6), no folder's own
    /// `.vivac/lane` file had ever named `main`: the first one it writes,
    /// at the folder a tree moved out of, would have been refused by a
    /// check built to catch the folder with no file at all.
    lane_assumed: bool,
    /// The day the folder's own `.vivac/lane` says its lane was finished
    /// (`Located::finished`). `None` for a context with no folder behind
    /// it. Half of what `finished_on` reads; the tree is the other half.
    folder_finished: Option<String>,
    /// Set by [`Ctx::reopening`]: the one write that passes a finished lane.
    reopening: bool,
    capture_loading: bool,
    opening_loading: bool,
}

impl Ctx {
    /// The only place `self.tree` is ever replaced. Whatever rebuilt it --
    /// a fresh fold, a reload from the index, one folded from events
    /// already read -- the context keeps looking from its own lane:
    /// `self.lane` is the folder's and does not move just because the tree
    /// underneath it did. Two call sites used to assign `self.tree`
    /// directly and disagreed about this, one of them only under lock
    /// contention (`t594`): a reload nobody routed
    /// through here answers from `main` while the store keeps signing as
    /// whatever lane this context actually is.
    fn adopt(&mut self, tree: Tree) {
        self.tree = tree;
        match &self.lane {
            Some(l) => self.tree.for_lane(l),
            // A worktree waiting to join reads from a key nobody has ever
            // written to, not from `main`'s: `t594` §2.3 rule 3 wants its
            // stack empty and its brief without a HERE, and this is what
            // gives it that without inventing a second way to ask for it.
            None if self.pending_lane.is_some() => self.tree.for_lane(PENDING_VIEW),
            None => {}
        }
    }

    /// Finishes building a `Ctx` once its tree is already folded and
    /// `resolve_whose` has already decided whose lane it runs as. Shared by
    /// every constructor below. `store` carries no lane of its own to set
    /// here any more (`f608`, third time -- see `Store::append`'s own doc):
    /// `self.lane` is the only copy, and `emit` is what hands it to
    /// `append` on every write, so a `Ctx` and what it writes cannot drift
    /// apart the way a `Store` left holding a stale one could.
    fn finish(
        store: Store,
        tree: Tree,
        seen: (u64, Option<std::time::SystemTime>),
        whose_lane: WhoseLane,
    ) -> Ctx {
        let anchor = anchor::detect(&store.root);
        let mut ctx = Ctx {
            store,
            lane: whose_lane.lane,
            lane_dir: whose_lane.lane_dir,
            visited: whose_lane.visited,
            tree: Tree::default(),
            anchor,
            seen,
            wrote: None,
            lock: None,
            pending_lane: whose_lane.pending_lane,
            caller_declared: whose_lane.caller_declared,
            lane_assumed: whose_lane.lane_assumed,
            folder_finished: whose_lane.folder_finished,
            reopening: false,
            capture_loading: false,
            opening_loading: false,
        };
        ctx.adopt(tree);
        ctx
    }

    /// For a command that only ever reads. `LOADING.md` §4: this is a read,
    /// so it is free to refresh the derived index once its tail passes the
    /// threshold -- see `index::load`.
    pub fn load(store: Store, whose: Whose) -> Result<Ctx, Failure> {
        Ctx::load_opt(store, true, whose)
    }

    /// For a command that may append to the log. Still free to read a warm
    /// or stale index -- applying its tail is cheap enough for the write
    /// budget -- but it must never pay to rewrite the file itself
    /// (`LOADING.md` §4, "when it is rewritten").
    pub fn load_for_write(store: Store, whose: Whose) -> Result<Ctx, Failure> {
        Ctx::load_opt(store, false, whose)
    }

    pub(crate) fn load_for_opening(mut store: Store, whose: Whose) -> Result<Ctx, Failure> {
        let (tree, seen) = store.load_for_opening()?;
        let tree_has_lanes = tree.has_a_declared_lane();
        let whose_lane = resolve_whose(whose, &tree, tree_has_lanes, &store.root);
        let mut ctx = Ctx::finish(store, tree, seen, whose_lane);
        ctx.opening_loading = true;
        Ok(ctx)
    }

    pub(crate) fn load_for_capture(mut store: Store, whose: Whose) -> Result<Ctx, Failure> {
        let tree = store.fold_for_capture()?;
        let seen = store.capture_seen()?;
        let tree_has_lanes = tree.has_a_declared_lane();
        let whose_lane = resolve_whose(whose, &tree, tree_has_lanes, &store.root);
        let mut ctx = Ctx::finish(store, tree, seen, whose_lane);
        ctx.capture_loading = true;
        Ok(ctx)
    }

    fn load_opt(store: Store, allow_index_refresh: bool, whose: Whose) -> Result<Ctx, Failure> {
        let seen = crate::store::fingerprint(&store.log());
        let tree = crate::index::load(&store, allow_index_refresh)?;
        // `t594` §2.3: whose lane a folder is needs the tree already
        // folded -- it depends on the repositories a lane declared, and
        // that is in the log -- so it is decided here, and nowhere else.
        // `t594`: read off the fold itself, not `config`'s
        // own sentence, which can say either more or less than the log
        // actually backs up (`Tree::has_a_declared_lane`'s own doc).
        let tree_has_lanes = tree.has_a_declared_lane();
        let whose_lane = resolve_whose(whose, &tree, tree_has_lanes, &store.root);
        Ok(Ctx::finish(store, tree, seen, whose_lane))
    }

    /// Same read `changes` and `why` need, handing back the events instead
    /// of dropping them. Both need the log's own fields -- `actor`, `lane`,
    /// the exact payload -- which the derived index does not carry, so this
    /// always folds the whole log rather than going through `index::load`:
    /// there is no tail to apply that would save the read those two need
    /// anyway.
    pub fn load_with_log(store: Store, whose: Whose) -> Result<(Ctx, Vec<Event>), Failure> {
        let seen = crate::store::fingerprint(&store.log());
        #[cfg(windows)]
        let mut store = store;
        #[cfg(windows)]
        let (events, broken) = store.read_authoritative()?;
        #[cfg(not(windows))]
        let (events, broken) = store.read_all()?;
        let tree = fold(&events, broken);
        let tree_has_lanes = tree.has_a_declared_lane();
        let whose_lane = resolve_whose(whose, &tree, tree_has_lanes, &store.root);
        let ctx = Ctx::finish(store, tree, seen, whose_lane);
        Ok((ctx, events))
    }

    /// A `Ctx` over events already read, for a caller that keeps them --
    /// `project.rs`'s resident tree among them. `t594`:
    /// this used to keep its own `Option<String>`, "answer as the founding
    /// lane" spelled as `None` rather than as `Whose::Founding` -- the
    /// exact ambiguity the enum exists to rule out -- and a worktree
    /// joined by the CLI kept answering as `main` the moment it was
    /// served by `vivac mcp` or `vivac web` instead. `Registry::open`
    /// decides the `Whose` for each root it opens, `Resolved` for the one
    /// the process started in and `Founding` for every other.
    pub fn from_events(
        store: Store,
        events: &[Event],
        broken: usize,
        seen: (u64, Option<std::time::SystemTime>),
        whose: Whose,
    ) -> Ctx {
        let tree = fold(events, broken);
        let tree_has_lanes = tree.has_a_declared_lane();
        let whose_lane = resolve_whose(whose, &tree, tree_has_lanes, &store.root);
        Ctx::finish(store, tree, seen, whose_lane)
    }

    /// Replaces what this context knows about the tree -- the store handle, the
    /// folded tree and the fingerprint it was folded at -- without replacing the
    /// context itself. The write lock, which belongs to the caller's turn and
    /// not to the fold, survives: replacing the whole context mid-write would
    /// drop the lock on the floor and leave the write running with nothing
    /// holding the tree (`f602`). `wrote` does not survive -- it is the record
    /// of one particular write, and a fold triggered by a read that happens to
    /// run between two writes must not leave a stale one behind for the next
    /// `emit` to append to.
    pub fn refold(
        &mut self,
        store: Store,
        events: &[Event],
        broken: usize,
        seen: (u64, Option<std::time::SystemTime>),
    ) {
        self.store = store;
        // `adopt`, not a direct assignment: `self.lane` is the context's
        // own and does not move just because the tree underneath it did.
        self.adopt(fold(events, broken));
        self.anchor = anchor::detect(&self.store.root);
        self.seen = seen;
        self.wrote = None;
    }

    /// Takes the tree's write lock (`d598`) and brings the tree up to date.
    /// **Idempotent**: a `Ctx` that already holds it returns without taking it
    /// again, so an operation that locks on its own inside a caller that
    /// already locked does not wait five seconds for itself (`f602`).
    ///
    /// Returns whether *this* call is the one that took it. An operation that
    /// locks on its own releases only what it took: releasing a lock somebody
    /// above it is still holding would leave that caller writing with nothing
    /// holding the tree, which is the same bug the argument to `append` exists
    /// to make impossible.
    pub fn lock_for_write(&mut self) -> Result<bool, Failure> {
        self.take_write_lock(true)
    }

    /// Project refreshes its tree and log together under this same lock.
    pub(crate) fn lock_for_project_write(&mut self) -> Result<bool, Failure> {
        self.take_write_lock(false)
    }

    fn take_write_lock(&mut self, refresh: bool) -> Result<bool, Failure> {
        if self.lock.is_some() {
            return Ok(false);
        }
        self.check_write_lane()?;
        let lock = self.store.lock_for_write()?;
        let now = crate::store::fingerprint(&self.store.log());
        #[cfg(windows)]
        let requires_refold = self.store.needs_log_refold();
        #[cfg(not(windows))]
        let requires_refold = false;
        if refresh && self.opening_loading {
            match self
                .store
                .refresh_opening(&lock, now.0 == self.seen.0 && now.1 != self.seen.1)
            {
                Ok(events) => {
                    if !events.is_empty() {
                        for event in events {
                            self.tree
                                .apply(event.seq, &event.ts, &event.lane, &event.payload);
                        }
                        self.tree.sort_nodes();
                    }
                    self.seen = self.store.capture_seen()?;
                }
                Err(_) => {
                    let mut store = Store::open_strict(self.store.root.clone())?;
                    let (tree, seen) = store.fold_opening_authoritative()?;
                    self.adopt(tree);
                    self.store = store;
                    self.seen = seen;
                }
            }
        } else if refresh && self.capture_loading {
            let events = self
                .store
                .refresh_capture(&lock, now.0 == self.seen.0 && now.1 != self.seen.1)?;
            if !events.is_empty() {
                for event in events {
                    self.tree
                        .apply(event.seq, &event.ts, &event.lane, &event.payload);
                }
                self.tree.sort_nodes();
            }
            self.seen = now;
        } else if refresh && (now != self.seen || requires_refold) {
            #[cfg(windows)]
            if self.store.has_log_reader() || requires_refold {
                let mut store = Store::open_strict(self.store.root.clone())?;
                let (events, broken) = store.read_authoritative()?;
                self.adopt(fold(&events, broken));
                self.store = store;
            } else {
                self.adopt(crate::index::load(&self.store, false)?);
            }
            #[cfg(not(windows))]
            self.adopt(crate::index::load(&self.store, false)?);
            self.seen = now;
        }
        self.check_write_lane()?;
        self.lock = Some(lock);
        Ok(true)
    }

    /// Rechecked after a resident refresh while no other writer can append.
    pub(crate) fn check_write_lane(&self) -> Result<(), Failure> {
        // `t594` §2.3 rule 3, and §6.9: a folder that holds the tree, has
        // no lane file of its own and answers as `main` only because
        // nothing said otherwise is fine -- until some other folder has
        // claimed `main` for itself (`lane.claimed`, `d597`), at which
        // point this one can still be read but must not write. Checked
        // before taking the lock and again after refreshing under it.
        // A read never pays for it. `caller_declared` exempts a
        // lane the caller already named outright (`Whose::Declared`):
        // `setup` is the only caller that ever sets it, and it is the
        // very command §6.9's own message sends you to -- refusing it too
        // would be a message that answers itself (`t594`).
        //
        // `lane_assumed`, not just the word `main`: the sentence above is
        // about a folder with nothing on disk to back up its answer, and
        // until `relocate` (`t594` §4.6) that was the only way `lane` ever
        // came out as `main` once `main_claimed` was true, so checking the
        // word alone happened to agree with checking the file. `relocate`
        // is the first thing that writes a `.vivac/lane` naming `main`
        // itself, at the folder a tree moves out of, and that folder is
        // exactly one of the tree's lanes -- the sentence's own exception,
        // not its target.
        if !self.caller_declared
            && self.lane_assumed
            && self.lane.as_deref() == Some(crate::lane::MAIN)
            && self.tree.main_claimed
        {
            return Err(Failure::not_a_lane());
        }
        if self.reopening {
            return Ok(());
        }
        self.refuse_finished()
    }

    /// Lets this context take the write lock although its lane is finished.
    /// Only `lane reopen` calls it: that write is what ends the finish, and
    /// every other write still goes through the refusal.
    pub(crate) fn reopening(&mut self) {
        self.reopening = true;
    }

    /// The day this context's lane was finished, if it was: by the tree or
    /// by its folder's mark (`lane_finished_on`). A pending worktree is no
    /// lane yet, and never finished.
    pub fn finished_on(&self) -> Option<&str> {
        let lane = self.lane.as_deref()?;
        lane_finished_on(self.folder_finished.as_deref(), &self.tree, lane)
    }

    /// A finished lane writes nothing (`d4462`): every write takes the lock
    /// through `check_write_lane`, which ends here, and a write that keeps
    /// something before it takes the lock -- an artifact's bytes -- calls
    /// this first. Reading never gets here. Reopening a lane is the one write
    /// that has to pass a finished lane, and it is to skip this call, not to
    /// change it. [`refuse_finished_folder`] is the same refusal for a
    /// command with no `Ctx`.
    pub(crate) fn refuse_finished(&self) -> Result<(), Failure> {
        match self.finished_on() {
            Some(date) => Err(Failure::lane_finished(date)),
            None => Ok(()),
        }
    }

    /// Whether this context currently holds the write lock. Only the tests
    /// read it, the same way only they read `Project::full_folds`: nothing
    /// else needs to ask, since every caller either took the lock itself or
    /// trusts the one that did.
    #[cfg(test)]
    pub fn holds_write_lock(&self) -> bool {
        self.lock.is_some()
    }

    /// Releases the write lock. The CLI never calls it -- the process ends and
    /// the operating system lets go -- and the resident server calls it after
    /// every write, because it outlives its own writes.
    pub fn unlock(&mut self) {
        self.lock = None;
    }

    /// Writes and **then applies in memory**, so that whatever gets printed
    /// next is the state after the operation and not the one before it.
    /// What is applied is what was written, stamp included, which is what a
    /// fresh fold of the log would apply (`f590`).
    pub(crate) fn emit(&mut self, bodies: Vec<Body>) -> R {
        let mut bodies = bodies;
        // `t594` §2.3 rule 3, step 3, moved here from where it
        // used to sit: a worktree joins the moment something actually
        // writes, never merely because the write lock was taken.
        // `lock_for_write` runs before an operation even knows whether it
        // has anything to write -- `pop` on an empty stack, a `note`
        // naming an id that does not resolve, the redaction guard
        // refusing -- and joining there left a lane file, a
        // `lane.declared` and a locked config behind a command that
        // changed nothing. `emit` is the one place that is only ever
        // reached once there is something real to append, so joining
        // here and declaring it happen in the very same call: the two
        // land together or neither does.
        if let Some(pending) = &self.pending_lane {
            let dir = pending.dir.clone();
            let folder_name = pending.name.clone();
            let repo = pending.repo.clone();
            let lock = self.lock.as_ref().ok_or_else(|| {
                Failure::Io(std::io::Error::other("write without the tree's lock"))
            })?;
            // `t594`: `pending_lane` was decided before
            // this lock was even taken, and `lock_for_write`'s own reload
            // re-plays the tree but never asks again whose folder this
            // is. Two processes that both resolve pending before either
            // writes -- the `SessionStart` hook and the first `push` an
            // MCP client sends, a very ordinary pair -- would otherwise
            // each mint an id of their own; the file keeps the second,
            // and everything the first wrote -- its stack, its focus,
            // its counters -- sits behind an id nobody ever reads again,
            // invisible to `check`. Reading the file again here, with
            // the lock already held, is the one place left that can
            // still catch the other writer: if it is there now, this
            // adopts it and signs with it, rather than declaring a
            // second lane for the same folder.
            if let Some(joined) = crate::lane::read(&dir.join(crate::store::DIR))? {
                self.lane = Some(joined.id.clone());
                self.lane_dir = dir.clone();
                self.tree.for_lane(&joined.id);
                self.pending_lane = None;
            } else {
                self.store.lock_lanes_in_config(lock)?;
                // `t594`: a worktree only ever gets this
                // far when the tree already has a lane declared
                // somewhere, which means at least one event already
                // exists -- so there is nothing left to seed here, and
                // the question of whether an empty `repos` list would
                // have lied about one does not arise either.
                //
                // This should be unreachable now that `tree_has_lanes`
                // reads `Tree::has_a_declared_lane`, the fold itself,
                // rather than `config`'s own sentence (`t594`):
                // a declared lane is an event, so a
                // pending worktree can only exist once there is a first
                // one to read here. It was reachable when `config` was
                // the question instead -- `config` outliving a log a
                // crash or a hand-deleted `events` left with nothing in
                // it, `main` still claiming lanes existed when nothing
                // any more said which one. A `Failure` and not another
                // `expect`, so the day something moves this gate again
                // without moving this along with it, the answer is a
                // sentence and not a panic with a backtrace.
                let Some(project) = crate::store::first_event_id(&self.store.root) else {
                    return Err(Failure::Io(std::io::Error::other(
                        "This tree says a lane was declared, but its log has no first \
                         event to found a new one on. Run this from the tree's own \
                         folder first: an ordinary write there recovers a log that was \
                         deleted or emptied, the same way it always has.",
                    )));
                };
                let id = crate::lane::new_id();
                let lane_file = crate::lane::Lane {
                    version: 1,
                    id: id.clone(),
                    project,
                    finished: None,
                };
                crate::lane::write(&dir.join(crate::store::DIR), &lane_file)?;
                self.lane = Some(id.clone());
                self.lane_dir = dir.clone();
                self.tree.for_lane(&id);
                self.pending_lane = None;
                // `t594`: redacted here, not when the
                // pending lane was first noticed, because only here does
                // the id exist to decorate the fallback with. Goes
                // through `lane::declared_name`, the one place this rule
                // is written (`t594`), the same as
                // `setup` already does, so two redacted lanes on the
                // same tree no longer share the bare word `lane`.
                let name = crate::lane::declared_name(&id, &folder_name);
                bodies.insert(
                    0,
                    Body::LaneDeclared {
                        lane: id,
                        name,
                        repos: vec![repo],
                    },
                );
            }
        }
        // `d444`: the one bit `Store::append`'s own write-lock needs and
        // cannot see for itself -- whether this tree already has a pillar
        // or a rule, from a write before this one.
        let already_governed = self.tree.has_governance;
        let lock = self
            .lock
            .as_ref()
            .ok_or_else(|| Failure::Io(std::io::Error::other("write without the tree's lock")))?;
        let lane = self.lane.as_deref().unwrap_or(crate::lane::MAIN);
        // Inside the lock and ahead of the operation's own events, so the
        // log reads in the order the work happened: the lane is declared,
        // then it says where it is, then it writes (§2.5).
        if let Some(w) = where_to_write(&self.tree, lane, &self.lane_dir) {
            bodies.insert(0, w);
        }
        let appended = self
            .store
            .append(lock, lane, bodies, self.tree.seq, already_governed)?;
        for e in &appended.events {
            self.tree.apply(e.seq, &e.ts, &e.lane, &e.payload);
        }
        self.seen = crate::store::fingerprint(&self.store.log());
        // Kept for a caller that maintains a resident tree (`f599`): more
        // than one `emit` can run under a single `Project::write`, so a
        // second append's events join the first's and its own offsets win.
        // An `emit` that wrote nothing -- `focus` and `restore` can, though
        // no MCP tool reaches either today -- leaves `wrote` exactly as it
        // was: there is nothing new to fold in, and an empty append's own
        // offsets would only overwrite a real one's with a no-op.
        if !appended.events.is_empty() {
            match self.wrote.take() {
                Some(mut w) => {
                    w.events.extend(appended.events);
                    w.last_line_offset = appended.last_line_offset;
                    w.end_offset = appended.end_offset;
                    self.wrote = Some(w);
                }
                None => self.wrote = Some(appended),
            }
        }
        Ok(())
    }

    fn resolve(&self, s: &str) -> Result<&crate::model::Node, Failure> {
        self.tree
            .resolve(s)
            .ok_or_else(|| Failure::usage(format!("No such node: {s}.")))
    }
}

/// What `resolve_whose` decided, bundled rather than a tuple: a fourth
/// element (`lane_assumed`) is one past what a tuple keeps readable as
/// which field is which.
struct WhoseLane {
    lane: Option<String>,
    pending_lane: Option<PendingLane>,
    /// See `Whose::Declared` and `Ctx::caller_declared`.
    caller_declared: bool,
    /// See `Ctx::lane_assumed`.
    lane_assumed: bool,
    /// See `Ctx::visited`.
    visited: Option<PathBuf>,
    /// See `Ctx::lane_dir`.
    lane_dir: PathBuf,
    /// See `Ctx::folder_finished`.
    folder_finished: Option<String>,
}

/// `t594` §2.3, step 1: decides whose lane a folder is, once its tree is
/// already folded, whether the caller already named it outright, and
/// whether `lane` is only a fallback with no `.vivac/lane` file behind it
/// (`WhoseLane::lane_assumed` -- `t594` §4.6, review round 1: the check this
/// used to feed `lock_for_write` a plain tuple for could not tell "answers
/// `main` because nothing said otherwise" apart from "answers `main`
/// because its own file says so", and only the first is what §6.9 is
/// about). `Whose::Founding` and `Whose::Declared` never have anything to
/// decide -- there is no `Located` to read a worktree off -- and never
/// leave a lane pending. `Founding` counts as assumed: it never had a
/// `Located` to read a lane file off in the first place. `Declared` is
/// exempt from §6.9 (`lock_for_write`) outright, regardless of
/// `lane_assumed`: it is the one case where the caller, not a resolved
/// folder, is the reason this answers as it does.
///
/// For `Whose::Resolved`, three cases:
///
/// 1. `Located.worktree` is `None`: the lane is `Located`'s, as it always
///    was before this task.
/// 2. It is `Some(w)` and `w` is one of the repositories the lane found
///    already declared: still `Located`'s lane. The worktree is that
///    lane's own repository at that path, and nothing more.
/// 3. It is `Some(w)`, it is not, **and `tree_has_lanes`**: `w` is another
///    lane, pending until it writes -- unless `Located`'s lane is finished,
///    by its folder's mark or by the tree (`d4462`). A worktree under a
///    finished lane is that lane's, and writes nothing, rather than joining
///    as a new one on its first write.
///
/// `tree_has_lanes` gates case 3 on purpose (`t594`): it
/// is the justification the task that built this already wrote down --
/// "only happens when the repository already declared a lane" -- and
/// never wired in. Without it, `session.started` alone -- a hook, not a
/// person, and one `.claude/settings.json` usually ships versioned so a
/// worktree the harness throws away can fire it before anyone runs
/// `setup` anywhere -- silently converts a tree nobody asked to convert.
/// With it, a worktree over a tree that has never had a lane declared
/// reads as `Located`'s lane, same as case 1, and writes nothing of its
/// own until a real lane exists to check it against.
///
/// `lane_assumed` is fixed once, from `located.lane.is_none()`, ahead of
/// all three cases: none of them touches whether `Located` itself carried
/// a lane file, only what a worktree underneath it is doing.
fn resolve_whose(whose: Whose, tree: &Tree, tree_has_lanes: bool, store_root: &Path) -> WhoseLane {
    let visited = match &whose {
        Whose::Resolved(l) => l.visited.clone(),
        _ => None,
    };
    let mut decided = decide_whose(whose, tree, tree_has_lanes, store_root);
    decided.visited = visited;
    decided
}

fn decide_whose(whose: Whose, tree: &Tree, tree_has_lanes: bool, store_root: &Path) -> WhoseLane {
    let located = match whose {
        // Neither has a `Located` to read a lane's own folder off.
        Whose::Founding => {
            // The founding lane's folder is the tree's own root by
            // definition (`Located::lane_dir`'s own doc): there is no
            // other folder it could ever be.
            return WhoseLane {
                lane: Some(crate::lane::MAIN.to_string()),
                pending_lane: None,
                caller_declared: false,
                lane_assumed: true,
                lane_dir: store_root.to_path_buf(),
                visited: None,
                folder_finished: None,
            };
        }
        Whose::Declared(id, lane_dir) => {
            // A redeclaration -- the lane already has repositories in
            // `tree.lanes` -- reads this back through `where_to_write`,
            // so it has to be the lane's own folder, not `store_root`:
            // for a lane joined from elsewhere the two are not the same,
            // and resolving its repositories against the tree root
            // instead of its own finds nothing there and reports every
            // one of them missing.
            return WhoseLane {
                lane: Some(id),
                pending_lane: None,
                caller_declared: true,
                lane_assumed: false,
                lane_dir,
                visited: None,
                folder_finished: None,
            };
        }
        Whose::Resolved(l) => l,
    };
    let lane_assumed = located.lane.is_none();
    let lane_dir = located.lane_dir.clone();
    let folder_finished = located.finished().map(str::to_string);
    let found_lane = located
        .lane
        .as_ref()
        .map(|l| l.id.clone())
        .unwrap_or_else(|| crate::lane::MAIN.to_string());
    let found = |lane_dir: PathBuf, folder_finished: Option<String>| WhoseLane {
        lane: Some(found_lane.clone()),
        pending_lane: None,
        caller_declared: false,
        lane_assumed,
        lane_dir,
        visited: None,
        folder_finished,
    };
    let Some(w) = located.worktree.as_ref() else {
        return found(lane_dir, folder_finished);
    };
    if lane_finished_on(folder_finished.as_deref(), tree, &found_lane).is_some() {
        return found(lane_dir, folder_finished);
    }
    let declared: &[crate::event::Repo] = tree
        .lanes
        .get(&found_lane)
        .map(|s| s.repos.as_slice())
        .unwrap_or(&[]);
    if repo_at(declared, &located.lane_dir, w).is_some() || !tree_has_lanes {
        return found(lane_dir, folder_finished);
    }
    // Step 4: the root commit is whatever the lane already declared for
    // the repository whose `.git` is this worktree's `commondir` -- never
    // asked of git again, since the datum is already in the log and this
    // runs on the write path.
    let root = anchor::main_copy_of(w).and_then(|main_root| {
        repo_at(declared, &located.lane_dir, &main_root).and_then(|r| r.root.clone())
    });
    let folder_name = w
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    WhoseLane {
        lane: None,
        pending_lane: Some(PendingLane {
            dir: w.clone(),
            // `d600`'s own guard runs in `emit`, not here (`t594`):
            // see `PendingLane::name`.
            name: folder_name,
            repo: crate::event::Repo {
                path: ".".to_string(),
                root,
            },
        }),
        caller_declared: false,
        lane_assumed,
        lane_dir,
        visited: None,
        folder_finished,
    }
}

/// [`Ctx::refuse_finished`] for a command that writes into the folder or the
/// tree's config without a `Ctx` -- `init`, `setup`, `share` -- and so has
/// to be refused before it shows or writes anything. The folder's mark
/// answers first; the tree is read only without one, and read without
/// writing to it. A tree that cannot be read is left to the command, which
/// fails on it the way it always did.
pub(crate) fn refuse_finished_folder(located: &crate::store::Located) -> Result<(), Failure> {
    if let Some(date) = located.finished() {
        return Err(Failure::lane_finished(date));
    }
    let lane = located
        .lane
        .as_ref()
        .map_or(crate::lane::MAIN, |l| l.id.as_str());
    let Ok(store) = Store::open_from_elsewhere(located.root.clone()) else {
        return Ok(());
    };
    let Ok(tree) = crate::index::load(&store, false) else {
        return Ok(());
    };
    match lane_finished_on(None, &tree, lane) {
        Some(date) => Err(Failure::lane_finished(date)),
        None => Ok(()),
    }
}

/// The day `lane` was finished, if it was: by the tree's own record first,
/// since the log is the authority, and else by its folder's mark. Either is
/// enough on its own: a backup restore can rebuild the folder's mark without
/// it, and the mark can fail to be written at all.
pub(crate) fn lane_finished_on<'a>(
    folder_finished: Option<&'a str>,
    tree: &'a Tree,
    lane: &str,
) -> Option<&'a str> {
    tree.lanes
        .get(lane)
        .and_then(|s| s.finished.as_deref())
        .or(folder_finished)
}

/// The declared repository, if any, whose path resolves to `target` once
/// joined to `lane_dir`: `anchor::main_copy_of`'s own criterion (`t594`
/// task 4). `anchor::same_folder` is what decides it -- this is the
/// comparison `f612` was first found in, between a path this process
/// joined by hand and one read out of files git itself wrote, so a case
/// difference or an 8.3 alias (what a Windows CI runner's own temp
/// directory actually handed out) makes the two disagree textually while
/// still naming the same folder.
fn repo_at<'a>(
    declared: &'a [crate::event::Repo],
    lane_dir: &Path,
    target: &Path,
) -> Option<&'a crate::event::Repo> {
    declared
        .iter()
        .find(|r| anchor::same_folder(&lane_dir.join(&r.path), target))
}

/// The `where.changed` this write has to carry, if any. A complete
/// photograph of the lane's declared repositories, compared against the
/// last one the lane wrote: a branch that differs, a detached sha that
/// differs with no rebase under way, or a repository that appeared or
/// vanished (§2.5). A new commit on the same branch is not a difference --
/// the sha inside a branch is what the stops anchor (§4.4).
fn where_to_write(tree: &Tree, lane: &str, lane_dir: &Path) -> Option<Body> {
    let declared = &tree.lanes.get(lane)?.repos;
    if declared.is_empty() {
        return None;
    }
    let now: Vec<crate::event::WhereRepo> =
        declared.iter().map(|r| snapshot_of(lane_dir, r)).collect();
    let last = tree.wheres.iter().rfind(|w| w.lane == lane);
    match last {
        Some(w) if !moved(&w.repos, &now) => None,
        _ => Some(Body::WhereChanged { repos: now }),
    }
}

/// Whether two photographs say the lane is somewhere else. Compares what
/// the lane is *on* -- the branch, the repository's presence, and the sha
/// only where there is no branch to name and no rebase moving it.
fn moved(before: &[crate::event::WhereRepo], now: &[crate::event::WhereRepo]) -> bool {
    if before.len() != now.len() {
        return true;
    }
    before.iter().zip(now).any(|(b, n)| {
        b.path != n.path
            || b.branch != n.branch
            || b.missing != n.missing
            || b.withheld != n.withheld
            || (b.branch.is_none() && !n.rebasing && b.sha != n.sha)
    })
}

/// One repository's line in the photograph, with the branch name run past
/// the redaction guard. A name the guard refuses is withheld rather than
/// refused: the pillar's "in doubt, refuse the write" was written for
/// prose somebody can rephrase, and a branch name is not ours to rewrite.
/// Withholding keeps both halves of it -- the secret stays out and the
/// write goes through (`d600`).
fn snapshot_of(lane_dir: &Path, r: &crate::event::Repo) -> crate::event::WhereRepo {
    let mut out = crate::event::WhereRepo {
        path: r.path.clone(),
        ..Default::default()
    };
    match anchor::where_of(&lane_dir.join(&r.path)) {
        anchor::Where::Missing => out.missing = true,
        anchor::Where::Head(h) => {
            out.sha = h.sha;
            out.rebasing = h.rebasing;
            match h.branch {
                Some(b) if redact::check_field("branch", &b).is_some() => out.withheld = true,
                b => out.branch = b,
            }
        }
    }
    out
}

/// One `RepoAnchor` per repository the lane has declared and that has a
/// commit to anchor to: this is `f613`'s own fix, replacing "is this
/// folder a repository?" -- `Ctx.anchor`'s own question, still `Null` at a
/// root that holds no git of its own -- with "what has the lane declared
/// underneath it?" A repository with no commit yet, or whose folder is
/// gone, contributes nothing: there is no commit to point at. A lane with
/// no declared repositories -- a tree nobody ran `setup` in, or a
/// worktree still pending -- gets the empty list, and the vivac keeps
/// reading as `anchor` alone (§4.4, `f25`).
fn anchors_of(ctx: &Ctx) -> Vec<crate::event::RepoAnchor> {
    let Some(lane) = ctx.lane.as_deref() else {
        return vec![];
    };
    let Some(state) = ctx.tree.lanes.get(lane) else {
        return vec![];
    };
    state
        .repos
        .iter()
        .filter_map(|r| {
            let repo_root = ctx.lane_dir.join(&r.path);
            // `d4159`: work done in a linked worktree of this repository is
            // anchored where it was done, not at the checkout the session
            // resolved to, and says which worktree by name.
            let site = ctx
                .visited
                .as_deref()
                .and_then(|visited| anchor::site_in(visited, &repo_root));
            let anchor::Where::Head(h) = anchor::where_of(
                site.as_ref()
                    .map_or(repo_root.as_path(), |s| s.root.as_path()),
            ) else {
                return None;
            };
            let sha = h.sha?;
            // A branch name the redaction guard refuses is left out rather
            // than kept under a flag `RepoAnchor` has no room for (§4.4):
            // the sha alone still anchors the vivac, and the write is
            // never blocked over a name that was never ours to reword.
            let branch = match h.branch {
                Some(b) if redact::check_field("branch", &b).is_some() => None,
                b => b,
            };
            // The same rule for the site's name, with a flag because the
            // name is the only thing that says where the work was (`d600`).
            let (site, site_withheld) = match site {
                Some(s) if redact::check_field("site", &s.name).is_some() => (None, true),
                Some(s) => (Some(s.name), false),
                None => (None, false),
            };
            Some(crate::event::RepoAnchor {
                path: r.path.clone(),
                branch,
                sha,
                site,
                site_withheld,
            })
        })
        .collect()
}

/// Builds a vivac out of the stack as it stands right now.
///
/// The `working_set` is **not measured**: measuring which files the pitch
/// touched would need a `post_tool` hook, which is not in Tier 0. It is
/// derived from the `governs` the stack declares, which is what there is, and
/// the `brief` says so rather than pretending it observed it.
fn vivac(
    ctx: &Ctx,
    kind: VivacKind,
    next_intent: &str,
    node_ref: Option<String>,
    label: &str,
) -> Body {
    let stack: Vec<(String, String)> = ctx
        .tree
        .stack()
        .iter()
        .filter_map(|&num| ctx.tree.node_by_num(num))
        .map(|n| (n.alias(), n.title(&ctx.tree).to_string()))
        .collect();
    let mut working_set: Vec<String> = ctx
        .tree
        .stack()
        .iter()
        .filter_map(|&num| ctx.tree.node_by_num(num))
        .flat_map(|n| n.governs(&ctx.tree).into_iter().map(str::to_string))
        .collect();
    working_set.sort();
    working_set.dedup();
    Body::VivacCreated {
        vivac: id::ulid(),
        num: ctx.tree.next_vivac_num.max(1),
        kind,
        stack,
        working_set,
        next_intent: next_intent.to_string(),
        anchor: ctx.anchor.snapshot(),
        anchors: anchors_of(ctx),
        node_ref,
        label: label.to_string(),
    }
}

/// No text reaches the log without coming through here. `root` is the tree
/// the text is written to: what an agent read in it is what the text may not
/// repeat (`d4600`).
fn guard_text(root: &Path, fields: &[(&str, &str)]) -> R {
    match redact::check_fields(fields).or_else(|| crate::session::read_secret_in(root, fields)) {
        Some(h) => Err(Failure::Redaction(Box::new(h))),
        None => Ok(()),
    }
}

/// Text off an untrusted payload, made safe to store without failing the
/// write. What the guard objected to never gets in; what replaces it names
/// the rule and nothing else, so the log shows that a refusal happened
/// without repeating what caused it.
fn guarded_or_refused(root: &Path, field: &str, text: &str) -> String {
    match redact::check_field(field, text)
        .or_else(|| crate::session::read_secret_in(root, &[(field, text)]))
    {
        Some(f) => format!("refused: {}", f.rule),
        None => text.to_string(),
    }
}

/// `--root` given together with `--parent` on `add`, `decide` or `push`:
/// both name where a node is born, and a node is born in one place. `t533`
/// §1.1, `d757` for `push`.
fn root_and_parent_error() -> Failure {
    Failure::usage(
        "--root and --parent both say where it is born, and a node is born in one place.\n  \
         Keep the one you mean.",
    )
}

/// The node `push --parent` names, resolved and checked open. Opening under
/// a closed or abandoned node would silently reopen a claim nobody made;
/// opening under a parked one would silently take back what somebody put
/// off. `d757`.
fn open_parent(ctx: &Ctx, id: &str) -> Result<crate::model::Node, Failure> {
    let n = ctx.resolve(id)?.clone();
    if n.state == State::Suspended {
        return Err(Failure::Model(format!(
            "  {} is parked. New work does not open under it until someone takes it back.\n\n  \
             To take it back:  vivac focus {}",
            n.alias(),
            n.num
        )));
    }
    if !n.state.is_open() {
        return Err(Failure::Model(format!(
            "  {} is {}. New work does not open under it.\n\n  \
             If it really was not finished:  vivac focus {} --reopen",
            n.alias(),
            n.state.word(n.kind),
            n.num
        )));
    }
    Ok(n)
}

/// Refuses a title that is the id of a node that exists (`f943`): the alias
/// every listing prints, or the node's ULID, once trimmed and nothing more.
/// A title cannot be changed later, so one that only names where the work
/// hangs from would stay wrong for good; `parent` is where that goes. Only
/// those two shapes count -- `t99999` with no such node, `v2` or `t145
/// follow-up` are titles, and a bare number or a prefix is not an id here --
/// so this reads the tree directly instead of going through `Ctx::resolve`.
///
/// `command` is the verb's own line for hanging the node, with `<ALIAS>`
/// standing for the node it names; the alias is the node's, even when the
/// title was its ULID. Runs before anything is written, and fails the way
/// `open_parent` does.
fn refuse_id_as_title(ctx: &Ctx, title: &str, command: &str) -> Result<(), Failure> {
    let shown = title.trim();
    let by_alias = || {
        let mut chars = shown.chars();
        let letter = chars.next()?;
        let digits = chars.as_str();
        if !letter.is_ascii_alphabetic()
            || digits.is_empty()
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let node = ctx.tree.node_by_num(digits.parse().ok()?)?;
        (node.alias() == shown).then_some(node)
    };
    let Some(node) = ctx.tree.node(shown).or_else(by_alias) else {
        return Ok(());
    };
    Err(Failure::Model(format!(
        "  \"{shown}\" is the id of a node, not a title, and a title cannot be changed later.\n  \
         To hang the new node from it:  {}",
        command.replace("<ALIAS>", &node.alias())
    )))
}

/// The stack's own nodes not on `num`'s path, and that path's own nodes not
/// yet on the stack -- each kept in its source's own order, so a caller
/// decides for itself how a `Popped` or a `Pushed` per node reads in the
/// log. Shared by `focus`, stepping back onto an existing node, and `push
/// --parent`, opening new work under one instead (`d757`).
fn stack_to(ctx: &Ctx, num: u64) -> (Vec<u64>, Vec<(u64, String)>) {
    let lineage: Vec<(u64, String)> = ctx
        .tree
        .ancestors(num)
        .iter()
        .map(|n| (n.num, n.id.clone()))
        .collect();
    let to_pop: Vec<u64> = ctx
        .tree
        .stack()
        .iter()
        .copied()
        .filter(|n| !lineage.iter().any(|(lineage_num, _)| lineage_num == n))
        .collect();
    let to_push: Vec<(u64, String)> = lineage
        .into_iter()
        .filter(|(n, _)| !ctx.tree.stack().contains(n))
        .collect();
    (to_pop, to_push)
}

fn kind_of(raw: Option<&str>, fallback: Kind) -> Result<Kind, Failure> {
    match raw {
        None => Ok(fallback),
        Some(s) => Kind::parse(s)
            .ok_or_else(|| Failure::usage(format!("Unknown type: {s}. They are: {}", Kind::ALL))),
    }
}

/// The node `--supersedes` names, once it is fit to be replaced (`d994`).
/// One check for `add`, `push` and `decide`, run before anything is written:
/// the old node has to be a governing kind, then still in force, and -- for
/// `add` and `push`, which pass the kind they are about to create -- the new
/// node has to be one of those kinds too.
fn superseded_by(
    ctx: &Ctx,
    old: &str,
    new_kind: Option<Kind>,
    via_mcp: bool,
) -> Result<Node, Failure> {
    let n = ctx.resolve(old)?.clone();
    let alias = n.alias();
    if !is_governing(n.kind) {
        return Err(Failure::Model(format!(
            "  {alias} cannot be replaced: only a decision, a constraint, a rule or a pillar is. Close it with vivac done instead."
        )));
    }
    if !n.state.is_open() {
        return Err(Failure::Model(format!(
            "  {alias} is {} already: only one still in force is replaced.",
            n.state.word(n.kind)
        )));
    }
    if let Some(kind) = new_kind.filter(|k| !is_governing(*k)) {
        let (flag, place) = if via_mcp {
            ("supersedes", "in type")
        } else {
            ("--supersedes", "with --type")
        };
        return Err(Failure::Model(format!(
            "  {flag} is only for a decision, a constraint, a rule or a pillar, and this one's type is {}: give it one of those {place}.",
            kind.word()
        )));
    }
    Ok(n)
}

/// The event that retires `old` for the node numbered `num` and born as
/// `kind` (`decide`'s own, now shared with `add` and `push`).
fn superseded_event(old: &Node, kind: Kind, num: u64) -> Body {
    Body::StateChanged {
        node: old.id.clone(),
        state: State::Superseded,
        outcome: format!("superseded by {}{num}", kind.prefix()),
        forced: false,
        until: None,
    }
}

/// The four kinds that govern and so can be replaced: the ones `is_front`
/// keeps out of pending work.
fn is_governing(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Decision | Kind::Constraint | Kind::Pillar | Kind::Rule
    )
}

/// The same guard `note` is held to: one line, not empty. `d415`.
fn validate_arm_text(s: &str) -> Result<(), Failure> {
    if s.trim().is_empty() {
        return Err(Failure::usage("An arm cannot be empty."));
    }
    if s.contains('\n') {
        return Err(Failure::usage(
            "An arm is one line: write it the way it would be typed.",
        ));
    }
    Ok(())
}

/// Is this slashed-and-unnormalized folder absolute? Checked on every
/// system regardless of which one is running, per `d441`: the log travels,
/// and a path only Windows would call absolute still carries this machine's
/// layout once it lands somewhere else.
fn is_absolute_arm_dir(slashed: &str) -> bool {
    if slashed.starts_with('/') || slashed.starts_with('~') {
        return true;
    }
    let mut chars = slashed.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic()
    )
}

/// `./vivac/` -> `vivac`; `vivac\src` (already slashed to `vivac/src`) stays
/// `vivac/src`; `.`, `./` or `.\` (slashed to `./`) -> `.`. `d441`.
fn normalize_arm_dir(slashed: &str) -> String {
    let parts: Vec<&str> = slashed
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .collect();
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// Checks 3 through 6 of `d441`'s six, shared by `--arm-dir` (`add`, `push`)
/// and `--dir` (`arm`): once a folder is known to have been given at all --
/// check 1 or 2, which differ in wording by caller -- absolute, `..`,
/// redaction and existence are the same check regardless of which flag
/// named it.
fn validate_arm_dir(raw: &str, tree_root: &Path) -> Result<String, Failure> {
    let slashed = raw.replace('\\', "/");
    if is_absolute_arm_dir(&slashed) {
        return Err(Failure::usage(
            "An arm's folder is relative to the one that holds .vivac: an \
             absolute path would write this machine's layout into the log.",
        ));
    }
    if slashed.split('/').any(|c| c == "..") {
        return Err(Failure::usage(
            "An arm's folder has to be inside the one that holds .vivac.",
        ));
    }
    let normalized = normalize_arm_dir(&slashed);
    guard_text(tree_root, &[("dir", &normalized)])?;
    if !tree_root.join(&normalized).is_dir() {
        return Err(Failure::usage(format!(
            "There is no folder {normalized} inside the one that holds .vivac."
        )));
    }
    Ok(normalized)
}

/// The wording of the missing-folder and folder-without-arm messages, in the
/// two vocabularies a flag can be named in: the CLI's own `--flag`, and
/// MCP's bare argument name. §21: "the same texts, with `arm_dir` in place
/// of `--arm-dir`, `dir` in place of `--dir` and `arm` in place of `--arm`."
fn needs_arm_dir_message(via_mcp: bool) -> String {
    let flag = if via_mcp { "arm_dir" } else { "--arm-dir" };
    format!(
        "An arm needs {flag}: the folder it runs in, relative to the one \
         that holds .vivac. Use . for that folder itself."
    )
}

fn arm_dir_without_arm_message(via_mcp: bool) -> String {
    let (dir_flag, arm_flag) = if via_mcp {
        ("arm_dir", "arm")
    } else {
        ("--arm-dir", "--arm")
    };
    format!("{dir_flag} says where an arm runs, and no {arm_flag} was given.")
}

fn needs_dir_message(via_mcp: bool) -> String {
    let flag = if via_mcp { "dir" } else { "--dir" };
    format!(
        "An arm needs {flag}: the folder it runs in, relative to the one \
         that holds .vivac. Use . for that folder itself."
    )
}

/// `--arm`/`--arm-dir`, checked against the type it is born with. `d415`:
/// only a rule may carry one, and it may carry none -- a rule with no arm is
/// judged. `d441`: whenever one or more `--arm` are given, `--arm-dir` is
/// mandatory and names the one folder every arm in this call runs in.
/// `via_mcp` only ever changes which vocabulary the missing-folder messages
/// use, never the check itself.
fn arms_of(
    ctx: &Ctx,
    raw: Vec<String>,
    dir: Option<String>,
    kind: Kind,
    via_mcp: bool,
) -> Result<Vec<Arm>, Failure> {
    if !raw.is_empty() && kind != Kind::Rule {
        return Err(Failure::usage(format!(
            "Only a rule has an arm; this would be {}.",
            kind.with_article()
        )));
    }
    if raw.is_empty() {
        if dir.is_some() {
            return Err(Failure::usage(arm_dir_without_arm_message(via_mcp)));
        }
        return Ok(vec![]);
    }
    let dir = match dir {
        Some(d) if !d.trim().is_empty() => d,
        _ => return Err(Failure::usage(needs_arm_dir_message(via_mcp))),
    };
    let normalized = validate_arm_dir(&dir, &ctx.store.root)?;
    for (i, a) in raw.iter().enumerate() {
        validate_arm_text(a)?;
        if raw[..i].contains(a) {
            return Err(Failure::usage(format!("The same arm is given twice: {a}")));
        }
    }
    Ok(raw
        .into_iter()
        .map(|command| Arm {
            dir: normalized.clone(),
            person: crate::session::person_at_terminal(via_mcp)
                || crate::session::said_appears(&ctx.store.root, &command),
            command,
        })
        .collect())
}

/// The words a norm may quote must be words the person typed in this tree's
/// recent sessions, as the prompt hook received them (`d4595`). Nothing is
/// written when they are not, and the refusal says what to do instead.
fn check_said(ctx: &Ctx, said: &str) -> Result<(), Failure> {
    if crate::session::said_appears(&ctx.store.root, said) {
        return Ok(());
    }
    Err(Failure::usage(
        "  said is not in what the person typed in this tree's recent sessions.\n  \
         Copy their words exactly, in their language, without joining two messages;\n  \
         or leave said out and the norm is kept as a proposal.",
    ))
}

/// What a node is born with as a norm (`d4595`). `said` is only for a
/// constraint, rule or pillar, and only when the person typed it. Without it
/// a norm is confirmed by a person at a terminal, and otherwise it is a
/// proposal: kept, and handed over as data. Every other kind carries neither.
fn authority_of(
    ctx: &Ctx,
    kind: Kind,
    said: Option<String>,
    via_mcp: bool,
) -> Result<(Option<String>, Option<NormOrigin>), Failure> {
    let norm = matches!(kind, Kind::Constraint | Kind::Rule | Kind::Pillar);
    match said {
        Some(_) if !norm => {
            let flag = if via_mcp { "said" } else { "--said" };
            Err(Failure::usage(format!(
                "{flag} goes on a norm (constraint, rule or pillar), and this is {}",
                kind.with_article()
            )))
        }
        Some(said) => {
            check_said(ctx, &said)?;
            Ok((Some(said), Some(NormOrigin::Said)))
        }
        None if !norm => Ok((None, None)),
        None if crate::session::person_at_terminal(via_mcp) => {
            Ok((None, Some(NormOrigin::Terminal)))
        }
        None => Ok((None, Some(NormOrigin::Proposal))),
    }
}

/// `attest <id>... [--said "<words>"]` -- a proposal confirmed, either with
/// the person's words once they have said them, or, with none, by a person at
/// a terminal (`d4595`). Appends one line for each and rewrites none, and
/// writes all of them or none. Only a proposal can be confirmed: a norm
/// already in force has nothing to confirm.
pub fn attest(ctx: &mut Ctx, p: params::Attest) -> Result<Outcome, Failure> {
    const TERMINAL_HINT: &str =
        "\n  A person at a terminal can confirm it without said: vivac attest <id>";
    let mut nodes: Vec<Node> = Vec::new();
    for id in &p.ids {
        let n = ctx.resolve(id)?.clone();
        if n.standing() != Standing::Proposal {
            return Err(Failure::usage(format!(
                "{} is not a proposal: only a norm an agent wrote without the person's words can be confirmed.",
                n.alias()
            )));
        }
        if nodes.iter().any(|seen| seen.num == n.num) {
            return Err(Failure::usage(format!("{} is named twice.", n.alias())));
        }
        nodes.push(n);
    }
    match &p.said {
        Some(said) => {
            if nodes.len() > 1 {
                return Err(Failure::usage(
                    "--said confirms one norm: it quotes words that were about one.",
                ));
            }
            check_said(ctx, said).map_err(|e| match e {
                Failure::Usage(m) => Failure::usage(format!("{m}{TERMINAL_HINT}")),
                other => other,
            })?;
            guard_text(&ctx.store.root, &[("said", said)])?;
        }
        None if crate::session::person_at_terminal(p.via_mcp) => {}
        None => {
            return Err(Failure::usage(format!(
                "usage: vivac attest <id> --said \"<the person's exact words>\"{TERMINAL_HINT}"
            )));
        }
    }
    ctx.emit(
        nodes
            .iter()
            .map(|n| Body::NodeAttested {
                node: n.id.clone(),
                said: p.said.clone(),
            })
            .collect(),
    )?;
    Ok(Outcome::Attested {
        aliases: nodes.iter().map(Node::alias).collect(),
        said: p.said,
    })
}

/// Splits one `--against` entry on the **first** `:`: the id to its left,
/// the sentence to its right, both trimmed. `t426` §2.1: the sentence may
/// carry more colons of its own.
fn split_against_entry(raw: &str) -> Result<(&str, &str), Failure> {
    let form_error =
        || Failure::usage("--against needs an id and a sentence: --against \"r12: why it holds\"");
    let (id, why) = raw.split_once(':').ok_or_else(form_error)?;
    let (id, why) = (id.trim(), why.trim());
    if id.is_empty() || why.is_empty() {
        return Err(form_error());
    }
    Ok((id, why))
}

/// `--against`, checked against what it points at. `t426` §2.1 and §2.2:
/// shared by `decide`, `push`, `add` and `declare`, since every one of them
/// judges an entry by the same questions -- only `push` and `add` ever
/// call it with a `kind` that is not already `Kind::Decision`, since a
/// decision is the only kind that may carry one.
///
/// Every check runs **before** anything is written, in order: the form of
/// each entry, that the id exists, that it names a pillar or a rule, that
/// it still governs, and that no id repeats within this one call.
fn against_of(ctx: &Ctx, raw: Vec<String>, kind: Kind) -> Result<Vec<Against>, Failure> {
    if !raw.is_empty() && kind != Kind::Decision {
        return Err(Failure::usage(format!(
            "--against goes on a decision, and this is {}",
            kind.with_article()
        )));
    }
    let mut out = Vec::with_capacity(raw.len());
    let mut seen: Vec<u64> = Vec::with_capacity(raw.len());
    for entry in &raw {
        let (id, why) = split_against_entry(entry)?;
        let n = ctx
            .tree
            .resolve(id)
            .ok_or_else(|| Failure::usage(format!("No such node: {id}.")))?;
        if !matches!(n.kind, Kind::Pillar | Kind::Rule) {
            return Err(Failure::usage(format!(
                "--against points at a pillar or a rule, and {} is {}",
                n.alias(),
                n.kind.with_article()
            )));
        }
        if !n.state.is_open() {
            return Err(Failure::usage(format!(
                "--against points at what still governs, and {} is {}: vivac rules lists what does",
                n.alias(),
                n.state.word(n.kind)
            )));
        }
        if seen.contains(&n.num) {
            return Err(Failure::usage(format!(
                "--against names {} twice",
                n.alias()
            )));
        }
        seen.push(n.num);
        out.push(Against {
            node: n.id.clone(),
            why: why.to_string(),
        });
    }
    Ok(out)
}

/// What it takes to create a node, named rather than positional.
///
/// `title` and `why` stay borrowed rather than owned: every caller still
/// needs its own copy afterwards (a title goes into the vivac, `add`'s
/// `where_at` reads the parent, not this), so taking a slice costs nothing
/// and asking for an owned `String` here would just make each caller clone
/// one it already had.
struct Born<'a> {
    title: &'a str,
    why: &'a str,
    kind: Kind,
    parent: Option<String>,
    refs: Vec<String>,
    governs: Vec<String>,
    blocks: bool,
    arms: Vec<Arm>,
    /// Already validated by `against_of`. Empty for every kind that is not
    /// a decision, since only a decision may carry one.
    against: Vec<Against>,
    /// What a norm is born with (`authority_of`): the person's words it
    /// quotes and where its authority came from. Both `None` for every kind
    /// that is not a norm.
    said: Option<String>,
    origin: Option<NormOrigin>,
}

/// Creates a node. Returns the event, the alias number assigned, and
/// whether the `against` key was written empty -- `d445`'s `no_against`,
/// which `push`, `add` and `decide` each fold into their own `Outcome`.
///
/// Takes a `Born` already extracted rather than `&Args`: the three ops that
/// call this (`push`, `add`, `decide`) do not all read the fields the same
/// way (`add` defaults `why` with `.opt_or`, `push` demands it), so the
/// reading stays with each caller and only the shared write comes here.
fn born(ctx: &Ctx, b: Born) -> Result<(Body, u64, String, bool), Failure> {
    crate::artifacts::validate_references(&ctx.tree, &b.refs)?;
    let mut fields: Vec<(&str, &str)> = vec![("title", b.title), ("why", b.why)];
    fields.extend(b.refs.iter().map(|r| ("ref", r.as_str())));
    fields.extend(b.governs.iter().map(|g| ("governs", g.as_str())));
    fields.extend(b.arms.iter().map(|a| ("arm", a.command.as_str())));
    fields.extend(b.against.iter().map(|a| ("against", a.why.as_str())));
    fields.extend(b.said.iter().map(|s| ("said", s.as_str())));
    guard_text(&ctx.store.root, &fields)?;

    let node = id::ulid();
    let num = ctx.tree.next_num.max(1);
    // `t426` §1.1: `Some` only for a decision born while at least one
    // pillar or rule is open -- the same predicate `vivac rules` lists
    // under -- and `Some(vec![])` when nothing was declared. Every other
    // node keeps writing exactly the bytes it always has.
    let against = (b.kind == Kind::Decision && ctx.tree.has_open_governance()).then_some(b.against);
    let no_against = against.as_ref().is_some_and(Vec::is_empty);
    Ok((
        Body::NodeCreated {
            node: node.clone(),
            num,
            kind: b.kind,
            title: b.title.to_string(),
            why: b.why.to_string(),
            parent: b.parent,
            blocks: b.blocks,
            refs: b.refs,
            governs: b.governs,
            arms: b.arms,
            against,
            said: b.said,
            origin: b.origin,
        },
        num,
        node,
        no_against,
    ))
}

/// Builds the source decision for an authored agent revision under the caller's lock.
pub(crate) fn agent_revision(
    ctx: &Ctx,
    title: &str,
    why: &str,
    parent: Option<&str>,
    against: Vec<String>,
) -> Result<(Body, String), Failure> {
    if ctx.lock.is_none() || why.trim().is_empty() {
        return Err(Failure::usage(
            "Agent revisions need --why and the tree's write lock.",
        ));
    }
    let parent = match parent {
        Some(id) => Some(ctx.resolve(id)?.id.clone()),
        None => ctx.tree.focus().map(|node| node.id.clone()),
    };
    let against = against_of(ctx, against, Kind::Decision)?;
    let (event, _, node, _) = born(
        ctx,
        Born {
            title,
            why,
            kind: Kind::Decision,
            parent,
            refs: vec![],
            governs: vec![],
            blocks: false,
            arms: vec![],
            against,
            said: None,
            origin: None,
        },
    )?;
    Ok((event, node))
}

/// `push` — open a detour. It is **the** operation: the provenance edge is
/// created here on its own, with nobody having to remember to declare it.
///
/// `--root` (`t533` §1) means born with no parent, nothing more: the kind
/// still defaults the way it always has for a parentless node (`Kind::Goal`),
/// and `add`/`decide`'s own stacks never move either way. On `push`, it also
/// leaves the stack holding only the new node -- what was on it stays open in
/// the tree, and the events that record it are the same ones `focus` already
/// writes crossing branches: a `stack.popped` per node that leaves, top to
/// bottom, then the `stack.pushed` of the new one.
///
/// `--parent` (`d757`) opens under a node other than the focus instead: the
/// stack is rebuilt to that node's own path, the way `focus` rebuilds it,
/// and the new node lands on top in the same move. Refused together with
/// `--root` -- a node is born in one place -- and on a node that is closed,
/// abandoned or parked (`open_parent`), so this never revives in silence
/// what somebody closed or put off.
pub fn push(ctx: &mut Ctx, p: params::Push) -> Result<Outcome, Failure> {
    let spine_before = ctx.tree.spine_nums();
    if p.root && p.parent.is_some() {
        return Err(root_and_parent_error());
    }
    refuse_id_as_title(
        ctx,
        &p.title,
        "vivac push \"<title>\" --why \"<why>\" --parent <ALIAS>",
    )?;
    let target = match &p.parent {
        Some(id) => Some(open_parent(ctx, id)?),
        None => None,
    };
    let parent = if p.root {
        None
    } else if let Some(t) = &target {
        Some(t.id.clone())
    } else {
        ctx.tree.focus().map(|n| n.id.clone())
    };
    let kind = kind_of(
        p.kind.as_deref(),
        if parent.is_none() {
            Kind::Goal
        } else {
            Kind::Task
        },
    )?;
    let superseded = match &p.supersedes {
        Some(s) => Some(superseded_by(ctx, s, Some(kind), p.via_mcp)?),
        None => None,
    };
    let arms = arms_of(ctx, p.arms, p.arm_dir, kind, p.via_mcp)?;
    let against = against_of(ctx, p.against, kind)?;
    let (said, origin) = authority_of(ctx, kind, None, p.via_mcp)?;
    let proposal = origin == Some(NormOrigin::Proposal);
    let (ev, num, node, no_against) = born(
        ctx,
        Born {
            title: &p.title,
            why: &p.why,
            kind,
            parent: parent.clone(),
            refs: p.refs,
            governs: p.governs,
            blocks: p.blocks,
            arms,
            against,
            said,
            origin,
        },
    )?;
    // What leaves the stack, and what joins it to reach the target's own
    // path: `--root` clears it outright and nothing joins; `--parent`
    // rebuilds it the way `focus` would; a plain push moves neither. Bottom
    // to top, kept for `left_stack` below and for what the vivac freezes.
    let (to_pop, to_push): (Vec<u64>, Vec<(u64, String)>) = if p.root {
        (ctx.tree.stack().to_vec(), Vec::new())
    } else if let Some(t) = &target {
        stack_to(ctx, t.num)
    } else {
        (Vec::new(), Vec::new())
    };
    // The vivac goes **before** the push: it freezes the stack at the moment
    // of the fork, which is the belay where you make yourself safe before
    // setting off. The `next_intent` is the child being opened, because that
    let v = vivac(ctx, VivacKind::Push, &p.title, parent, "");
    let mut evs = vec![v, ev];
    if let Some(old) = &superseded {
        evs.push(superseded_event(old, kind, num));
    }
    for &n in to_pop.iter().rev() {
        if let Some(left) = ctx.tree.node_by_num(n) {
            evs.push(Body::Popped {
                node: left.id.clone(),
            });
        }
    }
    for (_, id) in &to_push {
        evs.push(Body::Pushed { node: id.clone() });
    }
    evs.push(Body::Pushed { node });
    ctx.emit(evs)?;

    let left_stack: Vec<String> = to_pop
        .iter()
        .filter_map(|&n| ctx.tree.node_by_num(n))
        .map(|n| n.alias())
        .collect();
    // The deepest of what left that is still open or parked: the one worth
    // naming to get back to. Depth here means position in the old stack, top
    // first, not how far it is from any root.
    let back_to: Option<String> = to_pop
        .iter()
        .rev()
        .filter_map(|&n| ctx.tree.node_by_num(n))
        .find(|n| matches!(n.state, State::Active | State::Suspended))
        .map(|n| n.alias());

    // `emit` already applied the push in memory, so the stack includes the
    // new node and there is no need to add one.
    let depth_of = ctx.tree.stack_depth();
    // §6.1: intervene, never block. A deep stack is almost never lack of
    // discipline: the root goal moved and nobody re-rooted. `--root` always
    // leaves the stack one level deep, so this never fires for it, and
    // `--parent` rebuilds the stack to the node the agent chose, so a depth
    // reached that way was picked on purpose, not drifted into -- measured
    // twice, a push under a level-3 node came back with this advice although
    // the node was exactly where it belonged (`d796`, `f758`).
    let advice = if depth_of >= 4 && target.is_none() {
        // The node named is the **bottom of this stack**, never the tree's
        // first root: the number measures the stack (`f156`), so taking the
        // number from one place and the node from another gives a true count
        // pointing at the wrong goal. It showed up as soon as there was more
        // than one root -- which is what `promote` exists to make -- and the
        // advice named whichever root was written first, closed or not
        // (`f331`).
        ctx.tree.stack_bottom().map(|root| outcome::DepthAdvice {
            depth: depth_of,
            root_alias: root.alias(),
            root_title: root.title(&ctx.tree).to_string(),
            // `t533` §2.5: the bottom can now be closed or parked, since
            // `done`/`park` no longer unstack a node that is not the top.
            root_mark: (!root.state.is_open()).then(|| root.state.word(root.kind).to_string()),
        })
    } else {
        None
    };
    Ok(Outcome::Pushed {
        alias: format!("{}{}", kind.prefix(), num),
        title: p.title,
        blocks: p.blocks,
        advice,
        no_against,
        left_stack,
        back_to,
        under: target.map(|t| t.alias()),
        superseded: superseded.map(|v| outcome::SupersededNode { alias: v.alias() }),
        norms: norms_of_new_spine(&ctx.tree, &spine_before),
        proposal,
    })
}

/// The norms that stop reaching sessions because `num` was just closed, in a
/// tree that scopes its norms by work: the open ones hanging directly from
/// it. A norm under a subtask that is still open lives on, and so does one
/// whose parent was closed before this call. Nothing for a close that wrote
/// nothing, and nothing in a `legacy` tree, where a closed parent changes
/// no norm's reach.
fn expiring_norms(tree: &Tree, num: u64, closed: &outcome::Closed) -> Vec<outcome::NormRow> {
    if closed.already.is_some() || closed.still_standing.is_some() {
        return Vec::new();
    }
    norms_closing_with(tree, &[num])
}

/// The open norms hanging directly from any node of `nums`, in a tree that
/// scopes its norms by work: the ones that stop reaching sessions once those
/// nodes are closed, whether they already are (`pop`, `done`) or are about to
/// be (`lane finish`, before and after). Nothing in a `legacy` tree. Ordered
/// by number.
pub(crate) fn norms_closing_with(tree: &Tree, nums: &[u64]) -> Vec<outcome::NormRow> {
    if tree.scope() != crate::event::Scope::Work {
        return Vec::new();
    }
    let mut found: Vec<&Node> = nums
        .iter()
        .flat_map(|&num| tree.children(num))
        .filter(|n| n.kind == Kind::Constraint && n.state.is_open() && n.in_force())
        .collect();
    found.sort_by_key(|n| n.num);
    found
        .into_iter()
        .map(|n| outcome::NormRow {
            alias: n.alias(),
            title: n.norm_text(tree),
        })
        .collect()
}

/// The open norms hanging directly from a node that joined the focus line
/// with this move and was not on it before, leaving out the ones whose work
/// is closed. The difference between the two lines, so it needs no memory of
/// the session: the CLI and the MCP server never learn its id.
fn norms_of_new_spine(tree: &Tree, before: &HashSet<u64>) -> Vec<outcome::NormRow> {
    let Some(&top) = tree.stack().last() else {
        return Vec::new();
    };
    let joined: HashSet<u64> = tree
        .spine_nums()
        .into_iter()
        .filter(|num| !before.contains(num))
        .collect();
    tree.branch_norms(top)
        .into_iter()
        .filter(|n| n.parent.is_some_and(|p| joined.contains(&p)))
        .map(|n| outcome::NormRow {
            alias: n.alias(),
            title: n.norm_text(tree),
        })
        .collect()
}

/// `pop` — close the focus and come back to the parent with context.
///
/// `f552` (`t533` §2.2): the focus can now be something `done` or `park`
/// closed while it sat below the top of the stack, and the path only reached
/// it once everything above it was popped in turn. Popping it does not undo
/// that: nothing is open to close, so no `state.changed` is written, the
/// closure rule is never consulted, and `--force` changes nothing. The
/// `stack.popped` and the vivac are written exactly as they always are.
///
/// `f884`/`d885`: a decision still in force is a different case from either
/// of those, and comes first -- an ACTIVE decision pushed as the focus does
/// not close on `pop` either, the same rule `d879` gave `done`, applied to
/// the other door. The stack still steps back, so `pop` is never refused;
/// only `Body::Popped` is written, no `Body::StateChanged`, and `--force`
/// changes nothing here either, for the same reason it changes nothing in
/// `f552`'s branch: there is no closure condition to force past. An outcome
/// text handed to `pop` would otherwise be silently dropped, so it is kept,
/// as a note on the decision, in the same `emit` as the `Popped`.
pub fn pop(ctx: &mut Ctx, p: params::Pop) -> Result<Outcome, Failure> {
    let focus = ctx
        .tree
        .focus()
        .ok_or_else(|| {
            Failure::usage(
                "The stack is empty. Open something:  vivac push \"<title>\" --why \"<reason>\"",
            )
        })?
        .clone();
    let outcome_text = p.outcome.as_str();
    // `d915`: the outcome is what was finished, and it lives on the node.
    // Handed to the stop as its intent, the brief read it back as what was
    // about to happen (`f910`), so without `--next` there is none.
    let next = p.next.as_deref().unwrap_or("");
    guard_text(
        &ctx.store.root,
        &[("outcome", outcome_text), ("next", next)],
    )?;
    let left = left_open(
        &ctx.tree,
        Some(focus.num),
        &focus.refs(&ctx.tree),
        outcome_text,
    );
    let v = vivac(ctx, VivacKind::Pop, next, Some(focus.id.clone()), "");
    // Trap: two separate `emit`s in a row, not one lot like `push` -- one
    // inside `close_node` (or one of the two bare branches below), one here
    // for the vivac -- and the parent's counts below have to be read only
    // after both, or the number comes out wrong.
    let closed = if focus.kind == Kind::Decision && focus.state.is_open() {
        let note_kept = !outcome_text.is_empty();
        let mut evs = vec![Body::Popped {
            node: focus.id.clone(),
        }];
        if note_kept {
            evs.push(Body::NodeNoted {
                node: focus.id.clone(),
                note: outcome_text.to_string(),
            });
        }
        ctx.emit(evs)?;
        outcome::Closed {
            alias: focus.alias(),
            title: focus.title(&ctx.tree).to_string(),
            force: p.force,
            already: None,
            still_standing: Some(note_kept),
        }
    } else if focus.state.is_open() {
        close_node(ctx, &focus, outcome_text, p.force, true)?
    } else {
        ctx.emit(vec![Body::Popped {
            node: focus.id.clone(),
        }])?;
        outcome::Closed {
            alias: focus.alias(),
            title: focus.title(&ctx.tree).to_string(),
            force: p.force,
            already: Some(focus.state.word(focus.kind).to_string()),
            still_standing: None,
        }
    };
    ctx.emit(vec![v])?;
    let parent = match focus.parent.and_then(|p| ctx.tree.node_by_num(p)) {
        Some(parent) => Some(outcome::PoppedTo {
            alias: parent.alias(),
            title: parent.title(&ctx.tree).to_string(),
            counts: ctx.tree.counts(parent.num),
        }),
        None => None,
    };
    // Read after both emits: the close and then the stop. A `--next` makes
    // the stop a spoken one, which starts the count over.
    let asks_for_next = asks_for_next(&ctx.tree, &closed);
    let expiring_norms = expiring_norms(&ctx.tree, focus.num, &closed);
    Ok(Outcome::Popped {
        closed,
        parent,
        left_open: left,
        expiring_norms,
        asks_for_next,
    })
}

/// `d937`: what a close adds when the lane's latest close crossed a multiple
/// of 25 changes since its last spoken stop. Only a command that wrote a close
/// can show it: a node already closed, or a decision popped off the stack,
/// wrote none, and the lane's flag would still be standing from the last one.
fn asks_for_next(tree: &Tree, closed: &outcome::Closed) -> Option<outcome::AsksForNext> {
    if closed.already.is_some() || closed.still_standing.is_some() {
        return None;
    }
    let state = tree.state();
    state.close_crossing.then(|| outcome::AsksForNext {
        changes: state.since_spoken,
        since: tree.last_spoken_vivac().map(|v| v.alias()),
    })
}

/// `d926`: the findings still open that a close or a decision leaves
/// behind -- born right under `num`, or named in `refs` or in the prose
/// just written.
///
/// Opening a finding happens at a seam, and closing one happened at none:
/// the work that fixed it usually named it -- 171 of the 388 closed by
/// 29-sep-2026 were named by a decision or by another node's close before
/// their own -- and nothing put it in front of anyone then (`q664`). So the
/// seam that just fired shows them. It asks nothing and waits for nothing:
/// ignored, the tree stays exactly as it was, which is what keeps this off
/// the relevance judgement `r510` forbids.
///
/// Only words with a letter before the number count as names, the way an
/// alias is written: a bare number in prose is a quantity far more often
/// than a node. A parked finding is left out, since someone already said
/// *not now* about it.
fn left_open(tree: &Tree, num: Option<u64>, refs: &[&str], prose: &str) -> Vec<outcome::LeftOpen> {
    let mut found: Vec<&Node> = num.map(|n| tree.children(n)).unwrap_or_default();
    let words = prose.split(|c: char| !c.is_ascii_alphanumeric());
    for w in refs.iter().copied().chain(words) {
        let w = w.trim().trim_start_matches('#');
        if w.starts_with(|c: char| c.is_ascii_alphabetic()) && looks_like_an_id(w) {
            found.extend(tree.resolve(w));
        }
    }
    found.retain(|n| n.kind == Kind::Finding && n.state == State::Active && Some(n.num) != num);
    found.sort_by_key(|n| n.num);
    found.dedup_by_key(|n| n.num);
    found
        .into_iter()
        .map(|n| outcome::LeftOpen {
            alias: n.alias(),
            title: n.title(tree).to_string(),
        })
        .collect()
}

/// Whether a word is shaped like the name of a node.
///
/// A bare number, or one character of type prefix and a number: `25`, `f25`.
/// Prose never looks like that, so a word that does and resolves to nothing is
/// a typo rather than a reason, and saying so beats guessing.
fn looks_like_an_id(s: &str) -> bool {
    let s = s.trim().trim_start_matches('#');
    let mut c = s.chars();
    let Some(first) = c.next() else {
        return false;
    };
    let rest = c.as_str();
    if first.is_ascii_digit() {
        return rest.chars().all(|c| c.is_ascii_digit());
    }
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

/// The node an operation acts on where naming it is optional, and the reason
/// written beside it.
///
/// **Two words are not ambiguous**: the first is an id and it has to resolve.
/// `park f74 "<reason>"` used to fall through to the focus when `f74` named
/// nothing, parking a node nobody had written down, filing `f74` itself as the
/// reason, dropping the reason actually typed, and exiting 0. The hole was
/// `and_then`, which flattens "did not resolve" into the same `None` as "was
/// not given" (`f74`).
///
/// One word **is** ambiguous by the grammar, because a reason is as good a
/// word as an alias. So it is resolved, and only a word shaped like an id has
/// to succeed.
fn named_or_focus(
    ctx: &Ctx,
    node: Option<&str>,
    reason: Option<&str>,
    usage: &'static str,
) -> Result<(Node, String), Failure> {
    let focus = || {
        ctx.tree
            .focus()
            .cloned()
            .ok_or_else(|| Failure::usage(usage))
    };
    match (node, reason) {
        (Some(s), Some(r)) => Ok((ctx.resolve(s)?.clone(), r.to_string())),
        (Some(w), None) => match ctx.tree.resolve(w) {
            Some(n) => Ok((n.clone(), String::new())),
            None if looks_like_an_id(w) => Err(Failure::usage(format!("No such node: {w}."))),
            None => Ok((focus()?, w.to_string())),
        },
        _ => Ok((focus()?, String::new())),
    }
}

/// `park` — what produces DO NOT TOUCH NOW; without it that section always
/// comes out empty. The closure rule does not stop it: parking claims nothing
/// finished, and if parking cost more than ignoring, nobody would park.
///
/// `--until` (`d899`) carries a return date straight into `Body::StateChanged`
/// -- `params::Park::from_args` has already validated it against the clock,
/// so this only ever has to write what it was given. `Model::apply` is where
/// the date actually takes hold, keyed off `State::Suspended` alone: this
/// function does not need to know that.
pub fn park(ctx: &mut Ctx, p: params::Park) -> Result<Outcome, Failure> {
    let (node, reason) = named_or_focus(
        ctx,
        p.node.as_deref(),
        p.reason.as_deref(),
        "usage: vivac park [<id>] [\"<reason>\"] [--until <date>]",
    )?;
    let reason = reason.as_str();
    guard_text(&ctx.store.root, &[("reason", reason)])?;
    let mut evs = vec![vivac(
        ctx,
        VivacKind::Park,
        reason,
        Some(node.id.clone()),
        "",
    )];
    evs.push(Body::StateChanged {
        node: node.id.clone(),
        state: State::Suspended,
        outcome: reason.to_string(),
        forced: false,
        until: p.until.clone(),
    });
    // `t533` §2.1: only when it is the stack's own top. Anywhere else, the
    // path still runs through it and the spine marks it parked instead.
    if ctx.tree.stack().last() == Some(&node.num) {
        evs.push(Body::Popped {
            node: node.id.clone(),
        });
    }
    ctx.emit(evs)?;
    Ok(Outcome::Parked {
        alias: node.alias(),
        title: node.title(&ctx.tree).to_string(),
    })
}

/// The closure rule. `MODEL.md` §7, and the **only** rule in the model that
/// refuses a user operation.
///
/// It earns that privilege because the case it prevents is measured: an
/// audit marked DONE with its findings open took 26 days to be spotted.
/// Without this, the model lets the same mistake happen again.
fn close_node(
    ctx: &mut Ctx,
    n: &crate::model::Node,
    outcome: &str,
    force: bool,
    unstack: bool,
) -> Result<crate::outcome::Closed, Failure> {
    // `f562`/`d878`: a node that is not open already has its outcome
    // recorded, and closing it again would stamp a new one over that. `pop`
    // never reaches this branch -- it only calls in when the focus is open
    // -- so this only guards `done`, the other door onto `close_node`.
    // `--force` is for the closure conditions checked below, not for this:
    // there is nothing to force, so nothing is written, the same answer
    // `pop` has given since `d554`.
    if !n.state.is_open() {
        return Ok(crate::outcome::Closed {
            alias: n.alias(),
            title: n.title(&ctx.tree).to_string(),
            force,
            already: Some(n.state.word(n.kind).to_string()),
            still_standing: None,
        });
    }
    if !force {
        let pending_count = ctx.tree.open_blockers(n.num);
        if !pending_count.is_empty() {
            let mut m = format!(
                "  {} CANNOT close: {} open closure condition(s)\n",
                n.alias(),
                pending_count.len()
            );
            for c in &pending_count {
                m.push_str(&format!("\n      {:<6} {}", c.alias(), c.title(&ctx.tree)));
            }
            m.push_str(&format!(
                "\n\n  A run closes with its findings, not with its report.\n  \
                 Closing it anyway leaves a trace:  vivac done {} --force",
                n.num
            ));
            return Err(Failure::Model(m));
        }
    }
    let mut evs = vec![Body::StateChanged {
        node: n.id.clone(),
        state: State::Done,
        outcome: outcome.to_string(),
        forced: force,
        until: None,
    }];
    // `t533` §2.1: only when it is the stack's own top. Anywhere else, the
    // path still runs through it and the spine marks it closed instead.
    if unstack && ctx.tree.stack().last() == Some(&n.num) {
        evs.push(Body::Popped { node: n.id.clone() });
    }
    ctx.emit(evs)?;
    Ok(crate::outcome::Closed {
        alias: n.alias(),
        title: n.title(&ctx.tree).to_string(),
        force,
        already: None,
        still_standing: None,
    })
}

/// `done` — close a node, through the closure rule in `close_node`.
///
/// `f562`/`d878`: a node that is not open already answers `already <word>,
/// left as it was` and nothing is written, the check `close_node` itself
/// makes before touching anything.
///
/// `f177`/`d879`: a decision still in force is a second, earlier refusal,
/// and lives here rather than in `close_node` -- it is `done`'s own rule,
/// not the closure rule `pop` also runs. A decision does not close by being
/// carried out; it keeps standing until another one names it in
/// `--supersedes`. Closing it here would drop it from the standing list the
/// brief hands every session without anyone asking for that, the way it did
/// before this was caught. `--force` does not reach this either: there is no
/// closure condition to force past, only a state that never closes this way.
pub fn done(ctx: &mut Ctx, p: params::Done) -> Result<Outcome, Failure> {
    let n = ctx.resolve(&p.id)?.clone();
    guard_text(&ctx.store.root, &[("outcome", &p.outcome)])?;
    if n.kind == Kind::Decision && n.state.is_open() {
        let alias = n.alias();
        return Err(Failure::Model(format!(
            "  {alias} is a decision, and a decision stays in force once it is carried\n  \
             out: done would take it off the decisions every session starts with.\n  \
             It stops standing when another decision replaces it:\n    \
             vivac decide \"<what replaces it>\" --reason \"<why>\" --supersedes {alias}\n  \
             If it was never a decision, write what it should have been in its place:\n    \
             vivac add \"<title>\" --type <constraint, rule or pillar> --supersedes {alias}"
        )));
    }
    let left = left_open(&ctx.tree, Some(n.num), &n.refs(&ctx.tree), &p.outcome);
    let closed = close_node(ctx, &n, &p.outcome, p.force, true)?;
    let asks_for_next = asks_for_next(&ctx.tree, &closed);
    let expiring_norms = expiring_norms(&ctx.tree, n.num, &closed);
    Ok(Outcome::Done {
        closed,
        left_open: left,
        expiring_norms,
        asks_for_next,
    })
}

/// What a finding that asked nothing is closed with, as `add` writes it.
const RECORD_OUTCOME: &str = "Record: nothing was pending when it was written.";

/// `add` — a node without touching the stack. It is how a tree that already
/// existed elsewhere gets in, and how a finding hangs off something that is
pub fn add(ctx: &mut Ctx, p: params::Add) -> Result<Outcome, Failure> {
    if p.root && p.parent.is_some() {
        return Err(root_and_parent_error());
    }
    refuse_id_as_title(ctx, &p.title, "vivac add \"<title>\" --parent <ALIAS>")?;
    let parent = if p.root {
        None
    } else {
        match &p.parent {
            Some(s) => Some(ctx.resolve(s)?.id.clone()),
            None => ctx.tree.focus().map(|n| n.id.clone()),
        }
    };
    let kind = kind_of(
        p.kind.as_deref(),
        if parent.is_none() {
            Kind::Goal
        } else {
            Kind::Task
        },
    )?;
    let superseded = match &p.supersedes {
        Some(s) => Some(superseded_by(ctx, s, Some(kind), p.via_mcp)?),
        None => None,
    };
    if p.pending && kind != Kind::Finding {
        return Err(Failure::usage(
            "--pending only applies to a finding: it keeps a finding open because it asks for something.",
        ));
    }
    let arms = arms_of(ctx, p.arms, p.arm_dir, kind, p.via_mcp)?;
    let against = against_of(ctx, p.against, kind)?;
    let (said, origin) = authority_of(ctx, kind, p.said, p.via_mcp)?;
    let proposal = origin == Some(NormOrigin::Proposal);
    let (ev, num, id, no_against) = born(
        ctx,
        Born {
            title: &p.title,
            why: &p.why,
            kind,
            parent: parent.clone(),
            refs: p.refs,
            governs: p.governs,
            blocks: p.blocks,
            arms,
            against,
            said,
            origin,
        },
    )?;
    // A finding that asks nothing is a record: it is born closed, in the
    // same write. Blocking its parent is asking for something.
    let record = kind == Kind::Finding && !p.pending && !p.blocks;
    let mut evs = vec![ev];
    if record {
        evs.push(Body::StateChanged {
            node: id,
            state: State::Done,
            outcome: RECORD_OUTCOME.to_string(),
            forced: false,
            until: None,
        });
    }
    if let Some(old) = &superseded {
        evs.push(superseded_event(old, kind, num));
    }
    ctx.emit(evs)?;
    let parent_info = parent
        .and_then(|id| ctx.tree.node(&id))
        .map(|n| outcome::AddedUnder {
            alias: n.alias(),
            title: n.title(&ctx.tree).to_string(),
        });
    if record {
        return Ok(Outcome::Recorded {
            alias: format!("{}{}", kind.prefix(), num),
            title: p.title,
            parent: parent_info,
            superseded: superseded.map(|v| outcome::SupersededNode { alias: v.alias() }),
        });
    }
    Ok(Outcome::Added {
        alias: format!("{}{}", kind.prefix(), num),
        title: p.title,
        parent: parent_info,
        blocks: p.blocks,
        no_against,
        superseded: superseded.map(|v| outcome::SupersededNode { alias: v.alias() }),
        proposal,
    })
}

pub fn note(ctx: &mut Ctx, p: params::Note) -> Result<Outcome, Failure> {
    let (n, note) = match (p.node.as_deref(), p.note.as_deref()) {
        (Some(s), Some(t)) => (ctx.resolve(s)?.clone(), t.to_string()),
        (Some(t), None) => {
            let f = ctx
                .tree
                .focus()
                .ok_or_else(|| Failure::usage("usage: vivac note [<id>] \"<note>\""))?;
            (f.clone(), t.to_string())
        }
        _ => return Err(Failure::usage("usage: vivac note [<id>] \"<note>\"")),
    };
    guard_text(&ctx.store.root, &[("note", &note)])?;
    ctx.emit(vec![Body::NodeNoted {
        node: n.id.clone(),
        note,
    }])?;
    // Read after the note is applied: the count the reminder speaks of
    // includes this one (`d945`). `checked_rem` rather than `%`, which clippy
    // wants as `is_multiple_of`, a name the identifier guard does not know.
    let since_child = ctx
        .tree
        .node_by_num(n.num)
        .map_or(0, |n| n.notes_since_child);
    Ok(Outcome::Noted {
        alias: n.alias(),
        notes_since_child: (since_child > 0
            && since_child.checked_rem(NOTES_SINCE_CHILD_EVERY) == Some(0))
        .then_some(since_child),
    })
}

pub fn block(ctx: &mut Ctx, p: params::Block) -> Result<Outcome, Failure> {
    let n = ctx.resolve(&p.id)?.clone();
    let Some(parent) = n.parent.and_then(|p| ctx.tree.node_by_num(p)) else {
        return Err(Failure::usage(format!(
            "{} is the root: there is no parent to block.",
            n.alias()
        )));
    };
    let blocks = !p.off;
    let (pa, pt) = (parent.alias(), parent.title(&ctx.tree).to_string());
    ctx.emit(vec![Body::BlockChanged {
        node: n.id.clone(),
        blocks,
    }])?;
    Ok(Outcome::Blocked {
        alias: n.alias(),
        blocks,
        parent_alias: pa,
        parent_title: pt,
    })
}

/// `promote` — the focus becomes a goal of its own and the stack is cut there.
///
/// The provenance chain is **kept**: where it was born does not change just
/// because its rank did. Without this operation, the depth warning has no way
/// out and ends up being ignored.
pub fn promote(ctx: &mut Ctx, p: params::Promote) -> Result<Outcome, Failure> {
    let n = match p.id {
        Some(s) => ctx.resolve(&s)?.clone(),
        None => ctx
            .tree
            .focus()
            .ok_or_else(|| Failure::usage("usage: vivac promote [<id>]"))?
            .clone(),
    };
    ctx.emit(vec![Body::Promoted { node: n.id.clone() }])?;
    let parent = n
        .parent
        .and_then(|id| ctx.tree.node_by_num(id))
        .map(|parent| outcome::StillBornFrom {
            alias: parent.alias(),
            title: parent.title(&ctx.tree).to_string(),
        });
    Ok(Outcome::Promoted {
        alias: n.alias(),
        title: n.title(&ctx.tree).to_string(),
        parent,
    })
}

/// `abandon` — discard. It costs the same as `pop` on purpose: if abandoning
/// were dearer than ignoring, nobody would abandon and in three months the
/// tree would be noise.
///
/// The cascade is **not** the default. `MODEL.md` §6 wants it with a
/// confirmation and the list up front, and a non-interactive CLI cannot
/// confirm anything: it shows what would fall and asks for an explicit
///
/// **Rescue does not reparent** (`d33`). `MODEL.md` §6 said to re-parent the
/// descendant onto a living ancestor; that rewrites the birth, and invariant
/// 11 says a thing is born in one place. A rescued node stays where it was
/// born: alive, under an abandoned parent. It is the same shape as an open
/// finding under a closed batch, which the tree already knows how to show and
/// the brief already knows how to count.
pub fn abandon(ctx: &mut Ctx, p: params::Abandon) -> Result<Outcome, Failure> {
    let (n, reason) = named_or_focus(
        ctx,
        p.node.as_deref(),
        p.reason.as_deref(),
        "usage: vivac abandon [<id>] \"<reason>\"",
    )?;
    let reason = reason.as_str();
    guard_text(&ctx.store.root, &[("reason", reason)])?;

    // Rescuing a node rescues its descendants. Saving the parent and letting
    // the children die would be a half rescue nobody asked for, and would
    // orphan exactly what was meant to be kept.
    let mut rescued: std::collections::HashSet<String> = Default::default();
    for s in p.rescue {
        let r = ctx
            .tree
            .resolve(&s)
            .ok_or_else(|| Failure::usage(format!("no such node: {s}")))?;
        let (rid, r_num, ralias) = (r.id.clone(), r.num, r.alias());
        if rid == n.id {
            return Err(Failure::usage(format!(
                "{ralias} is the one being abandoned; it cannot be rescued from itself"
            )));
        }
        if !ctx.tree.descendants(n.num).iter().any(|d| d.id == rid) {
            return Err(Failure::usage(format!(
                "{ralias} does not hang off {}: there is nothing to rescue it from",
                n.alias()
            )));
        }
        rescued.insert(rid.clone());
        for d in ctx.tree.descendants(r_num) {
            rescued.insert(d.id.clone());
        }
    }

    let (falling, saved): (Vec<&Node>, Vec<&Node>) = ctx
        .tree
        .descendants(n.num)
        .into_iter()
        .filter(|d| d.state.is_open())
        .partition(|d| !rescued.contains(&d.id));

    // Only what falls unnamed needs confirming. If everything was rescued,
    // there is nothing left to confirm.
    if !falling.is_empty() && !p.cascade {
        let mut m = format!(
            "  {}  {}\n  has {} open descendant(s) with no rescue:\n",
            n.alias(),
            n.title(&ctx.tree),
            falling.len()
        );
        for d in &falling {
            m.push_str(&format!("\n      {:<6} {}", d.alias(), d.title(&ctx.tree)));
        }
        m.push_str("\n\n  Abandon all of it:     vivac abandon ");
        m.push_str(&n.num.to_string());
        m.push_str(" --cascade");
        m.push_str("\n  Save some of it:       vivac abandon ");
        m.push_str(&n.num.to_string());
        m.push_str(" --rescue <id>");
        m.push_str("\n  Save it as a goal:     vivac promote <id>");
        return Err(Failure::Model(m));
    }

    let mut evs = vec![Body::StateChanged {
        node: n.id.clone(),
        state: State::Abandoned,
        outcome: reason.to_string(),
        forced: false,
        until: None,
    }];
    let falling_count = falling.len();
    let saved_lines: Vec<(String, String)> = saved
        .iter()
        .map(|d| (d.alias(), d.title(&ctx.tree).to_string()))
        .collect();
    for d in falling {
        evs.push(Body::StateChanged {
            node: d.id.clone(),
            state: State::Abandoned,
            outcome: format!("cascaded from {}", n.alias()),
            forced: false,
            until: None,
        });
    }
    // The stack is the path to the focus and cannot cross an abandoned node,
    // so everything hanging off the abandoned one leaves it --the rescued
    // included, which stays alive but stops being on the path--.
    let mut out_of_scope: Vec<(u64, String)> = vec![(n.num, n.id.clone())];
    out_of_scope.extend(
        ctx.tree
            .descendants(n.num)
            .iter()
            .map(|d| (d.num, d.id.clone())),
    );
    for (num, id) in out_of_scope {
        if ctx.tree.stack().contains(&num) {
            evs.push(Body::Popped { node: id });
        }
    }

    ctx.emit(evs)?;
    Ok(Outcome::Abandoned {
        alias: n.alias(),
        title: n.title(&ctx.tree).to_string(),
        cascaded: (falling_count > 0).then_some(falling_count),
        rescued: saved_lines
            .into_iter()
            .map(|(alias, title)| outcome::RescuedNode { alias, title })
            .collect(),
    })
}

/// `focus` — step back into a node that already exists.
///
/// Without this the stack only works inside one session: the next day the log
/// holds the whole tree and the stack is empty, and there is no way to say "I
/// am on this" without opening a new node, which is exactly the litter to be
/// avoided. The stack becomes the path from the root down to the node, which
/// is what working on it means.
pub fn focus(ctx: &mut Ctx, p: params::Focus) -> Result<Outcome, Failure> {
    let n = ctx.resolve(&p.id)?.clone();
    let spine_before = ctx.tree.spine_nums();

    if !n.state.is_open() && !p.reopen {
        // Parking says "maybe I will be back", so returning is the normal
        // operation and asks no permission. Closing claims something finished:
        // undoing that has to be deliberate.
        if n.state != State::Suspended {
            return Err(Failure::Model(format!(
                "  {} is {}. Going back into it undoes that claim.\n\n  \
                 If it really was not finished:  vivac focus {} --reopen",
                n.alias(),
                n.state.word(n.kind),
                n.num
            )));
        }
    }

    // `stack_to` (`d757`): shared with `push --parent`, which rebuilds the
    // stack the same way to open new work under a node other than the
    // focus.
    let (to_pop, to_push) = stack_to(ctx, n.num);
    let mut evs: Vec<Body> = to_pop
        .iter()
        .filter_map(|&num| ctx.tree.node_by_num(num))
        .map(|n| Body::Popped { node: n.id.clone() })
        .collect();
    if !n.state.is_open() {
        evs.push(Body::StateChanged {
            node: n.id.clone(),
            state: State::Active,
            outcome: String::new(),
            forced: false,
            until: None,
        });
    }
    evs.extend(
        to_push
            .iter()
            .map(|(_, id)| Body::Pushed { node: id.clone() }),
    );
    let revived = !n.state.is_open();
    ctx.emit(evs)?;
    // Trap: `render::stack` used to be called from here, reading `a` for its
    // own `--json` on its own. `main.rs` calls it separately now, after this
    // `Outcome` is printed -- `render.rs` is not touched, and the flag never
    // reached this call site from the CLI anyway (`focus` is not allowed
    // `--json` in `main.rs`'s table).
    Ok(Outcome::Focused {
        alias: n.alias(),
        revived,
        norms: norms_of_new_spine(&ctx.tree, &spine_before),
    })
}

/// `flag <id> <flag> --why <reason>` — raise or clear a flag.
///
/// The reason is **mandatory** when raising it. `BRIEF-SPEC.md` §10 tests it
/// as a contract: a flag with no reason informs nobody, it only adds noise to
/// the brief, and within a week they all get ignored.
///
/// `--on` (`d906`) carries a review date straight into `Body::FlagRaised` --
/// `params::Flag::from_args` has already validated it against the clock, so
/// this only has to refuse it on a flag it means nothing for. `Model::apply`
/// is where the date actually takes hold.
pub fn flag(ctx: &mut Ctx, p: params::Flag) -> Result<Outcome, Failure> {
    let n = ctx.resolve(&p.id)?.clone();
    let flag = Flag::parse(&p.flag).ok_or_else(|| {
        Failure::usage(format!("Unknown flag: {}. They are: {}", p.flag, Flag::ALL))
    })?;

    if p.off {
        ctx.emit(vec![Body::FlagCleared {
            node: n.id.clone(),
            flag,
        }])?;
        return Ok(Outcome::Flagged {
            alias: n.alias(),
            flag: flag.word().to_string(),
            change: outcome::FlagChange::Off,
        });
    }
    // `d906`: a date only means something for a review -- the other two are
    // about now, so a day to come has nothing to say about them.
    if p.on.is_some() && flag != Flag::Review {
        return Err(Failure::usage(
            "--on goes with review only: suspect and stale are about now.",
        ));
    }
    let reason = p.why.ok_or_else(|| {
        Failure::usage(
            "Missing --why. A flag with no reason informs nobody: in two weeks\n  \
             nobody will know what needed looking at, and they all get ignored.",
        )
    })?;
    guard_text(&ctx.store.root, &[("reason", &reason)])?;
    ctx.emit(vec![Body::FlagRaised {
        node: n.id.clone(),
        flag,
        reason: reason.clone(),
        on: p.on.clone(),
    }])?;
    Ok(Outcome::Flagged {
        alias: n.alias(),
        flag: flag.word().to_string(),
        change: outcome::FlagChange::Raised {
            title: n.title(&ctx.tree).to_string(),
            reason,
            on: p.on,
        },
    })
}

/// `arm <id> "<command>" [--off]` — record or remove what verifies a rule.
///
/// Vivac never runs it: `d415`. Shaped like `flag`, and like `flag` it
/// arms or disarms a closed node. Where it parts from `flag` is the
/// repeat: a flag folds into a set, so raising it twice changes nothing,
/// but arms fold into a list, so a repeated arm would show twice and the
/// removal of an absent one would write a line that changes no answer.
/// Both are refused before anything is written.
pub fn arm(ctx: &mut Ctx, p: params::Arm) -> Result<Outcome, Failure> {
    let n = ctx.resolve(&p.id)?.clone();
    if n.kind != Kind::Rule {
        return Err(Failure::usage(format!(
            "Only a rule has an arm; {} is {}.",
            n.alias(),
            n.kind.with_article()
        )));
    }
    let dir = match &p.dir {
        Some(d) if !d.trim().is_empty() => d.clone(),
        _ => return Err(Failure::usage(needs_dir_message(p.via_mcp))),
    };
    let dir = validate_arm_dir(&dir, &ctx.store.root)?;
    validate_arm_text(&p.command)?;
    let existing = n
        .arms_reviewed(&ctx.tree)
        .into_iter()
        .find(|(d, c, _)| *d == dir.as_str() && *c == p.command.as_str());
    let has = existing.is_some();
    let person = crate::session::person_at_terminal(p.via_mcp)
        || crate::session::said_appears(&ctx.store.root, &p.command);
    let is_review = !p.off && person && existing.is_some_and(|(_, _, reviewed)| !reviewed);
    if p.off && !has {
        return Err(Failure::usage(format!(
            "{0} has no such arm; vivac why {0} lists the ones it has.",
            n.alias()
        )));
    }
    if !p.off && has && !is_review {
        let unreviewed = existing.is_some_and(|(_, _, reviewed)| !reviewed);
        let mut message = format!("{} already has that arm.", n.alias());
        if unreviewed {
            message.push_str(
                "\n  It stays unreviewed until a person runs this same command in a terminal.",
            );
        }
        return Err(Failure::usage(message));
    }
    guard_text(&ctx.store.root, &[("arm", &p.command)])?;
    let body = if p.off {
        Body::ArmRemoved {
            node: n.id.clone(),
            dir: dir.clone(),
            command: p.command.clone(),
        }
    } else {
        Body::ArmAdded {
            node: n.id.clone(),
            dir: dir.clone(),
            command: p.command.clone(),
            person,
        }
    };
    ctx.emit(vec![body])?;
    Ok(Outcome::Armed {
        alias: n.alias(),
        dir,
        arm: p.command,
        change: if p.off {
            outcome::ArmChange::Removed
        } else if is_review {
            outcome::ArmChange::Reviewed
        } else {
            outcome::ArmChange::Added
        },
    })
}

/// `decide` — record a decision.
///
/// The discarded alternatives are optional in the schema and mandatory in
/// practice: without them, in a month the agent proposes again what you
/// already rejected.
pub fn decide(ctx: &mut Ctx, p: params::Decide) -> Result<Outcome, Failure> {
    if p.root && p.parent.is_some() {
        return Err(root_and_parent_error());
    }
    refuse_id_as_title(
        ctx,
        &p.title,
        "vivac decide \"<title>\" --reason \"<why>\" --parent <ALIAS>",
    )?;
    let superseded = match &p.supersedes {
        Some(s) => Some(superseded_by(ctx, s, None, false)?),
        None => None,
    };

    let mut body = p.reason.clone();
    if !p.alternatives.is_empty() {
        body.push_str(&format!("  |  discarded: {}", p.alternatives.join("; ")));
    }
    let parent = if p.root {
        None
    } else {
        match &p.parent {
            Some(s) => Some(ctx.resolve(s)?.id.clone()),
            None => ctx.tree.focus().map(|n| n.id.clone()),
        }
    };
    let against = against_of(ctx, p.against, Kind::Decision)?;
    let refs: Vec<&str> = p.refs.iter().map(String::as_str).collect();
    let left = left_open(&ctx.tree, None, &refs, &p.reason);
    let (ev, num, _, no_against) = born(
        ctx,
        Born {
            title: &p.title,
            why: &body,
            kind: Kind::Decision,
            parent,
            refs: p.refs,
            governs: p.governs,
            blocks: p.blocks,
            arms: vec![],
            against,
            said: None,
            origin: None,
        },
    )?;

    let mut evs = vec![ev];
    if let Some(v) = &superseded {
        // `supersedes` forms a chain: the old one becomes superseded, not deleted.
        evs.push(superseded_event(v, Kind::Decision, num));
    }
    ctx.emit(evs)?;
    Ok(Outcome::Decided {
        alias: format!("d{num}"),
        title: p.title,
        superseded: superseded.map(|v| outcome::SupersededNode { alias: v.alias() }),
        no_alternatives: p.alternatives.is_empty(),
        no_against,
        left_open: left,
    })
}

/// `declare <decision> --against "<id>: <why>"` — record, after the fact,
/// what a decision was judged against. `t426` §2.2: unlike `--against` at
/// birth, the decision may be in any state -- it declares a fact about the
/// past, not a claim about what it still governs.
pub fn declare(ctx: &mut Ctx, p: params::Declare) -> Result<Outcome, Failure> {
    let (Some(id), false) = (p.id.as_deref(), p.against.is_empty()) else {
        return Err(Failure::usage(
            "usage: vivac declare <decision> --against \"r12: <why>\"",
        ));
    };
    let n = ctx.resolve(id)?.clone();
    if n.kind != Kind::Decision {
        return Err(Failure::usage(format!(
            "vivac declare takes a decision, and {} is {}",
            n.alias(),
            n.kind.with_article()
        )));
    }
    let entries = against_of(ctx, p.against, Kind::Decision)?;
    // `d783`: a later `declare` on a pillar or rule the decision already
    // declares does not get refused any more -- it substitutes the
    // sentence. `against_of` already refused the same pillar or rule named
    // twice inside this one call, which is the only repeat that still is.
    // What each entry is replacing, if anything, is read here against the
    // tree as it stood before this write, so `Outcome::Declared` can show
    // it.
    let existing = n.against(&ctx.tree);
    let before: Vec<Option<String>> = entries
        .iter()
        .map(|e| {
            let num = ctx.tree.node(&e.node).map(|x| x.num);
            n.against
                .iter()
                .zip(existing.iter())
                .find(|(span, _)| Some(span.node) == num)
                .map(|(_, resolved)| resolved.why.to_string())
        })
        .collect();
    guard_text(
        &ctx.store.root,
        &entries
            .iter()
            .map(|a| ("against", a.why.as_str()))
            .collect::<Vec<_>>(),
    )?;
    ctx.emit(vec![Body::AgainstAdded {
        node: n.id.clone(),
        against: entries.clone(),
    }])?;
    Ok(Outcome::Declared {
        alias: n.alias(),
        against: entries
            .into_iter()
            .zip(before)
            .map(|(a, before)| outcome::DeclaredPair {
                node: ctx.tree.node(&a.node).map(|x| x.alias()).unwrap_or(a.node),
                why: a.why,
                before,
            })
            .collect(),
    })
}

/// One group of a composed label: `2 closed (f355, f730)`. The ids are the
/// aliases of the nodes kept, oldest first; when the count is larger than
/// the ids that could be named, they go under `latest`. A number that no
/// longer resolves is skipped, and a group with no ids left is the bare
/// count.
fn stretch_group(tree: &Tree, count: u64, word: &str, nums: &[u64]) -> Option<String> {
    if count == 0 {
        return None;
    }
    let ids: Vec<String> = nums
        .iter()
        .filter_map(|&num| tree.node_by_num(num))
        .map(|n| n.alias())
        .collect();
    Some(match (ids.is_empty(), count > ids.len() as u64) {
        (true, _) => format!("{count} {word}"),
        (false, true) => format!("{count} {word} (latest {})", ids.join(", ")),
        (false, false) => format!("{count} {word} ({})", ids.join(", ")),
    })
}

/// What `save` writes when it is given no label (`d936`): the stretch since
/// the lane's own last stop made by hand, as `1 new (d935), 2 closed (f355,
/// f730), 9 notes`. Empty when the stretch held nothing of the three.
fn stretch_label(tree: &Tree) -> String {
    let stretch = &tree.state().stretch;
    let mut groups: Vec<String> = Vec::new();
    groups.extend(stretch_group(
        tree,
        stretch.created,
        "new",
        &stretch.newest_created,
    ));
    groups.extend(stretch_group(
        tree,
        stretch.closed,
        "closed",
        &stretch.newest_closed,
    ));
    match stretch.noted {
        0 => {}
        1 => groups.push("1 note".to_string()),
        n => groups.push(format!("{n} notes")),
    }
    groups.join(", ")
}

/// `save [label]` — a safe stop on purpose.
pub fn save(ctx: &mut Ctx, p: params::Save) -> Result<Outcome, Failure> {
    guard_text(&ctx.store.root, &[("label", &p.label), ("next", &p.next)])?;
    // Read under the lock, after any reload `lock_for_write` did, and kept
    // in the event exactly as a given label would be.
    let label = if p.label.is_empty() {
        stretch_label(&ctx.tree)
    } else {
        p.label
    };
    let v = vivac(ctx, VivacKind::Manual, &p.next, None, &label);
    let num = ctx.tree.next_vivac_num.max(1);
    // Read off the event rather than resolved a second time: `vivac` has
    // already been to every repository's `HEAD`, and asking again would
    // pay those reads twice for an answer that cannot have changed inside
    // the lock.
    let anchors = match &v {
        Body::VivacCreated { anchors, .. } => anchors.clone(),
        _ => vec![],
    };
    ctx.emit(vec![v])?;
    // With no VCS no precision is faked: the vivac is worth the same, but
    // restoring it will only give plain age, not a diff.
    let anchor = ctx.anchor.snapshot();
    Ok(Outcome::Saved {
        num,
        label,
        anchor,
        anchors,
        next: p.next,
        found: outcome::StopFound::default(),
    })
}

/// What `save` adds to its answer once the stop is written (`d936`): what
/// the stop cannot see from `HEAD` alone. The caller runs it **after** the
/// tree's write lock is released, because it starts `git` and a slow `git`
/// must not hold every other writer -- the CLI releases the lock it took in
/// `main.rs`, and the MCP server calls it once `Project::write` has
/// released its own, so the two share this one function and neither
/// releases a lock it did not take (`f602`). Anything but a `Saved` passes
/// through untouched.
pub fn check_after_save(ctx: &Ctx, saved: &mut Outcome) {
    let Outcome::Saved { num, found, .. } = saved else {
        return;
    };
    *found = found_after(ctx, *num);
}

/// Per repository, the work not committed and the commits not pushed; and
/// the files changed since the lane's previous stop made by hand that no
/// node claims. Every `git` call of every repository is started at once.
///
/// The repositories are the ones the stop anchored: the lane's declared
/// ones, or the single folder `ctx.anchor` was detected at when it declared
/// none. Nothing here fetches, and nothing here fails: a repository git
/// cannot be asked about simply has nothing to report.
fn found_after(ctx: &Ctx, num: u64) -> outcome::StopFound {
    let tree = &ctx.tree;
    let lane_dir = ctx.lane_dir.as_path();
    let lane = tree.lane();
    let folders: Vec<(String, PathBuf)> = match tree.lanes.get(lane) {
        Some(s) if !s.repos.is_empty() => s
            .repos
            .iter()
            .map(|r| (r.path.clone(), lane_dir.join(&r.path)))
            .collect(),
        _ => vec![(String::new(), ctx.store.root.clone())],
    };
    let previous = tree
        .vivacs
        .iter()
        .rev()
        .find(|v| v.lane == lane && v.kind == VivacKind::Manual && v.num < num);
    let (each_standing, unclaimed) = std::thread::scope(|scope| {
        let each_standing: Vec<_> = folders
            .iter()
            .map(|(_, dir)| scope.spawn(move || anchor::standing_of(dir)))
            .collect();
        let unclaimed = previous.map(|since| {
            scope.spawn(move || {
                (
                    since.alias(),
                    crate::reconcile::unclaimed_since(tree, since, lane_dir),
                )
            })
        });
        (
            each_standing
                .into_iter()
                .map(|handle| handle.join().ok().flatten())
                .collect::<Vec<_>>(),
            unclaimed.and_then(|handle| handle.join().ok()),
        )
    });
    let repos = folders
        .iter()
        .zip(each_standing)
        .filter_map(|((path, _), standing)| {
            let standing = standing?;
            let not_committed = standing
                .paths
                .iter()
                .filter(|p| !crate::reconcile::in_store(p))
                .count();
            let not_pushed = standing.not_pushed.unwrap_or(0);
            (not_committed > 0 || not_pushed > 0).then(|| outcome::RepoFound {
                path: path.clone(),
                not_committed,
                not_pushed,
            })
        })
        .collect();
    outcome::StopFound {
        repos,
        unclaimed: unclaimed
            .filter(|(_, count)| *count > 0)
            .map(|(since, count)| outcome::UnclaimedFiles { count, since }),
    }
}

/// A saved entry resolved against the live tree once, up front: `num`,
/// whether it is still open, and the word for when it is not -- `None` when
/// a hand edit or an old bug left the alias resolving to nothing at all.
type MatchedEntry = Option<(u64, bool, String)>;

/// The word for a saved entry that fell out of the rebuilt path: its state,
/// or `"gone"` when it no longer resolves at all.
fn lost_state(matched: &MatchedEntry) -> String {
    matched
        .as_ref()
        .map(|(_, _, word)| word.clone())
        .unwrap_or_else(|| "gone".to_string())
}

/// What `restore` rebuilds from a vivac's saved stack: the real lineage to
/// put back (bottom to top), what stays on it despite not being open
/// (`kept`), and everything the saved stack named that fell out of the
/// rebuilt path entirely (`lost`), bottom to top itself.
///
/// `t533` §2.3: the stack it rebuilds is always a contiguous stretch of the
/// real tree's lineage, even when the vivac itself was saved by a version
/// whose own stack could skip over a closed ancestor. `N` is the saved
/// entry's own **deepest still-open node**; `B` is the first saved entry, from
/// the bottom, that is `N` or one of its ancestors. The new stack is the real
/// lineage from `B` to `N` -- contiguous by construction, never the saved
/// list itself. Every node from `B` to `N` that is not open is still on the
/// path, and says so rather than pretending it is open. Everything else
/// named by the saved stack is lost: above `N` as always, and below `B` too
/// -- a saved stack that is a subsequence of its top's lineage, which is what
/// every version has ever written, can only leave something unresolved down
/// there, but `restore` never drops what it leaves out in silence.
///
/// Split out from `restore` itself so this can be tested against a folded
/// `Tree` and a hand-built saved stack alone, with no store to write through.
fn restore_path(
    tree: &Tree,
    saved_stack: &[(String, String)],
) -> (
    Vec<(u64, String)>,
    Vec<outcome::KeptNode>,
    Vec<outcome::LostNode>,
) {
    let matched: Vec<MatchedEntry> = saved_stack
        .iter()
        .map(|(alias, _)| {
            tree.resolve(alias)
                .map(|n| (n.num, n.state.is_open(), n.state.word(n.kind).to_string()))
        })
        .collect();
    // `N`: the deepest (closest to the old top) saved entry that is still
    // open.
    let deepest_open = matched
        .iter()
        .rposition(|m| m.as_ref().is_some_and(|(_, open, _)| *open));

    let mut kept: Vec<outcome::KeptNode> = Vec::new();
    let mut lost: Vec<outcome::LostNode> = Vec::new();
    let mut lineage: Vec<(u64, String)> = Vec::new();

    match deepest_open {
        None => {
            // Nothing saved is still open: the whole point is lost, exactly
            // as it always has been.
            for (i, (alias, title)) in saved_stack.iter().enumerate() {
                lost.push(outcome::LostNode {
                    alias: alias.clone(),
                    title: title.clone(),
                    state: lost_state(&matched[i]),
                });
            }
        }
        Some(deepest_open) => {
            let (deepest_num, _, _) = matched[deepest_open].clone().unwrap();
            // The real lineage of `N`, root first: contiguous by
            // construction, unlike the saved list it may have come from.
            let full_lineage = tree.ancestors(deepest_num);
            // `B`: the first saved entry, from the bottom, that is `N` or one
            // of its ancestors.
            let bottom_index = (0..=deepest_open)
                .find(|&i| {
                    matched[i]
                        .as_ref()
                        .is_some_and(|(num, _, _)| full_lineage.iter().any(|a| a.num == *num))
                })
                .unwrap_or(deepest_open);
            let (bottom_num, _, _) = matched[bottom_index].clone().unwrap();
            let start = full_lineage
                .iter()
                .position(|a| a.num == bottom_num)
                .unwrap_or(0);
            for n in &full_lineage[start..] {
                lineage.push((n.num, n.id.clone()));
                if !n.state.is_open() {
                    kept.push(outcome::KeptNode {
                        alias: n.alias(),
                        title: n.title(tree).to_string(),
                        state: n.state.word(n.kind).to_string(),
                    });
                }
            }
            // Below `B`: never reached the lineage at all, and still named.
            for (i, (alias, title)) in saved_stack.iter().enumerate().take(bottom_index) {
                lost.push(outcome::LostNode {
                    alias: alias.clone(),
                    title: title.clone(),
                    state: lost_state(&matched[i]),
                });
            }
            // Above `N`: as always.
            for (i, (alias, title)) in saved_stack.iter().enumerate().skip(deepest_open + 1) {
                lost.push(outcome::LostNode {
                    alias: alias.clone(),
                    title: title.clone(),
                    state: lost_state(&matched[i]),
                });
            }
        }
    }
    (lineage, kept, lost)
}

/// `restore <v>` — go back to a vivac.
///
/// **It never touches the working tree.** Mixing context navigation with tree
/// manipulation turns a tool for attention into a branch manager worse than
/// git. It rebuilds the stack and presents the diff; `restore_path` above
/// does the rebuilding.
pub fn restore(ctx: &mut Ctx, p: params::Restore) -> Result<Outcome, Failure> {
    let v = ctx
        .tree
        .vivac(&p.vivac)
        .ok_or_else(|| Failure::usage(format!("No such vivac: {}.", p.vivac)))?
        .clone();

    // `d598`: git runs before the lock. A saved vivac never changes, so
    // what changed since its anchor is the same either side of the lock;
    // only the stack is decided under it, on the tree as it is then.
    let changes = ctx.anchor.changed_since(&v.anchor);
    let mine = ctx.lock_for_write()?;

    let (lineage, kept, lost) = restore_path(&ctx.tree, &v.stack);

    let mut evs: Vec<Body> = ctx
        .tree
        .stack()
        .iter()
        .filter(|num| !lineage.iter().any(|(lineage_num, _)| lineage_num == *num))
        .filter_map(|&num| ctx.tree.node_by_num(num))
        .map(|n| Body::Popped { node: n.id.clone() })
        .collect();
    for (num, id) in &lineage {
        if !ctx.tree.stack().contains(num) {
            evs.push(Body::Pushed { node: id.clone() });
        }
    }
    ctx.emit(evs)?;
    // The write is done and nothing after this reads or writes the tree
    // under the lock: `main.rs` still renders the stack before it returns,
    // and holding the lock through that would be a window nobody asked
    // for. Only released if this call is the one that took it: releasing a
    // lock a caller above is still holding would leave that caller writing
    // with nothing holding the tree (`f602`).
    if mine {
        ctx.unlock();
    }

    let anchor = if v.anchor.is_empty_tree() {
        outcome::RestoreAnchor::Empty
    } else if changes.is_empty() {
        outcome::RestoreAnchor::NoChanges {
            anchor_short: v.anchor.short().to_string(),
        }
    } else {
        outcome::RestoreAnchor::Changed {
            anchor_short: v.anchor.short().to_string(),
            changes: changes
                .iter()
                .map(|c| outcome::ChangeLine {
                    file_path: c.file_path.clone(),
                    times: c.times,
                })
                .collect(),
            working_set: v.working_set.clone(),
        }
    };
    // Trap: `render::stack` used to be called from here too, on the same `a`
    // it read `--json` from on its own. `main.rs` calls it separately now,
    // after this `Outcome` is printed -- `restore` is allowed no flags at all
    // in `main.rs`'s table, so `--json` never reached this call site either.
    Ok(Outcome::Restored {
        alias: v.alias(),
        kind: v.kind.word().to_string(),
        ts: v.ts,
        label: v.label,
        next_intent: v.next_intent,
        kept,
        lost,
        anchor,
    })
}

/// An automatic stop, for the end-of-session hook.
pub fn auto_vivac(
    ctx: &mut Ctx,
    kind: VivacKind,
    next: &str,
    label: &str,
) -> Result<Outcome, Failure> {
    guard_text(&ctx.store.root, &[("next", next), ("label", label)])?;
    let v = vivac(ctx, kind, next, None, label);
    ctx.emit(vec![v])?;
    Ok(Outcome::AutoStopped)
}

/// The opening of a session, for the start hook.
///
/// It records **what the brief claimed** --the focus it named and the stop it
/// showed as the last one-- so that *was the brief followed?* can be answered
/// by comparing that against the first node touched afterwards, instead of by
/// somebody's judgement.
///
/// These are inputs and never a verdict: what counts as *following* the brief
/// lives in whoever reads, not in the log. Storing the comparison instead of
/// its terms would freeze a definition that may well turn out to be wrong.
///
/// `source` and `session` come off a payload this program did not write, so
/// they go through the guard like any other text. Unlike everywhere else, a
/// finding does not stop the write: the field is replaced by the rule that
/// refused it and the opening is recorded regardless. The rest of the guard
/// can afford to refuse because somebody is there to reword the sentence; a
/// hook has nobody, and a hook that fails is a hook that gets switched off.
///
/// `session` is stored as a digest, never as the identifier the harness sent:
/// a log can leave the machine, and an identifier in it would name a session
/// to whoever reads it. The salt differs from the one that names the files in
/// `<store>/sessions/`, so the digest cannot be turned into one of those
/// names. The guard looks at the identifier first and the digest is taken only
/// of one it accepts: hashing text the guard refused (an email address, say)
/// would leave it open to being guessed by trying candidates, so a refused
/// identifier keeps the refusal and no digest.
///
/// `focus` and `vivac` are handed in rather than read off `ctx.tree`: the
/// caller takes them from what the brief actually painted, before
/// `lock_for_write` could have reloaded the tree out from under it.
pub fn session_started(
    ctx: &mut Ctx,
    source: &str,
    session: Option<String>,
    focus: Option<String>,
    vivac: Option<String>,
) -> Result<Outcome, Failure> {
    let source = guarded_or_refused(&ctx.store.root, "source", source);
    let session = session.map(|s| match redact::check_field("session", &s) {
        Some(f) => format!("refused: {}", f.rule),
        None => session_digest(&s),
    });
    ctx.emit(vec![Body::SessionStarted {
        source,
        focus,
        vivac,
        session,
    }])?;
    Ok(Outcome::SessionOpened)
}

/// The digest of a session identifier as the log keeps it: lowercase hex of
/// `sha256("vivac.session-log.v1:" + id)`.
fn session_digest(id: &str) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "{:x}",
        Sha256::digest(format!("vivac.session-log.v1:{id}").as_bytes())
    )
}

/// Declares this folder a lane of the tree, and locks the tree's config so
/// that a vivac too old to know lanes stops instead of reading half of it
/// (`d444`, §2.6).
///
/// `ctx` already holds the write lock and already runs as the lane being
/// declared (`Ctx::load_for_write`, then `lock_for_write`): this only ever
/// locks the config and then emits, in that order, never the other way.
/// A process that dies between the two leaves the config asking for a
/// vivac that knows lanes with no `lane.declared` to back it up yet, and
/// that is nothing to worry about -- the sentence it wrote is already
/// true, and the next `setup` writes the event that is still missing.
///
/// **Not** where this folder's own `.vivac/lane` gets written, when this
/// is a brand new lane: the caller (`write_lane`, `setup/claude_code.rs`)
/// puts that file down *before* this is even called, never after. The
/// reverse -- an event with no file behind it -- would leave this very
/// folder not knowing whose thread it is, and it would keep signing as
/// `main` while the tree it just wrote to says otherwise, which is the one
/// ordering nothing here is allowed to permit.
pub fn declare_lane(ctx: &mut Ctx, name: String, repos: Vec<crate::event::Repo>) -> R {
    declare_lane_bodies(ctx, name, repos, false)
}

/// `declare_lane` for the lane that starts a log `init` is creating: the
/// same append also says the tree scopes its norms by work, so a new tree
/// is never seen without it.
pub fn declare_founding_lane(ctx: &mut Ctx, name: String, repos: Vec<crate::event::Repo>) -> R {
    declare_lane_bodies(ctx, name, repos, true)
}

fn declare_lane_bodies(
    ctx: &mut Ctx,
    name: String,
    repos: Vec<crate::event::Repo>,
    founding: bool,
) -> R {
    let lock = ctx
        .lock
        .as_ref()
        .ok_or_else(|| Failure::Io(std::io::Error::other("write without the tree's lock")))?;
    ctx.store.lock_lanes_in_config(lock)?;
    let lane = ctx
        .lane
        .clone()
        .unwrap_or_else(|| crate::lane::MAIN.to_string());
    let mut bodies = vec![Body::LaneDeclared { lane, name, repos }];
    if founding {
        bodies.push(Body::ScopeChanged {
            scope: crate::event::Scope::Work,
        });
    }
    ctx.emit(bodies)
}

/// Closes each node of `close` as closed with its lane, then records that
/// `lane` finished and which nodes it closed, all in one append. The caller
/// already chose `close` under the write lock (`lane_finish`).
pub fn finish_lane(ctx: &mut Ctx, lane: &str, close: &[u64]) -> R {
    let name = match ctx.tree.lanes.get(lane) {
        Some(state) if !state.name.is_empty() => state.name.clone(),
        _ => lane.to_string(),
    };
    let outcome = format!("Closed with lane {name}");
    let ids: Vec<String> = close
        .iter()
        .filter_map(|&num| ctx.tree.node_by_num(num))
        .map(|n| n.id.clone())
        .collect();
    let mut bodies: Vec<Body> = ids
        .iter()
        .map(|id| Body::StateChanged {
            node: id.clone(),
            state: State::WithLane,
            outcome: outcome.clone(),
            forced: false,
            until: None,
        })
        .collect();
    bodies.push(Body::LaneFinished {
        lane: lane.to_string(),
        closed: ids,
    });
    ctx.emit(bodies)
}

/// One node `lane reopen` puts back: the state it had before its lane
/// finished.
pub struct Restore {
    pub node: String,
    pub state: State,
    pub outcome: String,
    pub until: Option<String>,
}

/// The nodes `lane` closed with itself that still stand closed with it, each
/// with the state it was in before that finish: the last `state.changed` it
/// had before the finish's own batch, with a parked node's reason and date, or
/// `active` when it had none. A node someone moved since is not listed.
pub fn restores(ctx: &Ctx, lane: &str) -> Result<Vec<Restore>, Failure> {
    let Some(state) = ctx.tree.lanes.get(lane) else {
        return Ok(Vec::new());
    };
    let (events, _) = ctx.store.read_all()?;
    let finish = events
        .iter()
        .rposition(|e| matches!(&e.payload, Body::LaneFinished { lane: l, .. } if l == lane));
    let Some(finish) = finish else {
        return Ok(Vec::new());
    };
    // The finish wrote its own `state.changed` events right before itself.
    let mut batch = finish;
    while batch > 0
        && matches!(
            &events[batch - 1].payload,
            Body::StateChanged { node, state: State::WithLane, .. }
                if state.finished_nodes.contains(node)
        )
    {
        batch -= 1;
    }
    let mut restores = Vec::new();
    for id in &state.finished_nodes {
        if !ctx
            .tree
            .node(id)
            .is_some_and(|n| n.state == State::WithLane)
        {
            continue;
        }
        let before = events[..batch].iter().rev().find_map(|e| match &e.payload {
            Body::StateChanged {
                node,
                state,
                outcome,
                until,
                ..
            } if node == id => Some((*state, outcome, until)),
            _ => None,
        });
        restores.push(match before {
            Some((State::Suspended, outcome, until)) => Restore {
                node: id.clone(),
                state: State::Suspended,
                outcome: outcome.clone(),
                until: until.clone(),
            },
            _ => Restore {
                node: id.clone(),
                state: State::Active,
                outcome: String::new(),
                until: None,
            },
        });
    }
    Ok(restores)
}

/// Puts back what `lane`'s finish closed (`restores`), then records that the
/// lane is open again, all in one append.
pub fn reopen_lane(ctx: &mut Ctx, lane: &str) -> R {
    let mut bodies: Vec<Body> = restores(ctx, lane)?
        .into_iter()
        .map(|r| Body::StateChanged {
            node: r.node,
            state: r.state,
            outcome: r.outcome,
            forced: false,
            until: r.until,
        })
        .collect();
    bodies.push(Body::LaneReopened {
        lane: lane.to_string(),
    });
    ctx.emit(bodies)
}

/// Records how the tree scopes its norms (`scope.changed`). The caller has
/// already decided that the scope differs from the tree's current one.
pub fn set_scope(ctx: &mut Ctx, scope: crate::event::Scope) -> R {
    ctx.emit(vec![Body::ScopeChanged { scope }])
}

#[cfg(test)]
mod opening_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::model::fold;

    fn created(seq: u64, num: u64, kind: Kind, parent: Option<&str>) -> Event {
        Event {
            seq,
            id: format!("e{seq}"),
            ts: "2026-09-13T00:00:00Z".to_string(),
            actor: "a".to_string(),
            lane: "main".to_string(),
            payload: Body::NodeCreated {
                node: format!("n{num}"),
                num,
                kind,
                title: format!("Node {num}"),
                why: "it is needed".to_string(),
                parent: parent.map(str::to_string),
                blocks: false,
                refs: vec![],
                governs: vec![],
                arms: vec![],
                against: None,
                said: None,
                origin: None,
            },
        }
    }

    /// `t533` §2.3, the hole a ruling caught: a saved entry sitting below `B`
    /// that does not resolve at all used to vanish from the report -- not
    /// `kept`, since it never reaches the rebuilt path, and not `lost`
    /// either, because that loop only ever looked above `N`. A saved stack
    /// that is a subsequence of its top's lineage -- what every version has
    /// ever written -- can only leave something unresolved in that slot, but
    /// `restore` still has to say so.
    #[test]
    fn a_saved_entry_below_the_path_that_does_not_resolve_is_reported_lost() {
        let events = vec![
            created(1, 1, Kind::Goal, None),
            created(2, 2, Kind::Task, Some("n1")),
            created(3, 3, Kind::Task, Some("n2")),
            created(4, 4, Kind::Task, Some("n3")),
        ];
        let tree = fold(&events, 0);
        let saved_stack = vec![
            ("f9".to_string(), "Nothing here resolves".to_string()),
            ("g1".to_string(), "Node 1".to_string()),
            ("t2".to_string(), "Node 2".to_string()),
            ("t3".to_string(), "Node 3".to_string()),
            ("t4".to_string(), "Node 4".to_string()),
        ];

        let (lineage, kept, lost) = restore_path(&tree, &saved_stack);

        assert_eq!(lineage.len(), 4, "the whole open lineage rebuilds");
        assert!(kept.is_empty(), "nothing on this path is closed");
        assert_eq!(
            lost.len(),
            1,
            "the entry below B must not vanish from the report: {lost:?}"
        );
        assert_eq!(lost[0].alias, "f9");
        assert_eq!(lost[0].state, "gone");
    }

    /// A directory removed when this value drops, whether the test that
    /// made it passed or panicked -- the same promise `tests/relocate.rs`'s
    /// own `Owned` and `tests/lanes.rs`'s own `RemoveOnDrop` already make.
    /// `an_inner_release_does_not_take_the_lock_from_the_caller_above`
    /// below discarded its own path into `_tmp` and never cleaned it up at
    /// all, on every run, not only a failing one.
    struct TmpDir(std::path::PathBuf);

    impl Drop for TmpDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn seeded_ctx(name: &str) -> (TmpDir, Ctx) {
        let tmp = std::env::temp_dir().join(format!("vivac-ops-{name}-{}", id::ulid()));
        let store = Store::create(&tmp).unwrap();
        (TmpDir(tmp), Ctx::load(store, Whose::Founding).unwrap())
    }

    #[cfg(windows)]
    #[test]
    fn an_authoritative_context_rejects_an_identically_stamped_replacement_before_refolding() {
        let tmp = TmpDir(crate::artifacts::standalone_root("replaced-context"));
        let mut store = Store::create(&tmp.0).unwrap();
        let log = store.log();
        let lock = store.lock_for_write().unwrap();
        store
            .append(
                &lock,
                crate::lane::MAIN,
                vec![Body::NodeNoted {
                    node: "n".into(),
                    note: "old".into(),
                }],
                9,
                false,
            )
            .unwrap();
        drop(lock);
        let (mut ctx, mut events) = Ctx::load_with_log(store, Whose::Founding).unwrap();
        let stamp = std::fs::metadata(&log).unwrap().modified().unwrap();
        let fingerprint = crate::store::fingerprint(&log);
        events[0].seq = 20;
        events[0].payload = Body::NodeNoted {
            node: "n".into(),
            note: "new".into(),
        };
        let mut replacement = serde_json::to_vec(&events[0]).unwrap();
        replacement.push(b'\n');
        crate::store::replace_whole(&log, &tmp.0.join("replacement"), &replacement).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&log)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp))
            .unwrap();
        assert_eq!(crate::store::fingerprint(&log), fingerprint);
        let body = || Body::NodeNoted {
            node: "n".into(),
            note: "next".into(),
        };
        ctx.lock_for_write().unwrap();
        let first = ctx.emit(vec![body()]);
        ctx.unlock();
        assert!(
            first.is_err(),
            "a replacement was appended using the previous tree"
        );
        assert_eq!(std::fs::read(&log).unwrap(), replacement);
        ctx.lock_for_write().unwrap();
        ctx.emit(vec![body()]).unwrap();
        ctx.unlock();
        let (recorded, broken) = ctx.store.read_all().unwrap();
        assert_eq!(broken, 0);
        assert_eq!(
            recorded.iter().map(|event| event.seq).collect::<Vec<_>>(),
            vec![20, 21]
        );
    }

    #[test]
    fn taking_the_write_lock_twice_does_not_deadlock() {
        let (_tmp, mut ctx) = seeded_ctx("relock");
        ctx.lock_for_write().unwrap();
        ctx.lock_for_write()
            .expect("a second take blocked on the first");
        ctx.unlock();
    }

    #[test]
    fn an_inner_release_does_not_take_the_lock_from_the_caller_above() {
        let (_tmp, mut ctx) = seeded_ctx("inner-release");
        assert!(
            ctx.lock_for_write().unwrap(),
            "the first take should be the one that locks"
        );
        let mine = ctx.lock_for_write().unwrap();
        assert!(
            !mine,
            "a second take must not claim the lock it already holds"
        );
        if mine {
            ctx.unlock();
        }
        assert!(
            ctx.holds_write_lock(),
            "an inner release dropped the caller's lock"
        );
        ctx.unlock();
    }

    /// `t594`: `lock_for_write` used to reload the tree by
    /// assigning `self.tree` directly, the one call site `adopt` did not
    /// yet cover, so a context on a lane other than `main` that reloaded
    /// under the lock -- because a second writer appended while it
    /// waited, exactly the two-writer scenario this whole stretch of work
    /// exists for -- came back reading `main` while its own store signed
    /// as the lane it actually is.
    #[test]
    fn a_reload_under_the_lock_keeps_answering_from_its_own_lane() {
        let tmp = std::env::temp_dir().join(format!("vivac-ops-lane-reload-{}", id::ulid()));
        let store = Store::create(&tmp).unwrap();
        let located = crate::store::Located {
            root: tmp.clone(),
            lane_dir: tmp.clone(),
            lane: Some(crate::lane::Lane {
                version: 1,
                id: "b".to_string(),
                project: String::new(),
                finished: None,
            }),
            worktree: None,
            visited: None,
        };
        let mut ctx = Ctx::load(store, Whose::Resolved(&located)).unwrap();

        // A second writer, signing as `main`, appends underneath: the
        // seam `lock_for_write` reloads for.
        let mut other = Store::open(tmp.clone()).unwrap();
        let lock = other.lock_for_write().unwrap();
        other
            .append(
                &lock,
                crate::lane::MAIN,
                vec![Body::Pushed {
                    node: "ghost".to_string(),
                }],
                0,
                false,
            )
            .unwrap();
        drop(lock);

        ctx.lock_for_write().unwrap();
        assert_eq!(
            ctx.tree.lane(),
            "b",
            "the reload under the lock forgot which lane this context is"
        );
        ctx.unlock();
        std::fs::remove_dir_all(&tmp).ok();
    }

    // -----------------------------------------------------------------
    // `t594` tramo 4, task 3: when `where.changed` gets written (§9.1.4).
    // -----------------------------------------------------------------

    fn where_tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("vivac-ops-where-{name}-{}", id::ulid()))
    }

    fn where_git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn where_git_repo_with_one_commit(at: &Path) {
        std::fs::create_dir_all(at).unwrap();
        where_git(at, &["init", "-q"]);
        where_git(at, &["config", "user.email", "t@example.com"]);
        where_git(at, &["config", "user.name", "t"]);
        std::fs::write(at.join("f.txt"), "x").unwrap();
        where_git(at, &["add", "."]);
        where_git(at, &["commit", "-q", "-m", "first"]);
    }

    fn where_head_sha(dir: &Path) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A tree whose only lane declares one repository at `path`.
    fn tree_with_repo(lane: &str, path: &str) -> Tree {
        let mut tree = Tree::default();
        tree.lanes.insert(
            lane.to_string(),
            crate::model::LaneState {
                repos: vec![crate::event::Repo {
                    path: path.to_string(),
                    root: None,
                }],
                ..Default::default()
            },
        );
        tree
    }

    fn push_where(tree: &mut Tree, seq: u64, lane: &str, repos: Vec<crate::event::WhereRepo>) {
        tree.wheres.push(crate::model::Where {
            seq,
            lane: lane.to_string(),
            repos,
        });
    }

    #[test]
    fn the_first_write_of_a_lane_with_repositories_always_carries_its_where() {
        let t = where_tmp("first-write");
        where_git_repo_with_one_commit(&t);
        where_git(&t, &["checkout", "-q", "-b", "develop"]);
        let tree = tree_with_repo("main", ".");

        let Some(Body::WhereChanged { repos }) = where_to_write(&tree, "main", &t) else {
            panic!("the first write of a lane with repositories must carry a where")
        };

        assert_eq!(repos[0].branch.as_deref(), Some("develop"));
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn another_branch_writes_a_where() {
        let t = where_tmp("another-branch");
        where_git_repo_with_one_commit(&t);
        where_git(&t, &["checkout", "-q", "-b", "feature"]);
        let mut tree = tree_with_repo("main", ".");
        push_where(
            &mut tree,
            1,
            "main",
            vec![crate::event::WhereRepo {
                path: ".".into(),
                branch: Some("develop".into()),
                ..Default::default()
            }],
        );

        assert!(matches!(
            where_to_write(&tree, "main", &t),
            Some(Body::WhereChanged { .. })
        ));
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn a_new_commit_on_the_same_branch_writes_nothing() {
        // The sha inside a branch is what the stops anchor (§4.4). Writing a
        // where per commit would put one event per commit in the log.
        let t = where_tmp("same-branch");
        where_git_repo_with_one_commit(&t);
        where_git(&t, &["checkout", "-q", "-b", "develop"]);
        let mut tree = tree_with_repo("main", ".");
        push_where(
            &mut tree,
            1,
            "main",
            vec![crate::event::WhereRepo {
                path: ".".into(),
                branch: Some("develop".into()),
                ..Default::default()
            }],
        );
        std::fs::write(t.join("g.txt"), "y").unwrap();
        where_git(&t, &["add", "."]);
        where_git(&t, &["commit", "-q", "-m", "second"]);

        assert!(where_to_write(&tree, "main", &t).is_none());
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn a_rebase_in_progress_does_not_write_one_per_commit() {
        let t = where_tmp("rebase-progress");
        where_git_repo_with_one_commit(&t);
        let gitdir = t.join(".git");
        std::fs::create_dir_all(gitdir.join("rebase-merge")).unwrap();
        std::fs::write(
            gitdir.join("rebase-merge").join("head-name"),
            "refs/heads/side\n",
        )
        .unwrap();
        let mut tree = tree_with_repo("main", ".");
        push_where(
            &mut tree,
            1,
            "main",
            vec![crate::event::WhereRepo {
                path: ".".into(),
                branch: Some("side".into()),
                rebasing: true,
                ..Default::default()
            }],
        );

        assert!(where_to_write(&tree, "main", &t).is_none());
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn a_different_detached_sha_writes_a_where() {
        let t = where_tmp("detached-sha");
        where_git_repo_with_one_commit(&t);
        let head = where_head_sha(&t);
        where_git(&t, &["checkout", "-q", &head]);
        let mut tree = tree_with_repo("main", ".");
        push_where(
            &mut tree,
            1,
            "main",
            vec![crate::event::WhereRepo {
                path: ".".into(),
                sha: Some("a".repeat(40)),
                ..Default::default()
            }],
        );

        let Some(Body::WhereChanged { repos }) = where_to_write(&tree, "main", &t) else {
            panic!("a different detached sha must carry a where")
        };

        assert_eq!(repos[0].sha.as_deref(), Some(head.as_str()));
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn a_repository_that_appeared_or_vanished_writes_a_where() {
        let t = where_tmp("vanished");
        std::fs::create_dir_all(&t).unwrap();
        let mut tree = tree_with_repo("main", ".");
        push_where(
            &mut tree,
            1,
            "main",
            vec![crate::event::WhereRepo {
                path: ".".into(),
                branch: Some("develop".into()),
                ..Default::default()
            }],
        );

        let Some(Body::WhereChanged { repos }) = where_to_write(&tree, "main", &t) else {
            panic!("a repository that vanished must carry a where")
        };

        assert!(repos[0].missing);
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn a_lane_with_no_declared_repositories_never_writes_one() {
        // This is §2.6 itself: a tree where nobody ran `setup` has no
        // declared repositories, so it keeps receiving exactly what 0.11
        // wrote.
        let t = where_tmp("no-repos");
        where_git_repo_with_one_commit(&t);
        let tree = Tree::default();

        assert!(where_to_write(&tree, "main", &t).is_none());
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn a_branch_name_the_guard_refuses_is_withheld_and_its_sha_kept() {
        let t = where_tmp("withheld-branch");
        where_git_repo_with_one_commit(&t);
        let secret_branch = format!("ghp_{}", "a".repeat(30));
        where_git(&t, &["checkout", "-q", "-b", &secret_branch]);
        let tree = tree_with_repo("main", ".");

        let Some(Body::WhereChanged { repos }) = where_to_write(&tree, "main", &t) else {
            panic!("a branch the guard refuses still has to carry its sha")
        };

        assert!(
            repos[0].withheld,
            "a secret-looking branch name must be withheld"
        );
        assert!(
            repos[0].branch.is_none(),
            "a withheld name is not written down"
        );
        assert!(repos[0].sha.is_some(), "the sha survives (d600)");
        std::fs::remove_dir_all(&t).ok();
    }
}
