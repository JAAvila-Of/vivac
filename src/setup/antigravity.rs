//! Antigravity, the third harness `vivac setup` knows.
//!
//! The CLI, the app and the editor read the same `.agents/` folder of a project,
//! so the same three pieces `codex.rs` writes go there: the MCP server in
//! `.agents/mcp_config.json`, the three session hooks as one named group in
//! `.agents/hooks.json`, and the skills in `.agents/skills/`, which are
//! the very files `setup codex` writes there (`t4179`).
//!
//! Merging and `--undo` keep the promises of the other two harnesses: each
//! file is created, added to, or left alone because it already has what this
//! run would write, and `--undo` takes off exactly what was written.
//!
//! The skills are shared. Whichever of the harnesses is undone leaves them
//! while another is still set up, and [`installed`] is how the others ask.

use super::claude_code::{
    close_with, mcp_state, not_object_conflict, print_plan, read_json, remove_if_empty,
    skill_fingerprint_intact, skill_state, skill_text, unreadable_conflict, McpState, SkillState,
    DRY_RUN_LINE, TRAILING_PARAGRAPH,
};
use super::json::{self, Value};
use super::tree;
use crate::args::Args;
use crate::failure::Failure;
use crate::output::outln;
use crate::plan::{heading, render_items, PlanItem};
use crate::style::Stream;
use std::path::{Path, PathBuf};

const MCP_LABEL: &str = ".agents/mcp_config.json";
const HOOKS_LABEL: &str = ".agents/hooks.json";
const GROUP: &str = "vivac";
pub(super) const HOOK_TIMEOUT: u64 = 30;

const SESSION_START_COMMAND: &str = "vivac session start --hook --context antigravity";
const SESSION_PROMPT_COMMAND: &str = "vivac session prompt --hook --context antigravity";
const SESSION_END_COMMAND: &str = "vivac session end --hook --context antigravity";

/// The three events of the group, each with the command it runs.
pub(super) const EVENTS: [(&str, &str); 3] = [
    ("SessionStart", SESSION_START_COMMAND),
    ("PreInvocation", SESSION_PROMPT_COMMAND),
    ("Stop", SESSION_END_COMMAND),
];

fn our_group() -> Value {
    let mut group = vec![("enabled", Value::Bool(true))];
    for (event, command) in EVENTS {
        group.push((
            event,
            Value::Array(vec![Value::object(vec![
                ("type", Value::str("command")),
                ("command", Value::str(command)),
                ("timeout", Value::Number(HOOK_TIMEOUT.into())),
            ])]),
        ));
    }
    Value::object(group)
}

fn our_server() -> Value {
    Value::object(vec![
        ("command", Value::str("vivac")),
        ("args", Value::Array(vec![Value::str("mcp")])),
    ])
}

/// Whether `a` and `b` hold the same JSON, whatever the order of an
/// object's keys.
fn same(a: &Value, b: &Value) -> bool {
    json::extends(a, b) && json::extends(b, a)
}

enum GroupState {
    Missing,
    Ours,
    /// A group called `vivac` that holds anything else.
    Foreign,
}

fn group_state(root: &Value) -> GroupState {
    match root.get(GROUP) {
        None => GroupState::Missing,
        Some(group) if same(group, &our_group()) => GroupState::Ours,
        Some(_) => GroupState::Foreign,
    }
}

/// Whether the hook group setup writes is there, as written. The other
/// harnesses ask before they take the shared skills away.
pub(super) fn installed(here: &Path) -> bool {
    let hooks = read_json(&paths(here).hooks);
    hooks
        .value
        .is_some_and(|root| matches!(group_state(&root), GroupState::Ours))
}

/// `root` without the group setup wrote.
fn without_our_group(root: &Value) -> Value {
    let mut root = root.clone();
    if let Some(fields) = root.as_object_mut() {
        fields.retain(|(key, _)| key != GROUP);
    }
    root
}

/// `root` without the server setup wrote, and without `mcpServers` once that
/// leaves it empty.
fn without_our_server(root: &Value) -> Value {
    let mut root = root.clone();
    let Some(mut servers) = root.get("mcpServers").cloned() else {
        return root;
    };
    if let Some(fields) = servers.as_object_mut() {
        fields.retain(|(key, _)| key != "vivac");
    }
    if servers
        .as_object()
        .is_some_and(<[(String, Value)]>::is_empty)
    {
        if let Some(fields) = root.as_object_mut() {
            fields.retain(|(key, _)| key != "mcpServers");
        }
    } else {
        root.set("mcpServers", servers);
    }
    root
}

