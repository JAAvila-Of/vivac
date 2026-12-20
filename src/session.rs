//! The three session hooks. `ROADMAP.md` §4.
//!
//! `session start` injects the brief and `session end` leaves an automatic
//! stop. They are the **seams of the session**, the way `push`/`pop` are the
//! seams of the work: they ask for no judgement of relevance, they just happen.
//!
//! `session prompt` (`d779`) is the third: a nudge, on every message, for the
//! long stretch between those two seams where the thread can still go cold.
//! It reads the log and never writes to it, and it never fails the turn --
//! see [`prompt`]'s own doc for the whole of that promise.
//!
//! Opening and closing hooks exit 0 outside a vivac tree. Legacy hooks stay
//! silent; the experimental module producer reports absence in its protocol.
//! A hook that fails in every directory without a tree gets switched off
//! within two days.

use crate::args::Args;
#[cfg(test)]
use crate::event::Body;
use crate::event::VivacKind;
use crate::failure::{Failure, R};
use crate::output::outln;

mod canonical;
mod declared;
mod folder;
mod join_offer;
mod norms;
mod opening;
mod process;
mod read_secrets;
mod reopening;
mod said;
#[cfg(test)]
mod tests;
mod tool;

pub use tool::tool;

/// Whether `span` is words the person typed in this tree in the last seven
/// days, as the prompt hook received them: what lets a norm carry `said`.
pub(crate) fn said_appears(root: &std::path::Path, span: &str) -> bool {
    said::appears(root, span)
}

/// The refusal for a text that holds a value an agent read from a file that
/// usually holds secrets, in this tree in the last seven days (`d4600`).
pub(crate) fn read_secret_in(
    root: &std::path::Path,
    fields: &[(&str, &str)],
) -> Option<crate::redact::Finding> {
    read_secrets::check(root, fields)
}

/// Keeps the person's message of this hook call, if it carries one, in the
/// per-tree store that [`said_appears`] reads. Silent on anything it cannot do.
fn keep_said(cwd: &std::path::Path, a: &Args) {
    let Ok(input) = serde_json::from_str::<serde_json::Value>(hook_stdin()) else {
        return;
    };
    let Some(message) = norms::message_of(&input, a.opt("context")) else {
        return;
    };
    if let Ok(Some(located)) = crate::store::locate(cwd) {
        said::keep(&located.root, &message);
    }
}

/// The folder a `session ... --hook` answers for: the one its session
/// started in, not wherever the agent's shell is standing now (`d4146`).
/// See [`folder`].
///
/// Antigravity runs its hooks from the `.agents` folder of the workspace, so
/// with its context the folder is the `cwd` field of the payload, taken the
/// way Claude Code's own project folder is, and never the hook's own. The
/// OpenCode plugin names the folder in the `directory` field of its payload,
/// and that one is taken the same way.
pub fn hook_folder(cwd: std::path::PathBuf, context: Option<&str>) -> std::path::PathBuf {
    let input: serde_json::Value =
        serde_json::from_str(hook_stdin()).unwrap_or(serde_json::Value::Null);
    let field = |key: &str| input.get(key).and_then(serde_json::Value::as_str);
    let (hook, project_dir) = match context {
        Some(opening::ANTIGRAVITY_CONTEXT) => (
            folder::Hook {
                event: field("hookEventName"),
                source: None,
                session: field("conversationId"),
                transcript: field("transcriptPath"),
            },
            field("cwd").map(std::ffi::OsString::from),
        ),
        Some(opening::OPENCODE_CONTEXT) => (
            folder::Hook {
                event: None,
                source: None,
                session: field("sessionID"),
                transcript: None,
            },
            field("directory").map(std::ffi::OsString::from),
        ),
        _ => (
            folder::Hook {
                event: field("hook_event_name"),
                source: field("source"),
                session: field("session_id"),
                transcript: None,
            },
            std::env::var_os("CLAUDE_PROJECT_DIR"),
        ),
    };
    folder::resolve(
        cwd,
        &hook,
        project_dir.as_deref(),
        crate::store::store_dir().as_deref(),
        |folder| crate::store::find_root(folder).is_ok_and(|root| root.is_some()),
    )
}

/// `session ended --hook`: the harness says the session in its payload is
/// over, so the lane stops counting it until one of its hooks runs again.
/// Says nothing and never fails, with no tree, no store, no session or a
/// payload that is not JSON. OpenCode's plugin calls the session `sessionID`.
pub fn ended(context: Option<&str>) {
    let input: serde_json::Value =
        serde_json::from_str(hook_stdin()).unwrap_or(serde_json::Value::Null);
    let key = if context == Some(opening::OPENCODE_CONTEXT) {
        "sessionID"
    } else {
        "session_id"
    };
    if let (Some(store), Some(session)) = (
        crate::store::store_dir(),
        input.get(key).and_then(serde_json::Value::as_str),
    ) {
        folder::end(&store, session);
    }
}

/// A person typing at a terminal, as far as this process can tell: stdin is
/// a terminal and no harness has exported the id of an agent's session.
/// Never true over MCP. `d4577`.
pub(crate) fn person_at_terminal(via_mcp: bool) -> bool {
    !via_mcp && crate::setup::stdin_is_terminal() && folder::harness_ids().is_empty()
}

/// The folder a manual command answers for (`d4165`): the one its session
/// started in, when the harness names the session in the environment, the
/// session's folder is kept, and it is in the same tree as `cwd`. `None`
/// means the command answers for `cwd`, as it always did. A `cd` to another
/// project, or to a folder outside every tree, is `cwd`'s own answer and
/// never the session's. Reads only: see [`folder::kept_for_manual`].
pub fn manual_folder(cwd: &std::path::Path) -> Option<std::path::PathBuf> {
    let ids = folder::harness_ids();
    if ids.is_empty() {
        return None;
    }
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let kept = folder::kept_for_manual(crate::store::store_dir().as_deref()?, &ids)?;
    if crate::anchor::same_folder(cwd, &kept) {
        return None;
    }
    let here = crate::store::locate(cwd).ok()??;
    let there = crate::store::locate(&kept).ok()??;
    crate::anchor::same_folder(&here.root, &there.root).then_some(kept)
}

/// The folder the hooks kept for the session `id` names, or `None`. Reads
/// the kept file and nothing else: it neither creates it nor refreshes its
/// age (`d4551`).
pub fn kept_folder(id: &str) -> Option<std::path::PathBuf> {
    folder::kept_for_manual(crate::store::store_dir().as_deref()?, &[id])
}

/// What the hook is handed on stdin.
///
/// Two fields are read and the rest is left where it is. `transcript_path`
/// travels in this same payload and it is the tempting one --it is what really
/// links the tree to the conversation-- but it carries the user's home
/// directory, and the security pillar vetoes that without negotiation. An
/// opaque identifier yes; a path into somebody's filesystem no.
struct HookInput {
    source: String,
    session: Option<String>,
}

/// The payload a harness writes to a hook's standard input, read whole once
/// and kept. `main` calls this before anything else for every `session ...
/// --hook`, including where there is no tree: a hook that exits without
/// reading leaves the harness writing into a closed pipe, which is the
/// broken pipe the test for "outside a tree" hit on a busy runner once
/// `session prompt` learned to return before touching its input.
pub fn hook_stdin() -> &'static str {
    static RAW: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    RAW.get_or_init(|| {
        use std::io::IsTerminal;
        let mut raw = String::new();
        // A terminal has no payload to give, and reading one would hang the
        // hook waiting for an EOF that never comes.
        if !std::io::stdin().is_terminal() {
            use std::io::Read;
            std::io::stdin().read_to_string(&mut raw).ok();
        }
        raw
    })
}

