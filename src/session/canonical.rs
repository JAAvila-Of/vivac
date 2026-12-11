//! The one path a file is matched by against `governs` (`d4452`).
//!
//! A norm's `governs` is written against the tree's own folder, where `main`
//! lives: `Web/src/**`. A lane is usually somewhere else, holding a clone or
//! a worktree of some of those repositories, at times under another folder
//! name, at times none at all. So a file is matched by the name its
//! repository has in `main`, found by the root commit both lanes declared,
//! and only when that is not known by where it sits in its lane, and then in
//! the tree's folder.
//!
//! Nothing here asks git or reads a directory: the declarations come from
//! the log the hook already loaded.

use crate::event::Repo;
use std::path::{Path, PathBuf};

/// Where a file sits when it is inside a linked worktree: the worktree's
/// own folder, and the folder of the main copy its history lives in.
pub(crate) type SiteOf<'a> = &'a dyn Fn(&str) -> Option<(PathBuf, PathBuf)>;

/// The path `governs` is matched against for the absolute `path` a tool is
/// about to touch, or `None` when it is neither in the lane's folder nor in
/// the tree's. In this order:
///
/// 1. inside a linked worktree of a repository the lane declared -- a site
///    an agent made, wherever it put it -- or inside a declared repository
///    itself, whose root commit `main` also declared: `main`'s name for it,
///    then the path inside it;
/// 2. inside the lane's folder: the path relative to it;
/// 3. inside the tree's folder: the path relative to it.
pub(crate) fn canonical_path(
    path: &str,
    lane_dir: &Path,
    lane_repos: &[Repo],
    main_repos: &[Repo],
    tree_root: &Path,
    site_of: SiteOf,
) -> Option<String> {
    if let Some(mapped) = through_site(path, lane_dir, lane_repos, main_repos, site_of) {
        return Some(mapped);
    }
    if let Some(in_lane) = relative_to(path, lane_dir) {
        return Some(through_repo(&in_lane, lane_repos, main_repos).unwrap_or(in_lane));
    }
    relative_to(path, tree_root)
}

/// Step 1 for a file inside a linked worktree whose main copy is one of the
/// lane's declared repositories. A worktree the lane declared as a
/// repository of its own has its main copy elsewhere, and is left to
/// [`through_repo`].
fn through_site(
    path: &str,
    lane_dir: &Path,
    lane_repos: &[Repo],
    main_repos: &[Repo],
    site_of: SiteOf,
) -> Option<String> {
    let (worktree, main_copy) = site_of(path)?;
    let main_copy = main_copy.to_string_lossy();
    let repo = if same_folder(&main_copy, lane_dir) {
        ".".to_string()
    } else {
        relative_to(&main_copy, lane_dir)?
    };
    let inside = relative_to(path, &worktree)?;
    let in_repo = if repo == "." {
        inside
    } else {
        format!("{repo}/{inside}")
    };
    let declared = |r: &Repo| match r.path.as_str() {
        "." => repo == ".",
        path => inside_repo(&repo, path).is_some_and(|rest| rest.is_empty()),
    };
    if !lane_repos.iter().any(declared) {
        return None;
    }
    through_repo(&in_repo, lane_repos, main_repos)
}

/// Whether `path` names `folder` itself.
fn same_folder(path: &str, folder: &Path) -> bool {
    let (Some(a), Some(b)) = (components(path), components(&folder.to_string_lossy())) else {
        return false;
    };
    a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| same(x, y))
}

/// `in_lane` renamed after `main`'s copy of the repository that holds it, or
/// `None` when no declared repository holds it, it has no root commit, or
/// `main` has none with the same one.
fn through_repo(in_lane: &str, lane_repos: &[Repo], main_repos: &[Repo]) -> Option<String> {
    let (repo, inside) = lane_repos
        .iter()
        .filter_map(|r| inside_repo(in_lane, &r.path).map(|rest| (r, rest)))
        .max_by_key(|(r, _)| segments(&r.path))?;
    let root = repo.root.as_deref()?;
    // A tree's folder can hold more than one copy of a repository -- a
    // worktree parked in `.worktrees/` beside the clone it came from. The
    // shortest name, in segments, is the one the owner writes `governs`
    // against, and the order of text settles a tie the same way every time.
    let main = main_repos
        .iter()
        .filter(|r| r.root.as_deref() == Some(root))
        .min_by(|a, b| {
            segments(&a.path)
                .cmp(&segments(&b.path))
                .then_with(|| a.path.cmp(&b.path))
        })?;
    Some(match (main.path.as_str(), inside.is_empty()) {
        (".", _) => inside,
        (name, true) => name.to_string(),
        (name, false) => format!("{name}/{inside}"),
    })
}

