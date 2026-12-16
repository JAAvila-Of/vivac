//! `vivac setup claude-code --user`: the same integration, installed once in
//! Claude Code's own configuration folder instead of in a project.
//!
//! It resolves no tree and plants none, so it runs anywhere. What it writes
//! is what project setup writes, minus the project's `.mcp.json`: the
//! opening bundle starts the server itself from its `plugin.json`.

use super::claude_code::{
    add_missing_hooks, bundle_items, hooks_complete, print_bundle_cleanup, read_json,
    read_migration_skill_at, skill_fingerprint_intact, skill_state, skill_text, take_off_hooks,
    without_legacy_opening, HookNeeds, SkillState,
};
use super::json;
use super::opening_bundle::{self, USER_CATALOG, USER_CURRENT, USER_LAYOUT};
use super::{agents_skill, artifacts_skill};
use crate::args::Args;
use crate::failure::Failure;
use crate::output::outln;
use crate::plan::{heading, render_items, PlanItem};
use crate::style::{self, Stream};
use std::path::{Path, PathBuf};

const SETTINGS_LABEL: &str = "settings.json";

/// Said after `--undo` when OpenCode's user setup read the skills it took.
const OPENCODE_READ: &str = "OpenCode's user setup read these skills from here. Give it its own copy:\n  vivac setup opencode --user";

/// Said after setup when OpenCode's user setup holds copies of the same
/// skills, which OpenCode now reads twice.
const OPENCODE_COPIES: &str = "OpenCode's user setup holds its own copy of these skills, and OpenCode now reads both. Drop its copy:\n  vivac setup opencode --user";
const MIGRATE_LABEL: &str = "skills/vivac-migrate/SKILL.md";
const BUNDLE_LABEL: &str = "skills/vivac-opening";

const TRAILING_PARAGRAPH: &str = "The hooks and the opening bundle load in every folder Claude Code opens, and the bundle starts the vivac server. Nothing outside this configuration folder is touched, and no project file is written.";

const SESSION_PARAGRAPH: &str = "Open a new Claude Code session in any folder. Where a tree is reachable the brief arrives on its own, and the vivac tools load from the opening bundle.";

/// Claude Code's configuration folder: `CLAUDE_CONFIG_DIR` when it is set and
/// not empty, `<home>/.claude` otherwise.
pub(super) fn config_dir() -> Option<PathBuf> {
    crate::agents::harness_home("CLAUDE_CONFIG_DIR", ".claude")
}

pub(super) fn run(a: &Args) -> Result<i32, Failure> {
    let Some(dir) = config_dir() else {
        return Err(Failure::usage(
            "Claude Code's configuration folder cannot be found: no home folder is set.\n\n  \
             Set CLAUDE_CONFIG_DIR to it and run this again.",
        ));
    };
    if !std::fs::metadata(&dir).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(Failure::Model(format!(
            "  Claude Code's configuration folder does not exist: {}\n\n  \
             Run Claude Code once, or create it, then run this again.\n\n  Nothing written.",
            dir.display()
        )));
    }
    if a.has("undo") {
        undo(&dir, a)
    } else {
        apply(&dir, a)
    }
}

/// Whether a user-level setup is in place and intact: every hook and the
/// opening bundle that carries the server.
pub(super) fn installed() -> bool {
    let Some(dir) = config_dir() else {
        return false;
    };
    let settings = read_json(&dir.join(SETTINGS_LABEL));
    settings.value.as_ref().is_some_and(hooks_complete)
        && matches!(
            opening_bundle::inspect_in(&dir, USER_LAYOUT, &USER_CATALOG),
            Ok(opening_bundle::Inspection::Intact { .. })
        )
}

fn settings_conflict(settings: &super::claude_code::JsonFile) -> Option<String> {
    if let Some((line, col)) = settings.parse_error {
        Some(super::claude_code::unreadable_conflict(
            SETTINGS_LABEL,
            line,
            col,
        ))
    } else if settings.not_object {
        Some(super::claude_code::not_object_conflict(SETTINGS_LABEL))
    } else {
        None
    }
}

fn nothing_written(conflicts: &[String]) -> Failure {
    let mut message = conflicts.join("\n\n");
    message.push_str("\n\n  Nothing written.");
    Failure::Model(message)
}

