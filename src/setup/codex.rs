//! Codex, the second harness `vivac setup` knows.
//!
//! `t592`, tranche 1: a clean project, none of the three files below there
//! yet. `d653` decided the shape -- the same three pieces `claude_code.rs`
//! writes, at the three places Codex reads them from inside a project:
//! the MCP server in `.codex/config.toml` (TOML, added between two marker
//! comments rather than parsed, `d654`), the two session hooks in
//! `.codex/hooks.json`, and the skill at `.agents/skills/vivac-migrate/`,
//! which is `claude_code::skill_text()` itself rather than a second copy of
//! it.
//!
//! Tranche 2's piece A (`t592`, `d710`) briefly gave this file a fourth
//! piece, the tree itself, through the module both harnesses shared
//! (`src/setup/tree.rs`, `r515`). `d723` piece B took it away again: plant,
//! join and `--name` are `init`'s alone now, so this file goes back to
//! exactly the three pieces Codex itself reads, once `super::resolve_for_setup`
//! has already said this folder is either the tree's own or one of its
//! declared lanes.
//!
//! Tranche 2's piece B (`t592` §4) is still here: each of the three files
//! merges with whatever is already there, the same three outcomes
//! `claude_code.rs` already gives its own files -- create it, add to what
//! is there, or leave it alone because it already has what this run would
//! write.
//!
//! Tranche 2's piece C (`t592` §5) is `--undo`: it takes off exactly what
//! this harness wrote and leaves everything else, the same promise
//! `claude_code::undo` already keeps for its own three files (`r515`, not
//! reinvented here). `d723` piece B: neither `--undo` here nor
//! `claude_code`'s reaches into `.vivac/lane` any more -- the lane is not
//! `setup`'s to touch, undoing included.
//!
//! Two things Codex needs that this run cannot do for it, because both live
//! outside the project (`d655`): the project has to be marked trusted in
//! the person's own Codex configuration before it reads anything under
//! `.codex/`, and each hook is approved on its own, against its hash,
//! inside Codex. The closing summary names both.

use super::claude_code::{
    append_hook, hook_state, not_object_conflict, read_json, remove_hook,
    remove_previous_tool_hook, skill_fingerprint_intact, skill_state, skill_text, tool_hook_state,
    unreadable_conflict, HookState, JsonFile, SkillState,
};
use super::json::{self, Value};
use super::tree;
use crate::args::Args;
use crate::failure::Failure;
use crate::output::outln;
use crate::plan::{heading, render_items, PlanItem};
use crate::style::Stream;
use std::path::{Path, PathBuf};

const CONFIG_LABEL: &str = ".codex/config.toml";
const HOOKS_LABEL: &str = ".codex/hooks.json";
pub(super) const SKILL_LABEL: &str = ".agents/skills/vivac-migrate/SKILL.md";

const LEGACY_START_COMMAND: &str = "vivac session start --hook";
const SESSION_START_COMMAND: &str = "vivac session start --hook --context codex";
const SESSION_END_COMMAND: &str = "vivac session end --hook";
const SESSION_PROMPT_COMMAND: &str = "vivac session prompt --hook";
const SESSION_TOOL_COMMAND: &str = "vivac session tool --hook";
/// The tool of Codex that names the files it edits in a field of its own, and
/// its shell, which can read a file by any name.
pub(super) const TOOL_MATCHER: &str = "apply_patch|Bash";
/// The matcher values an earlier setup wrote for the same hook. An entry that holds
/// one of them is setup's own and is replaced.
pub(super) const PREVIOUS_TOOL_MATCHERS: [&str; 1] = ["apply_patch"];
const SESSION_START_MATCHER: &str = "startup|resume|clear|compact";

/// `d654`: written whole, between the two marker comments a later `--undo`
/// will look for -- no TOML reader in this crate, and none needed for a
/// file this only ever writes out this way onto empty ground.
///
/// Only for that ground: once `.codex/hooks.json` exists, its state is read
/// and grown through the JSON machinery `claude_code.rs` already has
/// (`read_json`, `hook_state`, `append_hook`), not through this string.
/// `serde_json`'s own pretty-printer puts every object on its own line, so
/// its output stops matching this string byte for byte the moment there is
/// anything to merge with -- one puts `{ "type": ..., "command": ... }` on
/// one line and the other never does (`t592` tranche 2, piece B).
pub(super) fn validate_subagent_structure(root: &Value) -> Result<(), Failure> {
    let Some(hooks) = root.get("hooks") else {
        return Ok(());
    };
    let malformed = hooks.as_object().is_none()
        || hooks.get("SubagentStart").is_some_and(|event| {
            event.as_array().is_none_or(|entries| {
                entries.iter().any(|entry| {
                    entry.as_object().is_none()
                        || entry
                            .get("hooks")
                            .and_then(Value::as_array)
                            .is_none_or(|handlers| {
                                handlers.iter().any(|handler| handler.as_object().is_none())
                            })
                })
            })
        });
    if malformed {
        return Err(Failure::Model("The Codex SubagentStart configuration is malformed. Review its hooks object, event array and handler arrays; nothing written.".to_string()));
    }
    Ok(())
}

fn opening_handlers_mut<'a>(
    root: &'a mut Value,
    event: &'a str,
) -> impl Iterator<Item = &'a mut Value> {
    root.as_object_mut()
        .into_iter()
        .flatten()
        .filter(|(key, _)| key == "hooks")
        .flat_map(|(_, value)| value.as_object_mut().into_iter().flatten())
        .filter(move |(key, _)| key == event)
        .flat_map(|(_, value)| value.as_array_mut().into_iter().flatten())
        .flat_map(|entry| entry.as_object_mut().into_iter().flatten())
        .filter(|(key, _)| key == "hooks")
        .flat_map(|(_, value)| value.as_array_mut().into_iter().flatten())
}

pub(super) fn opening_state(root: &Value, event: &str) -> Result<(HookState, bool), Failure> {
    let openings = root
        .get("hooks")
        .and_then(|value| value.get(event))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|entry| {
            entry
                .get("hooks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter(|handler| {
            handler
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|command| super::claude_code::is_session_command(command, "start"))
        })
        .count();
    if openings > 1 {
        return Err(Failure::Model(format!("The Codex {event} transport has duplicate opening commands. Review the hooks before applying setup; nothing written.")));
    }
    let mut found = None;
    for entry in root
        .get("hooks")
        .and_then(|v| v.get(event))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for handler in entry
            .get("hooks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let command = handler.get("command").and_then(Value::as_str).unwrap_or("");
            if command != SESSION_START_COMMAND && command != LEGACY_START_COMMAND {
                continue;
            }
            let legacy = event == "SessionStart" && command == LEGACY_START_COMMAND;
            let limit = handler.get("additionalContextLimit");
            let zero = matches!(limit, Some(Value::Number(n)) if n.as_u64() == Some(0));
            let scope = if event == "SubagentStart" {
                entry.get("matcher").is_none()
            } else {
                entry.get("matcher").and_then(Value::as_str) == Some(SESSION_START_MATCHER)
            };
            let synchronous = matches!(handler.get("async"), None | Some(Value::Bool(false)));
            if found.is_some()
                || !scope
                || !synchronous
                || handler.get("type").and_then(Value::as_str) != Some("command")
                || (event == "SubagentStart" && command != SESSION_START_COMMAND)
                || !(zero || (legacy && limit.is_none()))
            {
                return Err(Failure::Model(format!("The Codex {event} transport has custom or duplicate settings. Review its command, matcher, additionalContextLimit and async settings; nothing written.")));
            }
            found = Some((HookState::Exact, legacy));
        }
    }
    Ok(found.unwrap_or_else(|| {
        (
            hook_state(root, event, "start", SESSION_START_COMMAND),
            false,
        )
    }))
}

