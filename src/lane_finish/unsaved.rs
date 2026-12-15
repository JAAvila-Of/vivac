//! What deleting a lane's folder would lose: changes git has not been told
//! about, commits that exist on no remote, what git ignores and what lies
//! outside every repository. Starts `git`, so only a command calls it, never
//! a hook.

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
        /// A stash exists: changes kept aside that no branch and no remote
        /// holds, so neither `status` nor the count above sees them.
        stashed: bool,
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

/// What a repository holds that no other copy has, in git's own terms,
/// stashes included; what git ignores is [`ignored`]'s.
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
    let Some(stashes) = git_output(repo, &["stash", "list"]) else {
        return Unsaved::Unknown;
    };
    let stashed = !stashes.trim().is_empty();
    if !uncommitted && unpushed == Some(0) && !stashed {
        Unsaved::Clean
    } else {
        Unsaved::Work {
            uncommitted,
            unpushed,
            stashed,
        }
    }
}

/// Folder names that a build or a tool makes again, so deleting them loses
/// nothing: counted, never named. A name off this list is named: better
/// one name too many than one loss unsaid.
const BUILD_FOLDERS: &[&str] = &[
    "bin",
    "obj",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".angular",
    ".terraform",
    ".gradle",
    ".vs",
    ".venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
];

/// What git ignores in a repository: the paths to look at before deleting,
/// and how many folders a build makes again.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Ignored {
    Listed {
        /// Relative to the repository, a folder ending in `/`.
        named: Vec<String>,
        build: usize,
    },
    /// Git could not be asked.
    Unknown,
}

/// What git ignores in `repo`: each path an ignore pattern matches, a
/// matching folder as one entry. A folder that only holds ignored paths is
/// not one, so `src/obj/` stays a build folder instead of hiding as `src/`.
/// `skip` is a path git reports that is not to be counted: the lane's own
/// `.vivac/` when the repository is the lane's folder.
pub(crate) fn ignored(repo: &Path, skip: Option<&str>) -> Ignored {
    let Some(status) = git_output(
        repo,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--ignored=matching",
            "--untracked-files=normal",
        ],
    ) else {
        return Ignored::Unknown;
    };
    let mut named = Vec::new();
    let mut build = 0;
    let mut entries = status.split('\0');
    while let Some(entry) = entries.next() {
        let (code, path) = (entry.get(..2), entry.get(3..));
        if matches!(code, Some(c) if c.starts_with('R') || c.starts_with('C')) {
            // A rename or copy carries its source as the next entry.
            entries.next();
            continue;
        }
        let (Some("!!"), Some(path)) = (code, path) else {
            continue;
        };
        if Some(path) == skip {
            continue;
        }
        let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        if path.ends_with('/') && BUILD_FOLDERS.contains(&last) {
            build += 1;
        } else {
            named.push(path.to_string());
        }
    }
    // Nearest the root first: a folder of plans or a log the person left
    // there, before a generated file deep in the tree.
    named.sort_by(|a, b| {
        let depth = |p: &str| p.trim_end_matches('/').matches('/').count();
        depth(a).cmp(&depth(b)).then_with(|| a.cmp(b))
    });
    Ignored::Listed { named, build }
}

/// What the lane's folder holds outside every repository and worktree in
/// `held`: names relative to `dir`, a folder ending in `/`. A folder that
/// holds one of them is looked into instead of named; a repository nobody
/// declared comes back apart, so its own state can be asked. The folder's
/// own `.vivac` and symbolic links are left out: deleting a link loses
/// nothing it points at. A folder with no file in it at any depth is left
/// out too: deleting it loses nothing. Nothing here starts `git`.
pub(crate) fn outside(dir: &Path, held: &[PathBuf]) -> (Vec<String>, Vec<PathBuf>) {
    // One spelling for both sides, so a worktree whose path git wrote with
    // other separators or case still matches the entry that holds it.
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let held: Vec<PathBuf> = held.iter().map(|h| real(h)).collect();
    let mut names = Vec::new();
    let mut undeclared = Vec::new();
    walk_outside(&real(dir), "", &held, &mut names, &mut undeclared);
    names.sort();
    (names, undeclared)
}