fn servers_conflict() -> String {
    format!(
        "  {MCP_LABEL} has an \"mcpServers\" entry that is not an object, so setup\n  \
         will not touch it: it could only overwrite it."
    )
}

fn name_conflict(command_and_args: &str) -> String {
    format!(
        "  {MCP_LABEL} already has a server called \"vivac\", and it does not run\n  \
         vivac mcp:\n      {command_and_args}\n  \
         setup never rewrites an entry it did not write. Rename or remove that\n  \
         one, then run setup again."
    )
}

fn group_conflict() -> String {
    format!(
        "  {HOOKS_LABEL} already has a group called \"vivac\" that setup did not\n  \
         write, and setup never rewrites a group it did not write. Rename or\n  \
         remove it, then run setup again."
    )
}

struct Paths {
    mcp: PathBuf,
    hooks: PathBuf,
}

fn paths(root: &Path) -> Paths {
    Paths {
        mcp: root.join(".agents").join("mcp_config.json"),
        hooks: root.join(".agents").join("hooks.json"),
    }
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

/// Which of the files a run creates, adds to or leaves alone.
pub(super) fn verb(exists: bool, needs_write: bool) -> &'static str {
    match (exists, needs_write) {
        (_, false) => "keep",
        (true, true) => "add",
        (false, true) => "create",
    }
}

pub(super) fn migration_skill_item(state: &SkillState) -> PlanItem {
    let (verb, what) = match state {
        SkillState::Missing => ("create", "how an agent brings another memory into vivac"),
        SkillState::Replaceable => ("replace", "the copy an earlier vivac wrote"),
        SkillState::Same => ("keep", "already there"),
        SkillState::Conflict => unreachable!("a skill conflict never reaches the plan"),
    };
    PlanItem::new(verb, super::codex::SKILL_LABEL, what)
}