fn configure_opening(root: &mut Value, event: &str, missing: bool) {
    if missing {
        append_hook(
            root,
            event,
            SESSION_START_COMMAND,
            if event == "SessionStart" {
                Some(SESSION_START_MATCHER)
            } else {
                None
            },
        );
    }
    for handler in opening_handlers_mut(root, event) {
        if matches!(
            handler.get("command").and_then(Value::as_str),
            Some(LEGACY_START_COMMAND | SESSION_START_COMMAND)
        ) {
            handler.set("command", Value::str(SESSION_START_COMMAND));
            handler.set("additionalContextLimit", Value::Number(0.into()));
            handler.set("async", Value::Bool(false));
        }
    }
}

fn remove_opening(root: &mut Value, event: &str, command: &str) {
    let Some(mut hooks) = root.get("hooks").cloned() else {
        return;
    };
    let Some(mut entries) = hooks
        .get(event)
        .and_then(Value::as_array)
        .map(<[Value]>::to_vec)
    else {
        return;
    };
    entries.retain_mut(|entry| {
        let mut removed = false;
        if let Some(handlers) = entry.get("hooks").and_then(Value::as_array) {
            let kept: Vec<_> = handlers
                .iter()
                .filter(|handler| handler.get("command").and_then(Value::as_str) != Some(command))
                .cloned()
                .collect();
            removed = kept.len() != handlers.len();
            entry.set("hooks", Value::Array(kept));
        }
        (event == "SubagentStart" && !removed)
            || !entry
                .get("hooks")
                .and_then(Value::as_array)
                .is_some_and(|handlers| handlers.is_empty())
            || entry.as_object().is_some_and(|fields| {
                fields.iter().any(|(key, _)| {
                    key != "hooks" && (event == "SubagentStart" || key != "matcher")
                })
            })
    });
    if entries.is_empty() {
        if let Some(fields) = hooks.as_object_mut() {
            fields.retain(|(key, _)| key != event);
        }
    } else {
        hooks.set(event, Value::Array(entries));
    }
    if hooks.as_object().is_some_and(|fields| fields.is_empty()) {
        if let Some(fields) = root.as_object_mut() {
            fields.retain(|(key, _)| key != "hooks");
        }
    } else {
        root.set("hooks", hooks);
    }
}

fn hooks_content() -> String {
    format!(
        "{{\n  \
           \"hooks\": {{\n    \
             \"SessionStart\": [\n      \
               {{\n        \
                 \"matcher\": \"{SESSION_START_MATCHER}\",\n        \
                 \"hooks\": [\n          \
                   {{ \"type\": \"command\", \"command\": \"{SESSION_START_COMMAND}\", \"additionalContextLimit\": 0, \"async\": false }}\n        \
                 ]\n      \
               }}\n    \
             ],\n    \
             \"SubagentStart\": [\n      \
               {{\n        \
                 \"hooks\": [\n          \
                   {{ \"type\": \"command\", \"command\": \"{SESSION_START_COMMAND}\", \"additionalContextLimit\": 0, \"async\": false }}\n        \
                 ]\n      \
               }}\n    \
             ],\n    \
             \"UserPromptSubmit\": [\n      \
               {{\n        \
                 \"hooks\": [\n          \
                   {{ \"type\": \"command\", \"command\": \"{SESSION_PROMPT_COMMAND}\" }}\n        \
                 ]\n      \
               }}\n    \
             ],\n    \
             \"PreToolUse\": [\n      \
               {{\n        \
                 \"matcher\": \"{TOOL_MATCHER}\",\n        \
                 \"hooks\": [\n          \
                   {{ \"type\": \"command\", \"command\": \"{SESSION_TOOL_COMMAND}\" }}\n        \
                 ]\n      \
               }}\n    \
             ],\n    \
             \"Stop\": [\n      \
               {{\n        \
                 \"hooks\": [\n          \
                   {{ \"type\": \"command\", \"command\": \"{SESSION_END_COMMAND}\" }}\n        \
                 ]\n      \
               }}\n    \
             ]\n  \
           }}\n\
         }}\n"
    )
}

// ---------------------------------------------------------------------------
// `.codex/config.toml`: no TOML reader in this crate (`d654`), so its state
// is read by scanning lines for the two marker comments setup's own block
// sits between, never by parsing.
// ---------------------------------------------------------------------------

const CONFIG_OPEN_MARKER: &str = "# added by vivac setup codex";
const CONFIG_CLOSE_MARKER: &str = "# end of what vivac setup codex added";

/// `d654`: written whole between the two markers above -- the block itself,
/// unchanged from tranche 1.
pub(super) const CONFIG_CONTENT: &str = "# added by vivac setup codex\n\
[mcp_servers.vivac]\n\
command = \"vivac\"\n\
args = [\"mcp\"]\n\
# end of what vivac setup codex added\n";

#[derive(Debug)]
enum ConfigState {
    Create,
    Append,
    Already,
}

/// `existing`'s own state, read by scanning its lines rather than parsing
/// TOML (`d654`): both markers present is `Already`, neither is `Append`,
/// and one without the other is a conflict this returns as `Err` rather
/// than a state, because a half-written block cannot be repaired by
/// guessing where it ended. `Err` covers a second case too: neither marker
/// present, but a foreign `[mcp_servers.vivac]` table already there would
/// collide with the one this run would add.
///
/// A line search is not a TOML parse: it can false-positive on a line
/// inside a multi-line string that happens to read exactly like one of
/// these markers or that table header. A false positive here is a plain
/// refusal instead of a broken file underneath -- the side to be wrong on.
fn config_state(existing: &str, label: &str) -> Result<ConfigState, String> {
    let lines: Vec<&str> = existing.lines().collect();
    let has_open = lines.contains(&CONFIG_OPEN_MARKER);
    let has_close = lines.contains(&CONFIG_CLOSE_MARKER);
    if has_open && has_close {
        return Ok(ConfigState::Already);
    }
    if has_open != has_close {
        return Err(config_marker_conflict(has_open, label));
    }
    if lines.iter().any(|&l| l.trim() == "[mcp_servers.vivac]") {
        return Err(config_table_conflict(label));
    }
    Ok(ConfigState::Append)
}

fn config_marker_conflict(has_open: bool, label: &str) -> String {
    let (missing_word, missing_marker) = if has_open {
        ("closing", CONFIG_CLOSE_MARKER)
    } else {
        ("opening", CONFIG_OPEN_MARKER)
    };
    format!(
        "  {label} has one of setup's own two markers and not the other.\n  \
         The {missing_word} one is missing:\n      {missing_marker}\n  \
         A half-written block is not repaired by guessing where it ended. Fix it\n  \
         by hand, or take out the marker that is there, then run setup again."
    )
}

fn config_table_conflict(label: &str) -> String {
    format!(
        "  {label} already has a [mcp_servers.vivac] table that setup did not\n  \
         write, and setup never rewrites an entry it did not write. Adding ours\n  \
         below it would declare that table twice, which is a file Codex cannot\n  \
         read at all. Rename or remove it, then run setup again."
    )
}

/// `existing`, with setup's own block appended at the end, preceded by a
/// blank line: `existing` itself is never touched, down to the byte, other
/// than gaining a trailing newline first when it did not already end in
/// one.
fn append_config(existing: &str) -> String {
    let mut s = existing.to_string();
    if !s.ends_with('\n') {
        s.push('\n');
    }
    s.push('\n');
    s.push_str(CONFIG_CONTENT);
    s
}

// ---------------------------------------------------------------------------
// `.codex/config.toml`, the `--undo` side (`t592` tranche 2, piece C): the
// same two markers `config_state` scans for, read for the opposite
// question -- not whether the block can be added, but whether it can be
// taken off. A half-written block is the one state `--undo` treats
// differently from `apply`: `config_state` refuses outright on it, but
// `--undo` never blocks on a file it is not sure it can touch -- it leaves
// that one file alone and says why, the same as a hook it does not
// recognise or a skill changed since setup wrote it.
// ---------------------------------------------------------------------------

