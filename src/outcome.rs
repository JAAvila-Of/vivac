//! What a write returns, instead of printing it.
//!
//! `t106`: the CLI is not the only caller any more, and a caller over MCP
//! cannot read stdout. Every write op is moving from printing straight to a
//! terminal to returning an `Outcome`, so a second surface can read the same
//! answer the CLI does. `main.rs` and the MCP server both turn one into
//! text through `to_text` below -- a mirror of `brief::to_text`, which
//! already proved the split works: the data is built once, and the
//! rendering into a sentence is a formatting step over it, not a second
//! source of truth.
//!
//! **A variant carries the value an operation computed, never the sentence it
//! would have printed.** Where today's code interpolates a value into a
//! string -- `r.phrase()`, `kind.prefix()`, an anchor's short hash -- the
//! field here is that value, and `to_text` does the interpolating. Where
//! today's code prints a fixed sentence that names no data of its own, the
//! field is the `bool` or `Option` that decides whether it appears, and the
//! sentence itself lives in `to_text`. A model rule such as the depth
//! threshold `push` warns past, or whether a close needed `--force`, is
//! decided once, by the operation that knows the rule; `to_text` only knows
//! how to say what was already decided.

use crate::anchor::AnchorRef;
use crate::model::Counts;
use crate::width::pad;

/// What `save` found unfinished once the stop was written (`d936`): per
/// repository, work not committed and commits not pushed, and the files
/// changed since the lane's previous stop made by hand that no node claims.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct StopFound {
    pub repos: Vec<RepoFound>,
    pub unclaimed: Option<UnclaimedFiles>,
}

impl StopFound {
    pub fn is_empty(&self) -> bool {
        self.repos.is_empty() && self.unclaimed.is_none()
    }
}

/// One repository with something off. `path` is the declared path, empty for
/// a lane that declared none; printed with no lead for either, or for `.`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RepoFound {
    pub path: String,
    pub not_committed: usize,
    pub not_pushed: usize,
}

/// Files changed since the stop `since` that no node's `governs` covers.
#[derive(Debug, Clone, serde::Serialize)]
pub struct UnclaimedFiles {
    pub count: usize,
    pub since: String,
}

/// A node closed, win or by force. Shared by `pop` and `done`, which both
/// wrap it: closing itself is one rule (`ops::close_node`) applied from two
/// places.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Closed {
    pub alias: String,
    pub title: String,
    pub force: bool,
    /// `f552` (`t533` §2.2): the word it already was, when `pop` reaches a
    /// focus that was not open to begin with -- `done`/`park` closed it while
    /// it sat below the top of the stack, and nothing here closes it again.
    /// Always present; `None` for an ordinary close, on both `pop` and
    /// `done`.
    pub already: Option<String>,
    /// `f884`/`d885`: `pop` reaching an ACTIVE decision does not close it
    /// either -- only the stack steps back. `Some(note_kept)` marks that
    /// case, where `note_kept` says whether the outcome text `pop` was given
    /// survived as a note on the decision instead of being dropped. `None`
    /// for every other close, on both `pop` and `done`, the same shape as
    /// `already`.
    pub still_standing: Option<bool>,
}

/// A finding still open when `pop`, `done` or `decide` wrote: born right
/// under the node, or named in its refs or in the prose just written.
/// `d926`: the work that fixes a finding tends to name it, and nothing
/// closed it at that moment.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LeftOpen {
    pub alias: String,
    pub title: String,
}

/// A norm of the work, as a row: what `push` and `focus` hand over when the
/// work moves into a branch that has them, and what a close lists when its
/// norms stop reaching sessions.
#[derive(Debug, Clone, serde::Serialize)]
pub struct NormRow {
    pub alias: String,
    pub title: String,
}

/// `push`'s advice to reconsider the root, past a stack four deep. `MODEL.md`
/// §6.1: intervene, never block, so it is advice and never a refusal.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DepthAdvice {
    pub depth: usize,
    pub root_alias: String,
    pub root_title: String,
    /// `t533` §2.5: the bottom of the stack can now be closed or parked --
    /// `done`/`park` no longer unstack a node that is not the top -- and the
    /// advice carries its word rather than calling it open when it is not.
    /// `None` while it is still open.
    pub root_mark: Option<String>,
}

/// Where `pop` lands: the parent that becomes the new focus, with what is
/// still open below it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PoppedTo {
    pub alias: String,
    pub title: String,
    pub counts: Counts,
}

