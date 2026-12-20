//! Claude Code, the one harness `vivac setup` knows today.
//!
//! What is Claude Code's own: the two files it reads (`.claude/settings.json`
//! and `.mcp.json`), the skill it looks for under `.claude/skills/`, the
//! shape of a hook entry, and how a command line already there is told apart
//! from a foreign one. `t565` §9: this is the module `INTEGRATION.md` points
//! at for the level-one work of a new harness.
//!
//! `d723` piece B: this file no longer touches the tree at all -- planting,
//! joining and `--name` moved to `init` in piece A, and here that means
//! `run` never reaches `tree::plan` or `tree::plan_join` any more. What
//! stays is exactly the three pieces Claude Code itself reads, once
//! `super::resolve_for_setup` has already said this folder is either the
//! tree's own or one of its declared lanes. `tree_below_join_refusal` and
//! `join_with_and` stay here even so: `init`'s own `--join` still calls
//! them, and moving two functions nobody asked to move is not this piece's
//! job.

use super::json::{self, Value};
use super::opening_bundle;
use super::tree;
use crate::args::Args;
use crate::failure::Failure;
use crate::output::outln;
use crate::plan::{heading, render_items, PlanItem};
use crate::style::{self, Stream};
use std::path::{Path, PathBuf};

const SETTINGS_LABEL: &str = ".claude/settings.json";
const MCP_LABEL: &str = ".mcp.json";
const SKILL_LABEL: &str = ".claude/skills/vivac-migrate/SKILL.md";

const SESSION_START_COMMAND: &str = "vivac session start --hook";
const SESSION_FALLBACK_COMMAND: &str = "vivac session start --hook --context claude-fallback";
const SESSION_GUARD_COMMAND: &str = "vivac session guard --hook";
const SESSION_END_COMMAND: &str = "vivac session end --hook";
const SESSION_PROMPT_COMMAND: &str = "vivac session prompt --hook";
const SESSION_TOOL_COMMAND: &str = "vivac session tool --hook";
const SESSION_ENDED_COMMAND: &str = "vivac session ended --hook";
/// The tools of Claude Code that name the file they act on in a field, and
/// the two that run a shell command, which can read a file by any name.
/// `PowerShell` is what Claude Code on Windows registers when `Bash` is not there.
pub(super) const TOOL_MATCHER: &str = "Read|Write|Edit|MultiEdit|NotebookEdit|Bash|PowerShell|Grep";
/// The matcher values an earlier setup wrote for the same hook. An entry that holds
/// one of them is setup's own and is replaced.
pub(super) const PREVIOUS_TOOL_MATCHERS: [&str; 1] = ["Read|Write|Edit|MultiEdit|NotebookEdit"];

const FRONTMATTER: &str = include_str!("skill-frontmatter.md");
const BODY: &str = include_str!("skill-body.md");

pub fn run(cwd: &Path, a: &Args) -> Result<i32, Failure> {
    if a.has("undo") {
        return undo(cwd, a);
    }
    let roots = super::resolve_for_setup(cwd)?;
    // Still checked here, and still excluded from `--undo`: undoing
    // whatever an earlier setup wrote there is always safe, home folder or
    // global store included.
    if let Some(refusal) = super::refuse_home_or_global_store(&roots) {
        return Err(refusal);
    }
    apply(&roots, a)
}

// ---------------------------------------------------------------------------
// Shared: the vivac-command test, and reading the two JSON files.
// ---------------------------------------------------------------------------

/// Whether `word`'s first token, quotes and path stripped, is `vivac`:
/// `t565` §7.4.
pub(super) fn is_vivac_command(word: &str) -> bool {
    let word = word.replace('"', "");
    let base = word.rsplit(['/', '\\']).next().unwrap_or(word.as_str());
    let stem = if base.len() >= 4 && base[base.len() - 4..].eq_ignore_ascii_case(".exe") {
        &base[..base.len() - 4]
    } else {
        base
    };
    stem.eq_ignore_ascii_case("vivac")
}

/// `pub(super)`: `codex.rs` reads its own `.codex/hooks.json` through this
/// same struct and its fields, rather than a second reader for JSON it also
/// treats the way `d654` reserves for JSON alone (`t592` tranche 2, piece B).
pub(super) struct JsonFile {
    pub(super) exists: bool,
    pub(super) raw: String,
    pub(super) indent: String,
    pub(super) eol: &'static str,
    pub(super) trailing_newline: bool,
    /// `Some` once parsed as an object; `None` for a missing file (nothing to
    /// parse) or a conflict (unreadable, or not an object).
    pub(super) value: Option<Value>,
    /// Line and column of a parse failure, for the conflict message.
    pub(super) parse_error: Option<(usize, usize)>,
    pub(super) not_object: bool,
}

pub(super) fn read_json(path: &Path) -> JsonFile {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return JsonFile {
            exists: false,
            raw: String::new(),
            indent: "  ".to_string(),
            eol: "\n",
            trailing_newline: true,
            value: Some(Value::object(vec![])),
            parse_error: None,
            not_object: false,
        };
    };
    let indent = json::detect_indent(&raw);
    let eol = json::detect_eol(&raw);
    let trailing_newline = json::has_trailing_newline(&raw);
    match json::parse(&raw) {
        Ok(v) if v.is_object() => JsonFile {
            exists: true,
            raw,
            indent,
            eol,
            trailing_newline,
            value: Some(v),
            parse_error: None,
            not_object: false,
        },
        Ok(_) => JsonFile {
            exists: true,
            raw,
            indent,
            eol,
            trailing_newline,
            value: None,
            parse_error: None,
            not_object: true,
        },
        Err(e) => JsonFile {
            exists: true,
            raw,
            indent,
            eol,
            trailing_newline,
            value: None,
            parse_error: Some((e.line(), e.column())),
            not_object: false,
        },
    }
}

// ---------------------------------------------------------------------------
// Command hooks and opening module configuration.
// ---------------------------------------------------------------------------

/// `pub(super)`: `codex.rs` reads its own two hooks through this same type
/// (`t592` tranche 2, piece B).
pub(super) enum HookState {
    Missing,
    Exact,
    Different(String),
}

pub(super) fn is_session_command(command: &str, session_word: &str) -> bool {
    let mut words = command.split_whitespace();
    words.next().is_some_and(is_vivac_command)
        && words.next() == Some("session")
        && words.next() == Some(session_word)
}

/// Looks through `event`'s array, under the top-level `hooks` object
/// (`SessionStart` or `Stop` are never top-level keys of their own: Claude
/// Code nests every event under `hooks`), for a vivac command whose
/// arguments start with `session start` or `session end`.
///
/// `pub(super)`: Codex nests its own two events under the same top-level
/// `hooks` key, so `codex.rs` reads its own hooks.json through this same
/// function (`t592` tranche 2, piece B).
pub(super) fn hook_state(root: &Value, event: &str, session_word: &str, ours: &str) -> HookState {
    let Some(arr) = root
        .get("hooks")
        .and_then(|h| h.get(event))
        .and_then(Value::as_array)
    else {
        return HookState::Missing;
    };
    for entry in arr {
        let Some(hooks) = entry.get("hooks").and_then(Value::as_array) else {
            continue;
        };
        for h in hooks {
            let Some(cmd) = h.get("command").and_then(Value::as_str) else {
                continue;
            };
            if is_session_command(cmd, session_word) {
                return if cmd == ours {
                    HookState::Exact
                } else {
                    HookState::Different(cmd.to_string())
                };
            }
        }
    }
    HookState::Missing
}

/// Whether an entry of the `PreToolUse` hook carries one of `previous`, the
/// matcher values an earlier setup wrote.
fn is_previous_matcher(matcher: Option<&str>, previous: &[&str]) -> bool {
    matcher.is_some_and(|m| previous.contains(&m))
}