impl HookInput {
    /// Antigravity's payload names no source and calls the session its
    /// conversation, and OpenCode's calls it `sessionID`. Which one it is
    /// comes from the context the hook was given and is never guessed from
    /// the shape of the payload.
    fn read(a: &Args) -> HookInput {
        let v: serde_json::Value =
            serde_json::from_str(hook_stdin()).unwrap_or(serde_json::Value::Null);
        if a.opt("context") == Some(opening::OPENCODE_CONTEXT) {
            return HookInput {
                source: v
                    .get("source")
                    .and_then(|s| s.as_str())
                    .unwrap_or("unknown")
                    .to_string(),
                session: v
                    .get("sessionID")
                    .and_then(|s| s.as_str())
                    .map(str::to_string),
            };
        }
        if a.opt("context") == Some(opening::ANTIGRAVITY_CONTEXT) {
            return HookInput {
                source: "unknown".to_string(),
                session: v
                    .get("conversationId")
                    .and_then(|s| s.as_str())
                    .map(str::to_string),
            };
        }
        HookInput {
            // `unknown` and not an empty string, so that reading it later tells
            // "it did not say" apart from "we did not look".
            source: v
                .get("source")
                .and_then(|s| s.as_str())
                .unwrap_or("unknown")
                .to_string(),
            session: v
                .get("session_id")
                .and_then(|s| s.as_str())
                .map(str::to_string),
        }
    }
}

/// Where one per-session mark of the Claude opening fallback lives: a file
/// under the temp directory named from a hash, like [`cooldown_path`], so the
/// session or agent identifier never reaches a filename. `kind` keeps the
/// marks apart from each other.
fn opening_mark(kind: &str, key: &str) -> std::path::PathBuf {
    let hash = crate::setup::fnv1a64(format!("{kind}:{key}").as_bytes());
    std::env::temp_dir()
        .join("vivac")
        .join(format!("opening-{hash:016x}"))
}

fn write_mark(path: &std::path::Path) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    std::fs::write(path, "v1").ok();
}

/// Takes the mark at `path` and says whether this call is the first to do so.
/// Best effort: a mark that cannot be written only repeats a warning.
fn claim_mark(path: &std::path::Path) -> bool {
    if path.exists() {
        return false;
    }
    write_mark(path);
    true
}

/// `session guard --hook` on every prompt. Without a valid receipt it tells
/// the person, and the model only when the fallback did not put the opening
/// in, once per session and variant. It reads no tree, writes nothing but its
/// marks in the temp directory, never echoes its input and always lets the
/// prompt go on.
pub fn guard() {
    let input: serde_json::Value =
        serde_json::from_str(hook_stdin()).unwrap_or(serde_json::Value::Null);
    let mut response = serde_json::json!({"continue": true});
    // `f4260`: user-level hooks run in every folder; with no tree above the
    // working folder or the project folder there is nothing to verify.
    if !opening::valid_receipt(&input) && !no_tree_anywhere() {
        let session = input.get("session_id").and_then(serde_json::Value::as_str);
        let key = session.map(opening::session_key);
        let delivered = key
            .as_deref()
            .is_some_and(|key| opening_mark(FALLBACK_DELIVERED, key).exists());
        let variant = if delivered {
            GUARD_DELIVERED
        } else {
            GUARD_UNVERIFIED
        };
        let first = key
            .as_deref()
            .is_none_or(|key| claim_mark(&opening_mark(variant, key)));
        if first {
            if delivered {
                response["systemMessage"] = "The vivac opening module is not running; the opening arrived through the command fallback. Run claude plugin validate .claude/skills/vivac-opening to check it.".into();
            } else {
                response["systemMessage"] = "Vivac opening context is unverified. Native work can continue; check the integration before relying on project context.".into();
                response["hookSpecificOutput"] = serde_json::json!({"hookEventName": "UserPromptSubmit", "additionalContext": opening::FALLBACK_NOTICE});
            }
        }
    }
    outln!("{response}");
}

/// True only when the walk found no tree from the working folder and none
/// from `CLAUDE_PROJECT_DIR`. A failed walk counts as "maybe a tree", so the
/// guard keeps warning. `locate` and not `find_root`, so a linked worktree
/// outside the folder holding its tree still counts. Read-only.
fn no_tree_anywhere() -> bool {
    let mut folders = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        folders.push(cwd);
    }
    if let Some(dir) = std::env::var_os("CLAUDE_PROJECT_DIR").filter(|d| !d.is_empty()) {
        folders.push(std::path::PathBuf::from(dir));
    }
    !folders.is_empty()
        && folders
            .iter()
            .all(|p| matches!(crate::store::locate(p), Ok(None)))
}

const FALLBACK_DELIVERED: &str = "fallback-delivered";
const GUARD_DELIVERED: &str = "guard-delivered";
const GUARD_UNVERIFIED: &str = "guard-unverified";

pub fn start(ctx: &mut crate::ops::Ctx, a: &Args, project: &str) -> R {
    if !a.has("hook") {
        return crate::brief::brief(&ctx.tree, &ctx.store.root, &ctx.lane_dir, a, project);
    }
    if a.opt("context").is_some_and(supports_opening_context) {
        let opened = bounded_start(ctx, a, project);
        if opened.is_ok()
            && a.opt("context") == Some(opening::ANTIGRAVITY_CONTEXT)
            && opening::Request::read(opening::ANTIGRAVITY_CONTEXT).is_ok()
        {
            reopening::keep_start();
        }
        return opened;
    }
    // `d4462`: a session opened in a finished lane is told one line, and
    // nothing is written. The opening contexts get it in `build_opening`.
    if let Some(date) = ctx.finished_on() {
        outln!("  {}", crate::brief::finished_line(date));
        return Ok(());
    }
    // In hook mode the brief goes straight to stdout, in plain text: Claude
    // Code's own hook reference says plain-text stdout on `SessionStart`
    // becomes context the agent can see and act on (`f403`, `f404`), so there
    // is no envelope to build and no format only this one hook understands.
    let text = crate::brief::to_text(
        &ctx.tree,
        &ctx.store.root,
        &ctx.lane_dir,
        a,
        project,
        true,
        true,
    )?;
    print!("{text}");
    reconciliation(&ctx.lane_dir);
    if let Some(notice) = collision_notice(
        HookInput::read(a).session.as_deref(),
        &ctx.lane_dir,
        false,
        false,
    ) {
        outln!("{notice}");
    }
    // The brief goes out **first**, and the write cannot take it down. A
    // failure that left the agent with no brief would turn a hole in the
    // instrument into blindness in the product, which is a far worse trade: a
    // log missing an opening shows up on reading, an agent missing its brief
    // does not show up until the thread is already lost.
    let hook = HookInput::read(a);
    // The focus the brief paints is the top of the stack: it walks the
    // ancestors of `stack.last()` and keeps the last of the lineage, which is
    // that same node again.
    //
    // What the brief painted, taken before the lock: a writer that lands
    // while this one waits must not rewrite what the agent was shown.
    let shown_focus = ctx.tree.focus().map(|n| n.id.clone());
    // By lane, matching what `brief`/`to_text` just painted (`brief.rs`'s
    // own resume line reads `last_vivac()` too): the tree-wide
    // `vivacs.last()` used to record a stop this session never saw,
    // whenever another lane's stop happened to sit last in the log
    // (`t594`).
    let shown_vivac = ctx.tree.last_vivac().map(|v| v.id.clone());
    match ctx.lock_for_write() {
        Ok(mine) => {
            crate::ops::session_started(ctx, &hook.source, hook.session, shown_focus, shown_vivac)
                .ok();
            // The write is done; nothing after this needs the lock, and the
            // process outlives it. Only released if this call is the one
            // that took it (`f602`).
            if mine {
                ctx.unlock();
            }
        }
        // The brief is already out. A session another writer kept from
        // being recorded is a small hole in the log; say so where the
        // agent reads, and never let it cost the brief (`d598`).
        Err(Failure::Busy(_)) => {
            outln!(
                "  Session not recorded: another vivac process held the tree for {} seconds.",
                crate::store::LOCK_DEADLINE.as_secs()
            );
        }
        Err(_) => {}
    }
    Ok(())
}