/// What a close says when its lane has gone a long while without anyone
/// saying what comes next (`d937`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct AsksForNext {
    /// The changes the lane made since its last spoken stop.
    pub changes: u64,
    /// That stop's alias. `None` when the lane never had one.
    pub since: Option<String>,
}

/// The parent `add` filed a node under, when it did not land at the root.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AddedUnder {
    pub alias: String,
    pub title: String,
}

/// The parent `promote` leaves behind. Provenance does not move: the node
/// promoted is still born from here, only its rank changed (`d33`'s sibling
/// rule for goals).
#[derive(Debug, Clone, serde::Serialize)]
pub struct StillBornFrom {
    pub alias: String,
    pub title: String,
}

/// A node `abandon` saved out of the fall, still born where it was.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RescuedNode {
    pub alias: String,
    pub title: String,
}

/// The governing node `--supersedes` retires.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SupersededNode {
    pub alias: String,
}

/// The two shapes `flag` can leave: cleared, or raised with the reason that
/// justified it. `BRIEF-SPEC.md` §10 makes the reason mandatory on the way in;
/// this is what comes back out.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "change")]
pub enum FlagChange {
    Off,
    /// `on` is `flag --on`'s review date, when the flag came with one.
    /// `d906`.
    Raised {
        title: String,
        reason: String,
        on: Option<String>,
    },
}

/// The shapes `arm` can leave, mirroring `FlagChange`: `d415`, `d4577`.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "change")]
pub enum ArmChange {
    Added,
    Removed,
    /// A person ran, at a terminal, an arm that was already there and that no
    /// person had reviewed. `d4577`.
    Reviewed,
}

/// One declaration `declare` recorded: the pillar or rule's own alias and
/// the sentence on how the decision holds against it. `t426` §2.2.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DeclaredPair {
    pub node: String,
    pub why: String,
    /// The sentence this one replaced, when the decision already declared
    /// this pillar or rule. `None` the first time. `d783`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
}

/// `false` is never serialized: otherwise `d445`'s `no_against` would
/// change the JSON of every write that is not a decision, which `t426` §2.3
/// keeps byte for byte what it already was.
fn is_false(b: &bool) -> bool {
    !*b
}

/// A node `restore` cannot put back on the stack, and why: it closed, it was
/// abandoned, or it no longer exists at all.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LostNode {
    pub alias: String,
    pub title: String,
    /// Already resolved to a word (`n.state.word(n.kind)`, or the literal
    /// `"gone"`): there is no live node left to ask, past this point, for a
    /// node that no longer resolves at all.
    pub state: String,
}

/// A node `restore` keeps on the rebuilt path even though it is not open:
/// `t533` §2.3. Same shape as [`LostNode`], because both name a node and the
/// word for the state it is in -- the difference is which one still counts
/// as part of the stack.
#[derive(Debug, Clone, serde::Serialize)]
pub struct KeptNode {
    pub alias: String,
    pub title: String,
    pub state: String,
}

/// One path that changed since a vivac's anchor, and how many times.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ChangeLine {
    pub file_path: String,
    pub times: usize,
}

/// The three shapes `restore`'s diff can take. Which one applies is a fact
/// about the anchor and the repository, decided once by the operation; the
/// render only knows how to say each of the three.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "anchor")]
pub enum RestoreAnchor {
    /// `Null`: there was never anything to diff against (`MODEL.md` §8).
    Empty,
    NoChanges {
        anchor_short: String,
    },
    Changed {
        anchor_short: String,
        changes: Vec<ChangeLine>,
        /// The `governs` globs the stack declared at save time. Empty unless
        /// something on it declared one, and that is what decides whether
        /// the "touch what the stack governed" count is worth saying at all.
        working_set: Vec<String>,
    },
}