/// What `PreToolUse` says about setup's own tool hook, `Missing` when the
/// entry is one an earlier setup wrote with a narrower matcher: setup puts
/// the current one in its place.
pub(super) fn tool_hook_state(root: &Value, ours: &str, previous: &[&str]) -> HookState {
    let previous_entry = root
        .get("hooks")
        .and_then(|h| h.get("PreToolUse"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|entry| {
            is_previous_matcher(entry.get("matcher").and_then(Value::as_str), previous)
                && entry
                    .get("hooks")
                    .and_then(Value::as_array)
                    .is_some_and(|hs| {
                        hs.len() == 1 && hs[0].get("command").and_then(Value::as_str) == Some(ours)
                    })
        });
    match hook_state(root, "PreToolUse", "tool", ours) {
        HookState::Exact if previous_entry => HookState::Missing,
        state => state,
    }
}

/// Takes off the tool hook entries of setup that hold an earlier matcher.
pub(super) fn remove_previous_tool_hook(root: &mut Value, ours: &str, previous: &[&str]) -> bool {
    remove_hook_where(root, "PreToolUse", ours, |matcher| {
        is_previous_matcher(matcher, previous)
    })
}

fn our_hook_entry(command: &str) -> Value {
    Value::object(vec![(
        "hooks",
        Value::Array(vec![Value::object(vec![
            ("type", Value::str("command")),
            ("command", Value::str(command)),
        ])]),
    )])
}

fn managed_hook_state(
    root: &Value,
    event: &str,
    word: &str,
    exact: &str,
) -> Result<HookState, Failure> {
    let mut found = false;
    for handler in root
        .get("hooks")
        .and_then(|hooks| hooks.get(event))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|group| {
            group
                .get("hooks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
    {
        if let Some(command) = handler.get("command").and_then(Value::as_str) {
            if is_session_command(command, word) {
                if command != exact
                    || handler.get("type").and_then(Value::as_str) != Some("command")
                {
                    return Err(Failure::Model("Conflicting Claude Code opening or guard command. Review the existing hooks before setup.\n\n  Nothing written.".into()));
                }
                found = true;
            }
        }
    }
    Ok(if found {
        HookState::Exact
    } else {
        HookState::Missing
    })
}

/// What the vivac `session start` hooks under one start event are: the
/// legacy command (only `SessionStart` ever carried it) and the opening
/// fallback. Any other `vivac session start ...` is custom and refuses the
/// run, so nothing is rewritten around a command a person has to review.
struct StartHandlers {
    legacy: bool,
    fallback: bool,
}

fn managed_start_handlers(
    root: &Value,
    event: &str,
    legacy_allowed: bool,
) -> Result<StartHandlers, Failure> {
    let mut found = StartHandlers {
        legacy: false,
        fallback: false,
    };
    for handler in root
        .get("hooks")
        .and_then(|hooks| hooks.get(event))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|group| {
            group
                .get("hooks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
    {
        let Some(command) = handler.get("command").and_then(Value::as_str) else {
            continue;
        };
        if !is_session_command(command, "start") {
            continue;
        }
        let command_type = handler.get("type").and_then(Value::as_str) == Some("command");
        if command_type && command == SESSION_FALLBACK_COMMAND {
            found.fallback = true;
        } else if command_type && legacy_allowed && command == SESSION_START_COMMAND {
            found.legacy = true;
        } else {
            return Err(Failure::Model("Conflicting Claude Code opening or guard command. Review the existing hooks before setup.\n\n  Nothing written.".into()));
        }
    }
    Ok(found)
}

fn remove_managed_hook(root: &mut Value, event: &str, command: &str) -> bool {
    let Some(mut hooks) = root.get("hooks").cloned() else {
        return false;
    };
    let Some(groups) = hooks.get(event).and_then(Value::as_array) else {
        return false;
    };
    let mut removed = false;
    let mut kept = Vec::new();
    for group in groups {
        let mut group = group.clone();
        if let Some(handlers) = group.get("hooks").and_then(Value::as_array) {
            let remaining: Vec<_> = handlers
                .iter()
                .filter(|handler| {
                    let own = handler.get("type").and_then(Value::as_str) == Some("command")
                        && handler.get("command").and_then(Value::as_str) == Some(command);
                    removed |= own;
                    !own
                })
                .cloned()
                .collect();
            if remaining.is_empty() && remaining.len() != handlers.len() {
                continue;
            }
            group.set("hooks", Value::Array(remaining));
        }
        kept.push(group);
    }
    if !removed {
        return false;
    }
    if kept.is_empty() {
        hooks
            .as_object_mut()
            .unwrap()
            .retain(|(key, _)| key != event);
    } else {
        hooks.set(event, Value::Array(kept));
    }
    if hooks.as_object().is_some_and(|fields| fields.is_empty()) {
        root.as_object_mut()
            .unwrap()
            .retain(|(key, _)| key != "hooks");
    } else {
        root.set("hooks", hooks);
    }
    true
}

/// What the hooks in a settings file already say about the commands setup
/// owns, read once so project and user setup judge them the same way.
pub(super) struct HookNeeds {
    pub(super) guard_state: HookState,
    pub(super) stop_state: HookState,
    pub(super) prompt_state: HookState,
    pub(super) tool_state: HookState,
    pub(super) ended_state: HookState,
    /// The legacy `SessionStart` command an earlier setup wrote.
    pub(super) legacy: bool,
    pub(super) session_fallback_missing: bool,
    pub(super) subagent_fallback_missing: bool,
}

impl HookNeeds {
    /// Refuses a custom opening or guard command rather than rewriting
    /// around it.
    pub(super) fn read(root: &Value) -> Result<HookNeeds, Failure> {
        let session_start_handlers = managed_start_handlers(root, "SessionStart", true)?;
        let subagent_start_handlers = managed_start_handlers(root, "SubagentStart", false)?;
        let guard_state =
            managed_hook_state(root, "UserPromptSubmit", "guard", SESSION_GUARD_COMMAND)?;
        Ok(HookNeeds {
            guard_state,
            stop_state: hook_state(root, "Stop", "end", SESSION_END_COMMAND),
            prompt_state: hook_state(root, "UserPromptSubmit", "prompt", SESSION_PROMPT_COMMAND),
            tool_state: tool_hook_state(root, SESSION_TOOL_COMMAND, &PREVIOUS_TOOL_MATCHERS),
            ended_state: hook_state(root, "SessionEnd", "ended", SESSION_ENDED_COMMAND),
            legacy: session_start_handlers.legacy,
            session_fallback_missing: !session_start_handlers.fallback,
            subagent_fallback_missing: !subagent_start_handlers.fallback,
        })
    }

    pub(super) fn guard_missing(&self) -> bool {
        matches!(self.guard_state, HookState::Missing)
    }

    pub(super) fn stop_missing(&self) -> bool {
        matches!(self.stop_state, HookState::Missing)
    }

    pub(super) fn prompt_missing(&self) -> bool {
        matches!(self.prompt_state, HookState::Missing)
    }

    pub(super) fn tool_missing(&self) -> bool {
        matches!(self.tool_state, HookState::Missing)
    }

    pub(super) fn ended_missing(&self) -> bool {
        matches!(self.ended_state, HookState::Missing)
    }

    pub(super) fn any_to_write(&self) -> bool {
        self.guard_missing()
            || self.stop_missing()
            || self.prompt_missing()
            || self.tool_missing()
            || self.ended_missing()
            || self.legacy
            || self.session_fallback_missing
            || self.subagent_fallback_missing
    }

    pub(super) fn additions(&self) -> HookAdditions {
        HookAdditions {
            guard: self.guard_missing(),
            stop: self.stop_missing(),
            prompt: self.prompt_missing(),
            tool: self.tool_missing(),
            ended: self.ended_missing(),
            session_fallback: self.session_fallback_missing,
            subagent_fallback: self.subagent_fallback_missing,
        }
    }
}

/// Which of the hook entries setup owns a run adds.
pub(super) struct HookAdditions {
    guard: bool,
    stop: bool,
    prompt: bool,
    tool: bool,
    ended: bool,
    session_fallback: bool,
    subagent_fallback: bool,
}

/// Drops the legacy `SessionStart` command, then appends what is missing,
/// in the order every setup has written it.
pub(super) fn add_missing_hooks(root: &mut Value, add: &HookAdditions) {
    remove_managed_hook(root, "SessionStart", SESSION_START_COMMAND);
    if add.guard {
        append_hook(root, "UserPromptSubmit", SESSION_GUARD_COMMAND, None);
    }
    if add.stop {
        append_hook(root, "Stop", SESSION_END_COMMAND, None);
    }
    if add.prompt {
        append_hook(root, "UserPromptSubmit", SESSION_PROMPT_COMMAND, None);
    }
    if add.tool {
        remove_previous_tool_hook(root, SESSION_TOOL_COMMAND, &PREVIOUS_TOOL_MATCHERS);
        append_hook(root, "PreToolUse", SESSION_TOOL_COMMAND, Some(TOOL_MATCHER));
    }
    if add.session_fallback {
        append_hook(root, "SessionStart", SESSION_FALLBACK_COMMAND, None);
    }
    if add.subagent_fallback {
        append_hook(root, "SubagentStart", SESSION_FALLBACK_COMMAND, None);
    }
    if add.ended {
        append_hook(root, "SessionEnd", SESSION_ENDED_COMMAND, None);
    }
}

/// What taking setup's hooks off a settings value removed.
#[derive(Default)]
pub(super) struct HooksTaken {
    pub(super) session_start: bool,
    pub(super) subagent_start: bool,
    pub(super) guard: bool,
    pub(super) stop: bool,
    pub(super) prompt: bool,
    pub(super) tool: bool,
    pub(super) ended: bool,
}

impl HooksTaken {
    pub(super) fn any(&self) -> bool {
        self.session_start
            || self.subagent_start
            || self.guard
            || self.stop
            || self.prompt
            || self.tool
            || self.ended
    }
}

/// Removes exactly the commands setup writes and reports which were there.
pub(super) fn take_off_hooks(root: &mut Value) -> HooksTaken {
    let session_start = remove_managed_hook(root, "SessionStart", SESSION_START_COMMAND)
        | remove_managed_hook(root, "SessionStart", SESSION_FALLBACK_COMMAND);
    HooksTaken {
        session_start,
        subagent_start: remove_managed_hook(root, "SubagentStart", SESSION_FALLBACK_COMMAND),
        guard: remove_managed_hook(root, "UserPromptSubmit", SESSION_GUARD_COMMAND),
        stop: remove_hook(root, "Stop", SESSION_END_COMMAND),
        prompt: remove_hook(root, "UserPromptSubmit", SESSION_PROMPT_COMMAND),
        tool: remove_hook(root, "PreToolUse", SESSION_TOOL_COMMAND),
        ended: remove_hook(root, "SessionEnd", SESSION_ENDED_COMMAND),
    }
}

/// `root` without the legacy `SessionStart` command an earlier setup wrote:
/// what a written settings file must still contain.
pub(super) fn without_legacy_opening(root: &Value) -> Value {
    let mut before = root.clone();
    remove_managed_hook(&mut before, "SessionStart", SESSION_START_COMMAND);
    remove_previous_tool_hook(&mut before, SESSION_TOOL_COMMAND, &PREVIOUS_TOOL_MATCHERS);
    before
}

/// Whether `root` already holds every hook setup writes, exactly.
pub(super) fn hooks_complete(root: &Value) -> bool {
    HookNeeds::read(root).is_ok_and(|needs| {
        matches!(needs.guard_state, HookState::Exact)
            && matches!(needs.stop_state, HookState::Exact)
            && matches!(needs.prompt_state, HookState::Exact)
            && matches!(needs.tool_state, HookState::Exact)
            && matches!(needs.ended_state, HookState::Exact)
            && !needs.legacy
            && !needs.session_fallback_missing
            && !needs.subagent_fallback_missing
    })
}

pub(super) fn bundle_items(plan: &opening_bundle::Plan, here: &Path) -> Vec<PlanItem> {
    plan.writes
        .iter()
        .map(|write| {
            let verb = match &write.action {
                super::Action::Delete => "remove",
                super::Action::Write(_) if write.original.is_some() => "replace",
                super::Action::Write(_) => "create",
            };
            PlanItem::new(
                verb,
                write
                    .path
                    .strip_prefix(here)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
                "the owned opening bundle",
            )
        })
        .collect()
}

pub(super) fn print_bundle_cleanup(applied: &opening_bundle::ApplyResult) {
    for path in &applied.cleanup_failures {
        outln!(
            "Warning: an empty opening bundle directory could not be removed: {}",
            path.display()
        );
    }
}

/// The same entry `our_hook_entry` builds, with the matcher Codex's own
/// `SessionStart` filters its sources by. Claude Code's `SessionStart`
/// takes no matcher, so this is Codex's alone rather than a parameter on
/// the shared one.
fn our_hook_entry_with_matcher(command: &str, matcher: &str) -> Value {
    Value::object(vec![
        ("matcher", Value::str(matcher)),
        (
            "hooks",
            Value::Array(vec![Value::object(vec![
                ("type", Value::str("command")),
                ("command", Value::str(command)),
            ])]),
        ),
    ])
}

/// Gets `root[key]` as an object, creating it first if it is missing.
fn get_or_insert_object<'a>(root: &'a mut Value, key: &str) -> &'a mut Value {
    if root.get(key).map(Value::is_object) != Some(true) {
        root.set(key, Value::object(vec![]));
    }
    root.as_object_mut()
        .unwrap()
        .iter_mut()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
        .unwrap()
}

/// `matcher`: `None` for Claude Code's own hooks, which take no matcher at
/// all. Codex's `SessionStart` passes `Some` and its `Stop` passes `None`
/// too, because Codex ignores a matcher on that event (`t592` tranche 2,
/// piece B) -- the one place the two harnesses' hook shapes differ.
///
/// `pub(super)`: `codex.rs` appends its own two hooks through this same
/// function.
pub(super) fn append_hook(root: &mut Value, event: &str, command: &str, matcher: Option<&str>) {
    let hooks = get_or_insert_object(root, "hooks");
    if hooks.get(event).map(Value::as_array).is_none() {
        hooks.set(event, Value::Array(vec![]));
    }
    let arr = hooks
        .as_object_mut()
        .unwrap()
        .iter_mut()
        .find(|(k, _)| k == event)
        .map(|(_, v)| v)
        .unwrap()
        .as_array_mut()
        .unwrap();
    let entry = match matcher {
        Some(m) => our_hook_entry_with_matcher(command, m),
        None => our_hook_entry(command),
    };
    arr.push(entry);
}

/// Removes every array entry whose sole hook is exactly `command`, then
/// drops the event key if its array is now empty, and `hooks` itself if
/// that leaves it with nothing. `t565` §7.7.
///
/// `pub(super)`: `codex.rs` takes its own two hooks off through this same
/// function (`t592` tranche 2, piece C).
pub(super) fn remove_hook(root: &mut Value, event: &str, command: &str) -> bool {
    remove_hook_where(root, event, command, |_| true)
}

/// `remove_hook`, only for the entries whose `matcher` `matches` accepts.
fn remove_hook_where(
    root: &mut Value,
    event: &str,
    command: &str,
    matches: impl Fn(Option<&str>) -> bool,
) -> bool {
    let mut removed = false;
    let Some(hooks) = root.get("hooks").cloned() else {
        return false;
    };
    let Some(arr) = hooks.get(event).and_then(Value::as_array) else {
        return false;
    };
    let kept: Vec<Value> = arr
        .iter()
        .filter(|entry| {
            let is_ours = entry
                .get("hooks")
                .and_then(Value::as_array)
                .map(|hs| {
                    hs.len() == 1 && hs[0].get("command").and_then(Value::as_str) == Some(command)
                })
                .unwrap_or(false)
                && matches(entry.get("matcher").and_then(Value::as_str));
            if is_ours {
                removed = true;
            }
            !is_ours
        })
        .cloned()
        .collect();

    let mut new_hooks = hooks;
    if kept.is_empty() {
        if let Some(obj) = new_hooks.as_object_mut() {
            obj.retain(|(k, _)| k.as_str() != event);
        }
    } else {
        new_hooks.set(event, Value::Array(kept));
    }
    if new_hooks.as_object().is_some_and(|o| o.is_empty()) {
        if let Some(obj) = root.as_object_mut() {
            obj.retain(|(k, _)| k.as_str() != "hooks");
        }
    } else {
        root.set("hooks", new_hooks);
    }
    removed
}

// ---------------------------------------------------------------------------
// The MCP server entry.
// ---------------------------------------------------------------------------

pub(super) enum McpState {
    Missing,
    Ours,
    OtherName(String),
    NameTaken(String),
}

pub(super) fn describe_command(v: &Value) -> String {
    let cmd = v.get("command").and_then(Value::as_str).unwrap_or("");
    let args: Vec<String> = v
        .get("args")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if args.is_empty() {
        cmd.to_string()
    } else {
        format!("{cmd} {}", args.join(" "))
    }
}

fn is_our_mcp_entry(v: &Value) -> bool {
    let is_vivac = v
        .get("command")
        .and_then(Value::as_str)
        .is_some_and(is_vivac_command);
    let args_ok = v
        .get("args")
        .and_then(Value::as_array)
        .is_some_and(|a| a.len() == 1 && a[0].as_str() == Some("mcp"));
    is_vivac && args_ok
}

pub(super) fn mcp_state(root: &Value) -> McpState {
    let Some(servers) = root.get("mcpServers").and_then(Value::as_object) else {
        return McpState::Missing;
    };
    if let Some((_, v)) = servers.iter().find(|(k, _)| k == "vivac") {
        return if is_our_mcp_entry(v) {
            McpState::Ours
        } else {
            McpState::NameTaken(describe_command(v))
        };
    }
    for (name, v) in servers {
        if is_our_mcp_entry(v) {
            return McpState::OtherName(name.clone());
        }
    }
    McpState::Missing
}

fn our_mcp_entry() -> Value {
    Value::object(vec![
        ("type", Value::str("stdio")),
        ("command", Value::str("vivac")),
        ("args", Value::Array(vec![Value::str("mcp")])),
    ])
}

/// `root` with `mcpServers.vivac` removed, and `mcpServers` itself dropped
/// once that leaves it empty -- the same "an empty container does not
/// linger" rule `remove_hook` applies to `hooks`.
fn without_our_mcp_server(root: &Value) -> Value {
    let mut root = root.clone();
    let Some(mut servers) = root.get("mcpServers").cloned() else {
        return root;
    };
    if let Some(obj) = servers.as_object_mut() {
        obj.retain(|(k, _)| k != "vivac");
    }
    if servers.as_object().is_some_and(|o| o.is_empty()) {
        if let Some(obj) = root.as_object_mut() {
            obj.retain(|(k, _)| k.as_str() != "mcpServers");
        }
    } else {
        root.set("mcpServers", servers);
    }
    root
}

// ---------------------------------------------------------------------------
// The skill file.
// ---------------------------------------------------------------------------

/// `pub(super)`: `codex.rs` reads its own skill's state through this same
/// type (`t592` tranche 2, piece B).
pub(super) enum SkillState {
    Missing,
    Same,
    Replaceable,
    Conflict,
}

/// The marker names no harness, and used to name `claude-code` (`f714`):
/// this file is the same one byte for byte wherever setup writes it
/// (`d653`), so a project set up with Codex was handed a line proposing a
/// command for the other harness. What `extract_marker` reads back is the
/// prefix up to the fingerprint, which has not moved, so a file an earlier
/// vivac wrote still reads as its own and `--undo` still takes it away.
fn marker_line(fingerprint: u64) -> String {
    format!(
        "<!-- written by vivac setup; fingerprint {fingerprint:016x}; setup removes \
         it with --undo while the text is unchanged -->\n"
    )
}

fn skill_content_without_marker() -> String {
    format!("{FRONTMATTER}{BODY}")
}

fn skill_fingerprint() -> u64 {
    super::fnv1a64(skill_content_without_marker().as_bytes())
}

/// `pub(super)`: `codex.rs` writes this same file at its own path, byte for
/// byte, rather than keeping a second copy of the skill (`d653`).
pub(super) fn skill_text() -> String {
    format!("{FRONTMATTER}{}{BODY}", marker_line(skill_fingerprint()))
}

/// Splits `text` into its frontmatter, the marker's claimed fingerprint (as
/// the hex it was written with) and the content the fingerprint should have
/// been taken over -- `text` with the marker line and its newline removed.
/// `None` when there is no frontmatter or no line right after it: `t565`
/// §7.4's "any other case" for a skill with no marker at all.
pub(super) fn extract_marker(text: &str) -> Option<(String, String)> {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.first() != Some(&"---") {
        return None;
    }
    let close = lines.iter().skip(1).position(|&l| l == "---")? + 1;
    let marker_idx = close + 1;
    let marker = *lines.get(marker_idx)?;
    let fp = marker
        .strip_prefix("<!-- written by vivac setup; fingerprint ")?
        .split(';')
        .next()?
        .trim()
        .to_string();
    let mut without = lines;
    without.remove(marker_idx);
    Some((fp, without.join("\n")))
}

/// `pub(super)`: `codex.rs` calls this for its own skill file, since
/// `skill_text()` is `claude_code::skill_text()` itself rather than a
/// second copy (`d653`, `t592` tranche 2 piece B).
pub(super) fn skill_state(existing: &str) -> SkillState {
    if existing == skill_text() {
        return SkillState::Same;
    }
    match extract_marker(existing) {
        Some((fp_hex, content)) => {
            let claimed = u64::from_str_radix(&fp_hex, 16).ok();
            let actual = super::fnv1a64(content.as_bytes());
            if claimed == Some(actual) {
                SkillState::Replaceable
            } else {
                SkillState::Conflict
            }
        }
        None => SkillState::Conflict,
    }
}

/// Whether an existing skill's fingerprint is intact, regardless of whether
/// its text still matches what this version would write today. `--undo`
/// only ever removes a file it (or an earlier vivac) actually wrote.
///
/// `pub(super)`: `codex.rs` checks its own skill's fingerprint through this
/// same function before `--undo` takes it (`t592` tranche 2, piece C).
pub(super) fn skill_fingerprint_intact(existing: &str) -> bool {
    matches!(
        skill_state(existing),
        SkillState::Same | SkillState::Replaceable
    )
}

// ---------------------------------------------------------------------------
// Paths.
// ---------------------------------------------------------------------------

struct Paths {
    settings: PathBuf,
    mcp: PathBuf,
    skill: PathBuf,
}

fn paths(root: &Path) -> Paths {
    Paths {
        settings: root.join(".claude").join("settings.json"),
        mcp: root.join(".mcp.json"),
        skill: root
            .join(".claude")
            .join("skills")
            .join("vivac-migrate")
            .join("SKILL.md"),
    }
}

fn read_migration_skill(here: &Path) -> Result<Option<String>, Failure> {
    read_migration_skill_at(here, SKILL_LABEL)
}

/// `pub(super)`: user-level setup reads the same skill from Claude Code's
/// own configuration folder, under another label.
pub(super) fn read_migration_skill_at(here: &Path, label: &str) -> Result<Option<String>, Failure> {
    let conflict = || {
        Failure::Model(format!(
            "  {label} cannot be read safely: a path component is linked, has the wrong type, or is unreadable.\n\n  Nothing written."
        ))
    };
    let mut path = here.to_path_buf();
    let parts: Vec<_> = Path::new(label).components().collect();
    for (index, part) in parts.iter().enumerate() {
        path.push(part.as_os_str());
        match std::fs::symlink_metadata(&path) {
            Ok(metadata)
                if metadata.file_type().is_symlink()
                    || (index + 1 < parts.len() && !metadata.is_dir())
                    || (index + 1 == parts.len() && !metadata.is_file()) =>
            {
                return Err(conflict());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(conflict()),
        }
    }
    match std::fs::read_to_string(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(conflict()),
    }
}

// ---------------------------------------------------------------------------
// Recognizing an existing product, before planting a second map of it:
// `t594` §4.5, case 3 -- reached only when there is no tree above `here`
// at all. `trees_below`, `tree_below_refusal`, `refuse_second_map` and
// `second_map_hint` moved to `tree.rs` (`t592` tranche 2, `d710`), and
// `tree_above_refusal` moved with `--join`'s own preamble (piece G,
// `f714`). What stays here is only the `--join` case:
// `tree_below_join_refusal`, `pub(super)` since `codex.rs` calls it too now.
// ---------------------------------------------------------------------------

/// `d626`: the same disk state `tree::tree_below_refusal` names for a plant,
/// met by `--join` instead. The remedy is not the same door -- nothing
/// here was about to be planted, so "move that tree up, then run setup
/// again" would have pointed at a choice nobody was making, and naming
/// the folder to run `relocate` from, rather than a destination for it,
/// is what actually matches how `relocate` works: it runs from inside
/// the tree it moves, not from above it. `spec` is printed back exactly
/// as typed and quoted, the same as every other refusal in this module
/// names something -- it is the choice being made, not a tree this call
/// went looking for and resolved.
///
/// Every tree found is named, following `tree::tree_below_refusal`'s own
/// shape for the same disk state: whoever fixes the first and hits this
/// refusal again would only be learning the same thing twice.
///
/// A route is withheld whole when any segment of it trips the redaction
/// guard (`guarded_relative`, `d600`) -- the guard covers the folder
/// name it was built to cover, and a route this refusal prints can be
/// several of those deep. With a mix of withheld and shown routes, only
/// the shown ones are listed, and how many are missing is never said:
/// the count is also something the guard would be handing over.
pub(super) fn tree_below_join_refusal(here: &Path, below: &[PathBuf], spec: &str) -> Failure {
    let routes: Vec<Option<String>> = below.iter().map(|p| guarded_relative(here, p)).collect();
    let shown: Vec<&str> = routes.iter().filter_map(|r| r.as_deref()).collect();

    if let [only] = routes.as_slice() {
        return match only {
            Some(rel) => Failure::Model(format!(
                "  There is another product's tree below this folder:\n    \
                 {rel}\n\n  \
                 This folder cannot be a lane of \"{spec}\" while that tree is there: one\n  \
                 folder answers for one product, and a lane that contains another\n  \
                 product's tree would answer for two.\n\n  \
                 If the tree below is part of \"{spec}\", move it up. From inside {rel}:\n      \
                 vivac relocate ..\n  \
                 If it is a different product, join from a folder that does not contain it."
            )),
            None => Failure::Model(format!(
                "  There is another product's tree below this folder, under a name this tool\n  \
                 will not write down.\n\n  \
                 This folder cannot be a lane of \"{spec}\" while that tree is there: one\n  \
                 folder answers for one product, and a lane that contains another\n  \
                 product's tree would answer for two.\n\n  \
                 Join from a folder that does not contain it, or move that tree up from\n  \
                 inside it:   vivac relocate .."
            )),
        };
    }

    if shown.is_empty() {
        return Failure::Model(format!(
            "  There are other products' trees below this folder, under names this tool\n  \
             will not write down.\n\n  \
             This folder cannot be a lane of \"{spec}\" while any of them is there: one\n  \
             folder answers for one product, and a lane that contains another\n  \
             product's tree would answer for two.\n\n  \
             Join from a folder that does not contain them, or move them up from\n  \
             inside each one:   vivac relocate .."
        ));
    }

    let listed: String = shown.iter().map(|r| format!("    {r}\n")).collect();
    Failure::Model(format!(
        "  There are other products' trees below this folder:\n\
         {listed}\n  \
         This folder cannot be a lane of \"{spec}\" while any of them is there: one\n  \
         folder answers for one product, and a lane that contains another\n  \
         product's tree would answer for two.\n\n  \
         Any of them that belongs to \"{spec}\" can move up, from inside it:\n      \
         vivac relocate ..\n  \
         For the rest, join from a folder that does not contain them."
    ))
}

/// `path`'s own route down from `base`, forward slashes on every
/// platform, the same convention `event::Repo::relative` already prints
/// a repository under -- or `None` when any segment of that route trips
/// the redaction guard: `guarded_folder_name` only ever checked the last
/// one, and a route `tree_below_join_refusal` prints can run several
/// folders deep, any of which might be the one that should not travel
/// (`d600`).
fn guarded_relative(base: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(base).unwrap_or(path);
    let mut parts = Vec::new();
    for c in rel.components() {
        let part = c.as_os_str().to_string_lossy().into_owned();
        match crate::redact::check_field("folder name", &part) {
            Some(_) => return None,
            None => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

// ---------------------------------------------------------------------------
// Applying: plan, ask, write. `d723` piece B: no plan of the tree side
// joins this one any more -- `run` has already confirmed, through
// `super::resolve_for_setup`, that this folder is either the tree's own or
// one of its declared lanes, so there is nothing left here to plant,
// declare or lock.
// ---------------------------------------------------------------------------

/// Everything one `setup claude-code` run reads before it decides anything:
/// the three files, the opening bundle and the two shared skills, and the
/// state of each. Reading writes nothing, so `--refresh` asks it too.
struct Inspection {
    bundle: opening_bundle::Plan,
    paths: Paths,
    skill_raw: Option<String>,
    settings: JsonFile,
    mcp: JsonFile,
    agents_skill: super::agents_skill::Skill,
    artifacts_skill: super::agents_skill::Skill,
    mcp_root: Value,
    mcp_server_state: McpState,
    skill_file_state: SkillState,
    settings_root: Value,
    needs: HookNeeds,
}

impl Inspection {
    fn mcp_missing(&self) -> bool {
        matches!(self.mcp_server_state, McpState::Missing)
    }

    fn skill_missing_or_replaceable(&self) -> bool {
        matches!(
            self.skill_file_state,
            SkillState::Missing | SkillState::Replaceable
        )
    }

    fn nothing_to_write(&self) -> bool {
        !self.needs.any_to_write()
            && !self.mcp_missing()
            && !self.skill_missing_or_replaceable()
            && !self.agents_skill.needs_write()
            && !self.artifacts_skill.needs_write()
            && self.bundle.outcome == opening_bundle::Outcome::Current
    }
}

/// Refuses with every conflict at once, before anything is decided.
fn inspect(here: &Path) -> Result<Inspection, Failure> {
    let bundle =
        opening_bundle::plan_update(here, &opening_bundle::CATALOG, &opening_bundle::CURRENT)?;
    let paths = paths(here);
    let skill_raw = read_migration_skill(here)?;
    let settings = read_json(&paths.settings);
    let mcp = read_json(&paths.mcp);
    let agents_skill = super::agents_skill::Skill::read(here, super::agents_skill::CLAUDE_LABEL);
    let artifacts_skill = super::artifacts_skill::read(here, super::artifacts_skill::CLAUDE_LABEL);

    let mut conflicts: Vec<String> = Vec::new();
    if let Some(conflict) = agents_skill.conflict() {
        conflicts.push(conflict);
    }
    if let Some(conflict) = artifacts_skill.conflict() {
        conflicts.push(conflict);
    }
    if let Some((line, col)) = settings.parse_error {
        conflicts.push(unreadable_conflict(SETTINGS_LABEL, line, col));
    } else if settings.not_object {
        conflicts.push(not_object_conflict(SETTINGS_LABEL));
    }
    if let Some((line, col)) = mcp.parse_error {
        conflicts.push(unreadable_conflict(MCP_LABEL, line, col));
    } else if mcp.not_object {
        conflicts.push(not_object_conflict(MCP_LABEL));
    }

    let mcp_root = mcp.value.clone().unwrap_or_else(|| Value::object(vec![]));
    let mcp_server_state = if mcp.parse_error.is_none() && !mcp.not_object {
        mcp_state(&mcp_root)
    } else {
        McpState::Missing
    };
    if let McpState::NameTaken(cmd) = &mcp_server_state {
        conflicts.push(mcp_name_conflict(cmd));
    }

    let skill_file_state = match &skill_raw {
        None => SkillState::Missing,
        Some(text) => skill_state(text),
    };
    if matches!(skill_file_state, SkillState::Conflict) {
        conflicts.push(skill_conflict());
    }

    if !conflicts.is_empty() {
        let mut msg = conflicts.join("\n\n");
        msg.push_str("\n\n  Nothing written.");
        return Err(Failure::Model(msg));
    }

    let settings_root = settings.value.clone().unwrap();
    let needs = HookNeeds::read(&settings_root)?;
    Ok(Inspection {
        bundle,
        paths,
        skill_raw,
        settings,
        mcp,
        agents_skill,
        artifacts_skill,
        mcp_root,
        mcp_server_state,
        skill_file_state,
        settings_root,
        needs,
    })
}

/// What a `setup claude-code` run would do in `here`, written nowhere.
pub(super) fn pending(here: &Path) -> Result<super::Pending, Failure> {
    super::pending_of(inspect(here), Inspection::nothing_to_write)
}

fn apply(roots: &super::Roots, a: &Args) -> Result<i32, Failure> {
    let here = &roots.here;
    let inspection = inspect(here)?;
    let nothing_to_write = inspection.nothing_to_write();
    let mcp_missing = inspection.mcp_missing();
    let skill_missing_or_replaceable = inspection.skill_missing_or_replaceable();
    let Inspection {
        bundle,
        paths,
        skill_raw,
        settings,
        mcp,
        agents_skill,
        artifacts_skill,
        mcp_root,
        mcp_server_state,
        skill_file_state,
        settings_root,
        needs,
    } = inspection;
    let guard_missing = needs.guard_missing();
    let stop_missing = needs.stop_missing();
    let prompt_missing = needs.prompt_missing();
    let tool_missing = needs.tool_missing();
    let ended_missing = needs.ended_missing();
    let HookNeeds {
        guard_state: guard_hook_state,
        stop_state: stop_hook_state,
        prompt_state: prompt_hook_state,
        tool_state: tool_hook_state,
        ended_state: ended_hook_state,
        legacy: legacy_present,
        session_fallback_missing,
        subagent_fallback_missing,
    } = needs;

    let mut plan_block = heading(Stream::Out, "vivac setup claude-code", here);
    if let Some(warning) = git_root_warning(here) {
        plan_block.push_str(&warning);
        plan_block.push_str("\n\n");
    }
    plan_block.push_str(&render_items(
        Stream::Out,
        &plan_items(
            settings.exists,
            mcp.exists,
            &guard_hook_state,
            &stop_hook_state,
            &prompt_hook_state,
            &tool_hook_state,
            &ended_hook_state,
            guard_missing,
            stop_missing,
            prompt_missing,
            tool_missing,
            ended_missing,
            session_fallback_missing,
            subagent_fallback_missing,
            &mcp_server_state,
            &skill_file_state,
            &agents_skill,
            &artifacts_skill,
        ),
    ));

    plan_block.push_str(&render_items(Stream::Out, &bundle_items(&bundle, here)));
    if legacy_present {
        plan_block
            .push_str("\nRemove the legacy SessionStart command while preserving foreign hooks.\n");
    }

    // Checked before `nothing_to_write`, not after: that branch notes the
    // registry (`note_registry`), and `--dry-run` promises to write
    // nothing anywhere, the machine's registry included (`t594`).
    // An already-set-up project asking for `--dry-run` used
    // to reach the other branch first and note it anyway.
    if a.has("dry-run") {
        outln!(
            "{}",
            close_with(
                &format!("{plan_block}\n{CLAUDE_TRAILING_PARAGRAPH}"),
                DRY_RUN_LINE
            )
        );
        return Ok(0);
    }

    if nothing_to_write {
        // A real run, never `--dry-run`, thanks to the check above: noting
        // the registry is bookkeeping every ordinary command already does
        // on a pure read, not a write this promise is about (`d723` piece
        // B: `setup` never writes to the tree itself any more, so this is
        // all `note_registry` is left doing).
        tree::note_registry(roots);
        outln!(
            "{}",
            close_with(
                &plan_block,
                "Nothing to write: this project is already set up."
            )
        );
        print!(
            "{}",
            super::first_run_text(|| super::artifacts_skill::advice(super::Harness::ClaudeCode))
        );
        return Ok(0);
    }

    if !a.has("yes") && !super::stdin_is_terminal() {
        return Err(Failure::Model(super::no_terminal_text(
            super::Harness::ClaudeCode,
            a,
        )));
    }

    print_plan(&format!("{plan_block}\n{CLAUDE_TRAILING_PARAGRAPH}"));
    let proceed = a.has("yes") || super::ask("\nWrite it? [y/N] ");
    if !proceed {
        outln!("\nNothing written.");
        return Ok(0);
    }

    // Build every write, then commit them together (`t565` §7.3: "it
    // asks once for everything, and writes all of it or nothing"). `d723`
    // piece B: the tree's own `.gitignore` no longer joins this batch --
    // planting, the lane, the version lock and `.gitignore` are `init`'s
    // alone now, and this run never reaches any of them.
    let mut writes = Vec::new();
    if guard_missing
        || stop_missing
        || prompt_missing
        || tool_missing
        || ended_missing
        || legacy_present
        || session_fallback_missing
        || subagent_fallback_missing
    {
        let mut new_settings = settings_root.clone();
        add_missing_hooks(
            &mut new_settings,
            &HookAdditions {
                guard: guard_missing,
                stop: stop_missing,
                prompt: prompt_missing,
                tool: tool_missing,
                ended: ended_missing,
                session_fallback: session_fallback_missing,
                subagent_fallback: subagent_fallback_missing,
            },
        );
        let rendered = json::finalize(
            &json::render(&new_settings, &settings.indent),
            settings.eol,
            settings.trailing_newline,
        );
        let before = without_legacy_opening(&settings_root);
        writes.push(super::PlannedWrite {
            path: paths.settings.clone(),
            action: super::Action::Write(rendered),
            original: settings.exists.then(|| settings.raw.clone().into_bytes()),
            preserved: Some(Box::new(move |updated| json::extends(&before, updated))),
        });
    }

    if mcp_missing {
        let mut new_mcp = mcp_root.clone();
        let mut servers = new_mcp
            .get("mcpServers")
            .cloned()
            .unwrap_or_else(|| Value::object(vec![]));
        servers.set("vivac", our_mcp_entry());
        new_mcp.set("mcpServers", servers);
        let rendered = json::finalize(
            &json::render(&new_mcp, &mcp.indent),
            mcp.eol,
            mcp.trailing_newline,
        );
        let before = mcp_root.clone();
        writes.push(super::PlannedWrite {
            path: paths.mcp.clone(),
            action: super::Action::Write(rendered),
            original: mcp.exists.then(|| mcp.raw.clone().into_bytes()),
            preserved: Some(Box::new(move |updated| json::extends(&before, updated))),
        });
    }

    if skill_missing_or_replaceable {
        writes.push(super::PlannedWrite::write(
            paths.skill.clone(),
            skill_text(),
            skill_raw.clone().map(String::into_bytes),
        ));
    }

    agents_skill.write(&mut writes);
    artifacts_skill.write(&mut writes);
    let bundle_changed = bundle.outcome != opening_bundle::Outcome::Current;
    let applied = bundle.with_writes(writes)?.commit()?;
    print_bundle_cleanup(&applied);

    // `d723` piece B: this run never touched the tree, so what it wrote is
    // exactly the three pieces above -- `needs_lock`, `lane_declared` and
    // the rest of what `tree::commit` used to report are `init`'s to say
    // now, not `setup`'s.
    let written = Written {
        connection: guard_missing
            || stop_missing
            || prompt_missing
            || tool_missing
            || ended_missing
            || session_fallback_missing
            || subagent_fallback_missing
            || mcp_missing
            || legacy_present
            || bundle_changed,
        // `f638`, `d641`: every tree `setup` writes into already existed
        // before this run, so the one question left is whether this run
        // is the one adding the "vivac" server to it.
        // `t789`: since `init` plants on its own, every tree predates this
        // server, so "the tree was here first" no longer tells a hand
        // registration apart from a fresh plant. A hand registration is
        // something done to a tree in use, so a tree with no work in it
        // yet does not get the warning.
        hand_registered_risk: mcp_missing && tree_has_work(roots),
        skill: skill_missing_or_replaceable,
        undoable: guard_missing
            && stop_missing
            && prompt_missing
            && tool_missing
            && ended_missing
            && mcp_missing
            && matches!(skill_file_state, SkillState::Missing),
    };
    // Bookkeeping, not a write this promise is about (`note_registry`'s
    // own doc): the tree itself is untouched.
    tree::note_registry(roots);
    print!("\n{}", written_text(&written));
    // `f790`: the migrate advice moved off `init` and onto the first
    // successful `setup` of a lane that has not brought anything in yet.
    print!("{}", super::first_run_text(|| migrate_advice(roots)));
    print!(
        "{}",
        super::first_run_text(|| super::artifacts_skill::advice(super::Harness::ClaudeCode))
    );
    Ok(0)
}

/// `t579` §4's warning, reflowed to one line: only when `here` sits inside
/// a repository but is not its root, so nobody has to guess which folder
/// Claude Code was actually opened in.
pub(super) fn git_root_warning(here: &Path) -> Option<String> {
    if here.join(".git").exists() {
        return None;
    }
    let git_root = super::git_root_above(here)?;
    Some(format!(
        "This folder is inside the repository at {git_root}, not at its root. \
         Claude Code reads these files only from the folder it is opened in: if you \
         open it at {git_root}, run setup there instead.",
        git_root = git_root.display()
    ))
}

#[allow(clippy::too_many_arguments)]
fn plan_items(
    settings_exists: bool,
    mcp_exists: bool,
    guard_hook_state: &HookState,
    stop_hook_state: &HookState,
    prompt_hook_state: &HookState,
    tool_hook_state: &HookState,
    ended_hook_state: &HookState,
    guard_missing: bool,
    stop_missing: bool,
    prompt_missing: bool,
    tool_missing: bool,
    ended_missing: bool,
    session_fallback_missing: bool,
    subagent_fallback_missing: bool,
    mcp_server_state: &McpState,
    skill_file_state: &SkillState,
    agents_skill: &super::agents_skill::Skill,
    artifacts_skill: &super::agents_skill::Skill,
) -> Vec<PlanItem> {
    let mut items = Vec::new();

    let missing = [
        guard_missing,
        stop_missing,
        prompt_missing,
        tool_missing,
        ended_missing,
    ];
    let (settings_verb, settings_what) = match missing {
        [false, false, false, false, false]
            if session_fallback_missing || subagent_fallback_missing =>
        {
            ("add", "the opening fallback handlers")
        }
        [false, false, false, false, false] => ("keep", "already has all five hooks"),
        [true, false, false, false, false] => ("add", "the UserPromptSubmit guard"),
        [false, true, false, false, false] => ("add", "the Stop hook"),
        [false, false, true, false, false] => ("add", "the UserPromptSubmit hook"),
        [false, false, false, true, false] => ("add", "the PreToolUse hook"),
        [false, false, false, false, true] => ("add", "the SessionEnd hook"),
        _ => {
            let count = missing.iter().filter(|m| **m).count();
            let what = match count {
                2 => "two hooks",
                3 => "three hooks",
                4 => "four hooks",
                _ => "five hooks",
            };
            (if settings_exists { "add" } else { "create" }, what)
        }
    };
    let mut settings_item = PlanItem::new(settings_verb, SETTINGS_LABEL, settings_what);
    match guard_hook_state {
        HookState::Missing => {
            settings_item = settings_item.with_sub("UserPromptSubmit guard", SESSION_GUARD_COMMAND)
        }
        HookState::Different(cmd) => {
            settings_item =
                settings_item.with_sub("UserPromptSubmit guard", format!("already runs  {cmd}"))
        }
        HookState::Exact => {}
    }
    match stop_hook_state {
        HookState::Missing => settings_item = settings_item.with_sub("Stop", SESSION_END_COMMAND),
        HookState::Different(cmd) => {
            settings_item = settings_item.with_sub("Stop", format!("already runs  {cmd}"))
        }
        HookState::Exact => {}
    }
    match prompt_hook_state {
        HookState::Missing => {
            settings_item = settings_item.with_sub("UserPromptSubmit", SESSION_PROMPT_COMMAND)
        }
        HookState::Different(cmd) => {
            settings_item =
                settings_item.with_sub("UserPromptSubmit", format!("already runs  {cmd}"))
        }
        HookState::Exact => {}
    }
    match tool_hook_state {
        HookState::Missing => {
            settings_item = settings_item.with_sub("PreToolUse", SESSION_TOOL_COMMAND)
        }
        HookState::Different(cmd) => {
            settings_item = settings_item.with_sub("PreToolUse", format!("already runs  {cmd}"))
        }
        HookState::Exact => {}
    }
    match ended_hook_state {
        HookState::Missing => {
            settings_item = settings_item.with_sub("SessionEnd", SESSION_ENDED_COMMAND)
        }
        HookState::Different(cmd) => {
            settings_item = settings_item.with_sub("SessionEnd", format!("already runs  {cmd}"))
        }
        HookState::Exact => {}
    }
    if session_fallback_missing {
        settings_item = settings_item.with_sub("SessionStart", SESSION_FALLBACK_COMMAND);
    }
    if subagent_fallback_missing {
        settings_item = settings_item.with_sub("SubagentStart", SESSION_FALLBACK_COMMAND);
    }
    items.push(settings_item);

    let (mcp_verb, mcp_what): (&'static str, String) = match mcp_server_state {
        McpState::Missing if !mcp_exists => ("create", "the \"vivac\" server".to_string()),
        McpState::Missing => ("add", "the \"vivac\" server".to_string()),
        McpState::Ours => ("keep", "already has the \"vivac\" server".to_string()),
        McpState::OtherName(name) => ("keep", format!("already runs vivac mcp as \"{name}\"")),
        McpState::NameTaken(_) => unreachable!("a name conflict never reaches the plan"),
    };
    let mut mcp_item = PlanItem::new(mcp_verb, MCP_LABEL, mcp_what);
    if matches!(mcp_server_state, McpState::Missing) {
        mcp_item = mcp_item.with_sub("run", "vivac mcp");
    }
    items.push(mcp_item);

    let (skill_verb, skill_what) = match skill_file_state {
        SkillState::Missing => ("create", "how an agent brings another memory into vivac"),
        SkillState::Replaceable => ("replace", "the copy an earlier vivac wrote"),
        SkillState::Same => ("keep", "already there"),
        SkillState::Conflict => unreachable!("a skill conflict never reaches the plan"),
    };
    items.push(PlanItem::new(skill_verb, SKILL_LABEL, skill_what));
    items.push(agents_skill.plan());
    items.push(artifacts_skill.plan());

    items
}

// `pub(super)`: true of `codex.rs`'s own hooks and server too, and neither
// names Claude Code (`d653`).
pub(super) const TRAILING_PARAGRAPH: &str = "The hooks run a command in every session, and the server is how the agent writes to the tree. Nothing outside this directory is touched, and no file is copied.";
const CLAUDE_TRAILING_PARAGRAPH: &str = "The opening module supplies session context, the command hooks check its status and capture work, and the server is how the agent writes to the tree. Nothing outside this directory is touched, and existing files are not copied into backups.";

/// The plain sentence a plan to write always ends with, once every
/// optional warning ahead of it has had its own paragraph.
pub(super) const DRY_RUN_LINE: &str = "Nothing written: --dry-run.";

/// `body`, trimmed of its own trailing blank lines, then exactly one blank
/// line, then `tail`: every plan this module prints ends this way,
/// regardless of which optional paragraphs `body` happened to include
/// (`d792` -- never the double blank a paragraph's own trailing blank line
/// and this join both leaving one used to add up to).
pub(super) fn close_with(body: &str, tail: &str) -> String {
    format!("{}\n\n{tail}", body.trim_end_matches('\n'))
}

/// Prints `body` trimmed of its own trailing newlines, followed by
/// exactly one -- ahead of the prompt this always precedes. Built as a
/// variable and printed through `"{line}"` rather than `print!("{}\n",
/// ...)` on purpose: a format string ending in `\n` reads to `clippy` as a
/// plain `println!`, which `no_println` bans under `src/` (`outln!` is
/// its replacement, and a prompt has no line of its own yet to buffer).
pub(super) fn print_plan(body: &str) {
    let line = format!("{}\n", body.trim_end_matches('\n'));
    print!("{line}");
}

/// What this run wrote, which decides how it ends (`t579` §15.5): a
/// paragraph is only printed when it is true of this run, and it says
/// what that run did, no more and no less (`t594`) -- every one of
/// these is a separate thing `apply` can write to the tree or the
/// folder, and any subset of them can be true together.
struct Written {
    /// A hook or the server, which only a new session picks up.
    connection: bool,
    /// This run added the "vivac" server to a tree that was already here
    /// before it (`f638`, `d641`): a hand-registered local-scope server
    /// from before `setup` existed can shadow the one this run just added,
    /// and nothing on screen says so. Always `false`
    /// when `connection` is, since this is never true without the server
    /// being part of what made `connection` true. `d723` piece B: every
    /// tree `setup` writes into already existed before this run, so this
    /// no longer has a plant to be conditioned on.
    hand_registered_risk: bool,
    /// The skill, where it was missing or an earlier release's copy.
    skill: bool,
    /// All four of setup's pieces, the skill among them missing before:
    /// `--undo` removes all four, so only then does it take back exactly
    /// this run.
    undoable: bool,
}

fn written_text(w: &Written) -> String {
    let closing = super::written_paragraphs(style::good(Stream::Out, "Written."), || {
        let mut paragraphs = Vec::new();
        if w.connection {
            paragraphs.push(SESSION_PARAGRAPH.to_string());
            if w.hand_registered_risk {
                paragraphs.push(hand_registered_paragraph());
            }
        } else if w.skill {
            paragraphs.push(SKILL_PARAGRAPH.to_string());
        }
        paragraphs.push(FILES_PARAGRAPH.to_string());
        if w.undoable {
            paragraphs.push(undo_line());
        }
        paragraphs
    });
    format!("{closing}\n")
}

/// `Next:` at the end of a run this lane had never captured anything
/// before -- the whole tree's own text -- or had captured, but not from
/// this lane -- the narrower one. `f790`: this used to be `init`'s own
/// text, shown on the plant or the join itself; it moved here because the
/// question it answers ("has anything of mine landed in this tree yet?")
/// is not settled by planting or joining, only by writing, and `setup` is
/// the first write a fresh lane usually makes. Empty once this lane
/// already has a capture of its own, or once there is nowhere to read the
/// log from at all -- never blocks a run that could not check.
/// Whether the tree `roots` names has had any work land on it, in any
/// lane. Unreadable reads as no work.
fn tree_has_work(roots: &super::Roots) -> bool {
    crate::store::Store::open(roots.tree.clone())
        .and_then(|store| store.read_all())
        .map(|(events, _)| crate::session::capture_count(&events) > 0)
        .unwrap_or(false)
}

pub(super) fn migrate_advice(roots: &super::Roots) -> String {
    let Some(located) = &roots.located else {
        return String::new();
    };
    let Ok(store) = crate::store::Store::open(roots.tree.clone()) else {
        return String::new();
    };
    let Ok((events, _)) = store.read_all() else {
        return String::new();
    };
    let lane_id = located
        .lane
        .as_ref()
        .map(|l| l.id.as_str())
        .unwrap_or(crate::lane::MAIN);
    if crate::session::capture_count(&events) == 0 {
        format!("\n{}", migrate_next_block())
    } else if crate::session::lane_capture_count(&events, lane_id) == 0 {
        format!("\n{}", join_migrate_next_block())
    } else {
        String::new()
    }
}

/// The heading every `Next:` block after a migrate nudge shares, and the
/// bold command line under it: `f790` moved both off `init` and reused
/// them for whichever of the two paragraphs below actually applies.
fn migrate_next_heading() -> String {
    format!(
        "{} bring in what this project already knows. Ask the agent:\n\n  {}",
        style::bold(Stream::Out, "Next:"),
        style::bold(
            Stream::Out,
            "Use the vivac-migrate skill to bring everything this project knows into vivac."
        )
    )
}

/// Nothing in the whole tree has captured anything yet. `d970`: that is
/// also a project that starts out with vivac and has nothing to bring in,
/// whose person skipped the skill and with it the only step that turns the
/// other system off, so the last sentence says the skill is for them too.
fn migrate_next_block() -> String {
    format!(
        "{}\n\n{}\n\n{}\n",
        migrate_next_heading(),
        "It shows you a plan before writing anything, checks what it wrote, and offers \
         to retire the other maps one at a time, only if you say yes.",
        "Until then, another memory system you use keeps talking to the agent as before, \
         and may tell it to use that system first. That is expected: the skill only reads \
         from it. Ask for it even when this project is new and has nothing to bring in: \
         turning that system off here is the skill's job too."
    )
}

/// The tree has captures, none of them this lane's own: `f678`/`d683`'s own
/// argument was for the tree, which a join finds already there and may
/// already carry content for -- true, and beside the point. This folder's
/// own instruction files, the harness's memory and its documents came
/// with the folder, not the tree, and joining a tree never reads any of
/// that.
fn join_migrate_next_block() -> String {
    format!(
        "{}\n\n{}\n\n{}\n",
        migrate_next_heading(),
        "This folder's own knowledge is not in the tree. Instruction files, the harness's \
         memory and the documents that live here came with the folder, and joining a tree \
         does not read them.",
        "The tree already has content, and the skill expects that: it looks at what is \
         there before writing, and proposes a note on the node that already says it \
         rather than a duplicate."
    )
}

/// The paragraph about the tree itself: `tree_kept_paragraph` when none of
/// the three actually happened, and one sentence naming exactly the ones
/// that did otherwise -- never more than what this run wrote, and never
/// silent about any of it.
///
/// The three are independent, and saying so in the type is the fix: they
/// were mutually exclusive branches before, so a run that did two of them
/// could only name one, and a run that only wrote the tree's `.gitignore`
/// had no branch at all and claimed to have changed nothing -- two lines
/// under its own plan announcing that write (`t594`).
///
/// `pub(super)`: `init.rs` is this function's only caller since `d723`
/// piece B -- `setup` itself never writes to the tree any more, so `actor`
/// is always `"init"` at the one call site left. Kept as a parameter even
/// so, rather than a literal `"init"` inlined below: renaming a plain
/// helper that already says what it takes is not this piece's job.
pub(super) fn tree_paragraph(
    actor: &str,
    gitignore_created: bool,
    lane_declared: bool,
    config_locked: bool,
) -> String {
    let mut clauses = Vec::new();
    if gitignore_created {
        clauses.push("its own .gitignore");
    }
    if lane_declared {
        clauses.push("this folder's own thread");
    }
    if config_locked {
        clauses.push("the sentence that stops an older vivac from reading it");
    }
    if clauses.is_empty() {
        return tree_kept_paragraph(actor);
    }
    // Noun phrases rather than verb phrases: they share one subject, so
    // two of them join without the reader having to carry a verb across
    // the list, and none of them can be read as belonging to this run
    // rather than to the tree.
    format!(
        "The tree was already there, and {actor} wrote in it: {}.",
        join_with_and(&clauses)
    )
}

/// `name`'s own collision paragraph (`t640`, point 10 bis): `name` already
/// names another project on this machine. A product's own name runs up to
/// `tree::NAME_MAX_LEN` characters, none of them this run's to shorten, so
/// this is never wrapped by hand (`d792`): the terminal wraps it if it has
/// to.
///
/// `pub(super)`: `init.rs`'s own plan reads this (`d723` piece A) -- `--name`
/// moved there with the rest of the tree side in piece B, so `init` is this
/// function's only caller left.
pub(super) fn name_collision_paragraph(name: &str) -> String {
    format!(
        "\"{name}\" already names another project on this machine. With both answering \
         to it, {} will need a path instead of the name: two projects that share a name \
         give it nothing to tell them apart by.\n\n",
        style::bold(Stream::Out, "--join")
    )
}

/// `items`, in English list form: one on its own, two joined by "and",
/// three or more comma-separated with "and" before the last.
///
/// `pub(crate)`: `tree::tree_below_refusal` joins a list of folder names
/// the same way, and so does the opening's offer, rather than fixing the
/// same rule a second time.
pub(crate) fn join_with_and(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => one.to_string(),
        [a, b] => format!("{a} and {b}"),
        _ => {
            let (last, rest) = items.split_last().expect("checked non-empty above");
            format!("{} and {last}", rest.join(", "))
        }
    }
}

const SESSION_PARAGRAPH: &str = "Open a new Claude Code session in this folder. The brief arrives on its own when it starts. If Claude Code asks whether to use the \"vivac\" server from .mcp.json, say yes: it is what lets the agent write to the tree.";

/// `f638`: before `setup` existed, the README told people to run
/// `claude mcp add vivac -- vivac mcp`, which registers the server in
/// Claude Code's local scope. Claude Code connects to a same-named server
/// once, preferring local scope over the project scope `.mcp.json` holds,
/// so an entry this run adds there can go silently unused.
///
/// setup never reads a harness's personal configuration to check for a
/// hand-made registration directly: for Claude Code that file
/// (`~/.claude.json`) also holds the sign-in session, and the security
/// pillar vetoes opening it (`d641`). So the condition below is inferred
/// from the project instead -- the tree was here before this run, and
/// this run is the one adding the "vivac" server to `.mcp.json` -- rather
/// than read from the harness itself.
///
/// Each harness `setup` covers later says this in its own words and with
/// its own command, at this same point in its closing message.
/// A function rather than a constant: the command it names is code-ish
/// prose (`d792`), on its own bold line rather than folded into the
/// sentence around it.
fn hand_registered_paragraph() -> String {
    format!(
        "The tree was here before this server was. If you once registered vivac by hand \
         with claude mcp add, Claude Code keeps using that registration and not this one. \
         To keep only this one, run from this folder:\n\n  {}",
        style::bold(Stream::Out, "claude mcp remove vivac -s local")
    )
}

const SKILL_PARAGRAPH: &str =
    "The vivac-migrate skill is now the one this version of vivac ships. Sessions opened \
     from now on use it.";

/// `tree_paragraph`'s own text for nothing changed, naming `actor` the same
/// way its other sentence does.
fn tree_kept_paragraph(actor: &str) -> String {
    format!("The tree was already there, and {actor} changed nothing in it.")
}

const FILES_PARAGRAPH: &str =
    "The hooks, the server and the skills are plain files in this project: commit them if \
     everyone who works here uses vivac, and keep them out of version control if only you \
     do. .vivac/ is never committed: it is this machine's record, and a copy of it in \
     every clone would diverge from the others. Its own .gitignore keeps it out.";

fn undo_line() -> String {
    format!(
        "{} {}",
        style::bold(Stream::Out, "Undo:"),
        style::bold(Stream::Out, "vivac setup claude-code --undo")
    )
}

/// The words come from `anchor::EVENTS_TRACKED_WARNING` (`f619`): `check`
/// reads that very same constant, so the two can no longer drift the way
/// they once did, and `check`'s copy never named a worktree at all. Bare,
/// with no newline of its own (`d792`): `init` joins it with whatever
/// other paragraphs a run has to show, one blank line between each.
pub(super) fn tracked_git_warning() -> String {
    crate::anchor::EVENTS_TRACKED_WARNING.to_string()
}

/// `pub(super)`: `codex.rs` reports the same conflict for its own
/// `.codex/hooks.json`, naming its own label (`t592` tranche 2, piece B).
pub(super) fn unreadable_conflict(label: &str, line: usize, column: usize) -> String {
    format!(
        "  {label} is not JSON setup can read (line {line}, column {column}), so\n  \
         it will not touch it: a file it cannot read is a file it could only\n  \
         overwrite."
    )
}

pub(super) fn not_object_conflict(label: &str) -> String {
    format!(
        "  {label} holds JSON whose top level is not an object, so setup will\n  \
         not touch it: a file it cannot read is a file it could only overwrite."
    )
}

fn mcp_name_conflict(command_and_args: &str) -> String {
    format!(
        "  .mcp.json already has a server called \"vivac\", and it does not run\n  \
         vivac mcp:\n      {command_and_args}\n  \
         setup never rewrites an entry it did not write. Rename or remove that\n  \
         one, then run setup again."
    )
}

fn skill_conflict() -> String {
    "  .claude/skills/vivac-migrate/SKILL.md is already there, and either setup\n  \
     did not write it or it was changed since. setup never overwrites it:\n  \
     move it away, then run setup again."
        .to_string()
}

// ---------------------------------------------------------------------------
// `--undo`.
// ---------------------------------------------------------------------------

/// What `--undo` reads before it decides anything, and what of it is setup's.
struct UndoInspection {
    bundle: opening_bundle::Plan,
    bundle_kept: bool,
    paths: Paths,
    skill_raw: Option<String>,
    settings: JsonFile,
    mcp: JsonFile,
    agents_skill: super::agents_skill::Skill,
    artifacts_skill: super::agents_skill::Skill,
    settings_root: Value,
    stop_hook_state: HookState,
    prompt_hook_state: HookState,
    tool_hook_state: HookState,
    ended_hook_state: HookState,
    mcp_root: Value,
    skill_ours: bool,
    opening_preview: Value,
    start_ours: bool,
    subagent_ours: bool,
    guard_ours: bool,
    other_start: bool,
    other_subagent: bool,
    other_guard: bool,
    stop_ours: bool,
    prompt_ours: bool,
    tool_ours: bool,
    ended_ours: bool,
    mcp_ours: bool,
}

impl UndoInspection {
    fn nothing_to_undo(&self) -> bool {
        !self.start_ours
            && !self.subagent_ours
            && !self.stop_ours
            && !self.prompt_ours
            && !self.tool_ours
            && !self.ended_ours
            && !self.mcp_ours
            && !self.skill_ours
            && !self.agents_skill.ours()
            && !self.artifacts_skill.ours()
            && !self.guard_ours
            && self.bundle.writes.is_empty()
            && !self.bundle_kept
    }
}

fn inspect_undo(here: &Path) -> Result<UndoInspection, Failure> {
    let bundle = opening_bundle::plan_undo(here, &opening_bundle::CATALOG)?;
    let bundle_kept = bundle.outcome == opening_bundle::Outcome::Kept;
    let paths = paths(here);
    let skill_raw = read_migration_skill(here)?;
    let settings = read_json(&paths.settings);
    let mcp = read_json(&paths.mcp);
    let agents_skill = super::agents_skill::Skill::read(here, super::agents_skill::CLAUDE_LABEL);
    let artifacts_skill = super::artifacts_skill::read(here, super::artifacts_skill::CLAUDE_LABEL);

    let mut conflicts: Vec<String> = Vec::new();
    if let Some((line, col)) = settings.parse_error {
        conflicts.push(unreadable_conflict(SETTINGS_LABEL, line, col));
    } else if settings.not_object {
        conflicts.push(not_object_conflict(SETTINGS_LABEL));
    }
    if let Some((line, col)) = mcp.parse_error {
        conflicts.push(unreadable_conflict(MCP_LABEL, line, col));
    } else if mcp.not_object {
        conflicts.push(not_object_conflict(MCP_LABEL));
    }
    if !conflicts.is_empty() {
        let mut msg = conflicts.join("\n\n");
        msg.push_str("\n\n  Nothing written.");
        return Err(Failure::Model(msg));
    }

    let settings_root = settings.value.clone().unwrap();
    let stop_hook_state = hook_state(&settings_root, "Stop", "end", SESSION_END_COMMAND);
    let prompt_hook_state = hook_state(
        &settings_root,
        "UserPromptSubmit",
        "prompt",
        SESSION_PROMPT_COMMAND,
    );
    let tool_hook_state = hook_state(&settings_root, "PreToolUse", "tool", SESSION_TOOL_COMMAND);
    let ended_hook_state = hook_state(&settings_root, "SessionEnd", "ended", SESSION_ENDED_COMMAND);
    let mcp_root = mcp.value.clone().unwrap();
    let mcp_server_state = mcp_state(&mcp_root);
    let skill_ours = skill_raw.as_deref().is_some_and(skill_fingerprint_intact);

    let mut opening_preview = settings_root.clone();
    let start_ours =
        remove_managed_hook(&mut opening_preview, "SessionStart", SESSION_START_COMMAND)
            | remove_managed_hook(
                &mut opening_preview,
                "SessionStart",
                SESSION_FALLBACK_COMMAND,
            );
    let subagent_ours = remove_managed_hook(
        &mut opening_preview,
        "SubagentStart",
        SESSION_FALLBACK_COMMAND,
    );
    let guard_ours = remove_managed_hook(
        &mut opening_preview,
        "UserPromptSubmit",
        SESSION_GUARD_COMMAND,
    );
    let other_start = managed_start_handlers(&settings_root, "SessionStart", true).is_err();
    let other_subagent = managed_start_handlers(&settings_root, "SubagentStart", false).is_err();
    let other_guard = managed_hook_state(
        &settings_root,
        "UserPromptSubmit",
        "guard",
        SESSION_GUARD_COMMAND,
    )
    .is_err();
    let stop_ours = matches!(stop_hook_state, HookState::Exact);
    let prompt_ours = matches!(prompt_hook_state, HookState::Exact);
    let tool_ours = matches!(tool_hook_state, HookState::Exact);
    let ended_ours = matches!(ended_hook_state, HookState::Exact);
    let mcp_ours = matches!(mcp_server_state, McpState::Ours);
    Ok(UndoInspection {
        bundle,
        bundle_kept,
        paths,
        skill_raw,
        settings,
        mcp,
        agents_skill,
        artifacts_skill,
        settings_root,
        stop_hook_state,
        prompt_hook_state,
        tool_hook_state,
        ended_hook_state,
        mcp_root,
        skill_ours,
        opening_preview,
        start_ours,
        subagent_ours,
        guard_ours,
        other_start,
        other_subagent,
        other_guard,
        stop_ours,
        prompt_ours,
        tool_ours,
        ended_ours,
        mcp_ours,
    })
}

/// Whether `--undo` would find anything of setup's in `here`: the same
/// read `--undo` makes, so a place counts as set up exactly when undoing it
/// would take something away.
pub(super) fn set_up_in(here: &Path) -> bool {
    inspect_undo(here).is_ok_and(|found| !found.nothing_to_undo())
}

/// Whether the read `--undo` makes succeeds and finds nothing of setup's in
/// `here`. A read that fails is not this: damaged files are still to be
/// reported, not taken for somebody else's.
pub(super) fn holds_nothing_of_setup(here: &Path) -> bool {
    inspect_undo(here).is_ok_and(|found| found.nothing_to_undo())
}

/// `d723` piece B: `--undo` takes off only the three pieces this harness
/// itself wrote. Neither the lane nor the tree is `setup`'s to touch, so
/// this reads and writes `here` alone -- no `Roots`, no `resolve_for_setup`,
/// and none of the tree's own refusals: undoing whatever an earlier setup
/// wrote is always safe, regardless of what the tree above `here` is doing.
fn undo(here: &Path, a: &Args) -> Result<i32, Failure> {
    let found = inspect_undo(here)?;
    let nothing_to_undo = found.nothing_to_undo();
    let UndoInspection {
        bundle,
        bundle_kept,
        paths,
        skill_raw,
        settings,
        mcp,
        agents_skill,
        artifacts_skill,
        settings_root,
        stop_hook_state,
        prompt_hook_state,
        tool_hook_state,
        ended_hook_state,
        mcp_root,
        skill_ours,
        opening_preview,
        start_ours,
        subagent_ours,
        guard_ours,
        other_start,
        other_subagent,
        other_guard,
        stop_ours,
        prompt_ours,
        tool_ours,
        ended_ours,
        mcp_ours,
    } = found;
    if nothing_to_undo {
        if other_start || other_subagent || other_guard {
            outln!("Warning: custom opening or guard commands are kept and may still execute.");
        }
        outln!("Nothing to undo: none of what setup writes is here.");
        return Ok(0);
    }

    // Preview the settings.json result to know whether it empties out.
    let mut preview = opening_preview;
    if stop_ours {
        remove_hook(&mut preview, "Stop", SESSION_END_COMMAND);
    }
    if prompt_ours {
        remove_hook(&mut preview, "UserPromptSubmit", SESSION_PROMPT_COMMAND);
    }
    if tool_ours {
        remove_hook(&mut preview, "PreToolUse", SESSION_TOOL_COMMAND);
    }
    if ended_ours {
        remove_hook(&mut preview, "SessionEnd", SESSION_ENDED_COMMAND);
    }
    let settings_becomes_empty = preview
        .as_object()
        .is_some_and(|s: &[(String, Value)]| s.is_empty());

    let mcp_becomes_empty = mcp_ours
        && without_our_mcp_server(&mcp_root)
            .as_object()
            .is_some_and(|s: &[(String, Value)]| s.is_empty());

    let ours = [
        start_ours || subagent_ours || guard_ours,
        stop_ours,
        prompt_ours,
        tool_ours,
        ended_ours,
    ];
    let (settings_verb, settings_what): (&'static str, &'static str) = match ours {
        [true, true, true, true, true] if settings_becomes_empty => (
            "remove",
            "the five hooks setup wrote; nothing else is left, so it goes",
        ),
        [true, true, true, true, true] => ("remove", "the five hooks setup wrote"),
        [true, false, false, false, false] if guard_ours => {
            ("remove", "the UserPromptSubmit guard")
        }
        [true, false, false, false, false] => ("remove", "the SessionStart hook"),
        [false, true, false, false, false] => ("remove", "the Stop hook"),
        [false, false, true, false, false] => ("remove", "the UserPromptSubmit hook"),
        [false, false, false, true, false] => ("remove", "the PreToolUse hook"),
        [false, false, false, false, true] => ("remove", "the SessionEnd hook"),
        [false, false, false, false, false] => ("keep", "left as it is"),
        _ => match (ours.iter().filter(|o| **o).count(), settings_becomes_empty) {
            (2, _) => ("remove", "the two hooks setup wrote"),
            (3, true) => (
                "remove",
                "the three hooks setup wrote; nothing else is left, so it goes",
            ),
            (3, false) => ("remove", "the three hooks setup wrote"),
            (_, true) => (
                "remove",
                "the four hooks setup wrote; nothing else is left, so it goes",
            ),
            _ => ("remove", "the four hooks setup wrote"),
        },
    };
    let mut settings_item = PlanItem::new(settings_verb, SETTINGS_LABEL, settings_what);
    if start_ours {
        settings_item = settings_item.with_sub("SessionStart", "the opening fallback handler");
    }
    if subagent_ours {
        settings_item = settings_item.with_sub("SubagentStart", "the opening fallback handler");
    }
    if other_start {
        settings_item =
            settings_item.with_sub("SessionStart", "runs vivac another way; left as it is");
    }
    if other_subagent {
        settings_item =
            settings_item.with_sub("SubagentStart", "runs vivac another way; left as it is");
    }
    if let HookState::Different(_) = &stop_hook_state {
        settings_item = settings_item.with_sub("Stop", "runs vivac another way; left as it is");
    }
    if let HookState::Different(_) = &prompt_hook_state {
        settings_item =
            settings_item.with_sub("UserPromptSubmit", "runs vivac another way; left as it is");
    }
    if let HookState::Different(_) = &tool_hook_state {
        settings_item =
            settings_item.with_sub("PreToolUse", "runs vivac another way; left as it is");
    }
    if let HookState::Different(_) = &ended_hook_state {
        settings_item =
            settings_item.with_sub("SessionEnd", "runs vivac another way; left as it is");
    }

    let (mcp_verb, mcp_what) = if mcp_becomes_empty {
        (
            "remove",
            "the \"vivac\" server; nothing else is left, so it goes",
        )
    } else if mcp_ours {
        ("remove", "the \"vivac\" server")
    } else {
        ("keep", "left as it is")
    };

    let (skill_verb, skill_what) = if skill_ours {
        ("remove", "the skill setup wrote")
    } else if skill_raw.is_some() {
        ("keep", "changed since setup wrote it; left as it is")
    } else {
        ("keep", "left as it is")
    };

    let items = vec![
        settings_item,
        PlanItem::new(mcp_verb, MCP_LABEL, mcp_what),
        PlanItem::new(skill_verb, SKILL_LABEL, skill_what),
        agents_skill.undo_plan(),
        artifacts_skill.undo_plan(),
    ];
    let mut items = items;
    items.extend(bundle_items(&bundle, here));
    if bundle_kept {
        items.push(PlanItem::new(
            "keep",
            ".claude/skills/vivac-opening",
            "edited; the complete bundle remains and may still execute",
        ));
    }
    let mut s = heading(Stream::Out, "vivac setup claude-code --undo", here);
    s.push_str(&render_items(Stream::Out, &items));
    if other_start || other_subagent || other_guard {
        s.push_str("\nWarning: custom opening or guard commands are kept and may still execute.\n");
    }

    if a.has("dry-run") {
        outln!("{}", close_with(&s, DRY_RUN_LINE));
        return Ok(0);
    }

    // `f718`: the same guard `apply` has had all along, missing
    // here. Without it a run with nobody to answer printed the question
    // anyway, removed nothing, and exited 0 -- and 0 with nothing done is
    // what a script reads as done.
    if !a.has("yes") && !super::stdin_is_terminal() {
        return Err(Failure::Model(super::no_terminal_text(
            super::Harness::ClaudeCode,
            a,
        )));
    }

    print_plan(&s);
    let proceed = a.has("yes") || super::ask("\nUndo it? [y/N] ");
    if !proceed {
        outln!("\nNothing written.");
        return Ok(0);
    }

    // Every change -- a rewrite or a removal -- is one commit, the same
    // all-or-nothing guarantee `apply` gives (`t565` §7.6).
    let mut writes = Vec::new();
    if start_ours
        || subagent_ours
        || stop_ours
        || prompt_ours
        || tool_ours
        || ended_ours
        || guard_ours
    {
        let original = settings.raw.clone().into_bytes();
        if settings_becomes_empty {
            writes.push(super::PlannedWrite::delete(
                paths.settings.clone(),
                original,
            ));
        } else {
            let mut new_settings = settings_root.clone();
            if start_ours {
                remove_managed_hook(&mut new_settings, "SessionStart", SESSION_START_COMMAND);
                remove_managed_hook(&mut new_settings, "SessionStart", SESSION_FALLBACK_COMMAND);
            }
            if subagent_ours {
                remove_managed_hook(&mut new_settings, "SubagentStart", SESSION_FALLBACK_COMMAND);
            }
            if guard_ours {
                remove_managed_hook(&mut new_settings, "UserPromptSubmit", SESSION_GUARD_COMMAND);
            }
            if stop_ours {
                remove_hook(&mut new_settings, "Stop", SESSION_END_COMMAND);
            }
            if prompt_ours {
                remove_hook(
                    &mut new_settings,
                    "UserPromptSubmit",
                    SESSION_PROMPT_COMMAND,
                );
            }
            if tool_ours {
                remove_hook(&mut new_settings, "PreToolUse", SESSION_TOOL_COMMAND);
            }
            if ended_ours {
                remove_hook(&mut new_settings, "SessionEnd", SESSION_ENDED_COMMAND);
            }
            let rendered = json::finalize(
                &json::render(&new_settings, &settings.indent),
                settings.eol,
                settings.trailing_newline,
            );
            let before = settings_root.clone();
            writes.push(super::PlannedWrite {
                path: paths.settings.clone(),
                action: super::Action::Write(rendered),
                original: Some(original),
                preserved: Some(Box::new(move |updated| {
                    json::contained_in(updated, &before)
                })),
            });
        }
    }
    if mcp_ours {
        let original = mcp.raw.clone().into_bytes();
        if mcp_becomes_empty {
            writes.push(super::PlannedWrite::delete(paths.mcp.clone(), original));
        } else {
            let new_mcp = without_our_mcp_server(&mcp_root);
            let rendered = json::finalize(
                &json::render(&new_mcp, &mcp.indent),
                mcp.eol,
                mcp.trailing_newline,
            );
            let before = mcp_root.clone();
            writes.push(super::PlannedWrite {
                path: paths.mcp.clone(),
                action: super::Action::Write(rendered),
                original: Some(original),
                preserved: Some(Box::new(move |updated| {
                    json::contained_in(updated, &before)
                })),
            });
        }
    }
    if skill_ours {
        writes.push(super::PlannedWrite::delete(
            paths.skill.clone(),
            skill_raw.clone().unwrap().into_bytes(),
        ));
    }

    agents_skill.delete(&mut writes);
    artifacts_skill.delete(&mut writes);
    let applied = bundle.with_writes(writes)?.commit()?;
    print_bundle_cleanup(&applied);
    agents_skill.clean_empty_directory();
    artifacts_skill.clean_empty_directory();

    // Best-effort, and only once the commit above is known to have
    // succeeded: an empty directory left behind costs nothing to leave for
    // a later run, but is tidier gone. `d784`: only `vivac-migrate` itself
    // -- the one folder this tool's own name marks as its to take back --
    // not `skills` or `.claude` above it, which may have existed before
    // setup ever ran and are never setup's to remove for being empty.
    if skill_ours {
        remove_if_empty(paths.skill.parent());
    }

    if bundle_kept {
        outln!("\nThe edited opening bundle was kept and may still execute. The tree in .vivac/ is untouched.");
    } else {
        outln!("\nUndone. The tree in .vivac/ is untouched.");
    }
    Ok(0)
}

/// `pub(super)`: `codex.rs` cleans up its own empty directories with this
/// same best-effort removal after its own `--undo` commit (`t592` tranche 2,
/// piece C).
pub(super) fn remove_if_empty(dir: Option<&Path>) {
    if let Some(dir) = dir {
        let _ = std::fs::remove_dir(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_vivac_command_strips_quotes_path_and_extension() {
        assert!(is_vivac_command("vivac"));
        assert!(is_vivac_command("VIVAC"));
        assert!(is_vivac_command("\"vivac\""));
        assert!(is_vivac_command("C:/tools/vivac.exe"));
        assert!(is_vivac_command("C:\\tools\\vivac.EXE"));
        assert!(is_vivac_command("/usr/local/bin/vivac"));
        assert!(!is_vivac_command("vivacx"));
        assert!(!is_vivac_command("notvivac"));
    }

    /// Every sub label keeps at least two spaces before its value, however
    /// wide the widest one in the same plan is. The fixed column of 15
    /// printed `UserPromptSubmitvivac session prompt --hook` in 0.15.1.
    #[test]
    fn every_sub_label_keeps_two_spaces_before_its_value() {
        for label in ["SessionStart", "UserPromptSubmit", "Stop", "in"] {
            let item = PlanItem::new("add", "path", "what").with_sub(label, "VALUE");
            let rendered = render_items(Stream::Out, &[item]);
            let sub_line = rendered.lines().nth(1).unwrap();
            let gap = sub_line.trim_start().trim_start_matches(label);
            assert!(
                gap.starts_with("  "),
                "{label} leaves {gap:?} before its value: {sub_line:?}"
            );
        }
    }

    #[test]
    fn the_fingerprint_matches_the_known_hash_of_the_literal_text() {
        // Computed independently with FNV-1a/64 over the exact
        // frontmatter and body this file embeds. It moves whenever the
        // skill's text does, and moving it is meant to be deliberate: the
        // current change compacts instructions while retaining migration
        // approval, coverage and retirement gates.
        assert_eq!(skill_fingerprint(), 0x4bb8696d50eab09a);
    }

    #[test]
    fn extract_marker_reads_back_what_skill_text_writes() {
        let text = skill_text();
        let (fp_hex, content) = extract_marker(&text).unwrap();
        let fp = u64::from_str_radix(&fp_hex, 16).unwrap();
        assert_eq!(fp, skill_fingerprint());
        assert_eq!(content, skill_content_without_marker());
    }
}
