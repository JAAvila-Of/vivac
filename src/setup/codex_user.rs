//! `vivac setup codex --user`: the same integration, installed once in
//! Codex's own home folder instead of in a project.
//!
//! It resolves no tree and plants none, so it runs anywhere. What it writes
//! is what project setup writes, in the layout Codex reads from its home
//! folder: the server in `config.toml`, the hooks in `hooks.json` and the
//! three skills under `skills/`. The pieces are `codex.rs`'s own, read and
//! written through the same code with another [`codex::Place`].
//!
//! Trust is the person's: vivac never writes the approval Codex keeps for
//! each hook, so the closing text sends them to approve the hooks inside
//! Codex.

use super::codex;
use crate::args::Args;
use crate::failure::Failure;
use crate::output::outln;
use crate::plan::{heading, render_items};
use crate::style::{self, Stream};
use std::path::{Path, PathBuf};

const TRAILING_PARAGRAPH: &str = "The hooks run in every folder Codex opens, and the server is how the agent writes to the tree. Nothing outside Codex's home folder is touched, and no project file is written.";

const WRITTEN_PARAGRAPH: &str = "The vivac server, the four session hooks and the three skills are in Codex's home folder. Nothing outside it was touched, and no project file was written.";

const APPROVAL_PARAGRAPH: &str = "Codex runs a hook only after you approve it, and vivac never writes that approval for you. Open Codex and approve the vivac hooks there.";

const TWICE_SENTENCE: &str = "These folders also have the project setup. Until you remove it, every vivac hook runs twice in that tree and the agent sees vivac's tools twice:";

/// Codex's home folder: `CODEX_HOME` when it is set and not empty,
/// `<home>/.codex` otherwise.
pub(super) fn home_dir() -> Option<PathBuf> {
    crate::agents::harness_home("CODEX_HOME", ".codex")
}

pub(super) fn run(a: &Args) -> Result<i32, Failure> {
    let Some(dir) = home_dir() else {
        return Err(Failure::usage(
            "Codex's home folder cannot be found: no home folder is set.\n\n  \
             Set CODEX_HOME to it and run this again.",
        ));
    };
    if !std::fs::metadata(&dir).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(Failure::Model(format!(
            "  Codex's home folder does not exist: {}\n\n  \
             Run Codex once, or create it, then run this again.\n\n  Nothing written.",
            dir.display()
        )));
    }
    if a.has("undo") {
        undo(&dir, a)
    } else {
        apply(&dir, a)
    }
}

/// Whether a user-level setup is in place and intact: the marked server block
/// and every hook.
pub(super) fn installed() -> bool {
    home_dir().is_some_and(|dir| codex::intact_in(&dir, &codex::USER))
}

fn apply(dir: &Path, a: &Args) -> Result<i32, Failure> {
    let g = codex::inspect(dir, &codex::USER)?;
    let plan_block = format!(
        "{}{}",
        heading(Stream::Out, "vivac setup codex --user", dir),
        render_items(Stream::Out, &g.plan_items(&codex::USER))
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

    if g.nothing_to_write() {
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
            super::Harness::Codex,
            a,
        )));
    }
    super::claude_code::print_plan(&format!("{plan_block}\n{TRAILING_PARAGRAPH}"));
    if !(a.has("yes") || super::ask("\nWrite it? [y/N] ")) {
        outln!("\nNothing written.");
        return Ok(0);
    }

    super::commit(&g.writes())?;

    outln!(
        "\n{}\n\n{WRITTEN_PARAGRAPH}\n\n{APPROVAL_PARAGRAPH}\n\n{}\n\n{} {}",
        style::good(Stream::Out, "Written."),
        codex::hook_paragraph(),
        style::bold(Stream::Out, "Undo:"),
        style::bold(Stream::Out, "vivac setup codex --user --undo")
    );
    print_project_trees();
    Ok(0)
}

fn undo(dir: &Path, a: &Args) -> Result<i32, Failure> {
    let u = codex::inspect_undo(dir, &codex::USER)?;
    if u.nothing_to_undo(false) {
        outln!("Nothing to undo: none of what user-level setup writes is here.");
        return Ok(0);
    }

    let mut plan_block = heading(Stream::Out, "vivac setup codex --user --undo", dir);
    plan_block.push_str(&render_items(
        Stream::Out,
        &u.plan_items(&codex::USER, None),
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
            super::Harness::Codex,
            a,
        )));
    }
    super::claude_code::print_plan(&plan_block);
    if !(a.has("yes") || super::ask("\nUndo it? [y/N] ")) {
        outln!("\nNothing written.");
        return Ok(0);
    }

    super::commit(&u.writes(&codex::USER, false))?;
    u.clean_empty_directories(false);

    outln!(
        "\nUndone. The approvals Codex stored in [hooks.state] are Codex's own and stay where they are."
    );
    Ok(0)
}

/// Trees on this machine that also carry the Codex project setup, and the
/// command that takes it off. Never modifies any of them.
fn print_project_trees() {
    super::claude_user::list_project_trees(TWICE_SENTENCE, "codex", codex::installed);
}