enum ConfigUndoState {
    /// Both markers present: setup's own block is there to take off.
    Ours,
    /// Neither marker: nothing here is setup's, whether the file is
    /// missing, empty, or has content of its own that never went through
    /// `append_config`.
    NotOurs,
    /// One marker without the other -- `true` when the opening one is the
    /// one present, so the closing one is what is missing.
    HalfMarker(bool),
}

fn config_undo_state(existing: &str) -> ConfigUndoState {
    let lines: Vec<&str> = existing.lines().collect();
    let has_open = lines.contains(&CONFIG_OPEN_MARKER);
    let has_close = lines.contains(&CONFIG_CLOSE_MARKER);
    if has_open && has_close {
        ConfigUndoState::Ours
    } else if has_open != has_close {
        ConfigUndoState::HalfMarker(has_open)
    } else {
        ConfigUndoState::NotOurs
    }
}

/// `existing`, with setup's own block taken off -- the exact inverse of
/// `append_config`, byte for byte. Only ever called once `config_undo_state`
/// has already confirmed both markers are present.
///
/// The blank line right before the opening marker goes too, but only when
/// `append_config` is the one thing that could have put it there: a blank
/// line sitting right before the marker, with a line of its own before
/// that. A block written onto empty ground (`ConfigState::Create`) never
/// gained that blank line to begin with, so the marker starting at the very
/// top of the file leaves nothing extra to take off.
fn remove_config_block(existing: &str) -> String {
    let lines: Vec<&str> = existing.lines().collect();
    let open = lines
        .iter()
        .position(|&l| l == CONFIG_OPEN_MARKER)
        .expect("config_undo_state::Ours already confirmed this marker is here");
    let close = lines
        .iter()
        .position(|&l| l == CONFIG_CLOSE_MARKER)
        .expect("config_undo_state::Ours already confirmed this marker is here");
    let start = if open > 1 && lines[open - 1].is_empty() {
        open - 1
    } else {
        open
    };
    let mut kept: Vec<&str> = Vec::new();
    kept.extend_from_slice(&lines[..start]);
    kept.extend_from_slice(&lines[close + 1..]);
    let mut s = kept.join("\n");
    if !s.is_empty() {
        s.push('\n');
    }
    s
}

struct Paths {
    config: PathBuf,
    hooks: PathBuf,
    skill: PathBuf,
}

/// Where Codex reads each piece from, relative to the folder it is set up
/// in: the project's, or Codex's own home folder for `--user`. The labels
/// are what the plan and the refusals call each file.
pub(super) struct Place {
    config: &'static str,
    hooks: &'static str,
    skill: &'static str,
    agents_label: &'static str,
    artifacts_label: &'static str,
    /// A project file that setup leaves empty is removed with it; a file in
    /// the person's own home folder stays even then.
    removes_emptied_files: bool,
}

pub(super) const PROJECT: Place = Place {
    config: CONFIG_LABEL,
    hooks: HOOKS_LABEL,
    skill: SKILL_LABEL,
    agents_label: super::agents_skill::CODEX_LABEL,
    artifacts_label: super::artifacts_skill::CODEX_LABEL,
    removes_emptied_files: true,
};

pub(super) const USER: Place = Place {
    config: "config.toml",
    hooks: "hooks.json",
    skill: "skills/vivac-migrate/SKILL.md",
    agents_label: super::agents_skill::USER_LABEL,
    artifacts_label: super::artifacts_skill::USER_LABEL,
    removes_emptied_files: false,
};

fn paths(root: &Path, place: &Place) -> Paths {
    Paths {
        config: root.join(place.config),
        hooks: root.join(place.hooks),
        skill: root.join(place.skill),
    }
}

/// Whether either of the two things setup writes for Codex is there as it
/// wrote it: its block in `.codex/config.toml`, or one of its hooks in
/// `.codex/hooks.json`. The other harnesses ask before they take the shared
/// skills away.
pub(super) fn installed(here: &Path) -> bool {
    let target = paths(here, &PROJECT);
    let block = std::fs::read_to_string(&target.config)
        .is_ok_and(|text| matches!(config_undo_state(&text), ConfigUndoState::Ours));
    if block {
        return true;
    }
    let Some(root) = read_json(&target.hooks).value else {
        return false;
    };
    let exact =
        |state: Result<(HookState, bool), Failure>| matches!(state, Ok((HookState::Exact, _)));
    exact(opening_state(&root, "SessionStart"))
        || exact(opening_state(&root, "SubagentStart"))
        || matches!(
            hook_state(&root, "Stop", "end", SESSION_END_COMMAND),
            HookState::Exact
        )
        || matches!(
            hook_state(&root, "UserPromptSubmit", "prompt", SESSION_PROMPT_COMMAND),
            HookState::Exact
        )
        || matches!(
            hook_state(&root, "PreToolUse", "tool", SESSION_TOOL_COMMAND),
            HookState::Exact
        )
}

/// Whether everything setup writes for Codex outside the skills is there as
/// it wrote it, in the folder and layout `place` names: the marked server
/// block and all five hooks.
pub(super) fn intact_in(here: &Path, place: &Place) -> bool {
    let target = paths(here, place);
    let block = std::fs::read_to_string(&target.config)
        .is_ok_and(|text| matches!(config_undo_state(&text), ConfigUndoState::Ours));
    let Some(root) = read_json(&target.hooks).value else {
        return false;
    };
    let exact =
        |state: Result<(HookState, bool), Failure>| matches!(state, Ok((HookState::Exact, _)));
    block
        && exact(opening_state(&root, "SessionStart"))
        && exact(opening_state(&root, "SubagentStart"))
        && matches!(
            hook_state(&root, "Stop", "end", SESSION_END_COMMAND),
            HookState::Exact
        )
        && matches!(
            hook_state(&root, "UserPromptSubmit", "prompt", SESSION_PROMPT_COMMAND),
            HookState::Exact
        )
        && matches!(
            hook_state(&root, "PreToolUse", "tool", SESSION_TOOL_COMMAND),
            HookState::Exact
        )
}

pub fn run(cwd: &Path, a: &Args) -> Result<i32, Failure> {
    if a.has("undo") {
        return undo(cwd, a);
    }
    let roots = super::resolve_for_setup(cwd)?;
    if let Some(refusal) = super::refuse_home_or_global_store(&roots) {
        return Err(refusal);
    }
    apply(&roots, a)
}

/// The five hooks' state in one hooks file, and so what a run has to add.
struct HookPlan {
    start: HookState,
    start_upgrade: bool,
    stop: HookState,
    prompt: HookState,
    tool: HookState,
    subagent_missing: bool,
}

impl HookPlan {
    fn read(root: &Value) -> Result<HookPlan, Failure> {
        validate_subagent_structure(root)?;
        let (start, start_upgrade) = opening_state(root, "SessionStart")?;
        let (subagent, _) = opening_state(root, "SubagentStart")?;
        if matches!(subagent, HookState::Different(_)) {
            return Err(Failure::Model("The Codex SubagentStart transport has a custom opening command. Review it before applying setup; nothing written.".to_string()));
        }
        Ok(HookPlan {
            start,
            start_upgrade,
            stop: hook_state(root, "Stop", "end", SESSION_END_COMMAND),
            prompt: hook_state(root, "UserPromptSubmit", "prompt", SESSION_PROMPT_COMMAND),
            tool: tool_hook_state(root, SESSION_TOOL_COMMAND, &PREVIOUS_TOOL_MATCHERS),
            subagent_missing: matches!(subagent, HookState::Missing),
        })
    }

    fn start_missing(&self) -> bool {
        matches!(self.start, HookState::Missing)
    }

    fn stop_missing(&self) -> bool {
        matches!(self.stop, HookState::Missing)
    }

    fn prompt_missing(&self) -> bool {
        matches!(self.prompt, HookState::Missing)
    }

    fn tool_missing(&self) -> bool {
        matches!(self.tool, HookState::Missing)
    }

    fn needs_write(&self) -> bool {
        self.start_missing()
            || self.start_upgrade
            || self.stop_missing()
            || self.prompt_missing()
            || self.tool_missing()
            || self.subagent_missing
    }

