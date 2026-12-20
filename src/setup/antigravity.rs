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
    close_with, describe_command, is_vivac_command, not_object_conflict, print_plan, read_json,
    remove_if_empty, skill_fingerprint_intact, skill_state, skill_text, unreadable_conflict,
    SkillState, DRY_RUN_LINE, TRAILING_PARAGRAPH,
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
const ALLOW_LABEL: &str = "../antigravity-cli/settings.json";
const ALLOW_WHAT: &str = "vivac's tree-writing tools, allowed without asking";

/// The tools that write to the tree, as Antigravity's CLI names them in its
/// `permissions.allow` list. Never a wildcard, never the other tools.
const ALLOWED_TOOLS: [&str; 8] = [
    "add", "decide", "done", "note", "park", "pop", "push", "save",
];

fn allow_rule(tool: &str) -> String {
    format!("mcp(vivac/vivac_{tool})")
}
pub(super) const HOOK_TIMEOUT: u64 = 30;

const SESSION_START_COMMAND: &str = "vivac session start --hook --context antigravity";
const SESSION_PROMPT_COMMAND: &str = "vivac session prompt --hook --context antigravity";
const SESSION_END_COMMAND: &str = "vivac session end --hook --context antigravity";

/// The three events of the group that are written flat, each with the command
/// it runs.
pub(super) const EVENTS: [(&str, &str); 3] = [
    ("SessionStart", SESSION_START_COMMAND),
    ("PreInvocation", SESSION_PROMPT_COMMAND),
    ("Stop", SESSION_END_COMMAND),
];

/// The fourth event, which Antigravity only fires from an entry with a
/// matcher: its entries are groups of hooks, not hooks (`d4605`).
pub(super) const TOOL_EVENT: &str = "PreToolUse";
pub(super) const TOOL_COMMAND: &str = "vivac session tool --hook --context antigravity";
/// The tool that reads a file, and the one that runs a command, which can read
/// a file by any name.
pub(super) const TOOL_MATCHER: &str = "read_file|run_command";

fn flat_entry(command: &str) -> Value {
    Value::object(vec![
        ("type", Value::str("command")),
        ("command", Value::str(command)),
        ("timeout", Value::Number(HOOK_TIMEOUT.into())),
    ])
}

/// The group an earlier setup wrote: the three flat events, with no tool hook.
fn previous_group() -> Value {
    let mut group = vec![("enabled", Value::Bool(true))];
    for (event, command) in EVENTS {
        group.push((event, Value::Array(vec![flat_entry(command)])));
    }
    Value::object(group)
}

fn our_group() -> Value {
    let mut group = match previous_group() {
        Value::Object(fields) => fields,
        _ => unreachable!("a group is an object"),
    };
    group.push((
        TOOL_EVENT.to_string(),
        Value::Array(vec![Value::object(vec![
            ("matcher", Value::str(TOOL_MATCHER)),
            ("hooks", Value::Array(vec![flat_entry(TOOL_COMMAND)])),
        ])]),
    ));
    Value::Object(group)
}

/// What a project's server runs, and what every earlier vivac wrote at the
/// user level too.
const PLAIN_SERVER_ARGS: [&str; 1] = ["mcp"];

/// What the user-level server runs (`d4551`): the app starts it once, outside
/// any tree, and the flag is what makes it resolve a tree on every call.
const USER_SERVER_ARGS: [&str; 3] = ["mcp", "--context", "antigravity"];

fn server_args(place: &Place) -> &'static [&'static str] {
    if place.home {
        &USER_SERVER_ARGS
    } else {
        &PLAIN_SERVER_ARGS
    }
}

fn args_value(args: &[&str]) -> Value {
    Value::Array(args.iter().map(|word| Value::str(word)).collect())
}

fn our_server(place: &Place) -> Value {
    Value::object(vec![
        ("command", Value::str("vivac")),
        ("args", args_value(server_args(place))),
    ])
}

/// What `mcpServers` holds about vivac's own server.
enum ServerState {
    Missing,
    Ours,
    /// At the user level, the entry an earlier vivac wrote: it runs plain
    /// `vivac mcp`, which the app shows with no tools. Setup's own, so it is
    /// replaced rather than refused.
    Stale,
    /// Written by setup under a name of the person's own; left as it is.
    OtherName,
    NameTaken(String),
}