/// Everything one user-level run reads before it decides anything. Reading
/// writes nothing, so `--refresh` asks it too.
struct Inspection {
    bundle: opening_bundle::Plan,
    settings_path: PathBuf,
    settings: super::claude_code::JsonFile,
    skill_raw: Option<String>,
    agents_skill: agents_skill::Skill,
    artifacts_skill: agents_skill::Skill,
    skill_file_state: SkillState,
    settings_root: super::json::Value,
    needs: HookNeeds,
}

impl Inspection {
    fn skill_missing_or_replaceable(&self) -> bool {
        matches!(
            self.skill_file_state,
            SkillState::Missing | SkillState::Replaceable
        )
    }

    fn nothing_to_write(&self) -> bool {
        !self.needs.any_to_write()
            && !self.skill_missing_or_replaceable()
            && !self.agents_skill.needs_write()
            && !self.artifacts_skill.needs_write()
            && self.bundle.outcome == opening_bundle::Outcome::Current
    }
}

fn inspect(dir: &Path) -> Result<Inspection, Failure> {
    let bundle = opening_bundle::plan_update_in(dir, USER_LAYOUT, &USER_CATALOG, &USER_CURRENT)?;
    let settings_path = dir.join(SETTINGS_LABEL);
    let settings = read_json(&settings_path);
    let skill_raw = read_migration_skill_at(dir, MIGRATE_LABEL)?;
    let agents_skill = agents_skill::Skill::read(dir, agents_skill::USER_LABEL);
    let artifacts_skill = artifacts_skill::read(dir, artifacts_skill::USER_LABEL);

    let mut conflicts: Vec<String> = Vec::new();
    conflicts.extend(agents_skill.conflict());
    conflicts.extend(artifacts_skill.conflict());
    conflicts.extend(settings_conflict(&settings));
    let skill_file_state = match &skill_raw {
        None => SkillState::Missing,
        Some(text) => skill_state(text),
    };
    if matches!(skill_file_state, SkillState::Conflict) {
        conflicts.push(format!(
            "  {MIGRATE_LABEL} is already there, and either setup\n  \
             did not write it or it was changed since. setup never overwrites it:\n  \
             move it away, then run setup again."
        ));
    }
    if !conflicts.is_empty() {
        return Err(nothing_written(&conflicts));
    }

    let settings_root = settings.value.clone().unwrap();
    let needs = HookNeeds::read(&settings_root)?;
    Ok(Inspection {
        bundle,
        settings_path,
        settings,
        skill_raw,
        agents_skill,
        artifacts_skill,
        skill_file_state,
        settings_root,
        needs,
    })
}

/// What a user-level run would do in `dir`, written nowhere.
pub(super) fn pending(dir: &Path) -> Result<super::Pending, Failure> {
    super::pending_of(inspect(dir), Inspection::nothing_to_write)
}

