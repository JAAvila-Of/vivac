//! What deleting a lane's folder would lose: changes git has not been told
//! about and commits that exist on no remote. Starts `git`, so only a command
//! calls it, never a hook.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::anchor;

/// What a repository holds that no copy elsewhere has.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Unsaved {
    Clean,
    Work {
        uncommitted: bool,
        /// Commits reachable from a branch and from no remote branch; `None`
        /// when the repository has no remote to count against.
        unpushed: Option<usize>,
    },
    /// Git could not be asked, so nothing can be said about it.
    Unknown,
}

/// Standard output of `git args` run in `repo`, or `None` when git did not
/// run, refused or took longer than [`GIT_LIMIT`].
///
/// `--no-optional-locks`: `status` would otherwise refresh the index and take
/// `index.lock` in a repository someone may be working in.
fn git_output(repo: &Path, args: &[&str]) -> Option<String> {
    output_within(
        crate::artifacts::files::git_command(repo)
            .arg("--no-optional-locks")
            .args(args),
        GIT_LIMIT,
    )
}

/// How long one git call may take before it is stopped.
const GIT_LIMIT: Duration = Duration::from_secs(10);

/// Standard output of `command` when it succeeds within `limit`. One that
/// is still running at `limit` is killed, and says nothing.
fn output_within(command: &mut Command, limit: Duration) -> Option<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // Read apart, so a full pipe never blocks the child, and never joined
    // once the limit passes: whatever git left running may hold the pipe.
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = stdout.read_to_end(&mut bytes).map(|_| bytes);
        sent.send(read).ok();
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                child.kill().ok();
                child.wait().ok();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let bytes = received
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok()?
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// What a repository holds that no other copy has. Ignored files and stashes
/// are not reported.
pub(crate) fn unsaved(repo: &Path) -> Unsaved {
    let Some(status) = git_output(repo, &["status", "--porcelain", "--untracked-files=all"]) else {
        return Unsaved::Unknown;
    };
    let uncommitted = !status.trim().is_empty();
    let Some(remotes) = git_output(repo, &["remote"]) else {
        return Unsaved::Unknown;
    };
    let unpushed = if remotes.trim().is_empty() {
        None
    } else {
        let Some(count) = git_output(
            repo,
            &[
                "rev-list",
                "--count",
                "HEAD",
                "--branches",
                "--not",
                "--remotes",
            ],
        ) else {
            return Unsaved::Unknown;
        };
        let Ok(count) = count.trim().parse::<usize>() else {
            return Unsaved::Unknown;
        };
        Some(count)
    };
    if !uncommitted && unpushed == Some(0) {
        Unsaved::Clean
    } else {
        Unsaved::Work {
            uncommitted,
            unpushed,
        }
    }
}