    /// `root` with every missing hook added and the opening handler rewritten.
    fn merged(&self, root: &Value) -> Value {
        let mut merged = root.clone();
        if self.start_missing() || self.start_upgrade {
            configure_opening(&mut merged, "SessionStart", self.start_missing());
        }
        if self.subagent_missing {
            configure_opening(&mut merged, "SubagentStart", true);
        }
        if self.stop_missing() {
            append_hook(&mut merged, "Stop", SESSION_END_COMMAND, None);
        }
        if self.prompt_missing() {
            append_hook(
                &mut merged,
                "UserPromptSubmit",
                SESSION_PROMPT_COMMAND,
                None,
            );
        }
        if self.tool_missing() {
            remove_previous_tool_hook(&mut merged, SESSION_TOOL_COMMAND, &PREVIOUS_TOOL_MATCHERS);
            append_hook(
                &mut merged,
                "PreToolUse",
                SESSION_TOOL_COMMAND,
                Some(TOOL_MATCHER),
            );
        }
        merged
    }

    /// What the merge must still contain: `root` with only the opening
    /// upgrade applied.
    fn with_opening_upgrade(&self, root: &Value) -> Value {
        let mut before = root.clone();
        if self.start_upgrade {
            configure_opening(&mut before, "SessionStart", false);
        }
        remove_previous_tool_hook(&mut before, SESSION_TOOL_COMMAND, &PREVIOUS_TOOL_MATCHERS);
        before
    }
}

/// Everything one setup run reads before it decides anything: the three
/// files of the layout a [`Place`] names, the two shared skills, and the
/// state of each.
pub(super) struct Inspection {
    target: Paths,
    config_raw: Option<String>,
    config_state: ConfigState,
    hooks: JsonFile,
    hooks_root: Value,
    hook_plan: HookPlan,
    skill_raw: Option<String>,
    skill_file_state: SkillState,
    agents_skill: super::agents_skill::Skill,
    artifacts_skill: super::agents_skill::Skill,
}

fn nothing_written(conflicts: &[String]) -> Failure {
    let mut message = conflicts.join("\n\n");
    message.push_str("\n\n  Nothing written.");
    Failure::Model(message)
}

/// `t592` tranche 2, piece B: each of the three files can already be there,
/// so this reads its state first, the same shape `claude_code::apply` reads
/// `settings.json`, `.mcp.json` and the skill in, and refuses with every
/// conflict at once before anything is decided.
pub(super) fn inspect(here: &Path, place: &Place) -> Result<Inspection, Failure> {
    let target = paths(here, place);
    let config_raw = std::fs::read_to_string(&target.config).ok();
    let hooks = read_json(&target.hooks);
    let skill_raw = std::fs::read_to_string(&target.skill).ok();
    let agents_skill = super::agents_skill::Skill::read(here, place.agents_label);
    let artifacts_skill = super::artifacts_skill::read(here, place.artifacts_label);

    let mut conflicts: Vec<String> = Vec::new();
    if let Some(conflict) = agents_skill.conflict() {
        conflicts.push(conflict);
    }
    if let Some(conflict) = artifacts_skill.conflict() {
        conflicts.push(conflict);
    }

    let config_state_result = match &config_raw {
        None => Ok(ConfigState::Create),
        Some(text) => config_state(text, place.config),
    };
    if let Err(msg) = &config_state_result {
        conflicts.push(msg.clone());
    }

    if let Some((line, col)) = hooks.parse_error {
        conflicts.push(unreadable_conflict(place.hooks, line, col));
    } else if hooks.not_object {
        conflicts.push(not_object_conflict(place.hooks));
    }

    let skill_file_state = match &skill_raw {
        None => SkillState::Missing,
        Some(text) => skill_state(text),
    };
    if matches!(skill_file_state, SkillState::Conflict) {
        conflicts.push(skill_conflict_at(place.skill));
    }

    if !conflicts.is_empty() {
        return Err(nothing_written(&conflicts));
    }

    // Every conflict above is checked, so every `Err` branch already went
    // into `conflicts` and returned: what is left here is always `Ok`.
    let config_state = config_state_result.expect("checked above");
    let hooks_root = hooks.value.clone().unwrap_or_else(|| Value::object(vec![]));
    let hook_plan = HookPlan::read(&hooks_root)?;
    Ok(Inspection {
        target,
        config_raw,
        config_state,
        hooks,
        hooks_root,
        hook_plan,
        skill_raw,
        skill_file_state,
        agents_skill,
        artifacts_skill,
    })
}

/// What a setup run would do in `here`, written nowhere.
pub(super) fn pending(here: &Path, place: &Place) -> Result<super::Pending, Failure> {
    super::pending_of(inspect(here, place), Inspection::nothing_to_write)
}

impl Inspection {
    fn skill_missing_or_replaceable(&self) -> bool {
        matches!(
            self.skill_file_state,
            SkillState::Missing | SkillState::Replaceable
        )
    }

    pub(super) fn nothing_to_write(&self) -> bool {
        matches!(self.config_state, ConfigState::Already)
            && !self.hook_plan.needs_write()
            && !self.skill_missing_or_replaceable()
            && !self.agents_skill.needs_write()
            && !self.artifacts_skill.needs_write()
    }

    /// Named after `t565` §7.8's own two-column plan, reused rather than
    /// refixed a second time (`d653`): `PlanItem` and `render_items` are
    /// `crate::plan`'s.
    ///
    /// `config_state`, the hook states and `skill_file_state` decide which
    /// of the three outcomes each piece shows (`t592` tranche 2, piece B):
    /// "already has it" versus "add to it" versus "create it".
    pub(super) fn plan_items(&self, place: &Place) -> Vec<PlanItem> {
        let plan = &self.hook_plan;
        let (config_verb, config_what) = match self.config_state {
            ConfigState::Create => ("create", "the \"vivac\" server"),
            ConfigState::Append => ("add", "the \"vivac\" server"),
            ConfigState::Already => ("keep", "already has the \"vivac\" server"),
        };
        let mut config_item = PlanItem::new(config_verb, place.config, config_what);
        if !matches!(self.config_state, ConfigState::Already) {
            config_item = config_item.with_sub("run", "vivac mcp");
        }

        let missing = [
            plan.start_missing(),
            plan.stop_missing(),
            plan.prompt_missing(),
            plan.tool_missing(),
            plan.subagent_missing,
        ]
        .into_iter()
        .filter(|missing| *missing)
        .count();
        let hooks_verb = if missing == 0 {
            "keep"
        } else if self.hooks.exists {
            "add"
        } else {
            "create"
        };
        let hooks_what = match missing {
            0 => "already has all five hooks",
            1 if plan.start_missing() => "the SessionStart hook",
            1 if plan.stop_missing() => "the Stop hook",
            1 if plan.prompt_missing() => "the UserPromptSubmit hook",
            1 if plan.tool_missing() => "the PreToolUse hook",
            1 => "the SubagentStart hook",
            2 => "two hooks",
            3 => "three hooks",
            4 => "four hooks",
            _ => "five hooks",
        };
        let (hooks_verb, hooks_what) = if plan.start_upgrade {
            (
                "upgrade",
                "the SessionStart transport; add any missing hooks listed below",
            )
        } else {
            (hooks_verb, hooks_what)
        };
        let mut hooks_item = PlanItem::new(hooks_verb, place.hooks, hooks_what);
        if plan.start_upgrade {
            hooks_item = hooks_item.with_sub(
                "SessionStart",
                "complete bounded JSON context; additionalContextLimit 0; synchronous",
            );
        }
        if plan.subagent_missing {
            hooks_item = hooks_item.with_sub("SubagentStart", SESSION_START_COMMAND);
        }
        match &plan.start {
            HookState::Missing => {
                hooks_item = hooks_item.with_sub("SessionStart", SESSION_START_COMMAND)
            }
            HookState::Different(cmd) => {
                hooks_item = hooks_item.with_sub("SessionStart", format!("already runs  {cmd}"))
            }
            HookState::Exact => {}
        }
        match &plan.stop {
            HookState::Missing => hooks_item = hooks_item.with_sub("Stop", SESSION_END_COMMAND),
            HookState::Different(cmd) => {
                hooks_item = hooks_item.with_sub("Stop", format!("already runs  {cmd}"))
            }
            HookState::Exact => {}
        }
        match &plan.prompt {
            HookState::Missing => {
                hooks_item = hooks_item.with_sub("UserPromptSubmit", SESSION_PROMPT_COMMAND)
            }
            HookState::Different(cmd) => {
                hooks_item = hooks_item.with_sub("UserPromptSubmit", format!("already runs  {cmd}"))
            }
            HookState::Exact => {}
        }

        match &plan.tool {
            HookState::Missing => {
                hooks_item = hooks_item.with_sub("PreToolUse", SESSION_TOOL_COMMAND)
            }
            HookState::Different(cmd) => {
                hooks_item = hooks_item.with_sub("PreToolUse", format!("already runs  {cmd}"))
            }
            HookState::Exact => {}
        }

        let (skill_verb, skill_what) = match self.skill_file_state {
            SkillState::Missing => ("create", "how an agent brings another memory into vivac"),
            SkillState::Replaceable => ("replace", "the copy an earlier vivac wrote"),
            SkillState::Same => ("keep", "already there"),
            SkillState::Conflict => unreachable!("a skill conflict never reaches the plan"),
        };

        vec![
            config_item,
            hooks_item,
            PlanItem::new(skill_verb, place.skill, skill_what),
            self.agents_skill.plan(),
            self.artifacts_skill.plan(),
        ]
    }