fn apply(dir: &Path, a: &Args) -> Result<i32, Failure> {
    let found = inspect(dir)?;
    let nothing_to_write = found.nothing_to_write();
    let skill_missing_or_replaceable = found.skill_missing_or_replaceable();
    let Inspection {
        bundle,
        settings_path,
        settings,
        skill_raw,
        agents_skill,
        artifacts_skill,
        skill_file_state,
        settings_root,
        needs,
    } = found;

    let mut plan_block = heading(Stream::Out, "vivac setup claude-code --user", dir);
    let mut items = vec![hooks_item(&settings, &needs)];
    items.push(match &skill_file_state {
        SkillState::Missing => PlanItem::new(
            "create",
            MIGRATE_LABEL,
            "how an agent brings another memory into vivac",
        ),
        SkillState::Replaceable => {
            PlanItem::new("replace", MIGRATE_LABEL, "the copy an earlier vivac wrote")
        }
        _ => PlanItem::new("keep", MIGRATE_LABEL, "already there"),
    });
    items.push(agents_skill.plan());
    items.push(artifacts_skill.plan());
    items.extend(bundle_items(&bundle, dir));
    plan_block.push_str(&render_items(Stream::Out, &items));

    if a.has("dry-run") {
        outln!(
            "{}",
            super::claude_code::close_with(
                &format!("{plan_block}\n{TRAILING_PARAGRAPH}"),
                super::claude_code::DRY_RUN_LINE
            )
        );
        print_project_trees();
        return Ok(0);
    }

    if nothing_to_write {
        outln!(
            "{}",
            super::claude_code::close_with(
                &plan_block,
                "Nothing to write: the user-level setup is already in place."
            )
        );
        print_project_trees();
        return Ok(0);
    }

    if !a.has("yes") && !super::stdin_is_terminal() {
        return Err(Failure::Model(super::no_terminal_text(
            super::Harness::ClaudeCode,
            a,
        )));
    }
    super::claude_code::print_plan(&format!("{plan_block}\n{TRAILING_PARAGRAPH}"));
    if !(a.has("yes") || super::ask("\nWrite it? [y/N] ")) {
        outln!("\nNothing written.");
        return Ok(0);
    }

    let mut writes = Vec::new();
    if needs.any_to_write() {
        let mut new_settings = settings_root.clone();
        add_missing_hooks(&mut new_settings, &needs.additions());
        let rendered = json::finalize(
            &json::render(&new_settings, &settings.indent),
            settings.eol,
            settings.trailing_newline,
        );
        let before = without_legacy_opening(&settings_root);
        writes.push(super::PlannedWrite {
            path: settings_path,
            action: super::Action::Write(rendered),
            original: settings.exists.then(|| settings.raw.clone().into_bytes()),
            preserved: Some(Box::new(move |updated| json::extends(&before, updated))),
        });
    }
    if skill_missing_or_replaceable {
        writes.push(super::PlannedWrite::write(
            dir.join(MIGRATE_LABEL),
            skill_text(),
            skill_raw.map(String::into_bytes),
        ));
    }
    agents_skill.write(&mut writes);
    artifacts_skill.write(&mut writes);
    let applied = bundle.with_writes(writes)?.commit()?;
    print_bundle_cleanup(&applied);

    outln!(
        "\n{}",
        super::written_paragraphs(style::good(Stream::Out, "Written."), || vec![
            SESSION_PARAGRAPH.to_string(),
            format!(
                "{} {}",
                style::bold(Stream::Out, "Undo:"),
                style::bold(Stream::Out, "vivac setup claude-code --user --undo")
            ),
        ])
    );
    print_project_trees();
    if super::opencode_user::holds_own_copies(dir) {
        outln!("\n{OPENCODE_COPIES}");
    }
    Ok(0)
}

fn hooks_item(settings: &super::claude_code::JsonFile, needs: &HookNeeds) -> PlanItem {
    if !needs.any_to_write() {
        return PlanItem::new("keep", SETTINGS_LABEL, "already has the hooks setup writes");
    }
    let verb = if settings.exists { "add" } else { "create" };
    let mut item = PlanItem::new(verb, SETTINGS_LABEL, "the hooks setup writes");
    if needs.guard_missing() {
        item = item.with_sub("UserPromptSubmit guard", "vivac session guard --hook");
    }
    if needs.stop_missing() {
        item = item.with_sub("Stop", "vivac session end --hook");
    }
    if needs.prompt_missing() {
        item = item.with_sub("UserPromptSubmit", "vivac session prompt --hook");
    }
    if needs.tool_missing() {
        item = item.with_sub("PreToolUse", "vivac session tool --hook");
    }
    if needs.session_fallback_missing {
        item = item.with_sub(
            "SessionStart",
            "vivac session start --hook --context claude-fallback",
        );
    }
    if needs.subagent_fallback_missing {
        item = item.with_sub(
            "SubagentStart",
            "vivac session start --hook --context claude-fallback",
        );
    }
    if needs.ended_missing() {
        item = item.with_sub("SessionEnd", "vivac session ended --hook");
    }
    item
}

/// What `--undo` reads before it decides anything, and what of it is setup's.
struct UndoInspection {
    bundle: opening_bundle::Plan,
    bundle_kept: bool,
    settings_path: PathBuf,
    settings: super::claude_code::JsonFile,
    skill_raw: Option<String>,
    agents_skill: agents_skill::Skill,
    artifacts_skill: agents_skill::Skill,
    settings_root: super::json::Value,
    remaining: super::json::Value,
    taken: super::claude_code::HooksTaken,
    custom_commands: bool,
    skill_ours: bool,
}

impl UndoInspection {
    fn nothing_to_undo(&self) -> bool {
        !self.taken.any()
            && !self.skill_ours
            && !self.agents_skill.ours()
            && !self.artifacts_skill.ours()
            && self.bundle.writes.is_empty()
            && !self.bundle_kept
    }
}