pub fn supports_opening_context(context: &str) -> bool {
    opening::supports_context(context)
}

/// The notice that another session works in `folder`'s lane, for the model
/// of the session the hook belongs to (`d4167`). `None` without a session
/// id, without a store, or when there is nothing to say. With `pass_on`, for
/// the harnesses that show the person nothing a hook says, it asks the
/// model to pass it on (`d4243`).
fn collision_notice(
    session: Option<&str>,
    folder: &std::path::Path,
    only_new: bool,
    pass_on: bool,
) -> Option<String> {
    let minutes = folder::collision_minutes(
        &crate::store::store_dir()?,
        session?,
        folder,
        std::time::SystemTime::now(),
        only_new,
        folder::Reader::Model,
    )?;
    let pass_on = if pass_on {
        " Tell the person this at the start of your reply."
    } else {
        ""
    };
    Some(format!(
        "  Another session ran a hook in this lane {minutes} min ago: stack and focus are shared. If it is still open, start each agent in its own worktree to keep them apart.{pass_on}"
    ))
}

/// The same notice, written for the person, the first time each other
/// session turns up: Claude Code and Codex show a hook's `systemMessage` to
/// the person and not to the model (`f4242`, `d4243`).
fn shown_notice(session: Option<&str>, folder: &std::path::Path) -> Option<String> {
    let minutes = folder::collision_minutes(
        &crate::store::store_dir()?,
        session?,
        folder,
        std::time::SystemTime::now(),
        true,
        folder::Reader::Person,
    )?;
    Some(format!(
        "vivac: another session ran a hook in this lane {minutes} min ago and shares its stack and focus. If it is still open, start each agent in its own worktree to keep them apart."
    ))
}

/// A `claude-fallback` run whose input already carries the module's receipt:
/// the opening arrived, so there is nothing to do and nothing to read.
pub fn fallback_covered(context: &str) -> bool {
    opening::fallback_covered(context)
}

pub fn opening_absent(context: &str) {
    opening::absent(context);
}

/// What `session start --hook` does in a folder with no tree: the opening
/// is absent, or the offer to join a known project goes out in its place.
pub fn start_absent(folder: &std::path::Path, context: Option<&str>) {
    join_offer::start_absent(folder, context);
}

pub fn opening_preparation_failed(context: &str) {
    opening::preparation_failed(context);
}

fn bounded_start(ctx: &mut crate::ops::Ctx, a: &Args, project: &str) -> R {
    let request = match opening::Request::read(a.opt("context").unwrap()) {
        Ok(request) => request,
        Err(()) => {
            opening::invalid_input(a.opt("context").unwrap());
            return Ok(());
        }
    };
    let fallback = request.profile.is_fallback();
    let (source, session) = request.receipt();
    match build_opening(
        ctx,
        a,
        project,
        (source, session),
        request.session_id(),
        fallback,
    )? {
        Opened::TooLarge => request.profile.too_large(),
        Opened::Ready(text) => {
            request.profile.ready(text);
            if fallback {
                if let Some(key) = request.delivery_key() {
                    write_mark(&opening_mark(FALLBACK_DELIVERED, &key));
                }
            }
        }
    }
    Ok(())
}

/// What building one complete opening came to.
enum Opened {
    Ready(String),
    TooLarge,
}

/// The complete opening text, with its session recorded and its collision
/// notice, or the fact that it does not fit. `receipt` is what the log keeps
/// of the session and `notice_session` the session the notice is for, which
/// a subagent does not have.
fn build_opening(
    ctx: &mut crate::ops::Ctx,
    a: &Args,
    project: &str,
    receipt: (&str, Option<String>),
    notice_session: Option<&str>,
    fallback: bool,
) -> Result<Opened, Failure> {
    // `d4462`: the whole opening of a finished lane is one line, and the
    // session is not recorded.
    if let Some(date) = ctx.finished_on() {
        return Ok(Opened::Ready(format!(
            "  {}\n",
            crate::brief::finished_line(date)
        )));
    }
    let Some(PreparedOpening {
        mut text,
        shown_focus,
        shown_vivac,
    }) = prepare_opening(ctx, a, project, crate::agents::reconcile_for_opening)?
    else {
        return Ok(Opened::TooLarge);
    };
    if fallback && utf16_units(&text) > opening::FALLBACK_UNITS {
        return Ok(Opened::TooLarge);
    }
    let (source, session) = receipt;
    let too_large = |text: &str| {
        text.len() > opening::CONTEXT_BYTES
            || (fallback && utf16_units(text) > opening::FALLBACK_UNITS)
    };
    match record_opening(ctx, source, session, shown_focus, shown_vivac) {
        Ok(()) => {}
        Err(Failure::Busy(_)) => {
            text.push_str(&format!(
                "  Session not recorded: another vivac process held the tree for {} seconds.\n",
                crate::store::LOCK_DEADLINE.as_secs()
            ));
            if too_large(&text) {
                return Ok(Opened::TooLarge);
            }
        }
        Err(_) => {}
    }
    let pass_on = matches!(
        a.opt("context"),
        Some(opening::ANTIGRAVITY_CONTEXT | opening::OPENCODE_CONTEXT)
    );
    if let Some(notice) = collision_notice(notice_session, &ctx.lane_dir, false, pass_on) {
        text.push_str(&notice);
        text.push('\n');
        if too_large(&text) {
            return Ok(Opened::TooLarge);
        }
    }
    Ok(Opened::Ready(text))
}

fn utf16_units(text: &str) -> usize {
    text.encode_utf16().count()
}

struct PreparedOpening {
    text: String,
    shown_focus: Option<String>,
    shown_vivac: Option<String>,
}

fn record_opening(
    ctx: &mut crate::ops::Ctx,
    source: &str,
    session: Option<String>,
    shown_focus: Option<String>,
    shown_vivac: Option<String>,
) -> R {
    let mine = ctx.lock_for_write()?;
    crate::ops::session_started(ctx, source, session, shown_focus, shown_vivac).ok();
    if mine {
        ctx.unlock();
    }
    Ok(())
}

