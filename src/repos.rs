//! Which repositories a folder holds: `t594` §4.5.1's own walk, two levels
//! down from the folder that is scanned.
//!
//! A `.git` -- folder or file, a submodule and a linked worktree mark one
//! the same way -- ends the walk right there: nothing nested inside a
//! repository already found is a repository of its own. A `.vivac/` is
//! never entered either, since a lane or a tree never holds a repository.
//!
//! Two kinds of repository in the folder belong to something else, and the
//! walk leaves both out: one whose folder carries a `.vivac/` of its own,
//! which is another lane or another tree, and a linked worktree of a
//! repository the same walk found, which is a site of that repository
//! (`f4454`). `init` and the end of a turn both declare what this walk
//! returns, so the two never disagree about what a folder holds.

use crate::event::Repo;
use std::path::{Path, PathBuf};

/// The deepest a repository can sit beneath the folder that is scanned.
/// `t594` §4.5.1 fixes it at two, which is also what keeps a symlink cycle
/// from running away with the walk: nothing extra has to guard against
/// one when the recursion cannot go past this anyway.
const MAX_DEPTH: u32 = 2;

/// Every repository `folder` holds. Sorted by path, so two runs over an
/// unchanged folder produce the same list and `setup` can tell "nothing
/// changed" from "something did".
pub fn scan(folder: &Path) -> Vec<Repo> {
    scan_paths(folder)
        .into_iter()
        .map(|path| {
            let root = root_commit(&folder.join(&path));
            Repo { path, root }
        })
        .collect()
}

/// The paths [`scan`] would declare, relative to `folder`, with forward
/// slashes and sorted, without asking git anything.
pub fn scan_paths(folder: &Path) -> Vec<String> {
    walk_folder(folder).paths
}

/// What walking a folder found, and whether the walk read everything it
/// had to read.
pub struct Walked {
    pub paths: Vec<String>,
    /// `false` when some folder or entry could not be read: a repository
    /// may sit behind it, so what is missing from `paths` is not known to
    /// be gone. The end of a turn takes nothing out of a lane's
    /// declaration on a walk like that (`d4453`).
    pub whole: bool,
}

/// [`scan_paths`], saying also whether the walk was whole. Cheap enough
/// for a hook: the end of a turn walks a lane's folder with it every time
/// and only asks git about a path the lane never declared (`d4453`). It
/// reads directories, a `.vivac/` per repository, and for a linked
/// worktree its `.git` file and the folders it names.
pub fn walk_folder(folder: &Path) -> Walked {
    let mut found = Vec::new();
    let mut whole = true;
    walk(folder, folder, 0, &mut found, &mut whole);
    let repos: Vec<(String, PathBuf)> = found
        .into_iter()
        .filter(|(_, dir)| dir == folder || !dir.join(crate::store::DIR).exists())
        .collect();
    let sites = sites_among(folder, &repos);
    let mut paths: Vec<String> = repos
        .into_iter()
        .zip(sites)
        .filter(|(_, site)| !site)
        .map(|((path, _), _)| path)
        .collect();
    paths.sort();
    Walked { paths, whole }
}

/// For each of `repos`, whether it is a linked worktree whose main copy is
/// another of them, read off files: its `.git` and the gitdir that names.
/// A folder with no worktree in it costs one `is_file` per repository. The
/// main copy is compared by its spelling first, which is how git wrote it
/// and nearly always enough; only when that fails is every repository
/// resolved, once, never once per pair.
fn sites_among(folder: &Path, repos: &[(String, PathBuf)]) -> Vec<bool> {
    let spelled: Vec<PathBuf> = repos
        .iter()
        .map(|(_, dir)| crate::anchor::normalize(dir))
        .collect();
    let mut resolved: Option<Vec<Option<PathBuf>>> = None;
    let mut sites = vec![false; repos.len()];
    for (i, (_, dir)) in repos.iter().enumerate() {
        if dir == folder || !dir.join(".git").is_file() {
            continue;
        }
        let Some(main_copy) = crate::anchor::main_copy_of(dir) else {
            continue;
        };
        let main_spelled = crate::anchor::normalize(&main_copy);
        if spelled
            .iter()
            .enumerate()
            .any(|(j, other)| j != i && *other == main_spelled)
        {
            sites[i] = true;
            continue;
        }
        let Ok(main_resolved) = main_copy.canonicalize() else {
            continue;
        };
        let resolved = resolved.get_or_insert_with(|| {
            repos
                .iter()
                .map(|(_, dir)| dir.canonicalize().ok())
                .collect()
        });
        sites[i] = resolved
            .iter()
            .enumerate()
            .any(|(j, other)| j != i && other.as_ref() == Some(&main_resolved));
    }
    sites
}