fn inspect_undo(dir: &Path) -> Result<UndoInspection, Failure> {
    let bundle = opening_bundle::plan_undo_in(dir, USER_LAYOUT, &USER_CATALOG)?;
    let bundle_kept = bundle.outcome == opening_bundle::Outcome::Kept;
    let settings_path = dir.join(SETTINGS_LABEL);
    let settings = read_json(&settings_path);
    let skill_raw = read_migration_skill_at(dir, MIGRATE_LABEL)?;
    let agents_skill = agents_skill::Skill::read(dir, agents_skill::USER_LABEL);
    let artifacts_skill = artifacts_skill::read(dir, artifacts_skill::USER_LABEL);

    if let Some(conflict) = settings_conflict(&settings) {
        return Err(nothing_written(&[conflict]));
    }
    let settings_root = settings.value.clone().unwrap();
    let mut remaining = settings_root.clone();
    let taken = take_off_hooks(&mut remaining);
    let custom_commands = HookNeeds::read(&settings_root).is_err();
    let skill_ours = skill_raw.as_deref().is_some_and(skill_fingerprint_intact);
    Ok(UndoInspection {
        bundle,
        bundle_kept,
        settings_path,
        settings,
        skill_raw,
        agents_skill,
        artifacts_skill,
        settings_root,
        remaining,
        taken,
        custom_commands,
        skill_ours,
    })
}

/// Whether `--undo` would find anything of setup's in `dir`: the same read
/// `--undo` makes.
pub(super) fn set_up_in(dir: &Path) -> bool {
    inspect_undo(dir).is_ok_and(|found| !found.nothing_to_undo())
}

fn undo(dir: &Path, a: &Args) -> Result<i32, Failure> {
    let found = inspect_undo(dir)?;
    let opencode_read = super::opencode_user::reads_skills_from(dir);
    let nothing_to_undo = found.nothing_to_undo();
    let UndoInspection {
        bundle,
        bundle_kept,
        settings_path,
        settings,
        skill_raw,
        agents_skill,
        artifacts_skill,
        settings_root,
        remaining,
        taken,
        custom_commands,
        skill_ours,
    } = found;
    if nothing_to_undo {
        if custom_commands {
            outln!("Warning: custom opening or guard commands are kept and may still execute.");
        }
        outln!("Nothing to undo: none of what user-level setup writes is here.");
        return Ok(0);
    }

    let mut settings_item = if taken.any() {
        PlanItem::new("remove", SETTINGS_LABEL, "the hooks setup wrote")
    } else {
        PlanItem::new("keep", SETTINGS_LABEL, "left as it is")
    };
    if taken.session_start {
        settings_item = settings_item.with_sub("SessionStart", "the opening fallback handler");
    }
    if taken.subagent_start {
        settings_item = settings_item.with_sub("SubagentStart", "the opening fallback handler");
    }
    if taken.guard {
        settings_item = settings_item.with_sub("UserPromptSubmit", "the guard");
    }
    if taken.stop {
        settings_item = settings_item.with_sub("Stop", "the close hook");
    }
    if taken.prompt {
        settings_item = settings_item.with_sub("UserPromptSubmit", "the prompt hook");
    }
    if taken.tool {
        settings_item = settings_item.with_sub("PreToolUse", "the tool hook");
    }
    if taken.ended {
        settings_item = settings_item.with_sub("SessionEnd", "the end-of-session hook");
    }
    let (skill_verb, skill_what) = if skill_ours {
        ("remove", "the skill setup wrote")
    } else if skill_raw.is_some() {
        ("keep", "changed since setup wrote it; left as it is")
    } else {
        ("keep", "left as it is")
    };
    let mut items = vec![
        settings_item,
        PlanItem::new(skill_verb, MIGRATE_LABEL, skill_what),
        agents_skill.undo_plan(),
        artifacts_skill.undo_plan(),
    ];
    items.extend(bundle_items(&bundle, dir));
    if bundle_kept {
        items.push(PlanItem::new(
            "keep",
            BUNDLE_LABEL,
            "edited; the complete bundle remains and may still execute",
        ));
    }
    let mut plan_block = heading(Stream::Out, "vivac setup claude-code --user --undo", dir);
    plan_block.push_str(&render_items(Stream::Out, &items));
    if custom_commands {
        plan_block.push_str(
            "\nWarning: custom opening or guard commands are kept and may still execute.\n",
        );
    }

    if a.has("dry-run") {
        outln!(
            "{}",
            super::claude_code::close_with(&plan_block, super::claude_code::DRY_RUN_LINE)
        );
        return Ok(0);
    }
    if !a.has("yes") && !super::stdin_is_terminal() {
        return Err(Failure::Model(super::no_terminal_text(
            super::Harness::ClaudeCode,
            a,
        )));
    }
    super::claude_code::print_plan(&plan_block);
    if !(a.has("yes") || super::ask("\nUndo it? [y/N] ")) {
        outln!("\nNothing written.");
        return Ok(0);
    }

    let mut writes = Vec::new();
    if taken.any() {
        // The file stays even when nothing else is left in it: it is the
        // person's, and this run only took its own entries out.
        let rendered = json::finalize(
            &json::render(&remaining, &settings.indent),
            settings.eol,
            settings.trailing_newline,
        );
        let before = settings_root.clone();
        writes.push(super::PlannedWrite {
            path: settings_path,
            action: super::Action::Write(rendered),
            original: Some(settings.raw.clone().into_bytes()),
            preserved: Some(Box::new(move |updated| {
                json::contained_in(updated, &before)
            })),
        });
    }
    if skill_ours {
        writes.push(super::PlannedWrite::delete(
            dir.join(MIGRATE_LABEL),
            skill_raw.unwrap().into_bytes(),
        ));
    }
    agents_skill.delete(&mut writes);
    artifacts_skill.delete(&mut writes);
    let applied = bundle.with_writes(writes)?.commit()?;
    print_bundle_cleanup(&applied);
    agents_skill.clean_empty_directory();
    artifacts_skill.clean_empty_directory();
    if skill_ours {
        super::claude_code::remove_if_empty(dir.join(MIGRATE_LABEL).parent());
    }

    if bundle_kept {
        outln!("\nThe edited opening bundle was kept and may still execute.");
    } else {
        outln!("\nUndone.");
    }
    if opencode_read && !dir.join(MIGRATE_LABEL).exists() {
        outln!("\n{OPENCODE_READ}");
    }
    Ok(0)
}