fn prepare_opening(
    ctx: &mut crate::ops::Ctx,
    a: &Args,
    project: &str,
    mut reconcile: impl FnMut(&crate::ops::Ctx) -> (serde_json::Value, i32),
) -> Result<Option<PreparedOpening>, Failure> {
    let mut applied = false;
    for attempt in 0..2 {
        if ctx.seen == (0, None) {
            return Err(Failure::Model("Cannot prepare complete opening context: the event log metadata is unavailable. Retry the session opening when the log is readable.".into()));
        }
        if ctx.tree.broken_lines > 0 {
            return Err(Failure::Model("Cannot prepare complete opening context: the tree contains unreadable event lines. Run vivac check to inspect the store; restore a readable log before relying on opening context.".to_string()));
        }
        let seen = ctx.seen;
        let mut text = crate::brief::to_text(
            &ctx.tree,
            &ctx.store.root,
            &ctx.lane_dir,
            a,
            project,
            true,
            true,
        )?;
        if text.len() > opening::CONTEXT_BYTES {
            return Ok(None);
        }
        let shown_focus = ctx.tree.focus().map(|n| n.id.clone());
        let shown_vivac = ctx.tree.last_vivac().map(|v| v.id.clone());
        let (mut report, code) = reconcile(ctx);
        applied |= report["applied"].as_bool().unwrap_or(false);
        if applied && report.get("policy").is_some() {
            report["applied"] = serde_json::Value::Bool(true);
        }
        text.push_str(&custody_text(&ctx.lane_dir, &report, code));
        if crate::store::fingerprint(&ctx.store.log()) != seen {
            if attempt == 1 {
                return Err(Failure::Model("Cannot prepare complete opening context: the event log changed during both preparation attempts. Retry the session opening when the tree is stable.".into()));
            }
            let mine = ctx.lock_for_write()?;
            if mine {
                ctx.unlock();
            }
            continue;
        }
        if text.len() > opening::CONTEXT_BYTES {
            return Ok(None);
        }
        return Ok(Some(PreparedOpening {
            text,
            shown_focus,
            shown_vivac,
        }));
    }
    unreachable!("opening preparation has at most two attempts")
}

pub fn end(ctx: &mut crate::ops::Ctx, a: &Args, located: &crate::store::Located) -> R {
    if a.has("dry-run") {
        return dry_run(ctx, a, located);
    }
    let hook = a.has("hook");
    // `d4462`: a finished lane's turn writes nothing, the turn that ran
    // `lane finish` included. By hand, the lock below refuses it instead.
    if hook && ctx.finished_on().is_some() {
        return Ok(());
    }
    // `d787`'s turn clock closes here, ahead of every check below: the
    // turn happened whether or not this session leaves anything worth an
    // automatic stop.
    if hook {
        close_turn(located, a);
        // `d4453`: ahead of every early return below, since a turn with
        // nothing to stop can still be the one a repository arrived in.
        declared::refresh(ctx, located, &crate::clock::date_of(&now(a)));
    }
    // The cheap checks go first, against whatever this process already
    // loaded, so a turn with nothing to stop never asks for the lock at
    // all: a read-only tree or a filesystem with no lock support would
    // otherwise fail this hook on every ordinary turn instead of only on
    // the one that actually has something to close.
    if let Some(v) = nothing_to_stop(&ctx.tree) {
        return finish(located, a, v);
    }
    // The decision whether anything changed has to be made on the tree on
    // disk. In hook mode any failure to take the lock -- busy, or the lock
    // itself unsupported -- is swallowed the same way: the change that
    // armed this stop is still there for the next turn, and nothing is
    // lost. Without a hook it is still reported, as before.
    let mine = match ctx.lock_for_write() {
        Ok(mine) => mine,
        Err(_) if hook => return finish(located, a, Verdict::LockBusy),
        Err(e) => return Err(e),
    };
    // The lock may have reloaded the tree from disk, so the same cheap
    // checks are repeated here against what is actually there now.
    if let Some(v) = nothing_to_stop(&ctx.tree) {
        return finish(located, a, v);
    }
    let next = a.opt_or("next");
    let label = segment_label(&ctx.tree);
    let num = ctx.tree.next_vivac_num.max(1);
    if let Err(e) = crate::ops::auto_vivac(ctx, VivacKind::Auto, &next, &label) {
        finish(located, a, Verdict::Failed)?;
        return Err(e);
    }
    // The write is done; nothing after this needs the lock. Only released
    // if this call is the one that took it (`f602`).
    if mine {
        ctx.unlock();
    }
    finish(located, a, Verdict::Stopped(num))
}

/// What closing decided, or would decide (`f730`, `d935`).
///
/// The close hook has to print nothing (`f708`), and so an empty stack,
/// nothing new since the last stop and a hook that never ran used to look
/// exactly alike from outside: silence and no event. Each run of the hook
/// now leaves its verdict in a small file beside `d787`'s turn clock, never
/// in the log, and `session end --dry-run` reads it back.
#[derive(Debug, PartialEq)]
enum Verdict {
    EmptyStack,
    /// Nothing changed since this lane's last stop, which it names.
    NothingNew(Option<u64>),
    /// Another write held the tree; the stop is left for the next turn.
    LockBusy,
    Stopped(u64),
    Failed,
}

impl Verdict {
    /// The words the verdict file holds after its version and time.
    fn words(&self) -> String {
        match self {
            Verdict::EmptyStack => "empty".to_string(),
            Verdict::NothingNew(n) => format!("unchanged {}", n.unwrap_or(0)),
            Verdict::LockBusy => "busy".to_string(),
            Verdict::Stopped(n) => format!("stopped {n}"),
            Verdict::Failed => "failed".to_string(),
        }
    }

    fn parse<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<Verdict> {
        let num = |w: Option<&str>| w.and_then(|w| w.parse::<u64>().ok());
        Some(match words.next()? {
            "empty" => Verdict::EmptyStack,
            "unchanged" => Verdict::NothingNew(num(words.next()).filter(|&n| n > 0)),
            "busy" => Verdict::LockBusy,
            "stopped" => Verdict::Stopped(num(words.next())?),
            "failed" => Verdict::Failed,
            _ => return None,
        })
    }

    /// How the hook's last run reads, in the past.
    fn past(&self) -> String {
        match self {
            Verdict::EmptyStack => "the stack was empty, so it wrote no stop".to_string(),
            Verdict::NothingNew(n) => format!(
                "nothing had changed since {}, so it wrote no stop",
                stop_name(*n)
            ),
            Verdict::LockBusy => {
                "another write held the tree, so it left the stop for the next turn".to_string()
            }
            Verdict::Stopped(n) => format!("it wrote v{n}"),
            Verdict::Failed => "writing its stop failed, and the harness got the error".to_string(),
        }
    }
}

fn stop_name(n: Option<u64>) -> String {
    n.map_or_else(|| "the last stop".to_string(), |n| format!("v{n}"))
}