fn walk(base: &Path, dir: &Path, depth: u32, found: &mut Vec<(String, PathBuf)>, whole: &mut bool) {
    match dir.join(".git").try_exists() {
        Ok(true) => {
            if let Some(repo) = Repo::relative(base, dir, None) {
                found.push((repo.path, dir.to_path_buf()));
            }
            // Never descend into a repository already found: whatever sits
            // inside it belongs to that repository, not to this walk.
            return;
        }
        Ok(false) => {}
        Err(_) => {
            *whole = false;
            return;
        }
    }
    if depth == MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        *whole = false;
        return;
    };
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            *whole = false;
            continue;
        };
        let path = entry.path();
        if path.file_name().is_some_and(|n| n == crate::store::DIR) {
            continue;
        }
        // The type `read_dir` already carries costs nothing more to ask; a
        // link is followed the way `is_dir` follows it, and one that points
        // nowhere is simply not a folder. Anything else unreadable leaves
        // the walk not whole.
        let is_dir = match entry.file_type() {
            Ok(kind) if kind.is_symlink() => match std::fs::metadata(&path) {
                Ok(info) => info.is_dir(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(_) => {
                    *whole = false;
                    false
                }
            },
            Ok(kind) => kind.is_dir(),
            Err(_) => {
                *whole = false;
                false
            }
        };
        if is_dir {
            subdirs.push(path);
        }
    }
    subdirs.sort();
    for sub in subdirs {
        walk(base, &sub, depth + 1, found, whole);
    }
}