fn walk_outside(
    at: &Path,
    prefix: &str,
    held: &[PathBuf],
    names: &mut Vec<String>,
    undeclared: &mut Vec<PathBuf>,
) {
    let Ok(entries) = std::fs::read_dir(at) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if prefix.is_empty() && name == ".vivac" {
            continue;
        }
        let path = entry.path();
        if held.iter().any(|h| anchor::same_folder(h, &path)) {
            continue;
        }
        if !kind.is_dir() {
            names.push(format!("{prefix}{name}"));
            continue;
        }
        if held.iter().any(|h| h.starts_with(&path)) {
            walk_outside(&path, &format!("{prefix}{name}/"), held, names, undeclared);
        } else if path.join(".git").exists() {
            undeclared.push(path);
        } else if holds_a_file(&path) {
            names.push(format!("{prefix}{name}/"));
        }
    }
}

/// Whether deleting `dir` would lose a file: true at the first one found at
/// any depth, so a large folder stops early. A symbolic link is not one, the
/// same as above, and a folder that cannot be read counts as holding one:
/// what could not be looked at is never called empty.
fn holds_a_file(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    entries.flatten().any(|entry| match entry.file_type() {
        Ok(kind) if kind.is_symlink() => false,
        Ok(kind) if kind.is_dir() => holds_a_file(&entry.path()),
        _ => true,
    })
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
                unpushed: Some(0),
                stashed: false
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
                unpushed: Some(2),
                stashed: false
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
                unpushed: Some(1),
                stashed: false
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
                unpushed: Some(0),
                stashed: false
            }
        );
    }

    #[test]
    fn a_stash_is_reported_though_status_and_branches_say_nothing() {
        let root = temp_dir("stash");
        let repo = pushed_repo(&root);
        std::fs::write(repo.join("f.txt"), "changed").unwrap();
        git(
            &repo,
            &[
                "-c",
                "user.email=t@example.com",
                "-c",
                "user.name=t",
                "stash",
                "-q",
            ],
        );
        assert_eq!(
            unsaved(&repo),
            Unsaved::Work {
                uncommitted: false,
                unpushed: Some(0),
                stashed: true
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
                unpushed: None,
                stashed: false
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
    fn ignored_build_folders_are_counted_and_the_rest_named_nearest_the_root_first() {
        let root = temp_dir("ignored");
        let repo = pushed_repo(&root);
        std::fs::write(
            repo.join(".git").join("info").join("exclude"),
            "*.log\nplans/\nbin/\nobj/\n.vivac/\n",
        )
        .unwrap();
        for (sub, file) in [
            ("a/b", "deep.log"),
            ("plans", "p.md"),
            ("src/obj", "x"),
            ("bin", "y"),
            (".vivac", "lane"),
        ] {
            std::fs::create_dir_all(repo.join(sub)).unwrap();
            std::fs::write(repo.join(sub).join(file), "x").unwrap();
        }
        std::fs::write(repo.join("top.log"), "x").unwrap();

        assert_eq!(
            ignored(&repo, Some(".vivac/")),
            Ignored::Listed {
                named: vec![
                    "plans/".to_string(),
                    "top.log".to_string(),
                    "a/b/deep.log".to_string()
                ],
                build: 2,
            }
        );
    }

    #[test]
    fn outside_names_what_no_repository_holds_and_looks_inside_the_folders_that_hold_one() {
        let root = temp_dir("outside");
        let held = root.join("group").join("Web");
        std::fs::create_dir_all(&held).unwrap();
        std::fs::write(root.join("group").join("notes.md"), "n").unwrap();
        std::fs::create_dir_all(root.join("outputs")).unwrap();
        std::fs::write(root.join("outputs").join("o.csv"), "o").unwrap();
        std::fs::create_dir_all(root.join(".vivac")).unwrap();
        let other = root.join("Other");
        std::fs::create_dir_all(other.join(".git")).unwrap();

        let (names, undeclared) = outside(&root, &[held]);

        assert_eq!(
            names,
            vec!["group/notes.md".to_string(), "outputs/".to_string()]
        );
        assert_eq!(undeclared.len(), 1);
        assert!(undeclared[0].ends_with("Other"), "{undeclared:?}");
    }

    #[test]
    fn an_empty_folder_tree_outside_is_not_named() {
        let root = temp_dir("outside-empty");
        std::fs::create_dir_all(root.join(".claude").join("skills")).unwrap();

        let (names, undeclared) = outside(&root, &[]);

        assert!(names.is_empty(), "{names:?}");
        assert!(undeclared.is_empty(), "{undeclared:?}");
    }

    #[test]
    fn a_folder_with_one_file_deep_inside_is_named() {
        let root = temp_dir("outside-deep");
        let deep = root.join("docs").join("a").join("b");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("note.txt"), "n").unwrap();

        let (names, _) = outside(&root, &[]);

        assert_eq!(names, vec!["docs/".to_string()]);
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