/// Why closing would write no stop right now, or `None` when it would write
/// one.
fn nothing_to_stop(t: &crate::model::Tree) -> Option<Verdict> {
    // With no stack there is no thread to close, and an empty vivac is just
    // noise to be pruned later.
    if t.stack().is_empty() {
        return Some(Verdict::EmptyStack);
    }
    // Nor with nothing new. Claude Code does have a `SessionEnd` event, but
    // the automatic stop hangs off `Stop` instead: `Stop` fires on every
    // turn, so the last stop never depends on the session closing cleanly
    // (`f568`). Without this guard it would be forty identical stops a day,
    // and a stop that repeats is not a stop, it is a log.
    if t.state().seq_change <= t.state().seq_vivac {
        return Some(Verdict::NothingNew(t.last_vivac().map(|v| v.num)));
    }
    None
}

/// Where a run of `session end` finishes. The hook says nothing and leaves
/// its verdict for `--dry-run` to find; a person running it by hand is
/// told instead and leaves none, since what is kept is what the hook
/// decided.
fn finish(located: &crate::store::Located, a: &Args, v: Verdict) -> R {
    if a.has("hook") {
        write_verdict(&verdict_path(located), &now(a), &v);
        return Ok(());
    }
    match v {
        Verdict::EmptyStack => outln!("  Empty stack: no stop worth saving."),
        Verdict::NothingNew(_) => outln!("  Nothing changed since the last stop."),
        Verdict::Stopped(num) => outln!("  v{num}  automatic stop at session close"),
        Verdict::LockBusy | Verdict::Failed => {}
    }
    Ok(())
}

fn now(a: &Args) -> String {
    a.opt("now")
        .map(str::to_string)
        .unwrap_or_else(crate::clock::now_rfc3339)
}

/// The verdict file of this tree and lane: one per lane and not per
/// session, since the person asking has no session id to give. Keyed the
/// way `d787`'s turn clock is.
fn verdict_path(located: &crate::store::Located) -> std::path::PathBuf {
    let key = state_key(&located.root, &hook_lane(located), &None);
    let hash = crate::setup::fnv1a64(key.as_bytes());
    std::env::temp_dir()
        .join("vivac")
        .join(format!("end-{hash:016x}"))
}

/// One line, versioned: `v1 <time> <verdict words>`. Best effort, like the
/// turn clock beside it: a failure here costs `--dry-run` one lost answer,
/// never the turn.
fn write_verdict(path: &std::path::Path, at: &str, v: &Verdict) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    std::fs::write(path, format!("v1 {at} {}", v.words())).ok();
}

/// A file this version cannot read is no record at all, rather than a
/// failure: `--dry-run` then says there is none.
fn read_verdict(path: &std::path::Path) -> Option<(String, Verdict)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut words = text.split_whitespace();
    if words.next() != Some("v1") {
        return None;
    }
    let at = words.next()?.to_string();
    crate::clock::epoch_seconds(&at)?;
    Some((at, Verdict::parse(words)?))
}

/// Read the same evidence as the close rehearsal, without touching its file.
/// A verdict belongs to the lane, not to a particular harness.
pub(crate) fn close_evidence(
    located: &crate::store::Located,
) -> Option<(String, String, &'static str)> {
    read_verdict(&verdict_path(located)).map(|(at, v)| {
        let status = match v {
            Verdict::LockBusy => "warning",
            Verdict::Failed => "error",
            _ => "ok",
        };
        (at, v.past(), status)
    })
}

/// `session end --dry-run` (`d935`): what closing would do now, and what
/// the close hook decided the last time it ran in this lane. Writes
/// nothing and takes no lock: it is a person looking.
fn dry_run(ctx: &crate::ops::Ctx, a: &Args, located: &crate::store::Located) -> R {
    match nothing_to_stop(&ctx.tree) {
        Some(Verdict::EmptyStack) => {
            outln!("  Now: the stack is empty, so closing writes no stop.")
        }
        Some(Verdict::NothingNew(n)) => outln!(
            "  Now: nothing changed since {}, so closing writes no stop.",
            stop_name(n)
        ),
        _ => {
            let label = segment_label(&ctx.tree);
            let num = ctx.tree.next_vivac_num.max(1);
            if label.is_empty() {
                outln!("  Now: closing would write v{num}.")
            } else {
                outln!("  Now: closing would write v{num} ({label}).")
            }
        }
    }
    match read_verdict(&verdict_path(located)) {
        Some((at, v)) => {
            let when = crate::brief::earlier(&at, &now(a)).map_or_else(
                || "less than a minute ago".to_string(),
                |e| format!("{e} ago"),
            );
            outln!("  The close hook last ran here {when}: {}.", v.past());
        }
        None => {
            outln!("  No record of the close hook running in this lane on this machine.");
            // A hook running a vivac from before `d935` leaves no verdict
            // either, and says nothing about the harness.
            outln!("  If a turn has ended since setup, the harness did not run it, or ran a vivac");
            outln!("  older than this one.");
        }
    }
    Ok(())
}

/// What the segment being closed contained, counted off the seams.
///
/// The other four kinds of stop are written by somebody who knows what they
/// were doing, and they all carry a `next_intent`. The automatic one is
/// written by a hook that was never told: asking the agent for the intent is
/// the judgement of relevance `DX` already measured at zero uses. So it
/// carries what it can know without asking --how much the segment held-- and
/// leaves `next_intent` honestly empty (`f59`).
fn segment_label(t: &crate::model::Tree) -> String {
    let s = t.state();
    let mut parts = Vec::new();
    if s.seg_new > 0 {
        parts.push(format!("{} new", s.seg_new));
    }
    if s.seg_closed > 0 {
        parts.push(format!("{} closed", s.seg_closed));
    }
    if s.seg_notes == 1 {
        parts.push("1 note".to_string());
    } else if s.seg_notes > 1 {
        parts.push(format!("{} notes", s.seg_notes));
    }
    if parts.is_empty() && s.seg_events > 0 {
        parts.push(if s.seg_events == 1 {
            "1 change".to_string()
        } else {
            format!("{} changes", s.seg_events)
        });
    }
    parts.join(", ")
}

pub fn dispatch(
    ctx: &mut crate::ops::Ctx,
    a: &Args,
    project: &str,
    located: &crate::store::Located,
) -> R {
    match a.positional(0) {
        Some("start") => start(ctx, a, project),
        Some("end") => end(ctx, a, located),
        Some("others") if !a.has("hook") => others(located),
        // `prompt` is intercepted in `main.rs`, ahead of every tree lookup
        // this dispatch would otherwise make: `d779`'s whole point is that
        // it never fails the turn, and a `Ctx` that failed to load would
        // have already turned into a non-zero exit before reaching here.
        _ => Err(Failure::usage(
            "usage: vivac session start|end|prompt [--hook] | vivac session others",
        )),
    }
}

/// `session others` (`d4222`): the sessions that ran a hook in this lane in
/// the last 30 minutes, as minutes ago. The session the harness names in
/// the environment is left out; with none, or with two harnesses at once,
/// every one is listed and the line says this shell's own may be among
/// them. Reads only, so the hooks' notice is not spent here.
fn others(located: &crate::store::Located) -> R {
    let ids = folder::harness_ids();
    let own = match ids.as_slice() {
        [id] => Some(id.as_str()),
        _ => None,
    };
    let minutes = crate::store::store_dir()
        .map(|store| {
            folder::working_minutes(&store, own, &located.lane_dir, std::time::SystemTime::now())
        })
        .unwrap_or_default();
    let ago = match minutes.as_slice() {
        [] => String::new(),
        [only] => format!("{only} min ago"),
        [rest @ .., last] => {
            let rest: Vec<String> = rest.iter().map(u64::to_string).collect();
            format!("{} and {last} min ago", rest.join(", "))
        }
    };
    let other = if own.is_some() { " other" } else { "" };
    match minutes.len() {
        0 => outln!("  No{other} session in this lane ran a hook in the last 30 min."),
        1 => outln!("  1{other} session in this lane ran a hook {ago}."),
        n => outln!("  {n}{other} sessions in this lane ran a hook in the last 30 min: {ago}."),
    }
    if own.is_none() && !minutes.is_empty() {
        outln!("  No harness names this shell's session, so its own may be counted here.");
    }
    Ok(())
}