    /// The writes that bring the three files and the two shared skills to
    /// what setup writes, in the order the plan lists them.
    pub(super) fn writes(&self) -> Vec<super::PlannedWrite> {
        let mut writes = Vec::new();

        match self.config_state {
            ConfigState::Create => {
                writes.push(super::PlannedWrite::write(
                    self.target.config.clone(),
                    CONFIG_CONTENT.to_string(),
                    None,
                ));
            }
            ConfigState::Append => {
                let existing = self
                    .config_raw
                    .clone()
                    .expect("Append only reached with a file already there");
                let rendered = append_config(&existing);
                writes.push(super::PlannedWrite::write(
                    self.target.config.clone(),
                    rendered,
                    Some(existing.into_bytes()),
                ));
            }
            ConfigState::Already => {}
        }

        if self.hook_plan.needs_write() {
            if self.hooks.exists {
                let rendered = json::finalize(
                    &json::render(&self.hook_plan.merged(&self.hooks_root), &self.hooks.indent),
                    self.hooks.eol,
                    self.hooks.trailing_newline,
                );
                let before = self.hook_plan.with_opening_upgrade(&self.hooks_root);
                writes.push(super::PlannedWrite {
                    path: self.target.hooks.clone(),
                    action: super::Action::Write(rendered),
                    original: Some(self.hooks.raw.clone().into_bytes()),
                    preserved: Some(Box::new(move |updated| json::extends(&before, updated))),
                });
            } else {
                writes.push(super::PlannedWrite::write(
                    self.target.hooks.clone(),
                    hooks_content(),
                    None,
                ));
            }
        }

        if self.skill_missing_or_replaceable() {
            writes.push(super::PlannedWrite::write(
                self.target.skill.clone(),
                skill_text(),
                self.skill_raw.clone().map(String::into_bytes),
            ));
        }

        self.agents_skill.write(&mut writes);
        self.artifacts_skill.write(&mut writes);
        writes
    }
}

/// `.agents/skills/vivac-migrate/SKILL.md` is already there, and either
/// setup did not write it or it was changed since -- the same rejection
/// `claude_code.rs` gives its own skill, naming this harness's own path
/// (`t592` tranche 2, piece B).
pub(super) fn skill_conflict_at(label: &str) -> String {
    format!(
        "  {label} is already there, and either setup did not write it or\n  \
         it was changed since. setup never overwrites it: move it away, then run\n  \
         setup again."
    )
}

/// `d723` piece B: no plan of the tree side joins this one any more --
/// `run` has already confirmed, through `super::resolve_for_setup`, that
/// this folder is either the tree's own or one of its declared lanes, so
/// there is nothing left here to plant, declare or lock.
fn apply(roots: &super::Roots, a: &Args) -> Result<i32, Failure> {
    let here = &roots.here;
    let g = inspect(here, &PROJECT)?;

    let plan_block = format!(
        "{}{}",
        heading(Stream::Out, "vivac setup codex", here),
        render_items(Stream::Out, &g.plan_items(&PROJECT))
    );

    if a.has("dry-run") {
        outln!(
            "{}",
            super::claude_code::close_with(
                &format!("{plan_block}\n{}", super::claude_code::TRAILING_PARAGRAPH),
                super::claude_code::DRY_RUN_LINE
            )
        );
        return Ok(0);
    }

    if g.nothing_to_write() {
        // A real run, never `--dry-run`, thanks to the check above: noting
        // the registry is bookkeeping every ordinary command already does
        // on a pure read, not a write this promise is about (`d723` piece
        // B: `setup` never writes to the tree itself any more, so this is
        // all `note_registry` is left doing).
        tree::note_registry(roots);
        outln!(
            "{}",
            super::claude_code::close_with(
                &plan_block,
                "Nothing to write: this project is already set up."
            )
        );
        print!(
            "{}",
            super::first_run_text(|| super::artifacts_skill::advice(super::Harness::Codex))
        );
        return Ok(0);
    }

    if !a.has("yes") && !super::stdin_is_terminal() {
        return Err(Failure::Model(super::no_terminal_text(
            super::Harness::Codex,
            a,
        )));
    }

    super::claude_code::print_plan(&format!(
        "{plan_block}\n{}",
        super::claude_code::TRAILING_PARAGRAPH
    ));
    let proceed = a.has("yes") || super::ask("\nWrite it? [y/N] ");
    if !proceed {
        outln!("\nNothing written.");
        return Ok(0);
    }

    super::commit(&g.writes())?;

    // Bookkeeping, not a write this promise is about (`note_registry`'s
    // own doc): `d723` piece B, the tree itself is untouched.
    tree::note_registry(roots);

    print!("\n{}", written_text(here));
    if let Some(paragraph) = claude_only_paragraph(here) {
        print!("{}", super::first_run_text(|| format!("\n{paragraph}\n")));
    }
    // `f790`: the migrate advice moved off `init` and onto the first
    // successful `setup` of a lane that has not brought anything in yet.
    print!(
        "{}",
        super::first_run_text(|| super::claude_code::migrate_advice(roots))
    );
    print!(
        "{}",
        super::first_run_text(|| super::artifacts_skill::advice(super::Harness::Codex))
    );
    Ok(0)
}

// ---------------------------------------------------------------------------
// `--undo` (`t592` tranche 2, piece C): takes off exactly what this harness
// wrote, and leaves everything else. `claude_code::undo` already resolves
// this whole shape for its own three files; this mirrors it rather than
// reinventing it (`r515`) -- same order of pieces in the plan, same
// vocabulary, same all-or-nothing through the same `super::commit`.
// ---------------------------------------------------------------------------

/// What `--undo` reads before it decides anything, and what of it is setup's.
pub(super) struct UndoInspection {
    target: Paths,
    config_raw: Option<String>,
    config_state: Option<ConfigUndoState>,
    hooks: JsonFile,
    hooks_root: Value,
    start: HookState,
    start_ours: bool,
    undo_start_command: &'static str,
    stop: HookState,
    stop_ours: bool,
    prompt: HookState,
    prompt_ours: bool,
    tool: HookState,
    tool_ours: bool,
    subagent: HookState,
    subagent_ours: bool,
    hooks_become_empty: bool,
    skill_raw: Option<String>,
    skill_intact: bool,
    agents_skill: super::agents_skill::Skill,
    artifacts_skill: super::agents_skill::Skill,
}

