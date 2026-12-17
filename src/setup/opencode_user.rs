//! `vivac setup opencode --user`: the same integration, installed once in
//! OpenCode's own configuration folder instead of in a project.
//!
//! It resolves no tree and plants none, so it runs anywhere. What it writes
//! is what project setup writes, in the layout OpenCode reads from its
//! configuration folder: the plugin under `plugins/`, the server in
//! `opencode.json` and the skills under `skills/`. The pieces are
//! `opencode.rs`'s own, read and written through the same code with another
//! [`opencode::Place`].
//!
//! OpenCode also reads the skills under `.claude/skills` and `.agents/skills`
//! in the home folder. A skill it already finds there is not copied, so it
//! never holds two of the same name; one this setup copied earlier is taken
//! away once the other is there.

use super::opencode;
use crate::args::Args;
use crate::failure::Failure;
use crate::output::outln;
use crate::plan::{heading, render_items, PlanItem};
use crate::style::{self, Stream};
use std::path::{Path, PathBuf};

const SKILLS: [&str; 3] = ["vivac-migrate", "vivac-agents", "vivac-artifacts"];

const TRAILING_PARAGRAPH: &str = "The plugin runs vivac in every OpenCode session, and the server is how the agent writes to the tree. Nothing outside OpenCode's configuration folder is touched, and no project file is written.";

const SESSION_PARAGRAPH: &str = "Open a new OpenCode session in any folder. Where a tree is reachable the brief arrives with the first message; elsewhere vivac stays quiet.";

const TWICE_SENTENCE: &str = "These folders also have the OpenCode project setup. Until you remove it, the plugin runs twice there and the agent sees vivac's tools twice:";

/// OpenCode's configuration folder: `XDG_CONFIG_HOME/opencode` when that is
/// set and not empty, `<home>/.config/opencode` otherwise, on every system.
pub(super) fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("XDG_CONFIG_HOME") {
        Some(base) if !base.is_empty() => Some(PathBuf::from(base).join("opencode")),
        _ => crate::store::harness_home_dir().map(|home| home.join(".config").join("opencode")),
    }
}

pub(super) fn run(a: &Args) -> Result<i32, Failure> {
    let Some(dir) = config_dir() else {
        return Err(Failure::usage(
            "OpenCode's configuration folder cannot be found: no home folder is set.\n\n  \
             Set XDG_CONFIG_HOME to the folder that holds it and run this again.",
        ));
    };
    if !std::fs::metadata(&dir).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(Failure::Model(format!(
            "  OpenCode's configuration folder does not exist: {}\n\n  \
             Run OpenCode once, or create it, then run this again.\n\n  Nothing written.",
            dir.display()
        )));
    }
    if a.has("undo") {
        undo(&dir, a)
    } else {
        apply(&dir, a)
    }
}

/// Whether a user-level setup is in place and intact: the plugin and the
/// server.
pub(super) fn installed() -> bool {
    config_dir().is_some_and(|dir| opencode::intact_in(&dir, &opencode::USER))
}

/// Where OpenCode already reads the skill `name` from outside its own
/// folder: the first of `<home>/.claude/skills` and `<home>/.agents/skills`
/// that holds it. `CLAUDE_CONFIG_DIR` does not move this: OpenCode reads the
/// home folder.
pub(super) fn readable_skill(name: &str) -> Option<PathBuf> {
    let home = crate::store::harness_home_dir()?;
    [".claude", ".agents"]
        .into_iter()
        .map(|dir| home.join(dir).join("skills").join(name).join("SKILL.md"))
        .find(|path| path.is_file())
}

/// Whether a user-level setup is here, intact or not, and reads at least
/// one skill from `claude_dir`, Claude Code's configuration folder, instead of
/// holding its own. Claude Code's `--undo` says so when it takes them.
pub(super) fn reads_skills_from(claude_dir: &Path) -> bool {
    set_up_beside(claude_dir).is_some_and(|dir| {
        SKILLS.into_iter().any(|name| {
            !dir.join("skills").join(name).join("SKILL.md").exists()
                && claude_dir
                    .join("skills")
                    .join(name)
                    .join("SKILL.md")
                    .is_file()
        })
    })
}

/// Whether a user-level setup is here and holds its own copy of a skill that
/// `claude_dir` holds too: OpenCode then reads both, until this setup runs
/// again and drops its copy.
pub(super) fn holds_own_copies(claude_dir: &Path) -> bool {
    set_up_beside(claude_dir).is_some_and(|dir| {
        SKILLS.into_iter().any(|name| {
            dir.join("skills").join(name).join("SKILL.md").is_file()
                && claude_dir
                    .join("skills")
                    .join(name)
                    .join("SKILL.md")
                    .is_file()
        })
    })
}