/// What a write handed back, instead of a line on a terminal.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "op")]
pub enum Outcome {
    Pushed {
        alias: String,
        title: String,
        blocks: bool,
        advice: Option<DepthAdvice>,
        #[serde(skip_serializing_if = "is_false")]
        no_against: bool,
        /// `--root` (`t533` §1.4): the aliases that left the stack, bottom to
        /// top. Always present; `[]` when nothing left, `--root` or not.
        left_stack: Vec<String>,
        /// The deepest of `left_stack` that is still open or parked, the one
        /// worth naming to get back to. Always present; `null` when nothing
        /// left, or everything that did is closed or abandoned.
        back_to: Option<String>,
        /// `--parent` (`d757`): the node it opened under when that was not
        /// the focus. Absent otherwise, so a plain push reads as it always
        /// did.
        #[serde(skip_serializing_if = "Option::is_none")]
        under: Option<String>,
        /// `d994`: the governing node this one replaced. Always present;
        /// `null` when it replaced none, as `Decided` has it.
        superseded: Option<SupersededNode>,
        /// The norms of the branch this push moved into. Absent when none.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        norms: Vec<NormRow>,
        /// A norm kept as a proposal because no words of the person's came
        /// with it (`d4595`).
        #[serde(skip_serializing_if = "is_false")]
        proposal: bool,
    },
    Popped {
        closed: Closed,
        parent: Option<PoppedTo>,
        /// `d926`. Always present; `[]` when nothing was left open.
        left_open: Vec<LeftOpen>,
        /// The norms of the work this close ended, in a tree that scopes its
        /// norms by work: they stop reaching sessions now. Absent otherwise.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        expiring_norms: Vec<NormRow>,
        /// `d937`. Absent unless this close crossed a multiple of 25 changes.
        #[serde(skip_serializing_if = "Option::is_none")]
        asks_for_next: Option<AsksForNext>,
    },
    Done {
        closed: Closed,
        /// `d926`. Always present; `[]` when nothing was left open.
        left_open: Vec<LeftOpen>,
        /// As on `Popped`.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        expiring_norms: Vec<NormRow>,
        /// `d937`. Absent unless this close crossed a multiple of 25 changes.
        #[serde(skip_serializing_if = "Option::is_none")]
        asks_for_next: Option<AsksForNext>,
    },
    Added {
        alias: String,
        title: String,
        parent: Option<AddedUnder>,
        blocks: bool,
        #[serde(skip_serializing_if = "is_false")]
        no_against: bool,
        /// `d994`: the governing node this one replaced. Always present;
        /// `null` when it replaced none, as `Decided` has it.
        superseded: Option<SupersededNode>,
        /// A norm kept as a proposal because no words of the person's came
        /// with it (`d4595`).
        #[serde(skip_serializing_if = "is_false")]
        proposal: bool,
    },
    /// A finding that asked nothing, born closed.
    Recorded {
        alias: String,
        title: String,
        parent: Option<AddedUnder>,
        /// As on `Added`: always present, `null` when it replaced none.
        superseded: Option<SupersededNode>,
    },
    Noted {
        alias: String,
        /// The node's notes since something was last filed under it, set
        /// only when that count is a positive multiple of
        /// `NOTES_SINCE_CHILD_EVERY` -- the moment `note` says what goes in
        /// a node instead. Left out of the JSON otherwise, so every other
        /// note reads byte for byte as it did. `d945`.
        #[serde(skip_serializing_if = "Option::is_none")]
        notes_since_child: Option<u64>,
    },
    Blocked {
        alias: String,
        blocks: bool,
        parent_alias: String,
        parent_title: String,
    },
    Promoted {
        alias: String,
        title: String,
        parent: Option<StillBornFrom>,
    },
    Abandoned {
        alias: String,
        title: String,
        cascaded: Option<usize>,
        rescued: Vec<RescuedNode>,
    },
    Parked {
        alias: String,
        title: String,
    },
    Focused {
        alias: String,
        revived: bool,
        /// The norms of the branch this focus moved into. Absent when none.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        norms: Vec<NormRow>,
    },
    Flagged {
        alias: String,
        flag: String,
        change: FlagChange,
    },
    Armed {
        alias: String,
        /// The folder the arm runs in, already normalized -- `.` for the
        /// tree's own folder. `d441`: a pair with no folder is exactly what
        /// it retired, so the confirmation shows both halves.
        dir: String,
        arm: String,
        change: ArmChange,
    },
    /// Norms confirmed (`d4595`): with the person's words, or, with
    /// none, by a person at a terminal.
    Attested {
        aliases: Vec<String>,
        said: Option<String>,
    },
    Decided {
        alias: String,
        title: String,
        superseded: Option<SupersededNode>,
        no_alternatives: bool,
        #[serde(skip_serializing_if = "is_false")]
        no_against: bool,
        /// `d926`: the findings still open that the decision names. Always
        /// present; `[]` when it names none.
        left_open: Vec<LeftOpen>,
    },
    /// `declare`'s own write: what a decision was judged against, recorded
    /// after the fact. `t426` §2.2.
    Declared {
        alias: String,
        against: Vec<DeclaredPair>,
    },
    Saved {
        num: u64,
        label: String,
        anchor: AnchorRef,
        /// What the lane's own repositories anchored this stop to. Empty
        /// for a lane that declared none, where `anchor` still answers.
        anchors: Vec<crate::event::RepoAnchor>,
        next: String,
        /// `d936`: what the stop found unfinished, looked at after it was
        /// written. Absent from the JSON when nothing is off.
        #[serde(skip_serializing_if = "StopFound::is_empty")]
        found: StopFound,
    },
    Restored {
        alias: String,
        kind: String,
        ts: String,
        label: String,
        next_intent: String,
        /// Closed or parked nodes the rebuilt path still runs through:
        /// `t533` §2.3. Always present; `[]` when the whole path is open.
        kept: Vec<KeptNode>,
        lost: Vec<LostNode>,
        anchor: RestoreAnchor,
    },
    /// The end-of-session hook's automatic stop. Silent today, the same way
    /// `auto_vivac` prints nothing: a segment nobody was asked to summarize
    /// is not a place to start inventing prose.
    AutoStopped,
    /// A session opened, for the start hook. Silent for the same reason: the
    /// brief is what the hook actually shows, and this is not it.
    SessionOpened,
}