pub(super) fn inspect_undo(here: &Path, place: &Place) -> Result<UndoInspection, Failure> {
    let target = paths(here, place);
    let config_raw = std::fs::read_to_string(&target.config).ok();
    let hooks = read_json(&target.hooks);
    let skill_raw = std::fs::read_to_string(&target.skill).ok();
    let agents_skill = super::agents_skill::Skill::read(here, place.agents_label);
    let artifacts_skill = super::artifacts_skill::read(here, place.artifacts_label);

    let mut conflicts: Vec<String> = Vec::new();
    if let Some((line, col)) = hooks.parse_error {
        conflicts.push(unreadable_conflict(place.hooks, line, col));
    } else if hooks.not_object {
        conflicts.push(not_object_conflict(place.hooks));
    }
    if !conflicts.is_empty() {
        return Err(nothing_written(&conflicts));
    }

    // `.codex/config.toml` has no such abort of its own: a half-written
    // block is never unreadable the way broken JSON is, so `--undo` leaves
    // it alone and says why instead of blocking on it (`t592` tranche 2 §5).
    let config_state = config_raw.as_deref().map(config_undo_state);

    let hooks_root = hooks.value.clone().unwrap_or_else(|| Value::object(vec![]));
    validate_subagent_structure(&hooks_root)?;
    let (start, start_legacy) = opening_state(&hooks_root, "SessionStart").unwrap_or((
        HookState::Different("custom transport settings".to_string()),
        false,
    ));
    let undo_start_command = if start_legacy {
        LEGACY_START_COMMAND
    } else {
        SESSION_START_COMMAND
    };
    let stop = hook_state(&hooks_root, "Stop", "end", SESSION_END_COMMAND);
    let prompt = hook_state(
        &hooks_root,
        "UserPromptSubmit",
        "prompt",
        SESSION_PROMPT_COMMAND,
    );
    let tool = hook_state(&hooks_root, "PreToolUse", "tool", SESSION_TOOL_COMMAND);
    let (subagent, _) = opening_state(&hooks_root, "SubagentStart").unwrap_or((
        HookState::Different("custom transport settings".to_string()),
        false,
    ));
    let subagent_ours = matches!(subagent, HookState::Exact);
    let start_ours = matches!(start, HookState::Exact);
    let stop_ours = matches!(stop, HookState::Exact);
    let prompt_ours = matches!(prompt, HookState::Exact);
    let tool_ours = matches!(tool, HookState::Exact);
    let skill_intact = skill_raw.as_deref().is_some_and(skill_fingerprint_intact);

    let mut undo_inspection = UndoInspection {
        target,
        config_raw,
        config_state,
        hooks,
        hooks_root,
        start,
        start_ours,
        undo_start_command,
        stop,
        stop_ours,
        prompt,
        prompt_ours,
        tool,
        tool_ours,
        subagent,
        subagent_ours,
        hooks_become_empty: false,
        skill_raw,
        skill_intact,
        agents_skill,
        artifacts_skill,
    };
    undo_inspection.hooks_become_empty = undo_inspection
        .hooks_without_ours()
        .as_object()
        .is_some_and(|s: &[(String, Value)]| s.is_empty());
    Ok(undo_inspection)
}

/// Whether `--undo` would find anything of setup's in `here`: the same read
/// `--undo` makes. `shared` is true while another harness keeps the skills.
pub(super) fn set_up_in(here: &Path, place: &Place, shared: bool) -> bool {
    inspect_undo(here, place).is_ok_and(|found| !found.nothing_to_undo(shared))
}

/// Whether the read `--undo` makes succeeds and finds nothing of setup's in
/// `here`. A read that fails is not this: damaged files are still to be
/// reported, not taken for somebody else's.
pub(super) fn holds_nothing_of_setup(here: &Path, place: &Place, shared: bool) -> bool {
    inspect_undo(here, place).is_ok_and(|found| found.nothing_to_undo(shared))
}

impl UndoInspection {
    fn config_ours(&self) -> bool {
        matches!(self.config_state, Some(ConfigUndoState::Ours))
    }

    fn any_hook_ours(&self) -> bool {
        self.start_ours
            || self.stop_ours
            || self.prompt_ours
            || self.tool_ours
            || self.subagent_ours
    }

    /// The hooks file with every hook setup wrote taken out of it.
    fn hooks_without_ours(&self) -> Value {
        let mut remaining = self.hooks_root.clone();
        if self.start_ours {
            remove_opening(&mut remaining, "SessionStart", self.undo_start_command);
        }
        if self.stop_ours {
            remove_hook(&mut remaining, "Stop", SESSION_END_COMMAND);
        }
        if self.prompt_ours {
            remove_hook(&mut remaining, "UserPromptSubmit", SESSION_PROMPT_COMMAND);
        }
        if self.tool_ours {
            remove_hook(&mut remaining, "PreToolUse", SESSION_TOOL_COMMAND);
        }
        if self.subagent_ours {
            remove_opening(&mut remaining, "SubagentStart", SESSION_START_COMMAND);
        }
        remaining
    }

    /// The skills are the other harnesses' too: with `shared`, they stay.
    fn skill_ours(&self, shared: bool) -> bool {
        !shared && self.skill_intact
    }

    pub(super) fn nothing_to_undo(&self, shared: bool) -> bool {
        !self.config_ours()
            && !self.any_hook_ours()
            && !self.skill_ours(shared)
            && (shared || !self.agents_skill.ours())
            && (shared || !self.artifacts_skill.ours())
    }

    pub(super) fn plan_items(&self, place: &Place, shared_reason: Option<&str>) -> Vec<PlanItem> {
        let shared = shared_reason.is_some();
        let goes_with_it = |emptied: bool| emptied && place.removes_emptied_files;
        let own_count = [
            self.start_ours,
            self.stop_ours,
            self.prompt_ours,
            self.tool_ours,
            self.subagent_ours,
        ]
        .into_iter()
        .filter(|ours| *ours)
        .count();
        let hooks_verb = if own_count == 0 { "keep" } else { "remove" };
        let hooks_what = match own_count {
            5 if goes_with_it(self.hooks_become_empty) => {
                "the five hooks setup wrote; nothing else is left, so it goes"
            }
            5 => "the five hooks setup wrote",
            4 => "the four hooks setup wrote",
            3 => "the three hooks setup wrote",
            2 => "the two hooks setup wrote",
            1 if self.start_ours => "the SessionStart hook",
            1 if self.stop_ours => "the Stop hook",
            1 if self.prompt_ours => "the UserPromptSubmit hook",
            1 if self.tool_ours => "the PreToolUse hook",
            1 => "the SubagentStart hook",
            _ => "left as it is",
        };

        // `t592` tranche 2 §5: a half-written block is not this run's to
        // guess the end of, so the file is left alone and the line says why.
        // A status line and not the paragraph `apply` refuses with: that
        // paragraph ends by saying to run setup again, which is not what the
        // person in front of it asked for, and a plan reads as a grid.
        let config_item = match &self.config_state {
            Some(ConfigUndoState::HalfMarker(has_open)) => PlanItem::new(
                "keep",
                place.config,
                "left as it is: its marker block is half written",
            )
            .with_sub(
                "missing",
                if *has_open {
                    CONFIG_CLOSE_MARKER
                } else {
                    CONFIG_OPEN_MARKER
                },
            ),
            Some(ConfigUndoState::Ours) => {
                let existing = self
                    .config_raw
                    .as_deref()
                    .expect("ConfigUndoState::Ours only reached with a file present");
                if goes_with_it(remove_config_block(existing).trim().is_empty()) {
                    PlanItem::new(
                        "remove",
                        place.config,
                        "the \"vivac\" server; nothing else is left, so it goes",
                    )
                } else {
                    PlanItem::new("remove", place.config, "the \"vivac\" server")
                }
            }
            Some(ConfigUndoState::NotOurs) | None => {
                PlanItem::new("keep", place.config, "left as it is")
            }
        };

        let mut hooks_item = PlanItem::new(hooks_verb, place.hooks, hooks_what);
        if let HookState::Different(_) = &self.subagent {
            hooks_item = hooks_item.with_sub(
                "SubagentStart",
                "custom or duplicate settings; left as it is",
            );
        }
        if let HookState::Different(_) = &self.start {
            hooks_item =
                hooks_item.with_sub("SessionStart", "runs vivac another way; left as it is");
        }
        if let HookState::Different(_) = &self.stop {
            hooks_item = hooks_item.with_sub("Stop", "runs vivac another way; left as it is");
        }
        if let HookState::Different(_) = &self.prompt {
            hooks_item =
                hooks_item.with_sub("UserPromptSubmit", "runs vivac another way; left as it is");
        }
        if let HookState::Different(_) = &self.tool {
            hooks_item = hooks_item.with_sub("PreToolUse", "runs vivac another way; left as it is");
        }

        let (skill_verb, skill_what) = if self.skill_ours(shared) {
            ("remove", "the skill setup wrote")
        } else if shared && self.skill_intact {
            ("keep", shared_reason.unwrap_or_default())
        } else if self.skill_raw.is_some() {
            ("keep", "changed since setup wrote it; left as it is")
        } else {
            ("keep", "left as it is")
        };

        vec![
            config_item,
            hooks_item,
            PlanItem::new(skill_verb, place.skill, skill_what),
            match shared_reason {
                Some(reason) => self.agents_skill.shared_plan(reason),
                None => self.agents_skill.undo_plan(),
            },
            match shared_reason {
                Some(reason) => self.artifacts_skill.shared_plan(reason),
                None => self.artifacts_skill.undo_plan(),
            },
        ]
    }

