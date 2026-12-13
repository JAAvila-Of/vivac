//! OpenCode, the fourth harness `vivac setup` knows.
//!
//! OpenCode loads every plugin in a project's `.opencode/plugins/` folder and
//! reads the MCP servers from the `opencode.json` at its root, so two files
//! go there: the plugin, which is the transport for the three session hooks,
//! and the server entry. The skills are the ones `setup codex` writes in
//! `.agents/skills/`, which OpenCode reads too.
//!
//! The plugin holds no vivac logic (`opencode_plugin.ts` says so itself). It
//! is written byte for byte, and it is ours while it is byte for byte what
//! this version or an earlier one wrote.
//!
//! Merging and `--undo` keep the promises of the other harnesses: each file
//! is created, added to, or left alone because it already has what this run
//! would write, and `--undo` takes off exactly what was written.
//!
//! The skills are shared. Whichever of the harnesses is undone leaves them
//! while another is still set up, and [`installed`] is how the others ask.

use super::antigravity::{json_removal, json_write, migration_skill_item, verb};
use super::claude_code::{
    close_with, print_plan, read_json, remove_if_empty, skill_fingerprint_intact, skill_state,
    skill_text, DRY_RUN_LINE,
};
use super::json::{self, Value};
use super::tree;
use crate::args::Args;
use crate::failure::Failure;
use crate::output::outln;
use crate::plan::{heading, render_items, PlanItem};
use crate::style::Stream;
use std::path::{Path, PathBuf};

pub(super) const PLUGIN_LABEL: &str = ".opencode/plugins/vivac.ts";
pub(super) const CONFIG_LABEL: &str = "opencode.json";
const JSONC_LABEL: &str = "opencode.jsonc";

const PLUGIN_TEXT: &str = include_str!("opencode_plugin.ts");

/// The entry a person adds by hand when setup cannot write it, as the
/// conflict messages print it.
const ENTRY_TEXT: &str = r#""vivac": {"type": "local", "command": ["vivac", "mcp"]}"#;

/// FNV-1a digests of the plugin texts earlier versions wrote. A file holding
/// one of them is ours and is replaced.
const PREVIOUS_PLUGINS: &[u64] = &[
    // #347, before the unreachable notice asked the model to tell the person.
    0xaea6e50c49f7b781,
    // #354, before the prompt hook was handed the text of the message.
    0xecb40ff818d2ab19,
    // Before the plugin handed the files an agent reads or edits to the tool hook.
    0xa0364b9f2ad89843,
];

/// What a `vivac.ts` file holds, against what setup writes.
#[derive(Debug, PartialEq)]
pub(super) enum PluginState {
    /// The text this version writes.
    Current,
    /// A text an earlier version wrote.
    Previous,
    /// Anything else.
    Foreign,
}

pub(super) fn plugin_state(text: &str) -> PluginState {
    plugin_state_among(text, PREVIOUS_PLUGINS)
}

fn plugin_state_among(text: &str, previous: &[u64]) -> PluginState {
    if text == PLUGIN_TEXT {
        PluginState::Current
    } else if previous.contains(&super::fnv1a64(text.as_bytes())) {
        PluginState::Previous
    } else {
        PluginState::Foreign
    }
}

fn our_server() -> Value {
    Value::object(vec![
        ("type", Value::str("local")),
        (
            "command",
            Value::Array(vec![Value::str("vivac"), Value::str("mcp")]),
        ),
    ])
}

/// Whether `a` and `b` hold the same JSON, whatever the order of an
/// object's keys.
fn same(a: &Value, b: &Value) -> bool {
    json::extends(a, b) && json::extends(b, a)
}

enum ServerState {
    Missing,
    Ours,
    /// An `mcp.vivac` that is anything else.
    Foreign(String),
}

/// What `mcp.vivac` is, once `mcp` is known to be an object or absent.
fn server_state(root: &Value) -> ServerState {
    match root.get("mcp").and_then(|mcp| mcp.get("vivac")) {
        None => ServerState::Missing,
        Some(entry) if same(entry, &our_server()) => ServerState::Ours,
        Some(entry) => ServerState::Foreign(
            serde_json::to_string(entry).unwrap_or_else(|_| "an entry".to_string()),
        ),
    }
}