/// `git rev-list --max-parents=0 HEAD`, run inside `repo`: the commit it
/// was born from, which is what makes two clones of one repository
/// recognisable without a remote URL ever being written down (`d597`).
/// The lowest by text order, when there is more than one.
///
/// `t594` §4.5.1 made this the one place `setup` runs git, since setup is
/// nowhere near the write budget. `d4453` added the end of a turn, and only
/// for a repository its lane never declared, once: nobody is waiting on the
/// agent then, and asking costs one process per new repository.
///
/// `None` for a repository whose git fails -- no commits, git itself
/// missing, or anything else: losing the whole folder over one repository
/// with no root commit would cost far more than a lane that carries one
/// un-rooted repository does.
pub fn root_commit(repo: &Path) -> Option<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-list", "--max-parents=0", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .min()
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vivac-repos-{name}-{}", crate::id::ulid()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A `.git` folder is enough to mark a repository for this walk: no
    /// commit has to exist, since `root_commit` accounts for that on its
    /// own.
    fn make_repo(at: &Path) {
        std::fs::create_dir_all(at.join(".git")).unwrap();
    }

    fn real_git_repo(at: &Path) {
        std::fs::create_dir_all(at).unwrap();
        let run = |args: &[&str]| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(at)
                .args(args)
                .output()
                .unwrap();
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "t@example.com"]);
        run(&["config", "user.name", "t"]);
        std::fs::write(at.join("f.txt"), "x").unwrap();
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "first"]);
    }

    #[test]
    fn a_repository_two_levels_down_is_found_and_one_three_levels_down_is_not() {
        let dir = temp_dir("depth");
        make_repo(&dir.join("x").join("y"));
        make_repo(&dir.join("p").join("q").join("r"));
        let found = scan(&dir);
        let paths: Vec<&str> = found.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, vec!["x/y"], "{found:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_walk_does_not_descend_into_a_repository_it_already_found() {
        let dir = temp_dir("nodescend");
        make_repo(&dir.join("outer"));
        make_repo(&dir.join("outer").join("inner"));
        let found = scan(&dir);
        let paths: Vec<&str> = found.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, vec!["outer"], "{found:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_walk_never_enters_a_vivac_directory() {
        let dir = temp_dir("skipvivac");
        make_repo(&dir.join(crate::store::DIR).join("nested"));
        let found = scan(&dir);
        assert!(found.is_empty(), "{found:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_folder_itself_being_the_repository_is_recorded_as_a_dot() {
        let dir = temp_dir("dot");
        make_repo(&dir);
        let found = scan(&dir);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].path, ".");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn paths_are_relative_and_use_forward_slashes_on_every_platform() {
        let dir = temp_dir("slashes");
        make_repo(&dir.join("nested").join("webapi"));
        let found = scan(&dir);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].path, "nested/webapi");
        assert!(!found[0].path.contains('\\'));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_repository_whose_git_fails_is_kept_with_no_root_commit() {
        let dir = temp_dir("nogit");
        make_repo(&dir.join("broken"));
        let found = scan(&dir);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].path, "broken");
        assert_eq!(found[0].root, None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn scan_paths_finds_what_scan_finds_without_asking_git() {
        let dir = temp_dir("paths");
        make_repo(&dir.join("x").join("y"));
        make_repo(&dir.join("outer"));
        make_repo(&dir.join("outer").join("inner"));
        make_repo(&dir.join(crate::store::DIR).join("nested"));
        let paths = scan_paths(&dir);
        assert_eq!(paths, vec!["outer", "x/y"]);
        let scanned: Vec<String> = scan(&dir).into_iter().map(|r| r.path).collect();
        assert_eq!(paths, scanned);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn two_scans_of_an_unchanged_folder_are_equal() {
        let dir = temp_dir("stable");
        real_git_repo(&dir.join("webapi"));
        make_repo(&dir.join("broken"));
        let first = scan(&dir);
        let second = scan(&dir);
        assert_eq!(first, second);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn git(at: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(at)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn a_folder_with_a_vivac_of_its_own_is_left_out() {
        let dir = temp_dir("nested-lane");
        make_repo(&dir.join("Web"));
        make_repo(&dir.join("tmp").join("other"));
        std::fs::create_dir_all(dir.join("tmp").join("other").join(crate::store::DIR)).unwrap();
        assert_eq!(scan_paths(&dir), vec!["Web"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_folders_own_vivac_does_not_leave_it_out() {
        let dir = temp_dir("own-vivac");
        make_repo(&dir);
        std::fs::create_dir_all(dir.join(crate::store::DIR)).unwrap();
        assert_eq!(scan_paths(&dir), vec!["."]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_worktree_of_a_repository_in_the_folder_is_left_out() {
        let dir = temp_dir("site");
        real_git_repo(&dir.join("Web"));
        let site = dir.join("tmp").join("feat");
        git(
            &dir.join("Web"),
            &["worktree", "add", "-q", site.to_str().unwrap()],
        );
        let walked = walk_folder(&dir);
        assert_eq!(walked.paths, vec!["Web"]);
        assert!(walked.whole);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_worktree_of_a_repository_outside_the_folder_is_kept() {
        let outside = temp_dir("site-source");
        real_git_repo(&outside.join("Web"));
        let dir = temp_dir("site-holder");
        let site = dir.join("Front");
        git(
            &outside.join("Web"),
            &["worktree", "add", "-q", site.to_str().unwrap()],
        );
        assert_eq!(scan_paths(&dir), vec!["Front"]);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&outside).ok();
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_read_leaves_the_walk_not_whole() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("unreadable");
        make_repo(&dir.join("Web"));
        let locked = dir.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Someone running as root reads it anyway, and then there is
        // nothing to prove.
        if std::fs::read_dir(&locked).is_err() {
            let walked = walk_folder(&dir);
            assert_eq!(walked.paths, vec!["Web"]);
            assert!(!walked.whole);
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    // `d600`: a folder name the redaction guard rejects never reaches the
    // log, and the lane is declared anyway under a name derived only from
    // its own id. `name_for` ignores the folder name it is handed, so a
    // test that only calls it proves nothing about the guard itself --
    // `tests/lanes.rs`'s `a_worktree_named_a_secret_never_writes_it_to_the_log`
    // is the one that declares a real lane from a rejected name and reads
    // the real log (`t594`).
}