/// The part of `in_lane` inside the repository declared at `repo`, empty
/// for the repository's own folder, or `None` when it is not inside it.
fn inside_repo(in_lane: &str, repo: &str) -> Option<String> {
    if repo == "." {
        return Some(in_lane.to_string());
    }
    let file: Vec<&str> = in_lane.split('/').collect();
    let repo: Vec<&str> = repo.split('/').collect();
    if file.len() < repo.len() || !repo.iter().zip(&file).all(|(a, b)| same(a, b)) {
        return None;
    }
    Some(file[repo.len()..].join("/"))
}

/// How deep a declared path is: `0` for the folder itself.
fn segments(path: &str) -> usize {
    if path == "." {
        0
    } else {
        path.split('/').count()
    }
}

/// Whether two path segments name the same entry. Without regard to case on
/// Windows, where the file system does not keep them apart either.
fn same(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

pub(crate) fn is_absolute(path: &str) -> bool {
    let path = path.replace('\\', "/");
    path.starts_with('/') || path.as_bytes().get(1) == Some(&b':')
}

/// `path` as `/`-separated components, `.` and `..` resolved without touching
/// the disk. `None` for a path that is not absolute or climbs out of its own
/// root.
fn components(path: &str) -> Option<Vec<String>> {
    let path = path.replace('\\', "/");
    let path = path.strip_prefix("//?/").unwrap_or(&path);
    if !is_absolute(path) {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other.to_string()),
        }
    }
    Some(parts)
}

/// `path` relative to `root`, or `None` when it is outside it or is the root
/// itself. Compared without regard to case on Windows.
///
/// Either side may be spelled through a link the other is not: macOS hands
/// out `/tmp` and `/var` for `/private/tmp` and `/private/var`, and a lane's
/// folder is kept resolved. So when the spelling as given does not match,
/// the path is resolved as far as it exists on disk -- the file a tool is
/// about to write does not exist yet -- and compared again.
pub(crate) fn relative_to(path: &str, root: &Path) -> Option<String> {
    let mut roots = vec![components(&root.to_string_lossy())?];
    if let Ok(canonical) = std::fs::canonicalize(root) {
        roots.extend(components(&canonical.to_string_lossy()));
    }
    let given = components(path)?;
    let inside = |path: &[String]| {
        roots.iter().find_map(|root| {
            if path.len() <= root.len() || !root.iter().zip(path).all(|(a, b)| same(a, b)) {
                return None;
            }
            Some(path[root.len()..].join("/"))
        })
    };
    inside(&given).or_else(|| inside(&resolved(path)?))
}