/// Whether `entry` runs vivac with exactly `args`.
fn runs_vivac(entry: &Value, args: &[&str]) -> bool {
    let is_vivac = entry
        .get("command")
        .and_then(Value::as_str)
        .is_some_and(is_vivac_command);
    let same_args = entry
        .get("args")
        .and_then(Value::as_array)
        .is_some_and(|given| {
            given.len() == args.len()
                && given
                    .iter()
                    .zip(args)
                    .all(|(word, want)| word.as_str() == Some(want))
        });
    is_vivac && same_args
}

fn server_state_of(root: &Value, place: &Place) -> ServerState {
    let Some(servers) = root.get("mcpServers").and_then(Value::as_object) else {
        return ServerState::Missing;
    };
    let current = server_args(place);
    let ours = |entry: &Value| {
        runs_vivac(entry, current) || (place.home && runs_vivac(entry, &PLAIN_SERVER_ARGS))
    };
    if let Some((_, entry)) = servers.iter().find(|(key, _)| key == "vivac") {
        return if runs_vivac(entry, current) {
            ServerState::Ours
        } else if ours(entry) {
            ServerState::Stale
        } else {
            ServerState::NameTaken(describe_command(entry))
        };
    }
    servers
        .iter()
        .find(|(_, entry)| ours(entry))
        .map_or(ServerState::Missing, |_| ServerState::OtherName)
}

/// Whether `a` and `b` hold the same JSON, whatever the order of an
/// object's keys.
fn same(a: &Value, b: &Value) -> bool {
    json::extends(a, b) && json::extends(b, a)
}

enum GroupState {
    Missing,
    Ours,
    /// The group an earlier setup wrote, which has no tool hook. Setup's own,
    /// so it is replaced rather than refused.
    Previous,
    /// A group called `vivac` that holds anything else.
    Foreign,
}

fn group_state(root: &Value) -> GroupState {
    match root.get(GROUP) {
        None => GroupState::Missing,
        Some(group) if same(group, &our_group()) => GroupState::Ours,
        Some(group) if same(group, &previous_group()) => GroupState::Previous,
        Some(_) => GroupState::Foreign,
    }
}

/// Whether the hook group setup writes is there, as written. The other
/// harnesses ask before they take the shared skills away.
pub(super) fn installed(here: &Path) -> bool {
    let hooks = read_json(&paths(here, &PROJECT).hooks);
    hooks
        .value
        .is_some_and(|root| matches!(group_state(&root), GroupState::Ours | GroupState::Previous))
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
/// leaves it empty, unless `keep_servers` says the empty object stays.
fn without_our_server(root: &Value, keep_servers: bool) -> Value {
    let mut root = root.clone();
    let Some(mut servers) = root.get("mcpServers").cloned() else {
        return root;
    };
    if let Some(fields) = servers.as_object_mut() {
        fields.retain(|(key, _)| key != "vivac");
    }
    if !keep_servers
        && servers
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

fn servers_conflict(label: &str) -> String {
    format!(
        "  {label} has an \"mcpServers\" entry that is not an object, so setup\n  \
         will not touch it: it could only overwrite it."
    )
}

fn name_conflict(label: &str, command_and_args: &str, place: &Place) -> String {
    let runs = format!("vivac {}", server_args(place).join(" "));
    format!(
        "  {label} already has a server called \"vivac\", and it does not run\n  \
         {runs}:\n      {command_and_args}\n  \
         setup never rewrites an entry it did not write. Rename or remove that\n  \
         one, then run setup again."
    )
}

fn permissions_conflict() -> String {
    format!(
        "  {ALLOW_LABEL} has a \"permissions\" entry setup cannot read as rules, so setup will not add to it."
    )
}

fn group_conflict(label: &str) -> String {
    format!(
        "  {label} already has a group called \"vivac\" that setup did not\n  \
         write, and setup never rewrites a group it did not write. Rename or\n  \
         remove it, then run setup again."
    )
}

struct Paths {
    mcp: PathBuf,
    hooks: PathBuf,
    skill: PathBuf,
}

/// Where a harness-setup run reads and writes: a project's `.agents/` folder,
/// or Antigravity's own configuration folder, which holds the same three
/// pieces with other names.
pub(super) struct Place {
    mcp: &'static str,
    hooks: &'static str,
    skill: &'static str,
    agents_label: &'static str,
    artifacts_label: &'static str,
    /// The person's own configuration folder rather than a project. A file
    /// there that setup leaves empty stays, a server file with nothing in
    /// it is a server file with no servers, a file that is a link is written
    /// through, and the skills are Antigravity's alone.
    home: bool,
}

pub(super) const PROJECT: Place = Place {
    mcp: MCP_LABEL,
    hooks: HOOKS_LABEL,
    skill: super::codex::SKILL_LABEL,
    agents_label: super::agents_skill::CODEX_LABEL,
    artifacts_label: super::artifacts_skill::CODEX_LABEL,
    home: false,
};

pub(super) const USER: Place = Place {
    mcp: "mcp_config.json",
    hooks: "hooks.json",
    skill: "skills/vivac-migrate/SKILL.md",
    agents_label: super::agents_skill::USER_LABEL,
    artifacts_label: super::artifacts_skill::USER_LABEL,
    home: true,
};

fn paths(root: &Path, place: &Place) -> Paths {
    Paths {
        mcp: root.join(place.mcp),
        hooks: root.join(place.hooks),
        skill: root.join(place.skill),
    }
}

/// The file `path` stands for, when it is a link: setup writes to what the
/// link points at, so the link itself stays a link.
fn through_link(path: &Path, label: &str) -> Result<PathBuf, String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            std::fs::canonicalize(path).map_err(|_| {
                format!(
                    "  {label} is a link that points nowhere, so setup will not write\n  \
                     through it."
                )
            })
        }
        _ => Ok(path.to_path_buf()),
    }
}