/// Whether `root`, the parsed `opencode.json`, holds the server entry setup
/// writes. `vivac doctor` asks.
pub(super) fn server_is_current(root: &Value) -> bool {
    root.get("mcp").is_some_and(Value::is_object) && matches!(server_state(root), ServerState::Ours)
}

/// Whether the plugin setup writes is there, as written. The other harnesses
/// ask before they take the shared skills away.
pub(super) fn installed(here: &Path) -> bool {
    std::fs::read_to_string(paths(here).plugin)
        .is_ok_and(|text| plugin_state(&text) != PluginState::Foreign)
}

/// `root` without the server setup wrote, and without `mcp` once that leaves
/// it empty.
fn without_our_server(root: &Value) -> Value {
    let mut root = root.clone();
    let Some(mut servers) = root.get("mcp").cloned() else {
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
            fields.retain(|(key, _)| key != "mcp");
        }
    } else {
        root.set("mcp", servers);
    }
    root
}

/// What every conflict with `opencode.json` ends with: setup does not write
/// it, and the entry that would have gone in is told whole.
fn by_hand() -> String {
    format!(
        "  Nothing was written to it. To add the server yourself, put this inside the\n  \
         \"mcp\" object of {CONFIG_LABEL}:\n\n      {ENTRY_TEXT}"
    )
}

fn unreadable_config(line: usize, column: usize) -> String {
    format!(
        "  {CONFIG_LABEL} is not strict JSON (line {line}, column {column}); comments and\n  \
         trailing commas count, and setup will not rewrite a file it cannot read whole.\n\n{}",
        by_hand()
    )
}

fn not_object_config() -> String {
    format!(
        "  {CONFIG_LABEL} holds JSON whose top level is not an object, so setup will\n  \
         not touch it.\n\n{}",
        by_hand()
    )
}

fn map_conflict() -> String {
    format!(
        "  {CONFIG_LABEL} has an \"mcp\" entry that is not an object, so setup will not\n  \
         touch it: it could only overwrite it.\n\n{}",
        by_hand()
    )
}

fn name_conflict(entry: &str) -> String {
    format!(
        "  {CONFIG_LABEL} already has a server called \"vivac\", and it is not the one\n  \
         setup writes:\n      {entry}\n  \
         setup never rewrites an entry it did not write.\n\n{}",
        by_hand()
    )
}

fn jsonc_conflict() -> String {
    format!(
        "  {JSONC_LABEL} is next to {CONFIG_LABEL}, and OpenCode reads both, so setup\n  \
         cannot tell which of them should hold the server.\n\n{}",
        by_hand()
    )
}

fn plugin_conflict() -> String {
    format!(
        "  {PLUGIN_LABEL} is already there, and setup did not write it. setup never\n  \
         overwrites it: move it away, then run setup again."
    )
}

struct Paths {
    plugin: PathBuf,
    config: PathBuf,
}

