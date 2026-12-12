//! The opening's offer, in a folder with no tree, to join the project its
//! repositories belong to. It reads and prints; the one thing it writes is
//! the mark that keeps the detection to once a day per folder.

use super::opening::Request;
use crate::output::outln;
use std::path::{Path, PathBuf};

/// How long a delivered offer keeps the same folder quiet.
const QUIET_SECS: u64 = 24 * 60 * 60;

fn now_secs() -> u64 {
    crate::clock::unix_millis() / 1000
}

/// Named from a hash of the canonical folder and the repositories found in
/// it, as `cooldown_path` names its own: the folder's path stays out of a
/// filename, and a repository added to the folder changes the name.
fn mark_path(folder: &Path, repo_paths: &[String]) -> PathBuf {
    let canonical = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    let mut key = canonical.to_string_lossy().into_owned();
    for path in repo_paths {
        key.push('\n');
        key.push_str(path);
    }
    let hash = crate::setup::fnv1a64(key.as_bytes());
    std::env::temp_dir()
        .join("vivac")
        .join(format!("join-offer-{hash:016x}"))
}

/// Best effort: a mark that cannot be written costs one repeated detection,
/// never the opening.
fn keep_mark(mark: &Path) {
    if let Some(dir) = mark.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    std::fs::write(mark, now_secs().to_string()).ok();
}

/// Whether the mark holds a detection from the last day. A mark that is
/// missing, unreadable or dated in the future counts as none.
fn mark_is_fresh(mark: &Path) -> bool {
    let Some(last) = std::fs::read_to_string(mark)
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
    else {
        return false;
    };
    let now = now_secs();
    now >= last && now - last < QUIET_SECS
}

fn text(known: &crate::setup::KnownProduct, name: &str) -> Option<String> {
    let names = crate::setup::shared_repo_names(&known.sharing, &known.repos);
    let named: Vec<&str> = names.iter().map(String::as_str).collect();
    if named.is_empty() {
        return None;
    }
    let quoted = crate::registry::quote_if_needed(name);
    let subject = subject(&named);
    Some(format!(
        "vivac: this folder is not in any tree, but {subject} to {name}, a project vivac tracks in another folder. Ask the person whether to add this folder to that tree as a lane of its own. On a yes, run:\n\n  vivac init --join {quoted} --yes\n\nand tell them the vivac tools reach this session once it restarts; until then the vivac command works. On a no, leave it: this is offered again tomorrow at the earliest."
    ))
}

/// Who belongs to the project, as the offer says it. Opening a session in
/// the clone itself is the common case, and reads as this repository
/// rather than as a folder named by a phrase.
fn subject(named: &[&str]) -> String {
    match named {
        ["this folder itself"] => "this repository belongs".to_string(),
        [one] => format!("{one} here belongs"),
        _ => format!("{} here belong", crate::setup::join_with_and(named)),
    }
}

/// The text to offer for `folder`, when there is one: a known project with
/// a name to show (`d600`). A folder with no repositories has nothing to
/// look for. Otherwise the detection runs at most once a day for the same
/// folder and the same repositories, and its mark is written whatever it
/// finds. Any failure along the way is no offer.
fn pending(folder: &Path) -> Option<String> {
    let repo_paths = crate::repos::scan_paths(folder);
    if repo_paths.is_empty() {
        return None;
    }
    let mark = mark_path(folder, &repo_paths);
    if mark_is_fresh(&mark) {
        return None;
    }
    let known = crate::setup::known_product(folder);
    keep_mark(&mark);
    let known = known.ok()??;
    let name = known.sharing.name.clone()?;
    text(&known, &name)
}

/// What `session start --hook` does where there is no tree. With a context
/// the offer goes out through the profile of a session, never a subagent's;
/// anything else is what the opening always did there. Without one, the
/// plain text hook prints it.
pub(super) fn start_absent(folder: &Path, context: Option<&str>) {
    let Some(context) = context else {
        if let Some(text) = pending(folder) {
            outln!("{text}");
        }
        return;
    };
    if let Ok(request) = Request::read(context) {
        if request.is_session() {
            if let Some(text) = pending(folder) {
                request.profile.ready(text);
                return;
            }
        }
    }
    super::opening_absent(context);
}

#[cfg(test)]
mod tests {
    use super::subject;

    #[test]
    fn the_clone_itself_reads_as_this_repository() {
        assert_eq!(subject(&["this folder itself"]), "this repository belongs");
    }

    #[test]
    fn named_repositories_agree_with_their_count() {
        assert_eq!(subject(&["Web"]), "Web here belongs");
        assert_eq!(subject(&["Api", "Web"]), "Api and Web here belong");
    }
}