/// [`read_json`], except that in a person's own folder a file with nothing
/// but whitespace in it holds an empty object.
fn read_config(path: &Path, place: &Place) -> super::claude_code::JsonFile {
    let mut file = read_json(path);
    if place.home && file.exists && file.raw.trim().is_empty() {
        file.value = Some(Value::object(vec![]));
        file.parse_error = None;
        file.not_object = false;
    }
    file
}

/// Whether the hook group and the server setup writes are both there, as
/// written, in the folder `place` names.
pub(super) fn intact_in(here: &Path, place: &Place) -> bool {
    let target = paths(here, place);
    let group = read_config(&target.hooks, place)
        .value
        .is_some_and(|root| matches!(group_state(&root), GroupState::Ours));
    group && server_in(&target.mcp, place)
}

fn server_in(path: &Path, place: &Place) -> bool {
    read_config(path, place).value.is_some_and(|root| {
        root.get("mcpServers").is_some_and(Value::is_object)
            && matches!(server_state_of(&root, place), ServerState::Ours)
    })
}

/// Whether the user-level server file holds the entry an earlier vivac
/// wrote, which `vivac setup antigravity --user` replaces.
pub(super) fn server_stale_in(here: &Path, place: &Place) -> bool {
    read_config(&paths(here, place).mcp, place)
        .value
        .is_some_and(|root| {
            root.get("mcpServers").is_some_and(Value::is_object)
                && matches!(server_state_of(&root, place), ServerState::Stale)
        })
}