fn paths(root: &Path) -> Paths {
    Paths {
        plugin: root.join(".opencode").join("plugins").join("vivac.ts"),
        config: root.join(CONFIG_LABEL),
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

const TRAILING_PARAGRAPH: &str = "The plugin runs vivac in every session, and the server is how the agent writes to the tree. Nothing outside this directory is touched, and no file is copied.";

/// Everything one setup run reads before it decides anything. Reading
/// writes nothing, so `--refresh` asks it too.
struct Inspection {
    target: Paths,
    config: super::claude_code::JsonFile,
    plugin_raw: Option<String>,
    skill_path: PathBuf,
    skill_raw: Option<String>,
    agents_skill: super::agents_skill::Skill,
    artifacts_skill: super::agents_skill::Skill,
    config_root: Value,
    server: ServerState,
    plugin: Option<PluginState>,
    skill_file_state: super::claude_code::SkillState,
}

impl Inspection {
    fn server_missing(&self) -> bool {
        matches!(self.server, ServerState::Missing)
    }

    fn plugin_writes(&self) -> bool {
        self.plugin != Some(PluginState::Current)
    }

    fn skill_missing_or_replaceable(&self) -> bool {
        matches!(
            self.skill_file_state,
            super::claude_code::SkillState::Missing | super::claude_code::SkillState::Replaceable
        )
    }

    fn nothing_to_write(&self) -> bool {
        !self.server_missing()
            && !self.plugin_writes()
            && !self.skill_missing_or_replaceable()
            && !self.agents_skill.needs_write()
            && !self.artifacts_skill.needs_write()
    }
}

/// Refuses with every conflict at once, before anything is decided.
fn inspect(here: &Path) -> Result<Inspection, Failure> {
    let target = paths(here);
    let config = read_json(&target.config);
    let plugin_raw = std::fs::read_to_string(&target.plugin).ok();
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
    if let Some((line, column)) = config.parse_error {
        conflicts.push(unreadable_config(line, column));
    } else if config.not_object {
        conflicts.push(not_object_config());
    }

    let config_root = config
        .value
        .clone()
        .unwrap_or_else(|| Value::object(vec![]));
    // Past the refusals above the file holds an object, or is not there.
    let mut server = ServerState::Missing;
    if config.parse_error.is_none() && !config.not_object {
        if config_root.get("mcp").is_some_and(|mcp| !mcp.is_object()) {
            conflicts.push(map_conflict());
        } else {
            server = server_state(&config_root);
            if let ServerState::Foreign(entry) = &server {
                conflicts.push(name_conflict(entry));
            }
        }
    }
    if here.join(JSONC_LABEL).exists() {
        conflicts.push(jsonc_conflict());
    }

    let plugin = plugin_raw.as_deref().map(plugin_state);
    if plugin == Some(PluginState::Foreign) {
        conflicts.push(plugin_conflict());
    }

    let skill_file_state = match &skill_raw {
        None => super::claude_code::SkillState::Missing,
        Some(text) => skill_state(text),
    };
    if matches!(skill_file_state, super::claude_code::SkillState::Conflict) {
        conflicts.push(super::codex::skill_conflict());
    }

    if !conflicts.is_empty() {
        let mut msg = conflicts.join("\n\n");
        msg.push_str("\n\n  Nothing written.");
        return Err(Failure::Model(msg));
    }
    Ok(Inspection {
        target,
        config,
        plugin_raw,
        skill_path,
        skill_raw,
        agents_skill,
        artifacts_skill,
        config_root,
        server,
        plugin,
        skill_file_state,
    })
}

/// What a setup run would do in `here`, written nowhere.
pub(super) fn pending(here: &Path) -> Result<super::Pending, Failure> {
    super::pending_of(inspect(here), Inspection::nothing_to_write)
}

fn apply(roots: &super::Roots, a: &Args) -> Result<i32, Failure> {
    let here = &roots.here;
    let found = inspect(here)?;
    let nothing_to_write = found.nothing_to_write();
    let server_missing = found.server_missing();
    let plugin_writes = found.plugin_writes();
    let skill_missing_or_replaceable = found.skill_missing_or_replaceable();
    let Inspection {
        target,
        config,
        plugin_raw,
        skill_path,
        skill_raw,
        agents_skill,
        artifacts_skill,
        config_root,
        plugin,
        skill_file_state,
        ..
    } = found;

    let plugin_item = match plugin {
        None => PlanItem::new(
            "create",
            PLUGIN_LABEL,
            "the plugin that runs the session hooks",
        ),
        Some(PluginState::Previous) => {
            PlanItem::new("replace", PLUGIN_LABEL, "the copy an earlier vivac wrote")
        }
        _ => PlanItem::new("keep", PLUGIN_LABEL, "already the current plugin"),
    };
    let mut config_item = PlanItem::new(
        verb(config.exists, server_missing),
        CONFIG_LABEL,
        if server_missing {
            "the \"vivac\" server"
        } else {
            "already has the \"vivac\" server"
        },
    );
    if server_missing {
        config_item = config_item.with_sub("run", "vivac mcp");
    }
    let plan_block = format!(
        "{}{}",
        heading(Stream::Out, "vivac setup opencode", here),
        render_items(
            Stream::Out,
            &[
                plugin_item,
                config_item,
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
            super::first_run_text(|| super::artifacts_skill::advice(super::Harness::Opencode))
        );
        return Ok(0);
    }

    if !a.has("yes") && !super::stdin_is_terminal() {
        return Err(Failure::Model(super::no_terminal_text(
            super::Harness::Opencode,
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
    if plugin_writes {
        writes.push(super::PlannedWrite::write(
            target.plugin.clone(),
            PLUGIN_TEXT.to_string(),
            plugin_raw.clone().map(String::into_bytes),
        ));
    }
    if server_missing {
        let mut new_config = config_root.clone();
        let mut servers = new_config
            .get("mcp")
            .cloned()
            .unwrap_or_else(|| Value::object(vec![]));
        servers.set("vivac", our_server());
        new_config.set("mcp", servers);
        writes.push(json_write(
            &target.config,
            &config,
            &config_root,
            &new_config,
        ));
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
    print!(
        "{}",
        super::first_run_text(|| super::claude_code::migrate_advice(roots))
    );
    print!(
        "{}",
        super::first_run_text(|| super::artifacts_skill::advice(super::Harness::Opencode))
    );
    Ok(0)
}

/// What `--undo` reads before it decides anything, and what of it is setup's.
struct UndoInspection {
    target: Paths,
    config: super::claude_code::JsonFile,
    plugin_raw: Option<String>,
    skill_path: PathBuf,
    skill_raw: Option<String>,
    agents_skill: super::agents_skill::Skill,
    artifacts_skill: super::agents_skill::Skill,
    config_root: Value,
    server_ours: bool,
    plugin_ours: bool,
    shared_reason: Option<String>,
    shared: bool,
    skill_intact: bool,
    skill_ours: bool,
    agents_ours: bool,
    artifacts_ours: bool,
}

impl UndoInspection {
    fn nothing_to_undo(&self) -> bool {
        !self.server_ours
            && !self.plugin_ours
            && !self.skill_ours
            && !self.agents_ours
            && !self.artifacts_ours
    }
}

fn inspect_undo(here: &Path) -> Result<UndoInspection, Failure> {
    let target = paths(here);
    let config = read_json(&target.config);
    let plugin_raw = std::fs::read_to_string(&target.plugin).ok();
    let skill_path = here.join(super::codex::SKILL_LABEL);
    let skill_raw = std::fs::read_to_string(&skill_path).ok();
    let agents_skill = super::agents_skill::Skill::read(here, super::agents_skill::CODEX_LABEL);
    let artifacts_skill = super::artifacts_skill::read(here, super::artifacts_skill::CODEX_LABEL);

    if let Some((line, column)) = config.parse_error {
        return Err(Failure::Model(format!(
            "{}\n\n  Nothing written.",
            super::claude_code::unreadable_conflict(CONFIG_LABEL, line, column)
        )));
    }
    if config.not_object {
        return Err(Failure::Model(format!(
            "{}\n\n  Nothing written.",
            super::claude_code::not_object_conflict(CONFIG_LABEL)
        )));
    }

    let config_root = config
        .value
        .clone()
        .unwrap_or_else(|| Value::object(vec![]));
    let server_ours = config.exists
        && config_root.get("mcp").is_some_and(Value::is_object)
        && matches!(server_state(&config_root), ServerState::Ours);
    let plugin = plugin_raw.as_deref().map(plugin_state);
    let plugin_ours = matches!(plugin, Some(PluginState::Current | PluginState::Previous));

    // The skills are the other harnesses' too: they stay while one is set up.
    let shared_reason = super::skills_shared_with(here, super::Harness::Opencode);
    let shared = shared_reason.is_some();
    let skill_intact = skill_raw.as_deref().is_some_and(skill_fingerprint_intact);
    let skill_ours = !shared && skill_intact;
    let agents_ours = !shared && agents_skill.ours();
    let artifacts_ours = !shared && artifacts_skill.ours();
    Ok(UndoInspection {
        target,
        config,
        plugin_raw,
        skill_path,
        skill_raw,
        agents_skill,
        artifacts_skill,
        config_root,
        server_ours,
        plugin_ours,
        shared_reason,
        shared,
        skill_intact,
        skill_ours,
        agents_ours,
        artifacts_ours,
    })
}

/// Whether `--undo` would find anything of setup's in `here`: the same read
/// `--undo` makes.
pub(super) fn set_up_in(here: &Path) -> bool {
    inspect_undo(here).is_ok_and(|found| !found.nothing_to_undo())
}

/// Whether the read `--undo` makes succeeds and finds nothing of setup's in
/// `here`. A read that fails is not this: damaged files are still to be
/// reported, not taken for somebody else's.
pub(super) fn holds_nothing_of_setup(here: &Path) -> bool {
    inspect_undo(here).is_ok_and(|found| found.nothing_to_undo())
}

/// `--undo`: takes off what this harness wrote and leaves the rest. Like the
/// other harnesses' it reads `here` alone: undoing what an earlier setup
/// wrote is always safe, whatever the tree above is doing.
fn undo(here: &Path, a: &Args) -> Result<i32, Failure> {
    let found = inspect_undo(here)?;
    let nothing_to_undo = found.nothing_to_undo();
    let UndoInspection {
        target,
        config,
        plugin_raw,
        skill_path,
        skill_raw,
        agents_skill,
        artifacts_skill,
        config_root,
        server_ours,
        plugin_ours,
        shared_reason,
        shared,
        skill_intact,
        skill_ours,
        agents_ours: _,
        artifacts_ours: _,
    } = found;

    if nothing_to_undo {
        outln!("Nothing to undo: none of what setup writes is here.");
        return Ok(0);
    }

    let after_config = without_our_server(&config_root);
    let is_empty = |value: &Value| value.as_object().is_some_and(<[(String, Value)]>::is_empty);

    let plugin_item = if plugin_ours {
        PlanItem::new("remove", PLUGIN_LABEL, "the plugin setup wrote")
    } else if plugin_raw.is_some() {
        PlanItem::new(
            "keep",
            PLUGIN_LABEL,
            "changed since setup wrote it; left as it is",
        )
    } else {
        PlanItem::new("keep", PLUGIN_LABEL, "left as it is")
    };
    let config_item = if server_ours && is_empty(&after_config) {
        PlanItem::new(
            "remove",
            CONFIG_LABEL,
            "the \"vivac\" server; nothing else is left, so it goes",
        )
    } else if server_ours {
        PlanItem::new("remove", CONFIG_LABEL, "the \"vivac\" server")
    } else {
        PlanItem::new("keep", CONFIG_LABEL, "left as it is")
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
    let mut s = heading(Stream::Out, "vivac setup opencode --undo", here);
    s.push_str(&render_items(
        Stream::Out,
        &[
            plugin_item,
            config_item,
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
            super::Harness::Opencode,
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
    if plugin_ours {
        writes.push(super::PlannedWrite::delete(
            target.plugin.clone(),
            plugin_raw.clone().unwrap().into_bytes(),
        ));
    }
    if server_ours {
        writes.push(json_removal(
            &target.config,
            &config,
            &config_root,
            &after_config,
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
    if plugin_ours {
        remove_if_empty(target.plugin.parent());
        remove_if_empty(target.plugin.parent().and_then(Path::parent));
    }

    outln!("\nUndone. The tree in .vivac/ is untouched.");
    Ok(0)
}

const FILES_PARAGRAPH: &str =
    "The plugin and the server entry are plain files in this project: commit them if \
     everyone who works here uses vivac, and keep them out of version control if only you \
     do.";

const SESSION_PARAGRAPH: &str =
    "Open a new OpenCode session in this folder: the TUI, opencode run and the background \
     service all load the plugins of the project. The brief reaches the model on every \
     call, also after a session is resumed or compacted, and each turn adds only what is \
     new.";

fn written_text() -> String {
    let closing = super::written_paragraphs(crate::style::good(Stream::Out, "Written."), || {
        vec![FILES_PARAGRAPH.to_string(), SESSION_PARAGRAPH.to_string()]
    });
    format!("{closing}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_text_is_ours_and_a_changed_one_is_not() {
        assert_eq!(plugin_state(PLUGIN_TEXT), PluginState::Current);
        assert_eq!(
            plugin_state(&format!("{PLUGIN_TEXT}// edited\n")),
            PluginState::Foreign
        );
        assert_eq!(plugin_state(""), PluginState::Foreign);
    }

    #[test]
    fn a_text_an_earlier_version_wrote_is_replaceable() {
        let earlier = "// an earlier plugin\n";
        let digest = crate::setup::fnv1a64(earlier.as_bytes());
        assert_eq!(
            plugin_state_among(earlier, &[digest]),
            PluginState::Previous
        );
        assert_eq!(plugin_state_among(earlier, &[]), PluginState::Foreign);
        assert_eq!(
            plugin_state_among(PLUGIN_TEXT, &[digest]),
            PluginState::Current
        );
    }
}