/// `d779`: the thread has to have gone quiet for a while before the nudge
/// is worth the tokens. `d787` changes what "quiet" measures: minutes the
/// agent spent working without a capture landing, never wall-clock minutes
/// since the last write -- the stretch a person takes to answer does not
/// count against it (`f786`). Active time already implies the session has
/// been open a while, so the wall-clock floor this used to sit beside,
/// `PROMPT_SESSION_MIN`, is gone with it.
const PROMPT_QUIET_MIN: i64 = 10;
const PROMPT_COOLDOWN_MIN: i64 = 10;

/// How many events of the whole log are capture seams, across every lane:
/// `init --undo`'s own before-birth check (`d784`) asks whether a bare
/// plant has ever had any work land on it at all, not just this one
/// lane's share of it -- `lane.declared`, `lane.claimed`, `session.started`
/// and `where.changed` never count, the same as `is_capture` above.
pub(crate) fn capture_count(events: &[crate::event::Event]) -> usize {
    events.iter().filter(|e| e.payload.is_capture()).count()
}

/// [`capture_count`]'s own question, narrowed to one lane: `f790`'s own
/// migrate advice, moved onto `setup`'s closing text, asks not whether the
/// tree has ever captured anything but whether *this* lane has -- a lane
/// that just joined a tree full of another lane's work still has nothing
/// of its own brought in yet.
pub(crate) fn lane_capture_count(events: &[crate::event::Event], lane: &str) -> usize {
    events
        .iter()
        .filter(|e| e.lane == lane && e.payload.is_capture())
        .count()
}

/// The `ts` of the last event of this lane that `matches`, log order being
/// what `Store::read_all` already hands back: the last match in the vector
/// is the last one in time. The prompt hook reads this off the lane's folded
/// state now; this is the scan that state has to agree with.
#[cfg(test)]
pub(crate) fn last_matching_ts<'a>(
    events: &'a [crate::event::Event],
    lane: &str,
    matches: impl Fn(&Body) -> bool,
) -> Option<&'a str> {
    events
        .iter()
        .rev()
        .find(|e| e.lane == lane && matches(&e.payload))
        .map(|e| e.ts.as_str())
}

/// Where the turn/cooldown state for `key` lives: a file under
/// `std::env::temp_dir()`, named from a hash rather than the key itself --
/// the key can carry a session identifier, and the security pillar keeps
/// that out of a filename as much as out of the log. `d787` grew what
/// lives here from a bare last-nudge integer to [`TurnState`], and the
/// `Stop` hook now writes here too, through the same key `state_key`
/// builds for both.
fn cooldown_path(key: &str) -> std::path::PathBuf {
    let hash = crate::setup::fnv1a64(key.as_bytes());
    std::env::temp_dir()
        .join("vivac")
        .join(format!("prompt-{hash:016x}"))
}

/// The bookkeeping `cooldown_path` names, one line, versioned:
/// `v1 <last_nudge_secs> <turn_start_secs> <active_secs> <reference_secs>`,
/// every field epoch seconds and `0` meaning none -- never warned, no turn
/// open, no work folded in yet, no reference point seen. `active_secs` is
/// `d787`'s own addition: minutes the agent spent working, folded in one
/// turn at a time by the `Stop` hook, never read off the clock alone.
///
/// A file this version cannot make sense of -- missing, unreadable, or
/// left by whatever came before `d787` and held a bare integer -- reads
/// back as all zeros rather than failing: `d779`'s own rule that a hook
/// with an opinion about its own bookkeeping is a hook that can block on
/// it.
#[derive(Default)]
struct TurnState {
    last_nudge_secs: i64,
    turn_start_secs: i64,
    active_secs: i64,
    reference_secs: i64,
}

impl TurnState {
    fn read(path: &std::path::Path) -> TurnState {
        let Ok(text) = std::fs::read_to_string(path) else {
            return TurnState::default();
        };
        let mut words = text.split_whitespace();
        if words.next() != Some("v1") {
            return TurnState::default();
        }
        let mut field = || words.next().and_then(|w| w.parse::<i64>().ok());
        match (field(), field(), field(), field()) {
            (
                Some(last_nudge_secs),
                Some(turn_start_secs),
                Some(active_secs),
                Some(reference_secs),
            ) => TurnState {
                last_nudge_secs,
                turn_start_secs,
                active_secs,
                reference_secs,
            },
            _ => TurnState::default(),
        }
    }

    /// Best effort: a failure here costs the next read one lost update,
    /// never the turn itself.
    fn write(&self, path: &std::path::Path) {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        std::fs::write(
            path,
            format!(
                "v1 {} {} {} {}",
                self.last_nudge_secs, self.turn_start_secs, self.active_secs, self.reference_secs
            ),
        )
        .ok();
    }
}

/// The lane a `Located` resolves to, the one way every hook here reads it:
/// the lane file's own id, or the implicit `main` of a folder with none.
fn hook_lane(located: &crate::store::Located) -> String {
    located
        .lane
        .as_ref()
        .map(|l| l.id.clone())
        .unwrap_or_else(|| crate::lane::MAIN.to_string())
}

/// The turn/cooldown key `prompt` and the `Stop` hook both index their
/// state by, built the one way so the two can never resolve two different
/// files for what is really the same thread: the project's own opaque
/// first identifier, the tree's folder, the lane, and the session id the
/// harness sent on stdin.
///
/// A copy of a tree shares its first identifier with the original, so the
/// folder is what keeps their state apart (`d4220`). It is canonical, so
/// two spellings of one folder find one file. Every key goes through a
/// hash before it names a file, so the folder never reaches a filename.
fn state_key(root: &std::path::Path, lane: &str, session: &Option<String>) -> String {
    let project_id = crate::store::first_event_id(root).unwrap_or_default();
    let folder = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let folder = folder.to_string_lossy();
    match session {
        Some(s) => format!("{project_id}\u{0}{folder}\u{0}{lane}\u{0}{s}"),
        None => format!("{project_id}\u{0}{folder}\u{0}{lane}"),
    }
}

/// The `Stop` hook's half of `d787`'s turn clock: folds the turn that is
/// closing into `active_secs`, and clears `turn_start_secs` so the next
/// prompt does not double it. Best effort and silent, and called ahead of
/// [`nothing_to_stop`]'s own early return -- the turn happened whether or
/// not it leaves anything worth an automatic stop. A turn with no `Stop`
/// at all -- an interrupted one -- just has its `turn_start_secs`
/// overwritten by the next prompt: it undercounts, which is the safe
/// direction.
fn close_turn(located: &crate::store::Located, a: &Args) {
    let lane = hook_lane(located);
    let session = HookInput::read(a).session;
    let key = state_key(&located.root, &lane, &session);
    let path = cooldown_path(&key);
    let mut state = TurnState::read(&path);
    if state.turn_start_secs <= 0 {
        return;
    }
    let now = a
        .opt("now")
        .map(str::to_string)
        .unwrap_or_else(crate::clock::now_rfc3339);
    let Some(now_secs) = crate::clock::epoch_seconds(&now) else {
        return;
    };
    let worked_secs = (now_secs - state.turn_start_secs).max(0);
    state.active_secs += worked_secs;
    state.turn_start_secs = 0;
    state.write(&path);
}