    pub(super) fn writes(&self, place: &Place, shared: bool) -> Vec<super::PlannedWrite> {
        let mut writes = Vec::new();

        if self.config_ours() {
            let existing = self
                .config_raw
                .clone()
                .expect("config_ours only true with a file present");
            let removed = remove_config_block(&existing);
            if place.removes_emptied_files && removed.trim().is_empty() {
                writes.push(super::PlannedWrite::delete(
                    self.target.config.clone(),
                    existing.into_bytes(),
                ));
            } else {
                writes.push(super::PlannedWrite::write(
                    self.target.config.clone(),
                    removed,
                    Some(existing.into_bytes()),
                ));
            }
        }

        if self.any_hook_ours() {
            let original = self.hooks.raw.clone().into_bytes();
            if place.removes_emptied_files && self.hooks_become_empty {
                writes.push(super::PlannedWrite::delete(
                    self.target.hooks.clone(),
                    original,
                ));
            } else {
                let rendered = json::finalize(
                    &json::render(&self.hooks_without_ours(), &self.hooks.indent),
                    self.hooks.eol,
                    self.hooks.trailing_newline,
                );
                let before = self.hooks_root.clone();
                writes.push(super::PlannedWrite {
                    path: self.target.hooks.clone(),
                    action: super::Action::Write(rendered),
                    original: Some(original),
                    preserved: Some(Box::new(move |updated| {
                        json::contained_in(updated, &before)
                    })),
                });
            }
        }

        if self.skill_ours(shared) {
            writes.push(super::PlannedWrite::delete(
                self.target.skill.clone(),
                self.skill_raw.clone().unwrap().into_bytes(),
            ));
        }

        if !shared {
            self.agents_skill.delete(&mut writes);
            self.artifacts_skill.delete(&mut writes);
        }
        writes
    }

    /// Best-effort, and only once the commit is known to have succeeded: an
    /// empty directory left behind costs nothing to leave for a later run,
    /// but is tidier gone. `d784`: only the folders of the skills this tool's
    /// own names mark as its to take back, never the ones above them -- they
    /// may have existed before setup ever ran, and are never setup's to
    /// remove for being empty.
    pub(super) fn clean_empty_directories(&self, shared: bool) {
        if !shared {
            self.agents_skill.clean_empty_directory();
            self.artifacts_skill.clean_empty_directory();
        }
        if self.skill_ours(shared) {
            super::claude_code::remove_if_empty(self.target.skill.parent());
        }
    }
}

/// `d723` piece B: `--undo` takes off only the three pieces this harness
/// itself wrote. Neither the lane nor the tree is `setup`'s to touch, so
/// this reads and writes `here` alone -- no `Roots`, no
/// `resolve_for_setup`, and none of the tree's own refusals: undoing
/// whatever an earlier setup wrote is always safe, regardless of what the
/// tree above `here` is doing.
fn undo(here: &Path, a: &Args) -> Result<i32, Failure> {
    let u = inspect_undo(here, &PROJECT)?;
    // The skills are the other harnesses' too: they stay while one is set up.
    let shared_reason = super::skills_shared_with(here, super::Harness::Codex);
    let shared = shared_reason.is_some();

    if u.nothing_to_undo(shared) {
        outln!("Nothing to undo: none of what setup writes is here.");
        return Ok(0);
    }

    let mut s = heading(Stream::Out, "vivac setup codex --undo", here);
    s.push_str(&render_items(
        Stream::Out,
        &u.plan_items(&PROJECT, shared_reason.as_deref()),
    ));

    if a.has("dry-run") {
        outln!(
            "{}",
            super::claude_code::close_with(&s, super::claude_code::DRY_RUN_LINE)
        );
        return Ok(0);
    }

    // `f718`, the same guard the writing path has: a run with nobody to
    // answer used to print the question anyway, remove nothing and exit 0.
    if !a.has("yes") && !super::stdin_is_terminal() {
        return Err(Failure::Model(super::no_terminal_text(
            super::Harness::Codex,
            a,
        )));
    }

    super::claude_code::print_plan(&s);
    let proceed = a.has("yes") || super::ask("\nUndo it? [y/N] ");
    if !proceed {
        outln!("\nNothing written.");
        return Ok(0);
    }

    super::commit(&u.writes(&PROJECT, shared))?;
    u.clean_empty_directories(shared);

    outln!("\nUndone. The tree in .vivac/ is untouched.");
    Ok(0)
}

const FILES_PARAGRAPH: &str =
    "The server entry and the hooks file are plain files in this project: commit them if \
     everyone who works here uses vivac, and keep them out of version control if only you \
     do.";

/// `d655`: the two doors this run cannot open itself, because both live in
/// configuration this run never touches -- the person's own, for trust, and
/// Codex's own approval prompt, for the hook. `/hooks` is code-ish
/// (`d792`), so it stays on its own bold line rather than folded into the
/// sentence.
pub(super) fn hook_paragraph() -> String {
    format!(
        "Each hook not already approved is approved on its own, against its hash, and \
         asked again if it changes. Inside Codex, the first time and whenever a hook \
         changes:\n\n  {}",
        crate::style::bold(Stream::Out, "/hooks")
    )
}