/// `path` as components, with its deepest ancestor that exists resolved by
/// the file system and the rest appended unchanged. `None` when no part of
/// it exists.
fn resolved(path: &str) -> Option<Vec<String>> {
    let normalized = path.replace('\\', "/");
    let rooted = normalized
        .strip_prefix("//?/")
        .unwrap_or(&normalized)
        .starts_with('/');
    let mut parts = components(path)?;
    let mut rest: Vec<String> = Vec::new();
    while !parts.is_empty() {
        let joined = parts.join("/");
        let candidate = if rooted { format!("/{joined}") } else { joined };
        if let Ok(real) = std::fs::canonicalize(&candidate) {
            let mut out = components(&real.to_string_lossy())?;
            out.extend(rest.into_iter().rev());
            return Some(out);
        }
        rest.push(parts.pop()?);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An absolute spelling of `p` on this platform, for folders that never
    /// have to exist.
    fn abs(p: &str) -> String {
        if cfg!(windows) {
            format!("C:{p}")
        } else {
            p.to_string()
        }
    }

    fn dir(p: &str) -> PathBuf {
        PathBuf::from(abs(p))
    }

    fn repo(path: &str, root: Option<&str>) -> Repo {
        Repo {
            path: path.to_string(),
            root: root.map(str::to_string),
        }
    }

    fn canonical(file: &str, lane: &[Repo], main: &[Repo]) -> Option<String> {
        canonical_path(
            &abs(file),
            &dir("/lanes/fix"),
            lane,
            main,
            &dir("/work/tree"),
            &|_| None,
        )
    }

    #[test]
    fn a_file_in_a_declared_repo_takes_the_name_main_gives_it() {
        let got = canonical(
            "/lanes/fix/Web/src/a.ts",
            &[repo("Web", Some("R"))],
            &[repo("Web Emisores", Some("R"))],
        );
        assert_eq!(got.as_deref(), Some("Web Emisores/src/a.ts"));
    }

    #[test]
    fn a_lane_that_is_the_repo_itself_maps_through_its_dot() {
        let got = canonical(
            "/lanes/fix/src/a.ts",
            &[repo(".", Some("R"))],
            &[repo("Web", Some("R"))],
        );
        assert_eq!(got.as_deref(), Some("Web/src/a.ts"));
    }

    #[test]
    fn the_shortest_duplicate_in_main_wins() {
        let main = [
            repo(".worktrees/x", Some("R")),
            repo("tmp/Web", Some("R")),
            repo("Web", Some("R")),
        ];
        let got = canonical("/lanes/fix/Web/src/a.ts", &[repo("Web", Some("R"))], &main);
        assert_eq!(got.as_deref(), Some("Web/src/a.ts"));
    }

    #[test]
    fn the_deepest_declared_repo_holds_the_file() {
        let lane = [repo(".", Some("OUTER")), repo("vendor/lib", Some("LIB"))];
        let main = [repo("App", Some("OUTER")), repo("Lib", Some("LIB"))];
        let got = canonical("/lanes/fix/vendor/lib/x.rs", &lane, &main);
        assert_eq!(got.as_deref(), Some("Lib/x.rs"));
    }

    #[test]
    fn a_repo_main_does_not_know_falls_back_to_the_lane() {
        let got = canonical(
            "/lanes/fix/Web/src/a.ts",
            &[repo("Web", Some("R2"))],
            &[repo("Web", Some("R"))],
        );
        assert_eq!(got.as_deref(), Some("Web/src/a.ts"));
    }

    #[test]
    fn a_repo_with_no_root_falls_back_to_the_lane() {
        let got = canonical(
            "/lanes/fix/Front/src/a.ts",
            &[repo("Front", None)],
            &[repo("Web", Some("R"))],
        );
        assert_eq!(got.as_deref(), Some("Front/src/a.ts"));
    }

    #[test]
    fn a_file_outside_any_repo_is_lane_relative() {
        let got = canonical(
            "/lanes/fix/notes/a.md",
            &[repo("Web", Some("R"))],
            &[repo("Web", Some("R"))],
        );
        assert_eq!(got.as_deref(), Some("notes/a.md"));
    }

    #[test]
    fn a_file_outside_the_lane_but_inside_the_tree_is_tree_relative() {
        let got = canonical("/work/tree/docs/a.md", &[], &[]);
        assert_eq!(got.as_deref(), Some("docs/a.md"));
    }

    #[test]
    fn a_file_outside_both_has_no_path() {
        assert_eq!(canonical("/elsewhere/a.md", &[], &[]), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_path_spelled_through_a_link_still_matches_the_resolved_folder() {
        let base = std::env::temp_dir().join(format!("vivac-canonical-{}", crate::id::ulid()));
        let real = base.join("real");
        std::fs::create_dir_all(real.join("lane")).unwrap();
        std::os::unix::fs::symlink(&real, base.join("link")).unwrap();
        let lane = std::fs::canonicalize(real.join("lane")).unwrap();
        let file = base.join("link").join("lane").join("src").join("a.ts");
        let got = relative_to(&file.to_string_lossy(), &lane);
        assert_eq!(got.as_deref(), Some("src/a.ts"));
        std::fs::remove_dir_all(&base).ok();
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_case_does_not_matter() {
        let got = canonical_path(
            "C:/LANES/FIX/WEB/src/a.ts",
            &dir("/lanes/fix"),
            &[repo("Web", Some("R"))],
            &[repo("Web Emisores", Some("R"))],
            &dir("/work/tree"),
            &|_| None,
        );
        assert_eq!(got.as_deref(), Some("Web Emisores/src/a.ts"));
    }

    #[test]
    fn a_file_in_a_site_of_a_declared_repo_maps_through_it() {
        let site = |p: &str| {
            p.contains(".worktrees")
                .then(|| (dir("/lanes/fix/.worktrees/feat"), dir("/lanes/fix/Backend")))
        };
        let got = canonical_path(
            &abs("/lanes/fix/.worktrees/feat/src/a.cs"),
            &dir("/lanes/fix"),
            &[repo("Backend", Some("B"))],
            &[repo("Backend v2", Some("B"))],
            &dir("/work/tree"),
            &site,
        );
        assert_eq!(got.as_deref(), Some("Backend v2/src/a.cs"));
    }

    #[test]
    fn a_site_anywhere_maps_through_the_repo_it_came_from() {
        let site = |_: &str| Some((dir("/tmp/agent-wt"), dir("/lanes/fix")));
        let got = canonical_path(
            &abs("/tmp/agent-wt/src/a.ts"),
            &dir("/lanes/fix"),
            &[repo(".", Some("R"))],
            &[repo("Web", Some("R"))],
            &dir("/work/tree"),
            &site,
        );
        assert_eq!(got.as_deref(), Some("Web/src/a.ts"));
    }

    #[test]
    fn a_site_of_a_repo_the_lane_did_not_declare_is_lane_relative() {
        let site = |_: &str| Some((dir("/lanes/fix/wt"), dir("/elsewhere/Other")));
        let got = canonical_path(
            &abs("/lanes/fix/wt/src/a.ts"),
            &dir("/lanes/fix"),
            &[repo("Web", Some("R"))],
            &[repo("Web", Some("R"))],
            &dir("/work/tree"),
            &site,
        );
        assert_eq!(got.as_deref(), Some("wt/src/a.ts"));
    }
}
