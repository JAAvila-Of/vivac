//! `vivac setup --refresh`: brings every setup this machine already has up
//! to this version, after one question.
//!
//! It looks at the user-level setup of each harness that has one and at
//! every folder the registry knows, and writes nothing until a person says
//! yes. What counts as set up there is what `--undo` would take off, and
//! what is pending is what the harness's own `apply` reads before it
//! decides, so this holds no second definition of either. A conflict is
//! listed and never applied: setup does not overwrite what it did not write.

use super::{antigravity, antigravity_user, opencode, opencode_user};
use super::{claude_code, claude_user, codex, codex_user, Harness, Pending};
use crate::args::Args;
use crate::failure::Failure;
use crate::output::outln;
use crate::plan::{heading, render_items, PlanItem};
use crate::style::Stream;
use std::path::{Path, PathBuf};

/// One place a harness is set up, and what a run there would do.
struct Found {
    harness: Harness,
    /// The project folder, or the harness's own configuration folder.
    folder: PathBuf,
    user: bool,
    pending: Pending,
}

/// A harness's user-level setup: where it lives, and the two reads that
/// the harness's own setup makes.
struct UserLevel {
    harness: Harness,
    dir: fn() -> Option<PathBuf>,
    set_up_in: fn(&Path) -> bool,
    pending: fn(&Path) -> Result<Pending, Failure>,
}

fn user_levels() -> [UserLevel; 4] {
    [
        UserLevel {
            harness: Harness::ClaudeCode,
            dir: claude_user::config_dir,
            set_up_in: claude_user::set_up_in,
            pending: claude_user::pending,
        },
        UserLevel {
            harness: Harness::Codex,
            dir: codex_user::home_dir,
            set_up_in: |dir| codex::set_up_in(dir, &codex::USER, false),
            pending: |dir| codex::pending(dir, &codex::USER),
        },
        UserLevel {
            harness: Harness::Antigravity,
            dir: antigravity_user::config_dir,
            set_up_in: |dir| antigravity::set_up_in(dir, &antigravity::USER, false),
            pending: |dir| antigravity::pending(dir, &antigravity::USER),
        },
        UserLevel {
            harness: Harness::Opencode,
            dir: opencode_user::config_dir,
            set_up_in: |dir| opencode::set_up_in(dir, &opencode::USER),
            pending: opencode_user::pending,
        },
    ]
}