fn apply(roots: &super::Roots, a: &Args) -> Result<i32, Failure> {
    let here = &roots.here;
    let target = paths(here);
    let mcp = read_json(&target.mcp);
    let hooks = read_json(&target.hooks);
    let skill_path = here.join(super::codex::SKILL_LABEL);
    let skill_raw = std::fs::read_to_string(&skill_path).ok();
    let agents_skill = super::agents_skill::Skill::read(here, super::agents_skill::CODEX_LABEL);
    let artifacts_skill = super::artifacts_skill::read(here, super::artifacts_skill::CODEX_LABEL);

    let mut conflicts: Vec<String> = Vec::new();
    if let Some(conflict) = agents_skill.conflict() {
        conflicts.push(conflict);
    }
    if let Some(conflict) = artifacts_skill.conflict() {
        conflicts.push(conflict);
    }
    for (label, file) in [(MCP_LABEL, &mcp), (HOOKS_LABEL, &hooks)] {
        if let Some((line, col)) = file.parse_error {
            conflicts.push(unreadable_conflict(label, line, col));
        } else if file.not_object {
            conflicts.push(not_object_conflict(label));
        }
    }

    let mcp_root = mcp.value.clone().unwrap_or_else(|| Value::object(vec![]));
    let hooks_root = hooks.value.clone().unwrap_or_else(|| Value::object(vec![]));
    // Past the refusals above both files hold an object, or are not there.
    let mut server_state = McpState::Missing;
    if mcp_root
        .get("mcpServers")
        .is_some_and(|servers| !servers.is_object())
    {
        conflicts.push(servers_conflict());
    } else {
        server_state = mcp_state(&mcp_root);
        if let McpState::NameTaken(command) = &server_state {
            conflicts.push(name_conflict(command));
        }
    }
    let group = group_state(&hooks_root);
    if matches!(group, GroupState::Foreign) {
        conflicts.push(group_conflict());
    }

    let skill_file_state = match &skill_raw {
        None => SkillState::Missing,
        Some(text) => skill_state(text),
    };
    if matches!(skill_file_state, SkillState::Conflict) {
        conflicts.push(super::codex::skill_conflict());
    }

    if !conflicts.is_empty() {
        let mut msg = conflicts.join("\n\n");
        msg.push_str("\n\n  Nothing written.");
        return Err(Failure::Model(msg));
    }

    let mcp_missing = matches!(server_state, McpState::Missing);
    let group_missing = matches!(group, GroupState::Missing);
    let skill_missing_or_replaceable = matches!(
        skill_file_state,
        SkillState::Missing | SkillState::Replaceable
    );

    let nothing_to_write = !mcp_missing
        && !group_missing
        && !skill_missing_or_replaceable
        && !agents_skill.needs_write()
        && !artifacts_skill.needs_write();

    let mut mcp_item = PlanItem::new(
        verb(mcp.exists, mcp_missing),
        MCP_LABEL,
        if mcp_missing {
            "the \"vivac\" server"
        } else {
            "already has the \"vivac\" server"
        },
    );
    if mcp_missing {
        mcp_item = mcp_item.with_sub("run", "vivac mcp");
    }
    let mut hooks_item = PlanItem::new(
        verb(hooks.exists, group_missing),
        HOOKS_LABEL,
        if group_missing {
            "the \"vivac\" hook group"
        } else {
            "already has the \"vivac\" hook group"
        },
    );
    if group_missing {
        for (event, command) in EVENTS {
            hooks_item = hooks_item.with_sub(event, command);
        }
    }
    let plan_block = format!(
        "{}{}",
        heading(Stream::Out, "vivac setup antigravity", here),
        render_items(
            Stream::Out,
            &[
                mcp_item,
                hooks_item,
                migration_skill_item(&skill_file_state),
                agents_skill.plan(),
                artifacts_skill.plan(),
            ],
        )
    );

    if a.has("dry-run") {
        outln!(
            "{}",
            close_with(&format!("{plan_block}\n{TRAILING_PARAGRAPH}"), DRY_RUN_LINE)
        );
        return Ok(0);
    }

    if nothing_to_write {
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
            super::artifacts_skill::advice(super::Harness::Antigravity)
        );
        return Ok(0);
    }

    if !a.has("yes") && !super::stdin_is_terminal() {
        return Err(Failure::Model(super::no_terminal_text(
            super::Harness::Antigravity,
            a,
        )));
    }

    print_plan(&format!("{plan_block}\n{TRAILING_PARAGRAPH}"));
    let proceed = a.has("yes") || super::ask("\nWrite it? [y/N] ");
    if !proceed {
        outln!("\nNothing written.");
        return Ok(0);
    }

    let mut writes = Vec::new();
    if mcp_missing {
        let mut new_mcp = mcp_root.clone();
        let mut servers = new_mcp
            .get("mcpServers")
            .cloned()
            .unwrap_or_else(|| Value::object(vec![]));
        servers.set("vivac", our_server());
        new_mcp.set("mcpServers", servers);
        writes.push(json_write(&target.mcp, &mcp, &mcp_root, &new_mcp));
    }
    if group_missing {
        let mut new_hooks = hooks_root.clone();
        new_hooks.set(GROUP, our_group());
        writes.push(json_write(&target.hooks, &hooks, &hooks_root, &new_hooks));
    }
    if skill_missing_or_replaceable {
        writes.push(super::PlannedWrite::write(
            skill_path,
            skill_text(),
            skill_raw.clone().map(String::into_bytes),
        ));
    }
    agents_skill.write(&mut writes);
    artifacts_skill.write(&mut writes);
    super::commit(&writes)?;

    tree::note_registry(roots);

    print!("\n{}", written_text());
    print!("{}", super::claude_code::migrate_advice(roots));
    print!(
        "{}",
        super::artifacts_skill::advice(super::Harness::Antigravity)
    );
    Ok(0)
}

/// The write of a JSON file that grows from `before` to `after`, in the
/// file's own indent and line ending, and checked afterwards to hold
/// everything it held.
pub(super) fn json_write(
    path: &Path,
    file: &super::claude_code::JsonFile,
    before: &Value,
    after: &Value,
) -> super::PlannedWrite {
    let rendered = json::finalize(
        &json::render(after, &file.indent),
        file.eol,
        file.trailing_newline,
    );
    let before = before.clone();
    super::PlannedWrite {
        path: path.to_path_buf(),
        action: super::Action::Write(rendered),
        original: file.exists.then(|| file.raw.clone().into_bytes()),
        preserved: Some(Box::new(move |updated| json::extends(&before, updated))),
    }
}