/// Whether the last nudge this key saw, `last_nudge_secs` (`0` meaning
/// never), was more than `PROMPT_COOLDOWN_MIN` ago.
fn cooled_down(last_nudge_secs: i64, now_secs: i64) -> bool {
    last_nudge_secs == 0 || now_secs - last_nudge_secs >= PROMPT_COOLDOWN_MIN * 60
}

/// The text `prompt` prints when it decides to speak, `n` being the whole
/// minutes the agent has worked, across turns, since the reference point
/// -- session start, or a capture since, whichever is more recent -- with
/// the minutes a person spent answering left out (`d787`, `f786`).
fn prompt_text(n: i64) -> String {
    format!(
        "vivac: {n} min of work without a tree write. If a capture seam passed \
         (new work, choice, finding, deferral, completion or external change), \
         record it before answering.\n"
    )
}

/// `session prompt --hook` (`d779`): a nudge for the stretch between the two
/// boundaries `start` and `end` already cover, run on every message a person
/// sends. **Always exits 0.** The nudge itself only reads what the other
/// seams left behind. Missing or unreadable context keeps that nudge quiet.
/// Under an authorized automatic agent policy, the hook also runs native
/// import and synchronization before the nudge. Custody failures are reported
/// without failing the turn or writing a session trace for this hook.
pub fn prompt(cwd: &std::path::Path, a: &Args) {
    if a.has("hook") {
        keep_said(cwd, a);
        if let (Some(store), Some(session)) =
            (crate::store::store_dir(), HookInput::read(a).session)
        {
            folder::had_turn(&store, &session);
        }
    }
    if a.opt("context") == Some(opening::ANTIGRAVITY_CONTEXT) {
        return antigravity_prompt(cwd, a);
    }
    if a.opt("context") == Some(opening::OPENCODE_CONTEXT) {
        return opencode_prompt(cwd, a);
    }
    // The tree is loaded once for everything this call answers from it.
    let (strict, plain) = load_once(cwd);
    if finished(&strict, &plain) {
        return;
    }
    if a.has("hook") {
        let session = HookInput::read(a).session;
        if let Some(shown) = shown_notice(session.as_deref(), cwd) {
            return shown_prompt(cwd, a, session.as_deref(), shown, (strict, plain));
        }
    }
    if a.has("hook") {
        let session = HookInput::read(a).session;
        let text = reconciliation_text_with(cwd, strict.as_ref());
        if !text.is_empty() {
            outln!("{}", text.strip_suffix('\n').unwrap_or(&text));
        }
        if let Some(notice) = collision_notice(session.as_deref(), cwd, true, false) {
            outln!("{notice}");
        }
    }
    // What the message names comes after the nudge, and is all there is of it
    // when the message names nothing: that case prints what it always did.
    let loaded = strict.or(plain);
    let nudge = prompt_text_for(loaded.as_ref(), a);
    let named = norms::prompt_norms(loaded.as_ref(), a, &HookInput::read(a).session);
    if let Some(text) = &nudge {
        print!("{text}");
    }
    if let Some(text) = &named {
        print!("{text}");
    }
}

/// [`prompt`] in Claude Code and Codex on a turn with something to show
/// the person: one JSON answer, whose `systemMessage` they see and whose
/// `additionalContext` carries to the model what the plain text would have.
fn shown_prompt(
    cwd: &std::path::Path,
    a: &Args,
    session: Option<&str>,
    shown: String,
    (strict, plain): (Option<Loaded>, Option<Loaded>),
) {
    let mut text = reconciliation_text_with(cwd, strict.as_ref());
    if let Some(notice) = collision_notice(session, cwd, true, false) {
        text.push_str(&notice);
        text.push('\n');
    }
    let loaded = strict.or(plain);
    if let Some(nudge) = prompt_text_for(loaded.as_ref(), a) {
        text.push_str(&nudge);
    }
    if let Some(named) = norms::prompt_norms(loaded.as_ref(), a, &session.map(str::to_string)) {
        text.push_str(&named);
    }
    let mut response = serde_json::json!({ "systemMessage": shown });
    let text = text.trim_end_matches('\n');
    if !text.is_empty() {
        response["hookSpecificOutput"] =
            serde_json::json!({"hookEventName": "UserPromptSubmit", "additionalContext": text});
    }
    outln!("{response}");
}

/// Whether this payload is the first model call of a turn: Antigravity runs
/// the prompt hook before every call, and only the one numbered `0` is the
/// person's own message. Anything else, or no number at all, is not.
pub fn antigravity_turn_opens() -> bool {
    let input: serde_json::Value =
        serde_json::from_str(hook_stdin()).unwrap_or(serde_json::Value::Null);
    input
        .get("invocationNum")
        .and_then(serde_json::Value::as_u64)
        == Some(0)
}

/// Whether this payload belongs to a subagent: its `rootConversationId` names
/// another conversation, the one that started it. A payload that names no
/// root, names itself or names no conversation is left to the usual checks.
pub fn antigravity_subagent() -> bool {
    let input: serde_json::Value =
        serde_json::from_str(hook_stdin()).unwrap_or(serde_json::Value::Null);
    let field = |key: &str| input.get(key).and_then(serde_json::Value::as_str);
    matches!(
        (field("rootConversationId"), field("conversationId")),
        (Some(root), Some(own)) if root != own
    )
}

/// The fingerprints of what a subagent's tool call reads. It runs where
/// every other hook of a subagent leaves without a word, so it looks for the
/// tree from the payload's folder and keeps no session.
pub fn keep_subagent_reads(cwd: &std::path::Path) {
    let payload = hook_stdin();
    let folder = serde_json::from_str::<serde_json::Value>(payload)
        .ok()
        .and_then(|input| {
            input
                .get("cwd")
                .and_then(serde_json::Value::as_str)
                .map(std::path::PathBuf::from)
        })
        .unwrap_or_else(|| cwd.to_path_buf());
    read_secrets::keep_reads(&folder, Some(opening::ANTIGRAVITY_CONTEXT), payload);
}

/// [`prompt`] for Antigravity: what the other harnesses print is one message
/// injected into the conversation, and nothing at all when there is nothing
/// to say. The caller has already left on every call that is not the first
/// of its turn, before looking for a tree. Unlike the others it can write:
/// a conversation handed its opening again records that as a session start.
fn antigravity_prompt(cwd: &std::path::Path, a: &Args) {
    // The turn after a resume or a compact gets its opening again, ahead of
    // everything else this turn has to say.
    let mut messages: Vec<String> = reopening::opening_for_turn(cwd, a).into_iter().collect();
    let text = turn_text(cwd, a);
    if !text.is_empty() {
        messages.push(text);
    }
    if !messages.is_empty() {
        outln!("{}", opening::antigravity_messages(&messages));
    }
}