fn is_directory(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

/// Whether `harness` is set up in `folder`, by the read its `--undo` makes.
fn project_set_up(harness: Harness, folder: &Path) -> bool {
    let shared = || super::skills_shared_with(folder, harness).is_some();
    match harness {
        Harness::ClaudeCode => claude_code::set_up_in(folder),
        Harness::Codex => codex::set_up_in(folder, &codex::PROJECT, shared()),
        Harness::Antigravity => antigravity::set_up_in(folder, &antigravity::PROJECT, shared()),
        Harness::Opencode => opencode::set_up_in(folder, &opencode::PROJECT),
    }
}

/// Whether the read `--undo` makes in `folder` succeeds and finds nothing of
/// `harness`'s setup there. A read that fails is not this.
pub(super) fn holds_nothing_of_setup(harness: Harness, folder: &Path) -> bool {
    let shared = || super::skills_shared_with(folder, harness).is_some();
    match harness {
        Harness::ClaudeCode => claude_code::holds_nothing_of_setup(folder),
        Harness::Codex => codex::holds_nothing_of_setup(folder, &codex::PROJECT, shared()),
        Harness::Antigravity => {
            antigravity::holds_nothing_of_setup(folder, &antigravity::PROJECT, shared())
        }
        Harness::Opencode => opencode::holds_nothing_of_setup(folder, &opencode::PROJECT),
    }
}

/// What `harness`'s setup would do in `folder`, by the read its `apply` makes.
fn project_pending(harness: Harness, folder: &Path) -> Result<Pending, Failure> {
    match harness {
        Harness::ClaudeCode => claude_code::pending(folder),
        Harness::Codex => codex::pending(folder, &codex::PROJECT),
        Harness::Antigravity => antigravity::pending(folder, &antigravity::PROJECT),
        Harness::Opencode => opencode::pending(folder, &opencode::PROJECT),
    }
}

/// A read that failed for a reason other than a conflict still leaves
/// nothing this run can write, so a person is sent to look.
fn classify(read: Result<Pending, Failure>) -> Pending {
    read.unwrap_or(Pending::Conflict)
}

/// Every place on this machine a setup is in, in the order they are shown:
/// the user level first, then each known folder with its harnesses. The
/// flag is false when the registry could not be read.
fn scan() -> (Vec<Found>, bool) {
    let mut found = Vec::new();
    for level in user_levels() {
        let Some(dir) = (level.dir)() else { continue };
        if is_directory(&dir) && (level.set_up_in)(&dir) {
            let pending = classify((level.pending)(&dir));
            found.push(Found {
                harness: level.harness,
                folder: dir,
                user: true,
                pending,
            });
        }
    }
    let folders =
        crate::store::store_dir().and_then(|store| crate::registry::known_folders(&store).ok());
    let Some(folders) = folders else {
        return (found, false);
    };
    for folder in folders.iter().filter(|folder| is_directory(folder)) {
        for harness in super::HARNESSES
            .iter()
            .filter_map(|w| Harness::from_word(w))
        {
            if project_set_up(harness, folder) {
                found.push(Found {
                    harness,
                    folder: folder.clone(),
                    user: false,
                    pending: classify(project_pending(harness, folder)),
                });
            }
        }
    }
    (found, true)
}

fn refusal_with_yes() -> Failure {
    Failure::usage(
        "--refresh can write in other projects too, so it asks a person: run it in a terminal.",
    )
}

fn refusal_with_target() -> Failure {
    Failure::usage(
        "--refresh looks at every setup on this machine; it takes no harness, --user or --undo.",
    )
}

/// The row a place to write shows in the plan.
fn plan_item(found: &Found) -> PlanItem {
    let word = found.harness.word();
    let what = if found.user {
        format!("{word} user-level setup, written by an earlier vivac")
    } else {
        format!("{word} setup, written by an earlier vivac")
    };
    PlanItem::new("update", found.folder.display().to_string(), what)
}

/// The command a person runs to see why setup refuses in a place.
fn conflict_line(found: &Found) -> String {
    let word = found.harness.word();
    if found.user {
        format!("  vivac setup {word} --user")
    } else {
        let folder = found.folder.display().to_string();
        format!(
            "  cd {} && vivac setup {word}",
            super::quoted_if_it_has_a_space(&folder)
        )
    }
}

/// The words of the setup run that writes one place: its harness, `--user`
/// where it is the user level, and `--yes`, since the question was asked
/// once for all of them.
fn setup_words(found: &Found) -> Vec<String> {
    let mut words = vec![found.harness.word().to_string()];
    if found.user {
        words.push("--user".to_string());
    }
    words.push("--yes".to_string());
    words
}

/// What a run of [`apply_all`] did.
struct Applied {
    /// How many places were written.
    written: usize,
    /// Whether a Codex place, project or user level, was among them.
    codex: bool,
}

/// What a person must do once a Codex hook has changed, since Codex asks
/// again about each one and vivac never answers for them.
const CODEX_HOOKS_LINE: &str =
    "\nCodex asks again about each hook that changed: run /hooks inside Codex.";

/// Runs the setup of every place in `sites`, one after the other, each in
/// its own folder. A failure is printed and the rest still run. Each setup
/// says only how it went, not the text meant for a first run.
fn apply_all(sites: &[&Found]) -> Applied {
    apply_with(sites, |found| {
        Args::parse(setup_words(found)).and_then(|args| super::dispatch(&found.folder, &args))
    })
}

/// [`apply_all`] with the run of one place given, so the bookkeeping around
/// it can be checked without writing anywhere.
fn apply_with(sites: &[&Found], run_one: impl Fn(&Found) -> Result<i32, Failure>) -> Applied {
    super::during_refresh(|| {
        let mut applied = Applied {
            written: 0,
            codex: false,
        };
        for found in sites {
            // A blank line sets each place's plan apart from the one before.
            outln!();
            match run_one(found) {
                Ok(0) => {
                    applied.written += 1;
                    applied.codex |= found.harness == Harness::Codex;
                }
                Ok(_) => {}
                Err(failure) => {
                    crate::output::flush();
                    failure.print_to_stderr();
                }
            }
        }
        applied
    })
}

pub(super) fn run(cwd: &Path, a: &Args) -> Result<i32, Failure> {
    if a.has("yes") {
        return Err(refusal_with_yes());
    }
    let with_target = a.positional(0).is_some()
        || a.has("user")
        || a.has("undo")
        || super::MOVED_TO_INIT.iter().any(|flag| a.has(flag));
    if with_target {
        return Err(refusal_with_target());
    }

    let (found, registry_read) = scan();
    if !registry_read {
        outln!("{}", claude_user::REGISTRY_UNREADABLE);
    }
    if found.is_empty() {
        // With the registry unread, nothing found here proves nothing about
        // the projects, and the line above already says so.
        if !registry_read {
            return Ok(0);
        }
        outln!("vivac is not set up anywhere on this machine yet: run vivac setup <harness> in a project.");
        return Ok(0);
    }
    let to_write: Vec<&Found> = found
        .iter()
        .filter(|f| f.pending == Pending::Writes)
        .collect();
    let conflicts: Vec<&Found> = found
        .iter()
        .filter(|f| f.pending == Pending::Conflict)
        .collect();
    if to_write.is_empty() && conflicts.is_empty() {
        if found.len() == 1 {
            outln!("Setup is current in the one place vivac set it up.");
        } else {
            outln!(
                "Setup is current in all {} places vivac set it up.",
                found.len()
            );
        }
        return Ok(0);
    }

    let mut body = String::new();
    if !to_write.is_empty() {
        let items: Vec<PlanItem> = to_write.iter().map(|f| plan_item(f)).collect();
        body.push_str(&heading(Stream::Out, "vivac setup --refresh", cwd));
        body.push_str(&render_items(Stream::Out, &items));
    }
    if !conflicts.is_empty() {
        if !to_write.is_empty() {
            body.push('\n');
        }
        body.push_str(
            "These need you: setup there will not overwrite what it did not write. \
             Run it there to see why:\n\n",
        );
        for place in &conflicts {
            body.push_str(&conflict_line(place));
            body.push('\n');
        }
    }
    if to_write.is_empty() {
        outln!("{}", body.trim_end_matches('\n'));
        return Ok(0);
    }

    if a.has("dry-run") {
        outln!(
            "{}",
            claude_code::close_with(&body, claude_code::DRY_RUN_LINE)
        );
        return Ok(0);
    }
    if !super::stdin_is_terminal() {
        outln!(
            "{}",
            claude_code::close_with(
                &body,
                "In a terminal, vivac setup --refresh asks and does this for you."
            )
        );
        return Ok(0);
    }

    claude_code::print_plan(&body);
    let question = if to_write.len() == 1 {
        "\nUpdate the setup in this one place? [y/N] ".to_string()
    } else {
        format!(
            "\nUpdate the setup in these {} places? [y/N] ",
            to_write.len()
        )
    };
    if !super::ask(&question) {
        outln!("\nNothing was changed.");
        return Ok(0);
    }
    let applied = apply_all(&to_write);
    // With one place, its own setup has already said how it went.
    if to_write.len() > 1 {
        outln!(
            "\nUpdated {} of {} places.",
            applied.written,
            to_write.len()
        );
    }
    if applied.codex {
        outln!("{CODEX_HOOKS_LINE}");
    }
    Ok(i32::from(applied.written < to_write.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(harness: Harness, user: bool) -> Found {
        Found {
            harness,
            folder: PathBuf::from("some folder"),
            user,
            pending: Pending::Writes,
        }
    }

    #[test]
    fn a_project_place_is_written_with_its_harness_and_yes_only() {
        let words = setup_words(&place(Harness::Opencode, false));
        assert_eq!(words, ["opencode", "--yes"]);
        let args = Args::parse(words).unwrap();
        assert_eq!(args.positional(0), Some("opencode"));
        assert!(args.has("yes") && !args.has("user"));
    }

    #[test]
    fn a_user_place_is_written_with_user_and_yes() {
        let words = setup_words(&place(Harness::Codex, true));
        assert_eq!(words, ["codex", "--user", "--yes"]);
        let args = Args::parse(words).unwrap();
        assert_eq!(args.positional(0), Some("codex"));
        assert!(args.has("yes") && args.has("user"));
    }

    #[test]
    fn a_conflict_names_the_command_that_shows_why_and_quotes_a_folder_with_spaces() {
        assert_eq!(
            conflict_line(&place(Harness::Codex, false)),
            "  cd \"some folder\" && vivac setup codex"
        );
        assert_eq!(
            conflict_line(&place(Harness::ClaudeCode, true)),
            "  vivac setup claude-code --user"
        );
    }

    #[test]
    fn a_codex_place_that_was_written_is_reported_and_a_failed_one_is_not() {
        let codex = place(Harness::Codex, true);
        let claude = place(Harness::ClaudeCode, false);
        let sites = [&claude, &codex];
        let applied = apply_with(&sites, |found| {
            if found.harness == Harness::Codex {
                Err(Failure::usage("refused"))
            } else {
                Ok(0)
            }
        });
        assert_eq!(applied.written, 1);
        assert!(!applied.codex);

        let applied = apply_with(&sites, |_| Ok(0));
        assert_eq!(applied.written, 2);
        assert!(applied.codex);
    }

    #[test]
    fn each_place_runs_with_the_first_run_text_left_out() {
        let claude = place(Harness::ClaudeCode, false);
        let seen = std::cell::RefCell::new(Vec::new());
        apply_with(&[&claude], |_| {
            seen.borrow_mut()
                .push(super::super::first_run_text(|| "advice".to_string()));
            Ok(0)
        });
        assert_eq!(*seen.borrow(), [String::new()]);
        assert_eq!(
            super::super::first_run_text(|| "advice".to_string()),
            "advice"
        );
    }
}