/// `d445`'s warning: a pillar or a rule judged in silence reads the same
/// as one nobody checked at all, so a decision born while something governs
/// and declaring nothing says so, and says how to fix it. `t426` §2.3.
fn no_against_lines(out: &mut Vec<String>, alias: &str, form: Form) {
    out.push(
        "        no --against: a pillar judged in silence reads the same as one skipped"
            .to_string(),
    );
    out.push(match form {
        Form::Cli => format!("        vivac declare {alias} adds one"),
        Form::Tools => format!("        vivac_declare on {alias} adds one"),
    });
}

fn closed_lines(out: &mut Vec<String>, c: &Closed) {
    if let Some(note_kept) = c.still_standing {
        // `f884`/`d885`: `pop` on an ACTIVE decision, which never closes it.
        let mut line = format!(
            "  {}  {}  -> off the stack, still standing",
            c.alias, c.title
        );
        if note_kept {
            line.push_str("; the outcome is kept as a note");
        }
        out.push(line);
        return;
    }
    if let Some(word) = &c.already {
        // `f552` (`t533` §2.2): nothing closed here, so there is nothing to
        // say about `--force` either.
        out.push(format!(
            "  {}  {}  -> already {word}, left as it was",
            c.alias, c.title
        ));
        return;
    }
    out.push(format!(
        "  {}  {}  -> {}",
        c.alias,
        c.title,
        if c.force { "closed BY FORCE" } else { "closed" }
    ));
    if c.force {
        out.push("        recorded as a false close in every render".to_string());
    }
}

/// `d926`'s list, capped: the lines are there to be read in the turn the
/// work ended, and a wall of them is not. The count says what was left out.
const LEFT_OPEN_SHOWN: usize = 5;

/// The lines `save` adds after the anchor when its check found something
/// off: one per repository with something, then the unclaimed files. A
/// lane that declared no repositories has no path to lead with.
fn found_lines(out: &mut Vec<String>, found: &StopFound) {
    for r in &found.repos {
        let mut parts = Vec::new();
        if r.not_committed > 0 {
            parts.push(format!(
                "{} not committed",
                crate::reconcile::plural(r.not_committed, "file", "files")
            ));
        }
        if r.not_pushed > 0 {
            parts.push(format!(
                "{} not pushed",
                crate::reconcile::plural(r.not_pushed, "commit", "commits")
            ));
        }
        // A repository declared at the lane's own folder, `.`, is the lane
        // itself: its name would add nothing but punctuation.
        let lead = if r.path.is_empty() || r.path == "." {
            String::new()
        } else {
            format!("{}: ", r.path)
        };
        out.push(format!("        {lead}{}", parts.join(", ")));
    }
    if let Some(u) = &found.unclaimed {
        out.push(format!(
            "        {} since {} that no node claims:  vivac reconcile --since {}",
            crate::reconcile::plural(u.count, "file changed", "files changed"),
            u.since,
            u.since
        ));
    }
}