/// [`prompt`] for OpenCode: the same text, printed as it is, because the
/// plugin pushes whatever it reads. The plugin runs this hook once per turn,
/// so there is nothing to filter, and it prints nothing when there is
/// nothing to say.
fn opencode_prompt(cwd: &std::path::Path, a: &Args) {
    let text = turn_text(cwd, a);
    if !text.is_empty() {
        outln!("{text}");
    }
}

/// What a turn has to say to the harnesses that take one message and nothing
/// at all otherwise: custody, the lane's other session and the nudge, each
/// told once. Empty when there is nothing to say.
fn turn_text(cwd: &std::path::Path, a: &Args) -> String {
    let (strict, plain) = load_once(cwd);
    if finished(&strict, &plain) {
        return String::new();
    }
    let mut text = reconciliation_text_with(cwd, strict.as_ref());
    if let Some(notice) = collision_notice(HookInput::read(a).session.as_deref(), cwd, true, true) {
        text.push_str(&notice);
        text.push('\n');
    }
    let loaded = strict.or(plain);
    if let Some(nudge) = prompt_text_for(loaded.as_ref(), a) {
        text.push_str(&nudge);
    }
    if let Some(named) = norms::prompt_norms(loaded.as_ref(), a, &HookInput::read(a).session) {
        text.push_str(&named);
    }
    text.trim_end_matches('\n').to_string()
}

fn reconciliation(cwd: &std::path::Path) {
    let text = reconciliation_text(cwd);
    if !text.is_empty() {
        outln!("{}", text.strip_suffix('\n').unwrap_or(&text));
    }
}

fn reconciliation_text(cwd: &std::path::Path) -> String {
    reconciliation_text_with(cwd, None)
}

/// [`reconciliation_text`] from a tree the hook already loaded. Custody only
/// takes it when the store opened strictly, which is how custody opens it
/// itself; with none, custody reads for itself.
fn reconciliation_text_with(cwd: &std::path::Path, loaded: Option<&Loaded>) -> String {
    let (report, code) = match loaded {
        Some(loaded) => crate::agents::reconcile_for_hook_with_tree(&loaded.located, &loaded.tree),
        None => crate::agents::reconcile_for_hook(cwd),
    };
    custody_text(cwd, &report, code)
}

fn custody_text(cwd: &std::path::Path, report: &serde_json::Value, code: i32) -> String {
    if report.get("policy").is_none() {
        if code > 1 && crate::store::locate(cwd).ok().flatten().is_some() {
            return "  Agent custody incomplete. Inspect: vivac agents reconcile, or vivac agents for configuration errors.\n".to_string();
        }
        return String::new();
    }
    let pending = report["needs_review"].as_array().map_or(0, Vec::len);
    let blocked = report["blocked"].as_array().map_or(0, Vec::len);
    if report["policy"]["mode"] == "automatic"
        || pending + blocked > 0
        || report["applied"].as_bool().unwrap_or(false)
    {
        return format!("  Agent custody: mode {}; changes applied {}; needs review {}; blocked {}. Inspect: vivac agents reconcile. Review: vivac agents sync.\n",
            report["policy"]["mode"].as_str().unwrap_or("manual"), report["applied"], pending, blocked);
    }
    String::new()
}

/// What the prompt hook reads of the tree, loaded once per call and shared
/// by everything that answers from it: the folder's tree as the derived
/// index has it, looked at from this folder's lane. The index is read and
/// never rewritten, and the log is not read whole.
struct Loaded {
    located: crate::store::Located,
    lane: String,
    tree: crate::model::Tree,
}

/// The tree as agent custody needs to see it: the store opened strictly,
/// which never rebuilds a missing config and refuses a missing log. Custody
/// answers from this load; where it is `None`, custody reads for itself and
/// fails the way it always did.
fn load_strict(cwd: &std::path::Path) -> Option<Loaded> {
    let located = crate::store::locate(cwd).ok()??;
    let store = crate::store::Store::open_strict(located.root.clone()).ok()?;
    load_with(located, &store)
}

/// The same tree opened as the nudge and the norms always opened it, for
/// where the strict open refused.
fn load_plain(cwd: &std::path::Path) -> Option<Loaded> {
    let located = crate::store::locate(cwd).ok()??;
    let store = crate::store::Store::open(located.root.clone()).ok()?;
    load_with(located, &store)
}

/// [`load_strict`], and [`load_plain`] only where the strict open refused:
/// the one load a prompt answers from, read before anything is said.
fn load_once(cwd: &std::path::Path) -> (Option<Loaded>, Option<Loaded>) {
    let strict = load_strict(cwd);
    let plain = if strict.is_none() {
        load_plain(cwd)
    } else {
        None
    };
    (strict, plain)
}

/// Whether the lane the prompt answers for is finished (`d4462`): then it
/// says nothing at all, like every other hook of a finished lane.
fn finished(strict: &Option<Loaded>, plain: &Option<Loaded>) -> bool {
    strict.as_ref().or(plain.as_ref()).is_some_and(|l| {
        crate::ops::lane_finished_on(l.located.finished(), &l.tree, &l.lane).is_some()
    })
}

fn load_with(located: crate::store::Located, store: &crate::store::Store) -> Option<Loaded> {
    let lane = hook_lane(&located);
    let mut tree = crate::index::load(store, false).ok()?;
    tree.for_lane(&lane);
    Some(Loaded {
        located,
        lane,
        tree,
    })
}

/// [`prompt`]'s own decision, factored out so every early exit is a plain
/// `?` rather than a chain of nested matches: any `None` here is "nothing
/// to say", never a reason to report failure upward.
fn prompt_text_for(loaded: Option<&Loaded>, a: &Args) -> Option<String> {
    let Loaded {
        located,
        lane,
        tree,
    } = loaded?;
    let clock = tree.lanes.get(lane)?;
    let session_start = clock.last_session_start.as_deref()?;
    let last_capture = clock.last_capture.as_deref();

    let now = a
        .opt("now")
        .map(str::to_string)
        .unwrap_or_else(crate::clock::now_rfc3339);
    let now_secs = crate::clock::epoch_seconds(&now)?;
    let session_start_secs = crate::clock::epoch_seconds(session_start)?;

    let reference_secs = match last_capture.and_then(crate::clock::epoch_seconds) {
        Some(c_secs) if c_secs > session_start_secs => c_secs,
        _ => session_start_secs,
    };

    let session = HookInput::read(a).session;
    let key = state_key(&located.root, lane, &session);
    let path = cooldown_path(&key);
    let mut state = TurnState::read(&path);

    // A newer reference point than the one this state was last built
    // against: work already landed since, so the clock the agent's own
    // turns had been filling starts over at zero.
    if state.reference_secs != reference_secs {
        state.active_secs = 0;
        state.reference_secs = reference_secs;
    }

    let active_min = state.active_secs / 60;
    let speaks = active_min >= PROMPT_QUIET_MIN && cooled_down(state.last_nudge_secs, now_secs);

    // A turn opens here regardless of the decision above: the `Stop` hook
    // is what closes it, and this is always written -- `turn_start_secs`
    // changed even where nothing else did.
    state.turn_start_secs = now_secs;
    if speaks {
        state.last_nudge_secs = now_secs;
    }
    state.write(&path);

    speaks.then(|| prompt_text(active_min))
}
