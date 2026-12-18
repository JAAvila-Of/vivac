//! `vivac setup antigravity --user`: the same integration, installed once in
//! Antigravity's global configuration folder instead of in a project.
//!
//! It resolves no tree and plants none, so it runs anywhere. What it writes
//! is what project setup writes, under the names Antigravity reads there: the
//! hook group in `hooks.json`, the server in `mcp_config.json` and the three
//! skills under `skills/`. The pieces are `antigravity.rs`'s own, read and
//! written through the same code with another [`antigravity::Place`].

use super::antigravity;
use crate::args::Args;
use crate::failure::Failure;
use crate::output::outln;
use crate::plan::{heading, render_items};
use crate::style::{self, Stream};
use std::path::{Path, PathBuf};

const TRAILING_PARAGRAPH: &str = "The hooks run in every folder Antigravity opens, and the server is how the agent writes to the tree. Nothing outside ~/.gemini is touched, and no project file is written.";

const SESSION_PARAGRAPH: &str = "Open a new Antigravity conversation in any folder, in the CLI, the IDE or the app. Where a tree is reachable, the brief arrives when the conversation starts; elsewhere the hooks stay quiet.";

/// The CLI has its rules from this setup; the app and the editor read none
/// and ask (`f4568`).
const ALLOW_PARAGRAPH: &str = "The app and the IDE ask before vivac's tools run, unless they are set to run tools without asking. Answer \"Yes, and always allow\": the agent writes to the tree through them.";

const TWICE_SENTENCE: &str = "These folders also have the Antigravity project setup. Until you remove it, the IDE and the app may show the vivac server twice there.";

/// Antigravity's global configuration folder, `~/.gemini/config`. It has no
/// environment override: it follows the home folder the harness reads, which
/// on Windows is `USERPROFILE` (`d4547`).
pub(super) fn config_dir() -> Option<PathBuf> {
    crate::store::harness_home_dir().map(|home| home.join(".gemini").join("config"))
}

pub(super) fn run(a: &Args) -> Result<i32, Failure> {
    let Some(dir) = config_dir() else {
        return Err(Failure::usage(
            "Antigravity's configuration folder cannot be found: no home folder is set.",
        ));
    };
    if !std::fs::metadata(&dir).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(Failure::Model(format!(
            "  Antigravity's configuration folder does not exist: {}\n\n  \
             Run Antigravity once, or create it, then run this again.\n\n  Nothing written.",
            dir.display()
        )));
    }
    if a.has("undo") {
        undo(&dir, a)
    } else {
        apply(&dir, a)
    }
}

/// Whether a user-level setup is in place and intact: the hook group and the
/// server.
pub(super) fn installed() -> bool {
    config_dir().is_some_and(|dir| antigravity::intact_in(&dir, &antigravity::USER))
}

/// Whether the server entry there is the one an earlier vivac wrote, which
/// the app shows with no tools (`d4551`).
pub(super) fn server_stale() -> bool {
    config_dir().is_some_and(|dir| antigravity::server_stale_in(&dir, &antigravity::USER))
}

fn apply(dir: &Path, a: &Args) -> Result<i32, Failure> {
    let g = antigravity::inspect(dir, &antigravity::USER)?;
    let plan_block = format!(
        "{}{}",
        heading(Stream::Out, "vivac setup antigravity --user", dir),
        render_items(Stream::Out, &g.plan_items(&antigravity::USER))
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
            super::Harness::Antigravity,
            a,
        )));
    }
    super::claude_code::print_plan(&format!("{plan_block}\n{TRAILING_PARAGRAPH}"));
    if !(a.has("yes") || super::ask("\nWrite it? [y/N] ")) {
        outln!("\nNothing written.");
        return Ok(0);
    }

    super::commit(&g.writes(&antigravity::USER))?;

    outln!(
        "\n{}",
        super::written_paragraphs(style::good(Stream::Out, "Written."), || vec![
            SESSION_PARAGRAPH.to_string(),
            ALLOW_PARAGRAPH.to_string(),
            format!(
                "{} {}",
                style::bold(Stream::Out, "Undo:"),
                style::bold(Stream::Out, "vivac setup antigravity --user --undo")
            ),
        ])
    );
    print_project_trees();
    Ok(0)
}

fn undo(dir: &Path, a: &Args) -> Result<i32, Failure> {
    let u = antigravity::inspect_undo(dir, &antigravity::USER)?;
    // The skills here are Antigravity's alone, so nothing shares them.
    if u.nothing_to_undo(false) {
        outln!("Nothing to undo: none of what user-level setup writes is here.");
        return Ok(0);
    }

    let mut plan_block = heading(Stream::Out, "vivac setup antigravity --user --undo", dir);
    plan_block.push_str(&render_items(
        Stream::Out,
        &u.plan_items(&antigravity::USER, None),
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
            super::Harness::Antigravity,
            a,
        )));
    }
    super::claude_code::print_plan(&plan_block);
    if !(a.has("yes") || super::ask("\nUndo it? [y/N] ")) {
        outln!("\nNothing written.");
        return Ok(0);
    }

    super::commit(&u.writes(&antigravity::USER, false))?;
    u.clean_empty_directories(false);

    outln!("\nUndone.");
    Ok(0)
}

/// Trees on this machine that also carry the Antigravity project setup, and
/// the command that takes it off. Never modifies any of them.
fn print_project_trees() {
    super::claude_user::list_project_trees(
        TWICE_SENTENCE,
        "antigravity",
        antigravity::has_project_setup,
    );
}