/// The roots of the repository's linked worktrees that still exist, read
/// from `<commondir>/worktrees/*/gitdir`. Nothing here starts `git`.
pub(crate) fn sites_of(repo: &Path) -> Vec<PathBuf> {
    let Some(common) = anchor::commondir_of(repo) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(common.join("worktrees")) else {
        return Vec::new();
    };
    let mut sites: Vec<PathBuf> = entries
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            anchor::live_site(&common, &name).map(|site| site.folder)
        })
        .collect();
    sites.sort();
    sites
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vivac-unsaved-{name}-{}", crate::id::ulid()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn git(at: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(at)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    fn real_git_repo(at: &Path) {
        std::fs::create_dir_all(at).unwrap();
        git(at, &["init", "-q"]);
        git(at, &["config", "user.email", "t@example.com"]);
        git(at, &["config", "user.name", "t"]);
        std::fs::write(at.join("f.txt"), "x").unwrap();
        git(at, &["add", "."]);
        git(
            at,
            &[
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=",
                "commit",
                "-q",
                "-m",
                "first",
            ],
        );
    }

    /// A repository whose only commit is pushed to a bare remote.
    fn pushed_repo(root: &Path) -> PathBuf {
        let remote = root.join("remote.git");
        std::fs::create_dir_all(&remote).unwrap();
        git(&remote, &["init", "-q", "--bare"]);
        let repo = root.join("repo");
        real_git_repo(&repo);
        git(
            &repo,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&repo, &["push", "-q", "origin", "HEAD"]);
        repo
    }

    #[test]
    fn a_clean_pushed_repo_is_clean() {
        let root = temp_dir("clean");
        let repo = pushed_repo(&root);
        assert_eq!(unsaved(&repo), Unsaved::Clean);
    }

    #[test]
    fn an_uncommitted_change_is_reported() {
        let root = temp_dir("dirty");
        let repo = pushed_repo(&root);
        std::fs::write(repo.join("g.txt"), "new").unwrap();
        assert_eq!(
            unsaved(&repo),
            Unsaved::Work {
                uncommitted: true,
                unpushed: Some(0)
            }
        );
    }

    #[test]
    fn commits_on_no_remote_are_counted() {
        let root = temp_dir("ahead");
        let repo = pushed_repo(&root);
        for n in ["a", "b"] {
            std::fs::write(repo.join(format!("{n}.txt")), n).unwrap();
            git(&repo, &["add", "."]);
            git(
                &repo,
                &[
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=",
                    "commit",
                    "-q",
                    "-m",
                    n,
                ],
            );
        }
        assert_eq!(
            unsaved(&repo),
            Unsaved::Work {
                uncommitted: false,
                unpushed: Some(2)
            }
        );
    }

    #[test]
    fn commits_on_a_detached_head_are_counted() {
        let root = temp_dir("detached");
        let repo = pushed_repo(&root);
        git(&repo, &["checkout", "-q", "--detach"]);
        std::fs::write(repo.join("d.txt"), "d").unwrap();
        git(&repo, &["add", "."]);
        git(
            &repo,
            &[
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=",
                "commit",
                "-q",
                "-m",
                "d",
            ],
        );
        assert_eq!(
            unsaved(&repo),
            Unsaved::Work {
                uncommitted: false,
                unpushed: Some(1)
            }
        );
    }

    #[test]
    fn untracked_files_are_reported_whatever_the_user_configured() {
        let root = temp_dir("untracked");
        let repo = pushed_repo(&root);
        git(&repo, &["config", "status.showUntrackedFiles", "no"]);
        std::fs::write(repo.join("u.txt"), "u").unwrap();
        assert_eq!(
            unsaved(&repo),
            Unsaved::Work {
                uncommitted: true,
                unpushed: Some(0)
            }
        );
    }

    #[test]
    fn a_repo_with_no_remote_says_so_instead_of_counting() {
        let root = temp_dir("noremote");
        let repo = root.join("repo");
        real_git_repo(&repo);
        assert_eq!(
            unsaved(&repo),
            Unsaved::Work {
                uncommitted: false,
                unpushed: None
            }
        );
    }

    #[test]
    fn a_call_that_outlives_its_limit_is_stopped_and_says_nothing() {
        const SLOW: &str = "VIVAC_UNSAVED_SLOW_CHILD";
        if std::env::var_os(SLOW).is_some() {
            std::thread::sleep(Duration::from_secs(15));
            return;
        }
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "lane_finish::unsaved::tests::a_call_that_outlives_its_limit_is_stopped_and_says_nothing",
            ])
            .env(SLOW, "1");
        let started = std::time::Instant::now();

        assert_eq!(
            output_within(&mut command, Duration::from_millis(500)),
            None
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_folder_git_cannot_read_is_unknown() {
        let root = temp_dir("unreadable");
        assert_eq!(unsaved(&root.join("missing")), Unsaved::Unknown);
        assert_eq!(unsaved(&root), Unsaved::Unknown);
    }

    #[test]
    fn the_sites_of_a_repo_are_found_without_git() {
        let root = temp_dir("sites");
        let repo = root.join("main");
        let alive = root.join("alive");
        let gone = root.join("gone");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&alive).unwrap();
        for (name, folder) in [("alive", &alive), ("gone", &gone)] {
            let admin = repo.join(".git").join("worktrees").join(name);
            std::fs::create_dir_all(&admin).unwrap();
            let pointer = folder.join(".git");
            std::fs::write(admin.join("gitdir"), format!("{}\n", pointer.display())).unwrap();
        }
        std::fs::write(alive.join(".git"), "gitdir: elsewhere\n").unwrap();

        assert_eq!(sites_of(&repo), vec![alive]);
    }
}