/// The write that takes setup's part off a JSON file, or removes the file
/// when nothing else is left in it.
pub(super) fn json_removal(
    path: &Path,
    file: &super::claude_code::JsonFile,
    before: &Value,
    after: &Value,
) -> super::PlannedWrite {
    let original = file.raw.clone().into_bytes();
    if after.as_object().is_some_and(<[(String, Value)]>::is_empty) {
        return super::PlannedWrite::delete(path.to_path_buf(), original);
    }
    let rendered = json::finalize(
        &json::render(after, &file.indent),
        file.eol,
        file.trailing_newline,
    );
    let before = before.clone();
    super::PlannedWrite {
        path: path.to_path_buf(),
        action: super::Action::Write(rendered),
        original: Some(original),
        preserved: Some(Box::new(move |updated| {
            json::contained_in(updated, &before)
        })),
    }
}

/// `--undo`: takes off what this harness wrote and leaves the rest. Like the
/// other harnesses' it reads `here` alone: undoing what an earlier setup
/// wrote is always safe, whatever the tree above is doing.
fn undo(here: &Path, a: &Args) -> Result<i32, Failure> {
    let target = paths(here);
    let mcp = read_json(&target.mcp);
    let hooks = read_json(&target.hooks);
    let skill_path = here.join(super::codex::SKILL_LABEL);
    let skill_raw = std::fs::read_to_string(&skill_path).ok();
    let agents_skill = super::agents_skill::Skill::read(here, super::agents_skill::CODEX_LABEL);
    let artifacts_skill = super::artifacts_skill::read(here, super::artifacts_skill::CODEX_LABEL);

    let mut conflicts: Vec<String> = Vec::new();
    for (label, file) in [(MCP_LABEL, &mcp), (HOOKS_LABEL, &hooks)] {
        if let Some((line, col)) = file.parse_error {
            conflicts.push(unreadable_conflict(label, line, col));
        } else if file.not_object {
            conflicts.push(not_object_conflict(label));
        }
    }
    if !conflicts.is_empty() {
        let mut msg = conflicts.join("\n\n");
        msg.push_str("\n\n  Nothing written.");
        return Err(Failure::Model(msg));
    }

    let mcp_root = mcp.value.clone().unwrap_or_else(|| Value::object(vec![]));
    let hooks_root = hooks.value.clone().unwrap_or_else(|| Value::object(vec![]));
    let server_ours = mcp.exists
        && mcp_root.get("mcpServers").is_some_and(Value::is_object)
        && matches!(mcp_state(&mcp_root), McpState::Ours);
    let group = group_state(&hooks_root);
    let group_ours = hooks.exists && matches!(group, GroupState::Ours);

    // The skills are the other harnesses' too: they stay while one is set up.
    let shared_reason = super::skills_shared_with(here, super::Harness::Antigravity);
    let shared = shared_reason.is_some();
    let skill_intact = skill_raw.as_deref().is_some_and(skill_fingerprint_intact);
    let skill_ours = !shared && skill_intact;
    let agents_ours = !shared && agents_skill.ours();
    let artifacts_ours = !shared && artifacts_skill.ours();

    if !server_ours && !group_ours && !skill_ours && !agents_ours && !artifacts_ours {
        outln!("Nothing to undo: none of what setup writes is here.");
        return Ok(0);
    }

    let after_mcp = without_our_server(&mcp_root);
    let after_hooks = without_our_group(&hooks_root);
    let is_empty = |value: &Value| value.as_object().is_some_and(<[(String, Value)]>::is_empty);

    let mcp_item = if server_ours && is_empty(&after_mcp) {
        PlanItem::new(
            "remove",
            MCP_LABEL,
            "the \"vivac\" server; nothing else is left, so it goes",
        )
    } else if server_ours {
        PlanItem::new("remove", MCP_LABEL, "the \"vivac\" server")
    } else {
        PlanItem::new("keep", MCP_LABEL, "left as it is")
    };
    let hooks_item = if group_ours && is_empty(&after_hooks) {
        PlanItem::new(
            "remove",
            HOOKS_LABEL,
            "the \"vivac\" hook group; nothing else is left, so it goes",
        )
    } else if group_ours {
        PlanItem::new("remove", HOOKS_LABEL, "the \"vivac\" hook group")
    } else if matches!(group, GroupState::Foreign) {
        PlanItem::new(
            "keep",
            HOOKS_LABEL,
            "a \"vivac\" group setup did not write; left as it is",
        )
    } else {
        PlanItem::new("keep", HOOKS_LABEL, "left as it is")
    };
    let skill_item = if skill_ours {
        PlanItem::new("remove", super::codex::SKILL_LABEL, "the skill setup wrote")
    } else if shared && skill_intact {
        PlanItem::new(
            "keep",
            super::codex::SKILL_LABEL,
            shared_reason.as_deref().unwrap_or_default(),
        )
    } else if skill_raw.is_some() {
        PlanItem::new(
            "keep",
            super::codex::SKILL_LABEL,
            "changed since setup wrote it; left as it is",
        )
    } else {
        PlanItem::new("keep", super::codex::SKILL_LABEL, "left as it is")
    };
    let mut s = heading(Stream::Out, "vivac setup antigravity --undo", here);
    s.push_str(&render_items(
        Stream::Out,
        &[
            mcp_item,
            hooks_item,
            skill_item,
            if shared {
                agents_skill.shared_plan(shared_reason.as_deref().unwrap_or_default())
            } else {
                agents_skill.undo_plan()
            },
            if shared {
                artifacts_skill.shared_plan(shared_reason.as_deref().unwrap_or_default())
            } else {
                artifacts_skill.undo_plan()
            },
        ],
    ));

    if a.has("dry-run") {
        outln!("{}", close_with(&s, DRY_RUN_LINE));
        return Ok(0);
    }

    if !a.has("yes") && !super::stdin_is_terminal() {
        return Err(Failure::Model(super::no_terminal_text(
            super::Harness::Antigravity,
            a,
        )));
    }

    print_plan(&s);
    let proceed = a.has("yes") || super::ask("\nUndo it? [y/N] ");
    if !proceed {
        outln!("\nNothing written.");
        return Ok(0);
    }

    let mut writes = Vec::new();
    if server_ours {
        writes.push(json_removal(&target.mcp, &mcp, &mcp_root, &after_mcp));
    }
    if group_ours {
        writes.push(json_removal(
            &target.hooks,
            &hooks,
            &hooks_root,
            &after_hooks,
        ));
    }
    if skill_ours {
        writes.push(super::PlannedWrite::delete(
            skill_path,
            skill_raw.clone().unwrap().into_bytes(),
        ));
    }
    if !shared {
        agents_skill.delete(&mut writes);
        artifacts_skill.delete(&mut writes);
    }
    super::commit(&writes)?;
    if !shared {
        agents_skill.clean_empty_directory();
        artifacts_skill.clean_empty_directory();
    }
    if skill_ours {
        remove_if_empty(here.join(super::codex::SKILL_LABEL).parent());
    }

    outln!("\nUndone. The tree in .vivac/ is untouched.");
    Ok(0)
}

const FILES_PARAGRAPH: &str =
    "The server entry and the hooks file are plain files in this project: commit them if \
     everyone who works here uses vivac, and keep them out of version control if only you \
     do.";

const SESSION_PARAGRAPH: &str =
    "Open a new Antigravity conversation in this folder: the CLI, the app and the IDE read \
     the same .agents/ folder. The brief arrives when the conversation starts, and each \
     turn adds only what is new.";

/// A conversation picked up again has no event of its own, and neither does
/// `/compact`, so nothing is delivered again.
const CONTINUATION_PARAGRAPH: &str =
    "A resumed conversation is handed nothing new: what was injected when it started stays \
     in its history. /compact replaces that history with a summary the model writes, which \
     may not keep the brief whole. After either, ask the agent to call vivac_brief.";

fn written_text() -> String {
    format!(
        "{}\n",
        [
            crate::style::good(Stream::Out, "Written."),
            FILES_PARAGRAPH.to_string(),
            SESSION_PARAGRAPH.to_string(),
            CONTINUATION_PARAGRAPH.to_string(),
        ]
        .join("\n\n")
    )
}