/// `path`, quoted the way a TOML table key can actually hold it.
///
/// A double-quoted TOML string is *basic*: a backslash inside it escapes,
/// so printing a Windows path there verbatim -- `"C:\Users\...` -- hands
/// back something Codex's own TOML reader cannot parse. A *literal* string,
/// single-quoted, takes every byte between the quotes as it is and never
/// escapes at all, which is exactly what a path wants; TOML's own rule is
/// that a literal string cannot itself carry a single quote, so a path that
/// happens to have one falls back to a basic string, escaping the one
/// character that would otherwise be read as its own closing quote and the
/// backslash that a basic string would otherwise also read as an escape.
fn quoted_path(path: &str) -> String {
    if !path.contains('\'') {
        return format!("'{path}'");
    }
    let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// The TOML snippet is code-ish (`d792`), so both of its lines stay bold
/// and on their own, indented 2, rather than folded into the sentence
/// around them.
fn trusted_paragraph(here: &Path) -> String {
    format!(
        "Codex reads nothing under .codex/ in this project until the folder is trusted. \
         The first time Codex opens it, it asks: say yes. If it does not ask, add this to \
         ~/.codex/config.toml instead:\n\n  {}\n  {}",
        crate::style::bold(
            Stream::Out,
            &format!("[projects.{}]", quoted_path(&here.display().to_string()))
        ),
        crate::style::bold(Stream::Out, "trust_level = \"trusted\"")
    )
}

/// `f706`: the last word, because it decides who can do any of the three
/// things above. Under Codex's own sandbox `.codex` and `.agents` are
/// read-only once they exist as directories, which they do from the line
/// before this one, so running this again is a person's job from here on
/// and an agent that tries it only learns that it cannot.
const SANDBOX_PARAGRAPH: &str =
    "Running setup here again is yours to do from a terminal. Now that .codex/ and \
     .agents/ exist, Codex keeps both read-only inside its own sandbox, so an agent \
     working in this project cannot write to either.";

fn written_text(here: &Path) -> String {
    let closing = super::written_paragraphs(crate::style::good(Stream::Out, "Written."), || {
        vec![
            FILES_PARAGRAPH.to_string(),
            trusted_paragraph(here),
            hook_paragraph(),
            SANDBOX_PARAGRAPH.to_string(),
        ]
    });
    format!("{closing}\n")
}

/// The instruction files Codex reads on its own, in every folder from the
/// repository root down to the one it is opened in.
const CODEX_INSTRUCTIONS: [&str; 2] = ["AGENTS.override.md", "AGENTS.md"];

/// Claude Code's own, which Codex reads only when its configuration names
/// one as a fallback.
const CLAUDE_INSTRUCTIONS: [&str; 3] = ["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"];

/// `d978` (`q739`): the folders Codex reads instructions from, `here`
/// first and then each one above it up to the repository root, each with
/// how it is written from `here`. Only `here` when it is in no repository.
fn instruction_folders(here: &Path) -> Vec<(PathBuf, String)> {
    let mut folders = vec![(here.to_path_buf(), String::new())];
    if here.join(".git").exists() {
        return folders;
    }
    let Some(root) = super::git_root_above(here) else {
        return folders;
    };
    let mut d = here.to_path_buf();
    let mut up = String::new();
    while d != root && d.pop() {
        up.push_str("../");
        folders.push((d.clone(), up.clone()));
    }
    folders
}

/// `d978` (`q739`): what Claude Code's instruction file says reaches Codex
/// only through its own configuration, so a folder with that file and none
/// of Codex's is told so, and pointed at the tree, which the brief hands to
/// both. Presence alone: neither file is ever opened (`d422`), and with
/// both there nothing is said, since whether one repeats the other is
/// content.
fn claude_only_paragraph(here: &Path) -> Option<String> {
    let folders = instruction_folders(here);
    let has_codex_file = folders
        .iter()
        .any(|(d, _)| CODEX_INSTRUCTIONS.iter().any(|f| d.join(f).is_file()));
    if has_codex_file {
        return None;
    }
    let (found, name) = folders.iter().find_map(|(d, up)| {
        CLAUDE_INSTRUCTIONS
            .iter()
            .find(|f| d.join(f).is_file())
            .map(|f| (format!("{up}{f}"), f.rsplit('/').next().unwrap_or(f)))
    })?;
    Some(format!(
        "Codex finds no AGENTS.md here, only {found}. It reads {name} only when its own \
         configuration names it as a fallback, so what {found} says may not reach a Codex \
         session in this folder. What governs this project reaches Codex from the tree, \
         which the brief hands to every session: if {found} holds rules or decisions the \
         tree does not have yet, the vivac-migrate skill brings them in. A copy in AGENTS.md \
         would drift away from it."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Windows path is the ordinary case: no single quote in it, so the
    /// literal-string form applies and every backslash survives exactly
    /// once. Doubling it would be the basic-string escape, and this is not
    /// a basic string.
    #[test]
    fn a_path_with_no_single_quote_is_wrapped_in_single_quotes_untouched() {
        let path = r"C:\Users\someone\project";
        assert_eq!(quoted_path(path), r"'C:\Users\someone\project'");
    }

    /// The one case a literal string cannot hold: TOML forbids a single
    /// quote inside one, so this falls back to a basic string, and a basic
    /// string escapes both the quote and every backslash beside it.
    #[test]
    fn a_path_with_a_single_quote_falls_back_to_an_escaped_basic_string() {
        let path = r"C:\Users\o'someone\project";
        assert_eq!(quoted_path(path), r#""C:\\Users\\o'someone\\project""#);
    }

    /// The rule that actually keeps the line valid TOML, checked against
    /// both shapes at once rather than trusted from the two cases above:
    /// whatever `quoted_path` returns, a basic (double-quoted) result never
    /// leaves a lone backslash behind once every doubled pair is accounted
    /// for.
    #[test]
    fn the_result_never_leaves_a_bare_backslash_inside_double_quotes() {
        for path in [
            r"C:\Users\someone\project",
            r"C:\Users\o'someone\project",
            "/home/someone/project",
            "/home/o'someone/project",
        ] {
            let quoted = quoted_path(path);
            let Some(inner) = quoted.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
                continue;
            };
            let stripped_of_escaped_pairs = inner.replace("\\\\", "");
            assert!(
                !stripped_of_escaped_pairs.contains('\\'),
                "{quoted:?} leaves a backslash TOML would read as a bad escape"
            );
        }
    }

    // -----------------------------------------------------------------------
    // `config_state`: the four states and the fifth rejection, decided by
    // scanning lines rather than parsing TOML (`t592` tranche 2, piece B).
    // -----------------------------------------------------------------------

    #[test]
    fn config_state_reads_both_markers_as_already() {
        let existing = format!("{CONFIG_OPEN_MARKER}\nsomething\n{CONFIG_CLOSE_MARKER}\n");
        assert!(matches!(
            config_state(&existing, CONFIG_LABEL),
            Ok(ConfigState::Already)
        ));
    }

    #[test]
    fn config_state_reads_neither_marker_as_append() {
        assert!(matches!(
            config_state("[other]\nkey = 1\n", CONFIG_LABEL),
            Ok(ConfigState::Append)
        ));
    }

    #[test]
    fn config_state_rejects_an_opening_marker_with_no_closing_one() {
        let existing = format!("{CONFIG_OPEN_MARKER}\nsomething\n");
        let err = config_state(&existing, CONFIG_LABEL).unwrap_err();
        assert!(err.contains(CONFIG_LABEL), "{err}");
        assert!(err.contains("closing"), "{err}");
    }

    #[test]
    fn config_state_rejects_a_closing_marker_with_no_opening_one() {
        let existing = format!("something\n{CONFIG_CLOSE_MARKER}\n");
        let err = config_state(&existing, CONFIG_LABEL).unwrap_err();
        assert!(err.contains(CONFIG_LABEL), "{err}");
        assert!(err.contains("opening"), "{err}");
    }

    #[test]
    fn config_state_rejects_a_foreign_mcp_servers_vivac_table() {
        let existing = "[mcp_servers.vivac]\ncommand = \"something-else\"\n";
        let err = config_state(existing, CONFIG_LABEL).unwrap_err();
        assert!(err.contains(CONFIG_LABEL), "{err}");
        assert!(err.contains("[mcp_servers.vivac]"), "{err}");
    }

    #[test]
    fn append_config_adds_a_blank_line_then_the_block() {
        let existing = "# hand-written\n";
        let after = append_config(existing);
        assert_eq!(after, format!("# hand-written\n\n{CONFIG_CONTENT}"));
    }

    #[test]
    fn append_config_adds_the_missing_newline_before_the_blank_line() {
        let existing = "# hand-written, no trailing newline";
        let after = append_config(existing);
        assert_eq!(
            after,
            format!("# hand-written, no trailing newline\n\n{CONFIG_CONTENT}")
        );
    }
}