fn left_open_lines(out: &mut Vec<String>, left: &[LeftOpen], form: Form) {
    if left.is_empty() {
        return;
    }
    out.push("        findings still open, born under it or named in it:".to_string());
    for f in left.iter().take(LEFT_OPEN_SHOWN) {
        out.push(format!("          {:<6} {}", f.alias, f.title));
    }
    if left.len() > LEFT_OPEN_SHOWN {
        out.push(format!(
            "          ... and {} more",
            left.len() - LEFT_OPEN_SHOWN
        ));
    }
    out.push(match form {
        Form::Cli => "        settled by this? close each:  vivac done <id> \"<how>\"".to_string(),
        Form::Tools => "        settled by this? close each:  vivac_done  id, outcome".to_string(),
    });
}

fn norms_lines(out: &mut Vec<String>, norms: &[NormRow]) {
    if norms.is_empty() {
        return;
    }
    out.push("  norms of this work:".to_string());
    for n in norms {
        out.push(format!("    {:<6} {}", n.alias, n.title));
    }
}

/// The CLI's lines for norms that stop reaching sessions, the block `pop` and
/// `done` print, laid out for `lane finish`'s own list: before the finish
/// they only would (`closed` false), after it they do.
pub(crate) fn expiring_norms_text(norms: &[NormRow], closed: bool) -> Vec<String> {
    let mut out = Vec::new();
    expiring_norms_lines(&mut out, norms, Form::Cli, "  ", "      ", closed);
    out
}

/// Where `pop` and `done` have always put the block, under the line of what
/// closed.
const POP_MARGIN: &str = "        ";
const POP_ROW_MARGIN: &str = "          ";

/// `margin` is where the heading and the closing command start, and
/// `row_margin` where each norm does.
fn expiring_norms_lines(
    out: &mut Vec<String>,
    norms: &[NormRow],
    form: Form,
    margin: &str,
    row_margin: &str,
    closed: bool,
) {
    let Some(first) = norms.first() else {
        return;
    };
    out.push(if closed {
        format!("{margin}norms of this work, which stop reaching sessions now:")
    } else {
        format!("{margin}norms of this work, which would stop reaching sessions:")
    });
    for n in norms {
        out.push(format!("{row_margin}{:<6} {}", n.alias, n.title));
    }
    out.push(match form {
        Form::Cli => format!(
            "{margin}one that holds for the whole project:  vivac add \"<title>\" --type constraint --root --supersedes {}",
            first.alias
        ),
        Form::Tools => format!(
            "{margin}one that holds for the whole project:  vivac_add  title, type: constraint, root: true, supersedes: {}",
            first.alias
        ),
    });
}

fn asks_for_next_lines(out: &mut Vec<String>, ask: &Option<AsksForNext>, form: Form) {
    let Some(ask) = ask else {
        return;
    };
    let changes = crate::reconcile::plural(ask.changes as usize, "change", "changes");
    match &ask.since {
        Some(stop) => out.push(format!(
            "  {changes} since {stop}, the last stop that said what came next."
        )),
        None => out.push(format!("  {changes} and no stop has said what comes next.")),
    }
    out.push(match form {
        Form::Cli => {
            "  To leave the next step:  vivac save --next \"<what comes next>\"".to_string()
        }
        Form::Tools => "  To leave the next step:  vivac_save  next".to_string(),
    });
}

/// Which door the text is for: the six lines that name a next move name a
/// command for the CLI and a tool over MCP (`d964`).
#[derive(Clone, Copy)]
enum Form {
    Cli,
    Tools,
}

/// The `Outcome` as plain text, the way the CLI has always printed it.
///
/// A mirror of `brief::to_text`: the data is already final by the time it
/// gets here, so this only ever formats, never decides.
pub fn to_text(o: &Outcome) -> String {
    text_in(o, Form::Cli)
}

/// The same text as [`to_text`], with the moves it suggests named as tools:
/// what an agent writing over MCP is shown (`d964`).
pub fn to_tools_text(o: &Outcome) -> String {
    text_in(o, Form::Tools)
}

/// The one line that says a norm was kept as a proposal, and how it is
/// confirmed (`d4595`).
fn proposal_line(alias: &str, form: Form) -> String {
    match form {
        Form::Cli => format!(
            "  {alias}  kept as a proposal: it has no said. Once the person says it, confirm it: vivac attest {alias} --said \"<their words>\""
        ),
        Form::Tools => format!(
            "  {alias}  kept as a proposal: it has no said. Once the person says it, confirm it with vivac_attest (id {alias}, said: their exact words)"
        ),
    }
}