/// The one line said when the registry cannot be read, whatever was about to
/// look through it.
pub(super) const REGISTRY_UNREADABLE: &str =
    "The registry of known trees could not be read, so project setups were not looked for.";

/// Trees on this machine that also carry project-mode Claude Code files, and
/// the command that takes them off. Never modifies any of them.
fn print_project_trees() {
    list_project_trees(
        "These folders also have the project setup. Until you remove it, the agent there sees vivac's tools twice, and Claude Code opened in a repository below one of them asks about its .mcp.json and keeps the answer inside that repository:",
        "claude-code",
        has_project_setup,
    );
}

/// The registry's trees for which `has_setup` holds, each with the command
/// that takes its project setup off, under `sentence`. Never modifies any of
/// them. `harness` is the word `vivac setup` knows the harness by.
pub(super) fn list_project_trees(sentence: &str, harness: &str, has_setup: impl Fn(&Path) -> bool) {
    if super::in_refresh() {
        return;
    }
    let Some(store) = crate::store::store_dir() else {
        outln!("\n{REGISTRY_UNREADABLE}");
        return;
    };
    let folders = match crate::registry::known_folders(&store) {
        Ok(folders) => folders,
        Err(_) => {
            outln!("\n{REGISTRY_UNREADABLE}");
            return;
        }
    };
    let twice: Vec<&PathBuf> = folders.iter().filter(|f| has_setup(f)).collect();
    if twice.is_empty() {
        return;
    }
    outln!("\n{sentence}\n");
    for folder in twice {
        let shown = folder.display().to_string();
        let quoted = if shown.contains(' ') {
            format!("\"{shown}\"")
        } else {
            shown
        };
        outln!("  cd {quoted} && vivac setup {harness} --undo");
    }
}

/// Whether `folder` holds Claude Code files that project setup wrote: the
/// `vivac` server in `.mcp.json`, or the opening bundle.
fn has_project_setup(folder: &Path) -> bool {
    let bundle = std::fs::symlink_metadata(folder.join(".claude/skills/vivac-opening"))
        .is_ok_and(|metadata| metadata.is_dir());
    let server = read_json(&folder.join(".mcp.json"))
        .value
        .is_some_and(|root| {
            matches!(
                super::claude_code::mcp_state(&root),
                super::claude_code::McpState::Ours
            )
        });
    bundle || server
}