/// OpenCode's configuration folder, when a user-level setup is there and
/// `claude_dir` is the folder OpenCode reads skills from.
fn set_up_beside(claude_dir: &Path) -> Option<PathBuf> {
    let home = crate::store::harness_home_dir()?;
    if !same_dir(claude_dir, &home.join(".claude")) {
        return None;
    }
    config_dir().filter(|dir| opencode::set_up_in(dir, &opencode::USER))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// A skill OpenCode already reads from outside its folder, and the copy
/// this setup holds of it, if any and if it is setup's.
struct ReadElsewhere {
    label: &'static str,
    from: PathBuf,
    own_copy: Option<super::PlannedWrite>,
}

fn read_elsewhere(dir: &Path) -> Vec<ReadElsewhere> {
    let labels = [
        opencode::USER.skill,
        opencode::USER.agents_label,
        opencode::USER.artifacts_label,
    ];
    SKILLS
        .into_iter()
        .zip(labels)
        .filter_map(|(name, label)| {
            let from = readable_skill(name)?;
            let path = dir.join(label);
            let own_copy = std::fs::read_to_string(&path)
                .ok()
                .filter(|text| ours(name, dir, label, text))
                .map(|text| super::PlannedWrite::delete(path, text.into_bytes()));
            Some(ReadElsewhere {
                label,
                from,
                own_copy,
            })
        })
        .collect()
}

fn ours(name: &str, dir: &Path, label: &'static str, text: &str) -> bool {
    match name {
        "vivac-migrate" => super::claude_code::skill_fingerprint_intact(text),
        "vivac-artifacts" => super::artifacts_skill::read(dir, label).ours(),
        _ => super::agents_skill::Skill::read(dir, label).ours(),
    }
}

/// The plan and the writes of one run: a skill read elsewhere is not
/// written, and setup's own copy of it goes. The plan names the file
/// OpenCode reads, which is there, rather than a copy here that is not.
fn plan(dir: &Path) -> Result<(Vec<PlanItem>, Vec<super::PlannedWrite>), Failure> {
    let found =
        opencode::inspect(dir, &opencode::USER).map_err(|failure| in_folder(dir, failure))?;
    let mut items = found.plan_items(&opencode::USER);
    let mut writes = found.writes();
    for skill in read_elsewhere(dir) {
        let path = dir.join(skill.label);
        writes.retain(|write| write.path != path);
        let item = if skill.own_copy.is_some() {
            PlanItem::new(
                "remove",
                skill.label,
                format!("OpenCode reads it from {}", skill.from.display()),
            )
        } else {
            PlanItem::new(
                "keep",
                skill.from.display().to_string(),
                "OpenCode reads it here, so setup does not copy it",
            )
        };
        if let Some(slot) = items.iter_mut().find(|item| item.path == skill.label) {
            *slot = item;
        }
        writes.extend(skill.own_copy);
    }
    Ok((items, writes))
}

/// A refusal, said to be about OpenCode's configuration folder: the paths in
/// it are relative to that folder, and the person may have run this anywhere.
fn in_folder(dir: &Path, failure: Failure) -> Failure {
    match failure {
        Failure::Model(message) => Failure::Model(format!(
            "  In OpenCode's configuration folder, {}:\n\n{message}",
            dir.display()
        )),
        other => other,
    }
}

/// The folders of the skills this run took away, once they are empty.
fn remove_emptied_folders(writes: &[super::PlannedWrite]) {
    for write in writes {
        if matches!(write.action, super::Action::Delete) {
            super::claude_code::remove_if_empty(write.path.parent());
        }
    }
}

/// What a user-level setup run would do in `dir`, written nowhere.
pub(super) fn pending(dir: &Path) -> Result<super::Pending, Failure> {
    super::pending_of(plan(dir), |(_, writes)| writes.is_empty())
}

fn apply(dir: &Path, a: &Args) -> Result<i32, Failure> {
    let (items, writes) = plan(dir)?;
    let plan_block = format!(
        "{}{}",
        heading(Stream::Out, "vivac setup opencode --user", dir),
        render_items(Stream::Out, &items)
    );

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

    if writes.is_empty() {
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
            super::Harness::Opencode,
            a,
        )));
    }
    super::claude_code::print_plan(&format!("{plan_block}\n{TRAILING_PARAGRAPH}"));
    if !(a.has("yes") || super::ask("\nWrite it? [y/N] ")) {
        outln!("\nNothing written.");
        return Ok(0);
    }

    super::commit(&writes)?;
    remove_emptied_folders(&writes);

    outln!(
        "\n{}",
        super::written_paragraphs(style::good(Stream::Out, "Written."), || vec![
            SESSION_PARAGRAPH.to_string(),
            format!(
                "{} {}",
                style::bold(Stream::Out, "Undo:"),
                style::bold(Stream::Out, "vivac setup opencode --user --undo")
            ),
        ])
    );
    print_project_trees();
    Ok(0)
}

fn undo(dir: &Path, a: &Args) -> Result<i32, Failure> {
    let found =
        opencode::inspect_undo(dir, &opencode::USER).map_err(|failure| in_folder(dir, failure))?;
    if found.nothing_to_undo() {
        outln!("Nothing to undo: none of what user-level setup writes is here.");
        return Ok(0);
    }

    let mut plan_block = heading(Stream::Out, "vivac setup opencode --user --undo", dir);
    plan_block.push_str(&render_items(
        Stream::Out,
        &found.plan_items(&opencode::USER),
    ));

    if a.has("dry-run") {
        outln!(
            "{}",
            super::claude_code::close_with(&plan_block, super::claude_code::DRY_RUN_LINE)
        );
        return Ok(0);
    }
    if !a.has("yes") && !super::stdin_is_terminal() {
        return Err(Failure::Model(super::no_terminal_text(
            super::Harness::Opencode,
            a,
        )));
    }
    super::claude_code::print_plan(&plan_block);
    if !(a.has("yes") || super::ask("\nUndo it? [y/N] ")) {
        outln!("\nNothing written.");
        return Ok(0);
    }

    super::commit(&found.writes(&opencode::USER))?;
    found.clean_up(dir, &opencode::USER);

    outln!("\nUndone. Nothing outside OpenCode's configuration folder was touched.");
    Ok(0)
}

/// Trees on this machine that also carry the OpenCode project setup, and the
/// command that takes it off. Never modifies any of them.
fn print_project_trees() {
    super::claude_user::list_project_trees(TWICE_SENTENCE, "opencode", opencode::installed);
}