fn text_in(o: &Outcome, form: Form) -> String {
    let mut lines: Vec<String> = Vec::new();
    match o {
        Outcome::Pushed {
            alias,
            title,
            blocks,
            advice,
            no_against,
            left_stack,
            back_to,
            under,
            superseded,
            norms,
            proposal,
        } => {
            lines.push(format!("  {alias}  {title}"));
            if *proposal {
                lines.push(proposal_line(alias, form));
            }
            if let Some(s) = superseded {
                lines.push(format!("        {} becomes superseded", s.alias));
            }
            if *blocks {
                lines.push("        blocks its parent from closing".to_string());
            }
            // `--root` (`t533` §1.4) and `--parent` (`d757`): what the stack
            // held before is reported here, right after the node born and
            // what it blocks, prefixed by where the new node went.
            let place = match under {
                Some(p) => format!("under {p}"),
                None => "at the root".to_string(),
            };
            if let [bottom, .., top] = left_stack.as_slice() {
                lines.push(format!(
                    "        {place}: {} left the stack, {bottom} to {top}, none closed by this",
                    left_stack.len()
                ));
            } else if let [only] = left_stack.as_slice() {
                lines.push(format!(
                    "        {place}: {only} left the stack, not closed by this"
                ));
            }
            if let Some(b) = back_to {
                lines.push(format!("        back there with:  vivac focus {b}"));
            }
            norms_lines(&mut lines, norms);
            if let Some(a) = advice {
                lines.push(String::new());
                let mark = a
                    .root_mark
                    .as_deref()
                    .map(|w| format!(" [{w}]"))
                    .unwrap_or_default();
                lines.push(format!(
                    "  You are {} levels away from {} \"{}\"{mark}.",
                    a.depth, a.root_alias, a.root_title
                ));
                lines.push("  Is this still a detour, or did the real goal move?".to_string());
                lines.push("  If it moved:  vivac promote".to_string());
            }
            if *no_against {
                no_against_lines(&mut lines, alias, form);
            }
        }
        Outcome::Popped {
            closed,
            parent,
            left_open,
            expiring_norms,
            asks_for_next,
        } => {
            closed_lines(&mut lines, closed);
            left_open_lines(&mut lines, left_open, form);
            expiring_norms_lines(
                &mut lines,
                expiring_norms,
                form,
                POP_MARGIN,
                POP_ROW_MARGIN,
                true,
            );
            match parent {
                Some(p) => {
                    lines.push(format!("  back to {}  {}", p.alias, p.title));
                    let f = p.counts.phrase();
                    if !f.is_empty() {
                        lines.push(format!("        ({f} below it)"));
                    }
                }
                None => lines.push("  empty stack".to_string()),
            }
            asks_for_next_lines(&mut lines, asks_for_next, form);
        }
        Outcome::Done {
            closed,
            left_open,
            expiring_norms,
            asks_for_next,
        } => {
            closed_lines(&mut lines, closed);
            left_open_lines(&mut lines, left_open, form);
            expiring_norms_lines(
                &mut lines,
                expiring_norms,
                form,
                POP_MARGIN,
                POP_ROW_MARGIN,
                true,
            );
            asks_for_next_lines(&mut lines, asks_for_next, form);
        }
        Outcome::Added {
            alias,
            title,
            parent,
            blocks,
            no_against,
            superseded,
            proposal,
        } => {
            let where_at = match parent {
                Some(p) => format!(" under {}", p.alias),
                None => " (root)".to_string(),
            };
            lines.push(format!("  {alias}  {title}{where_at}"));
            if *proposal {
                lines.push(proposal_line(alias, form));
            }
            if let Some(s) = superseded {
                lines.push(format!("        {} becomes superseded", s.alias));
            }
            if *blocks {
                lines.push("        blocks its parent from closing".to_string());
            }
            if *no_against {
                no_against_lines(&mut lines, alias, form);
            }
        }
        Outcome::Recorded {
            alias,
            title,
            parent,
            superseded,
        } => {
            let where_at = match parent {
                Some(p) => format!(" under {}", p.alias),
                None => " (root)".to_string(),
            };
            lines.push(format!("  {alias}  {title}{where_at}  -> recorded"));
            if let Some(s) = superseded {
                lines.push(format!("        {} becomes superseded", s.alias));
            }
            lines.push(match form {
                Form::Cli => "        it asks nothing; to keep one open:  --pending".to_string(),
                Form::Tools => {
                    "        it asks nothing; to keep one open:  pending: true".to_string()
                }
            });
        }
        Outcome::Noted {
            alias,
            notes_since_child,
        } => {
            lines.push(format!("  {alias} noted"));
            if let Some(n) = notes_since_child {
                lines.push(format!(
                    "  {n} notes in a row on {alias} with nothing filed under it."
                ));
                lines.push(
                    "  A finding, a choice or something left to do is a node, not a note:"
                        .to_string(),
                );
                match form {
                    Form::Cli => {
                        lines.push(format!(
                            "    vivac add \"<title>\" --type finding|task --parent {alias}"
                        ));
                        lines.push(format!(
                            "    vivac decide \"<title>\" --reason \"<why>\" --parent {alias}"
                        ));
                    }
                    Form::Tools => {
                        lines.push(format!(
                            "    vivac_add  title, type: finding or task, parent: {alias}"
                        ));
                        lines.push(format!("    vivac_decide  title, reason, parent: {alias}"));
                    }
                }
            }
        }
        Outcome::Blocked {
            alias,
            blocks,
            parent_alias,
            parent_title,
        } => {
            let verb = if *blocks {
                "blocks"
            } else {
                "no longer blocks"
            };
            lines.push(format!(
                "  {alias} {verb} the close of {parent_alias}  {parent_title}"
            ));
        }
        Outcome::Promoted {
            alias,
            title,
            parent,
        } => {
            lines.push(format!("  {alias}  {title}  -> a goal of its own"));
            if let Some(p) = parent {
                lines.push(format!("        still born from {}  {}", p.alias, p.title));
            }
        }
        Outcome::Abandoned {
            alias,
            title,
            cascaded,
            rescued,
        } => {
            lines.push(format!("  {alias}  {title}  -> abandoned"));
            if let Some(n) = cascaded {
                lines.push(format!("        and {n} descendant(s) with it"));
            }
            if !rescued.is_empty() {
                lines.push(String::new());
                lines.push(format!("  Rescued, and still born from {alias}:"));
                for r in rescued {
                    lines.push(format!("      {:<6} {}", r.alias, r.title));
                }
                lines.push(String::new());
                lines.push(
                    "  Their lineage crosses an abandoned node on purpose: where they".to_string(),
                );
                lines.push("  were born does not change because it got discarded.".to_string());
            }
        }
        Outcome::Parked { alias, title } => {
            lines.push(format!("  {alias}  {title}  -> parked"));
            lines.push("        shows up in:  vivac parked".to_string());
        }
        Outcome::Focused {
            alias,
            revived,
            norms,
        } => {
            if *revived {
                lines.push(format!("  {alias} is open again"));
            }
            norms_lines(&mut lines, norms);
        }
        Outcome::Flagged {
            alias,
            flag,
            change,
        } => match change {
            FlagChange::Off => lines.push(format!("  {alias}  is no longer {flag}")),
            FlagChange::Raised { title, reason, on } => {
                match on {
                    Some(on) => lines.push(format!("  {alias}  {title}  -> {flag} on {on}")),
                    None => lines.push(format!("  {alias}  {title}  -> {flag}")),
                }
                lines.push(format!("        {reason}"));
                if on.is_some() {
                    lines.push("        shows up in:  vivac flagged".to_string());
                }
            }
        },
        Outcome::Armed {
            alias,
            dir,
            arm,
            change,
        } => match change {
            ArmChange::Added => lines.push(format!("  {alias}  armed in {dir}/: {arm}")),
            ArmChange::Removed => {
                lines.push(format!("  {alias}  no longer armed in {dir}/: {arm}"))
            }
            ArmChange::Reviewed => {
                lines.push(format!("  {alias}  reviewed, armed in {dir}/: {arm}"))
            }
        },
        Outcome::Attested { aliases, said } => {
            for alias in aliases {
                match said {
                    Some(said) => {
                        lines.push(format!("  {alias}  confirmed with the person's words"));
                        lines.push(format!("        \u{ab}{said}\u{bb}"));
                    }
                    None => lines.push(format!("  {alias}  confirmed by a person at a terminal")),
                }
            }
        }
        Outcome::Decided {
            alias,
            title,
            superseded,
            no_alternatives,
            no_against,
            left_open,
        } => {
            lines.push(format!("  {alias}  {title}"));
            if let Some(s) = superseded {
                lines.push(format!("        {} becomes superseded", s.alias));
            }
            if *no_alternatives {
                lines.push(
                    "        no alternatives recorded: in a month they get proposed again"
                        .to_string(),
                );
            }
            if *no_against {
                no_against_lines(&mut lines, alias, form);
            }
            left_open_lines(&mut lines, left_open, form);
        }
        Outcome::Declared { alias, against } => {
            for a in against {
                lines.push(format!("  {alias}  judged against {}: {}", a.node, a.why));
                if let Some(before) = &a.before {
                    lines.push(format!("        before: {before}"));
                }
            }
        }
        Outcome::Saved {
            num,
            label,
            anchor,
            anchors,
            next,
            found,
        } => {
            let shown = if label.is_empty() { "no label" } else { label };
            lines.push(format!("  v{num}  {shown}"));
            if let Some(a) = crate::model::anchoring(anchor, anchors) {
                lines.push(format!("        anchored to {a}"));
            } else {
                lines.push("        no anchor: there is no version control here".to_string());
            }
            found_lines(&mut lines, found);
            if next.is_empty() {
                lines.push(
                    "        no --next: coming back there will be nothing to pick up".to_string(),
                );
            }
        }
        Outcome::Restored {
            alias,
            kind,
            ts,
            label,
            next_intent,
            kept,
            lost,
            anchor,
        } => {
            lines.push(String::new());
            lines.push(format!(
                "  {alias} · {kind} · {}",
                crate::clock::date_of(ts)
            ));
            if !label.is_empty() {
                lines.push(format!("  {label}"));
            }
            lines.push(String::new());
            if !next_intent.is_empty() {
                lines.push(format!("  you were about to:  {next_intent}"));
                lines.push(String::new());
            }
            // `t533` §2.3: closed or parked, but still part of the rebuilt
            // path -- reported apart from what actually left the stack.
            for k in kept {
                lines.push(format!(
                    "  still on the path:  {} {} [{}]",
                    k.alias, k.title, k.state
                ));
            }
            if !kept.is_empty() {
                lines.push(String::new());
            }
            for p in lost {
                lines.push(format!(
                    "  no longer on the stack:  {} {} [{}]",
                    p.alias, p.title, p.state
                ));
            }
            if !lost.is_empty() {
                lines.push(String::new());
            }
            match anchor {
                RestoreAnchor::Empty => {
                    lines.push(
                        "  No anchor: there is no diff to show, only the date above.".to_string(),
                    );
                    lines.push(String::new());
                }
                RestoreAnchor::NoChanges { anchor_short } => {
                    lines.push(format!("  Nothing changed since {anchor_short}."));
                    lines.push(String::new());
                }
                RestoreAnchor::Changed {
                    anchor_short,
                    changes,
                    working_set,
                } => {
                    let touching = changes
                        .iter()
                        .filter(|c| {
                            working_set
                                .iter()
                                .any(|g| crate::glob::covers(g, &c.file_path))
                        })
                        .count();
                    let suffix = if working_set.is_empty() {
                        String::new()
                    } else {
                        format!(", {touching} of them touch what the stack governed")
                    };
                    lines.push(format!(
                        "  {} changes since {anchor_short}{suffix}",
                        changes.len()
                    ));
                    for c in changes.iter().take(6) {
                        lines.push(format!("      {} ({})", pad(&c.file_path, 52), c.times));
                    }
                    if changes.len() > 6 {
                        lines.push(format!("      ... and {} more", changes.len() - 6));
                    }
                    lines.push(String::new());
                }
            }
        }
        // Neither hook op has ever printed anything: both fire from a Claude
        // Code hook, never from a terminal, so there is nobody to tell.
        Outcome::AutoStopped | Outcome::SessionOpened => {}
    }
    // `Outcome::Focused { revived: false, .. }` and the two hook outcomes
    // just above are the shapes with nothing to say: the CLI printed no
    // line at all for them, and an empty `Vec` here has to come out as an
    // empty string and not as a single blank line.
    if lines.is_empty() {
        return String::new();
    }
    let mut s = lines.join("\n");
    s.push('\n');
    s
}