/// Whether a project holds either piece of the project setup: the hook
/// group or the server.
pub(super) fn has_project_setup(here: &Path) -> bool {
    installed(here) || server_in(&paths(here, &PROJECT).mcp, &PROJECT)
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

pub(super) fn migration_skill_item_at(state: &SkillState, label: &str) -> PlanItem {
    let (verb, what) = match state {
        SkillState::Missing => ("create", "how an agent brings another memory into vivac"),
        SkillState::Replaceable => ("replace", "the copy an earlier vivac wrote"),
        SkillState::Same => ("keep", "already there"),
        SkillState::Conflict => unreachable!("a skill conflict never reaches the plan"),
    };
    PlanItem::new(verb, label, what)
}

fn nothing_written(conflicts: &[String]) -> Failure {
    let mut message = conflicts.join("\n\n");
    message.push_str("\n\n  Nothing written.");
    Failure::Model(message)
}

/// Antigravity's CLI settings, where its `permissions.allow` rules live. Only
/// the person's own folder has them, and only once the CLI has run.
struct Allow {
    path: PathBuf,
    file: super::claude_code::JsonFile,
    root: Value,
    /// The tools of ours the list already holds, and those it lacks.
    present: Vec<&'static str>,
    missing: Vec<&'static str>,
}

impl Allow {
    fn tool_names(tools: &[&str]) -> String {
        tools.join(", ")
    }

    /// The rules the file holds under `permissions.allow`, if it has them.
    fn rules(root: &Value) -> Option<&[Value]> {
        root.get("permissions")?.get("allow")?.as_array()
    }

    fn after_adding(&self) -> Value {
        let mut root = self.root.clone();
        let mut permissions = root
            .get("permissions")
            .cloned()
            .unwrap_or_else(|| Value::object(vec![]));
        let mut allow = permissions
            .get("allow")
            .cloned()
            .unwrap_or_else(|| Value::Array(vec![]));
        if let Some(rules) = allow.as_array_mut() {
            rules.extend(
                self.missing
                    .iter()
                    .map(|tool| Value::str(&allow_rule(tool))),
            );
        }
        permissions.set("allow", allow);
        root.set("permissions", permissions);
        root
    }

    fn after_taking_off(&self) -> Value {
        let ours: Vec<String> = ALLOWED_TOOLS.iter().map(|tool| allow_rule(tool)).collect();
        let mut root = self.root.clone();
        let Some(mut permissions) = root.get("permissions").cloned() else {
            return root;
        };
        let mut allow = permissions
            .get("allow")
            .cloned()
            .unwrap_or_else(|| Value::Array(vec![]));
        if let Some(rules) = allow.as_array_mut() {
            rules.retain(|rule| {
                !rule
                    .as_str()
                    .is_some_and(|text| ours.iter().any(|o| o == text))
            });
        }
        if allow.as_array().is_some_and(<[Value]>::is_empty) {
            if let Some(fields) = permissions.as_object_mut() {
                fields.retain(|(key, _)| key != "allow");
            }
        } else {
            permissions.set("allow", allow);
        }
        if permissions
            .as_object()
            .is_some_and(<[(String, Value)]>::is_empty)
        {
            if let Some(fields) = root.as_object_mut() {
                fields.retain(|(key, _)| key != "permissions");
            }
        } else {
            root.set("permissions", permissions);
        }
        root
    }
}

/// Reads Antigravity's CLI settings next to `here`. `None` when this is not
/// the person's own folder or the CLI folder is not there; `Err` holds what
/// stops setup from touching the file.
fn read_allow(here: &Path, place: &Place) -> Result<Option<Allow>, Vec<String>> {
    if !place.home {
        return Ok(None);
    }
    let Some(folder) = here.parent().map(|parent| parent.join("antigravity-cli")) else {
        return Ok(None);
    };
    if !std::fs::metadata(&folder).is_ok_and(|metadata| metadata.is_dir()) {
        return Ok(None);
    }
    let path = through_link(&folder.join("settings.json"), ALLOW_LABEL).map_err(|c| vec![c])?;
    let file = read_config(&path, place);
    if let Some((line, col)) = file.parse_error {
        return Err(vec![unreadable_conflict(ALLOW_LABEL, line, col)]);
    }
    if file.not_object {
        return Err(vec![not_object_conflict(ALLOW_LABEL)]);
    }
    let root = file.value.clone().unwrap_or_else(|| Value::object(vec![]));
    if let Some(permissions) = root.get("permissions") {
        let readable = permissions.is_object()
            && permissions
                .get("allow")
                .is_none_or(|allow| allow.as_array().is_some());
        if !readable {
            return Err(vec![permissions_conflict()]);
        }
    }
    let held = Allow::rules(&root).unwrap_or_default();
    let has = |tool: &str| {
        let rule = allow_rule(tool);
        held.iter().any(|entry| entry.as_str() == Some(&rule))
    };
    let (present, missing) = ALLOWED_TOOLS.iter().partition(|tool| has(tool));
    Ok(Some(Allow {
        path,
        file,
        root,
        present,
        missing,
    }))
}

/// Everything one setup run reads before it decides anything: the two JSON
/// files and the three skills of the layout a [`Place`] names, and the state
/// of each.
pub(super) struct Inspection {
    target: Paths,
    mcp: super::claude_code::JsonFile,
    mcp_root: Value,
    hooks: super::claude_code::JsonFile,
    hooks_root: Value,
    server_state: ServerState,
    group: GroupState,
    skill_raw: Option<String>,
    skill_file_state: SkillState,
    agents_skill: super::agents_skill::Skill,
    artifacts_skill: super::agents_skill::Skill,
    allow: Option<Allow>,
}

pub(super) fn inspect(here: &Path, place: &Place) -> Result<Inspection, Failure> {
    let mut target = paths(here, place);
    let mut conflicts: Vec<String> = Vec::new();
    let agents_skill = super::agents_skill::Skill::read(here, place.agents_label);
    let artifacts_skill = super::artifacts_skill::read(here, place.artifacts_label);
    if let Some(conflict) = agents_skill.conflict() {
        conflicts.push(conflict);
    }
    if let Some(conflict) = artifacts_skill.conflict() {
        conflicts.push(conflict);
    }
    if place.home {
        for (path, label) in [
            (&mut target.mcp, place.mcp),
            (&mut target.hooks, place.hooks),
        ] {
            match through_link(path, label) {
                Ok(resolved) => *path = resolved,
                Err(conflict) => conflicts.push(conflict),
            }
        }
    }
    let mcp = read_config(&target.mcp, place);
    let hooks = read_config(&target.hooks, place);
    let skill_raw = std::fs::read_to_string(&target.skill).ok();
    for (label, file) in [(place.mcp, &mcp), (place.hooks, &hooks)] {
        if let Some((line, col)) = file.parse_error {
            conflicts.push(unreadable_conflict(label, line, col));
        } else if file.not_object {
            conflicts.push(not_object_conflict(label));
        }
    }

    let mcp_root = mcp.value.clone().unwrap_or_else(|| Value::object(vec![]));
    let hooks_root = hooks.value.clone().unwrap_or_else(|| Value::object(vec![]));
    // Past the refusals above both files hold an object, or are not there.
    let mut server_state = ServerState::Missing;
    if mcp_root
        .get("mcpServers")
        .is_some_and(|servers| !servers.is_object())
    {
        conflicts.push(servers_conflict(place.mcp));
    } else {
        server_state = server_state_of(&mcp_root, place);
        if let ServerState::NameTaken(command) = &server_state {
            conflicts.push(name_conflict(place.mcp, command, place));
        }
    }
    let group = group_state(&hooks_root);
    if matches!(group, GroupState::Foreign) {
        conflicts.push(group_conflict(place.hooks));
    }

    let skill_file_state = match &skill_raw {
        None => SkillState::Missing,
        Some(text) => skill_state(text),
    };
    if matches!(skill_file_state, SkillState::Conflict) {
        conflicts.push(super::codex::skill_conflict_at(place.skill));
    }

    let allow = match read_allow(here, place) {
        Ok(allow) => allow,
        Err(more) => {
            conflicts.extend(more);
            None
        }
    };

    if !conflicts.is_empty() {
        return Err(nothing_written(&conflicts));
    }
    Ok(Inspection {
        target,
        mcp,
        mcp_root,
        hooks,
        hooks_root,
        server_state,
        group,
        skill_raw,
        skill_file_state,
        agents_skill,
        artifacts_skill,
        allow,
    })
}

/// What a setup run would do in `here`, written nowhere.
pub(super) fn pending(here: &Path, place: &Place) -> Result<super::Pending, Failure> {
    super::pending_of(inspect(here, place), Inspection::nothing_to_write)
}

impl Inspection {
    fn mcp_missing(&self) -> bool {
        matches!(self.server_state, ServerState::Missing)
    }

    fn mcp_stale(&self) -> bool {
        matches!(self.server_state, ServerState::Stale)
    }

    fn group_missing(&self) -> bool {
        matches!(self.group, GroupState::Missing)
    }

    fn group_previous(&self) -> bool {
        matches!(self.group, GroupState::Previous)
    }

    fn skill_missing_or_replaceable(&self) -> bool {
        matches!(
            self.skill_file_state,
            SkillState::Missing | SkillState::Replaceable
        )
    }

    fn allow_missing(&self) -> bool {
        self.allow.as_ref().is_some_and(|a| !a.missing.is_empty())
    }

    pub(super) fn nothing_to_write(&self) -> bool {
        !self.allow_missing()
            && !self.mcp_missing()
            && !self.mcp_stale()
            && !self.group_missing()
            && !self.group_previous()
            && !self.skill_missing_or_replaceable()
            && !self.agents_skill.needs_write()
            && !self.artifacts_skill.needs_write()
    }

    pub(super) fn plan_items(&self, place: &Place) -> Vec<PlanItem> {
        let mcp_missing = self.mcp_missing();
        let group_missing = self.group_missing();
        let run = format!("vivac {}", server_args(place).join(" "));
        let mcp_item = if self.mcp_stale() {
            PlanItem::new(
                "update",
                place.mcp,
                "the \"vivac\" server an earlier vivac wrote, so the app can use it",
            )
            .with_sub("run", run)
        } else {
            let item = PlanItem::new(
                verb(self.mcp.exists, mcp_missing),
                place.mcp,
                if mcp_missing {
                    "the \"vivac\" server"
                } else {
                    "already has the \"vivac\" server"
                },
            );
            if mcp_missing {
                item.with_sub("run", run)
            } else {
                item
            }
        };
        let mut hooks_item = if self.group_previous() {
            PlanItem::new(
                "update",
                place.hooks,
                "the \"vivac\" hook group an earlier vivac wrote, with the tool hook",
            )
            .with_sub(TOOL_EVENT, TOOL_COMMAND)
        } else {
            PlanItem::new(
                verb(self.hooks.exists, group_missing),
                place.hooks,
                if group_missing {
                    "the \"vivac\" hook group"
                } else {
                    "already has the \"vivac\" hook group"
                },
            )
        };
        if group_missing {
            for (event, command) in EVENTS {
                hooks_item = hooks_item.with_sub(event, command);
            }
            hooks_item = hooks_item.with_sub(TOOL_EVENT, TOOL_COMMAND);
        }
        let mut items = vec![
            mcp_item,
            hooks_item,
            migration_skill_item_at(&self.skill_file_state, place.skill),
            self.agents_skill.plan(),
            self.artifacts_skill.plan(),
        ];
        if let Some(allow) = &self.allow {
            items.push(if allow.missing.is_empty() {
                PlanItem::new(
                    "keep",
                    ALLOW_LABEL,
                    "already allows vivac's tree-writing tools",
                )
            } else {
                PlanItem::new(verb(allow.file.exists, true), ALLOW_LABEL, ALLOW_WHAT)
                    .with_sub("allow", Allow::tool_names(&allow.missing))
            });
        }
        items
    }

    pub(super) fn writes(&self, place: &Place) -> Vec<super::PlannedWrite> {
        let mut writes = Vec::new();
        if self.mcp_missing() || self.mcp_stale() {
            let mut new_mcp = self.mcp_root.clone();
            let mut servers = new_mcp
                .get("mcpServers")
                .cloned()
                .unwrap_or_else(|| Value::object(vec![]));
            // An entry setup wrote earlier is changed in its arguments alone:
            // whatever else the person put in it stays.
            let server = match servers.get("vivac").cloned() {
                Some(mut entry) if self.mcp_stale() => {
                    entry.set("args", args_value(server_args(place)));
                    entry
                }
                _ => our_server(place),
            };
            servers.set("vivac", server);
            new_mcp.set("mcpServers", servers);
            writes.push(json_write(
                &self.target.mcp,
                &self.mcp,
                &self.mcp_root,
                &new_mcp,
            ));
        }
        if self.group_missing() || self.group_previous() {
            let mut new_hooks = self.hooks_root.clone();
            new_hooks.set(GROUP, our_group());
            writes.push(json_write(
                &self.target.hooks,
                &self.hooks,
                &self.hooks_root,
                &new_hooks,
            ));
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
        if let Some(allow) = self.allow.as_ref().filter(|a| !a.missing.is_empty()) {
            writes.push(json_write(
                &allow.path,
                &allow.file,
                &allow.root,
                &allow.after_adding(),
            ));
        }
        writes
    }
}

fn apply(roots: &super::Roots, a: &Args) -> Result<i32, Failure> {
    let here = &roots.here;
    let g = inspect(here, &PROJECT)?;
    let plan_block = format!(
        "{}{}",
        heading(Stream::Out, "vivac setup antigravity", here),
        render_items(Stream::Out, &g.plan_items(&PROJECT))
    );

    if a.has("dry-run") {
        outln!(
            "{}",
            close_with(&format!("{plan_block}\n{TRAILING_PARAGRAPH}"), DRY_RUN_LINE)
        );
        return Ok(0);
    }

    if g.nothing_to_write() {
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
            super::first_run_text(|| super::artifacts_skill::advice(super::Harness::Antigravity))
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

    super::commit(&g.writes(&PROJECT))?;

    tree::note_registry(roots);

    print!("\n{}", written_text());
    print!(
        "{}",
        super::first_run_text(|| super::claude_code::migrate_advice(roots))
    );
    print!(
        "{}",
        super::first_run_text(|| super::artifacts_skill::advice(super::Harness::Antigravity))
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
    if after.as_object().is_some_and(<[(String, Value)]>::is_empty) {
        return super::PlannedWrite::delete(path.to_path_buf(), file.raw.clone().into_bytes());
    }
    json_taking_off(path, file, before, after)
}

/// The write that takes setup's part off a JSON file and keeps the file,
/// whatever is left in it.
pub(super) fn json_taking_off(
    path: &Path,
    file: &super::claude_code::JsonFile,
    before: &Value,
    after: &Value,
) -> super::PlannedWrite {
    let original = file.raw.clone().into_bytes();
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

/// What `--undo` reads before it decides anything, and what of it is
/// setup's.
pub(super) struct UndoInspection {
    target: Paths,
    mcp: super::claude_code::JsonFile,
    mcp_root: Value,
    hooks: super::claude_code::JsonFile,
    hooks_root: Value,
    server_ours: bool,
    group: GroupState,
    group_ours: bool,
    skill_raw: Option<String>,
    skill_intact: bool,
    agents_skill: super::agents_skill::Skill,
    artifacts_skill: super::agents_skill::Skill,
    allow: Option<Allow>,
}

pub(super) fn inspect_undo(here: &Path, place: &Place) -> Result<UndoInspection, Failure> {
    let mut target = paths(here, place);
    let mut conflicts: Vec<String> = Vec::new();
    if place.home {
        for (path, label) in [
            (&mut target.mcp, place.mcp),
            (&mut target.hooks, place.hooks),
        ] {
            match through_link(path, label) {
                Ok(resolved) => *path = resolved,
                Err(conflict) => conflicts.push(conflict),
            }
        }
    }
    let mcp = read_config(&target.mcp, place);
    let hooks = read_config(&target.hooks, place);
    for (label, file) in [(place.mcp, &mcp), (place.hooks, &hooks)] {
        if let Some((line, col)) = file.parse_error {
            conflicts.push(unreadable_conflict(label, line, col));
        } else if file.not_object {
            conflicts.push(not_object_conflict(label));
        }
    }
    if !conflicts.is_empty() {
        return Err(nothing_written(&conflicts));
    }

    let skill_raw = std::fs::read_to_string(&target.skill).ok();
    let mcp_root = mcp.value.clone().unwrap_or_else(|| Value::object(vec![]));
    let hooks_root = hooks.value.clone().unwrap_or_else(|| Value::object(vec![]));
    let server_ours = mcp.exists
        && mcp_root.get("mcpServers").is_some_and(Value::is_object)
        && matches!(
            server_state_of(&mcp_root, place),
            ServerState::Ours | ServerState::Stale
        );
    let group = group_state(&hooks_root);
    let group_ours = hooks.exists && matches!(group, GroupState::Ours | GroupState::Previous);
    let skill_intact = skill_raw.as_deref().is_some_and(skill_fingerprint_intact);
    Ok(UndoInspection {
        agents_skill: super::agents_skill::Skill::read(here, place.agents_label),
        artifacts_skill: super::artifacts_skill::read(here, place.artifacts_label),
        target,
        mcp,
        mcp_root,
        hooks,
        hooks_root,
        server_ours,
        group,
        group_ours,
        skill_raw,
        skill_intact,
        // Undoing never stops for a settings file it cannot read: it is
        // taken to hold nothing of ours.
        allow: read_allow(here, place)
            .ok()
            .flatten()
            .filter(|a| !a.present.is_empty()),
    })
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
    fn after_mcp(&self, place: &Place) -> Value {
        without_our_server(&self.mcp_root, place.home)
    }

    fn after_hooks(&self) -> Value {
        without_our_group(&self.hooks_root)
    }

    /// The skills are the other harnesses' too: with `shared`, they stay.
    fn skill_ours(&self, shared: bool) -> bool {
        !shared && self.skill_intact
    }

    pub(super) fn nothing_to_undo(&self, shared: bool) -> bool {
        !self.server_ours
            && !self.group_ours
            && !self.skill_ours(shared)
            && (shared || !self.agents_skill.ours())
            && (shared || !self.artifacts_skill.ours())
            && self.allow.is_none()
    }

    pub(super) fn plan_items(&self, place: &Place, shared_reason: Option<&str>) -> Vec<PlanItem> {
        let shared = shared_reason.is_some();
        let is_empty = |value: &Value| value.as_object().is_some_and(<[(String, Value)]>::is_empty);
        let goes_with_it = |emptied: bool| emptied && !place.home;

        let mcp_item = if self.server_ours && goes_with_it(is_empty(&self.after_mcp(place))) {
            PlanItem::new(
                "remove",
                place.mcp,
                "the \"vivac\" server; nothing else is left, so it goes",
            )
        } else if self.server_ours {
            PlanItem::new("remove", place.mcp, "the \"vivac\" server")
        } else {
            PlanItem::new("keep", place.mcp, "left as it is")
        };
        let hooks_item = if self.group_ours && goes_with_it(is_empty(&self.after_hooks())) {
            PlanItem::new(
                "remove",
                place.hooks,
                "the \"vivac\" hook group; nothing else is left, so it goes",
            )
        } else if self.group_ours {
            PlanItem::new("remove", place.hooks, "the \"vivac\" hook group")
        } else if matches!(self.group, GroupState::Foreign) {
            PlanItem::new(
                "keep",
                place.hooks,
                "a \"vivac\" group setup did not write; left as it is",
            )
        } else {
            PlanItem::new("keep", place.hooks, "left as it is")
        };
        let skill_item = if self.skill_ours(shared) {
            PlanItem::new("remove", place.skill, "the skill setup wrote")
        } else if shared && self.skill_intact {
            PlanItem::new("keep", place.skill, shared_reason.unwrap_or_default())
        } else if self.skill_raw.is_some() {
            PlanItem::new(
                "keep",
                place.skill,
                "changed since setup wrote it; left as it is",
            )
        } else {
            PlanItem::new("keep", place.skill, "left as it is")
        };
        let allow_item = self
            .allow
            .as_ref()
            .map(|_| PlanItem::new("remove", ALLOW_LABEL, ALLOW_WHAT));
        let mut items = vec![
            mcp_item,
            hooks_item,
            skill_item,
            if shared {
                self.agents_skill
                    .shared_plan(shared_reason.unwrap_or_default())
            } else {
                self.agents_skill.undo_plan()
            },
            if shared {
                self.artifacts_skill
                    .shared_plan(shared_reason.unwrap_or_default())
            } else {
                self.artifacts_skill.undo_plan()
            },
        ];
        items.extend(allow_item);
        items
    }

    pub(super) fn writes(&self, place: &Place, shared: bool) -> Vec<super::PlannedWrite> {
        let removal = if place.home {
            json_taking_off
        } else {
            json_removal
        };
        let mut writes = Vec::new();
        if self.server_ours {
            writes.push(removal(
                &self.target.mcp,
                &self.mcp,
                &self.mcp_root,
                &self.after_mcp(place),
            ));
        }
        if self.group_ours {
            writes.push(removal(
                &self.target.hooks,
                &self.hooks,
                &self.hooks_root,
                &self.after_hooks(),
            ));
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
        if let Some(allow) = &self.allow {
            writes.push(json_taking_off(
                &allow.path,
                &allow.file,
                &allow.root,
                &allow.after_taking_off(),
            ));
        }
        writes
    }

    /// Best-effort, and only once the commit is known to have succeeded.
    pub(super) fn clean_empty_directories(&self, shared: bool) {
        if !shared {
            self.agents_skill.clean_empty_directory();
            self.artifacts_skill.clean_empty_directory();
        }
        if self.skill_ours(shared) {
            remove_if_empty(self.target.skill.parent());
        }
    }
}

/// `--undo`: takes off what this harness wrote and leaves the rest. Like the
/// other harnesses' it reads `here` alone: undoing what an earlier setup
/// wrote is always safe, whatever the tree above is doing.
fn undo(here: &Path, a: &Args) -> Result<i32, Failure> {
    let u = inspect_undo(here, &PROJECT)?;
    // The skills are the other harnesses' too: they stay while one is set up.
    let shared_reason = super::skills_shared_with(here, super::Harness::Antigravity);
    let shared = shared_reason.is_some();

    if u.nothing_to_undo(shared) {
        outln!("Nothing to undo: none of what setup writes is here.");
        return Ok(0);
    }

    let mut s = heading(Stream::Out, "vivac setup antigravity --undo", here);
    s.push_str(&render_items(
        Stream::Out,
        &u.plan_items(&PROJECT, shared_reason.as_deref()),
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

    super::commit(&u.writes(&PROJECT, shared))?;
    u.clean_empty_directories(shared);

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

/// Measured by hand (`f4568`): the app in its default mode asks even for the
/// tools that only read, the editor for the ones that write, and the CLI,
/// which project setup gives no rules, for the ones that write as well.
const ALLOW_PARAGRAPH: &str =
    "Antigravity asks before vivac's tools run, unless it is set to run tools without \
     asking. Answer \"Yes, and always allow\": the agent writes to the tree through them.";

/// A conversation picked up again has no event of its own, and neither does
/// `/compact`, so nothing is delivered again.
const CONTINUATION_PARAGRAPH: &str =
    "A conversation resumed in a new Antigravity process, or compacted, gets the brief again \
     on its next turn. A compaction is read from the transcript, where only the kind of each \
     new step is looked at; neither its path nor its content is ever kept.";

fn written_text() -> String {
    let closing = super::written_paragraphs(crate::style::good(Stream::Out, "Written."), || {
        vec![
            FILES_PARAGRAPH.to_string(),
            SESSION_PARAGRAPH.to_string(),
            ALLOW_PARAGRAPH.to_string(),
            CONTINUATION_PARAGRAPH.to_string(),
        ]
    });
    format!("{closing}\n")
}
