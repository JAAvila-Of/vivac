//! The norms of the files an agent is about to read or edit (`d4418`).
//!
//! A norm declares the files it is about by `governs`, so when a tool is about
//! to touch one, vivac knows for certain which norms are the file's. The hook
//! only annotates: it never denies, and it prints nothing when there is
//! nothing to say, outside a tree and on any input it cannot read.
//!
//! **The path is never kept.** It is read from the payload's structured
//! fields, made relative to the tree's root in memory, matched against the
//! `governs` globs and dropped. A shell command is never read for paths.

use super::norms::{read_seen, seen_path, write_seen};
use super::{hook_lane, state_key};
use crate::args::Args;
use crate::event::Kind;
use crate::model::{Node, NormPlace, Tree};
use std::collections::BTreeSet;

/// Norms delivered in one answer. The rest are counted, not listed.
const LIMIT: usize = 5;

/// The tools of Claude Code whose payload names the file in a structured
/// field.
const CLAUDE_TOOLS: [&str; 5] = ["Read", "Write", "Edit", "MultiEdit", "NotebookEdit"];

/// The tools of OpenCode that take a `path`.
const OPENCODE_TOOLS: [&str; 3] = ["read", "write", "edit"];

/// The headers of a Codex diff that name a file.
const DIFF_HEADERS: [&str; 4] = [
    "*** Add File: ",
    "*** Update File: ",
    "*** Delete File: ",
    "*** Move to: ",
];

/// The paths the payload says the tool is about to touch, as the harness
/// wrote them: absolute for Claude Code and OpenCode, relative to `cwd` for a
/// Codex diff.
fn paths_in(input: &serde_json::Value, opencode: bool) -> Vec<String> {
    let text = |value: Option<&serde_json::Value>| {
        value
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    };
    if opencode {
        let tool = text(input.get("tool")).unwrap_or_default();
        if !OPENCODE_TOOLS.contains(&tool.as_str()) {
            return Vec::new();
        }
        return text(input.get("path")).into_iter().collect();
    }
    let tool = text(input.get("tool_name")).unwrap_or_default();
    let fields = input.get("tool_input");
    if CLAUDE_TOOLS.contains(&tool.as_str()) {
        let key = if tool == "NotebookEdit" {
            "notebook_path"
        } else {
            "file_path"
        };
        return text(fields.and_then(|f| f.get(key))).into_iter().collect();
    }
    if tool == "apply_patch" {
        let diff = text(fields.and_then(|f| f.get("command"))).unwrap_or_default();
        let cwd = text(input.get("cwd")).unwrap_or_default();
        return diff
            .lines()
            .filter_map(|line| {
                DIFF_HEADERS
                    .iter()
                    .find_map(|header| line.strip_prefix(header))
            })
            .map(|path| {
                let path = path.trim();
                if is_absolute(path) || cwd.is_empty() {
                    path.to_string()
                } else {
                    format!("{cwd}/{path}")
                }
            })
            .collect();
    }
    Vec::new()
}

fn is_absolute(path: &str) -> bool {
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
fn relative_to(path: &str, root: &std::path::Path) -> Option<String> {
    let path = components(path)?;
    let same = |a: &str, b: &str| {
        if cfg!(windows) {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    let mut roots = vec![root.to_path_buf()];
    if let Ok(canonical) = std::fs::canonicalize(root) {
        roots.push(canonical);
    }
    roots.iter().find_map(|root| {
        let root = components(&root.to_string_lossy())?;
        if path.len() <= root.len() || !root.iter().zip(&path).all(|(a, b)| same(a, b)) {
            return None;
        }
        Some(path[root.len()..].join("/"))
    })
}

/// The open norms of the work that governs `file`: the branch norms of every
/// open node whose `governs` covers it, and the open constraints whose own
/// `governs` covers it, whose work is not closed.
fn norms_governing<'a>(tree: &'a Tree, file: &str) -> Vec<&'a Node> {
    let mut found: Vec<&Node> = Vec::new();
    for node in tree.nodes_iter().filter(|n| n.state.is_open()) {
        if !node
            .governs(tree)
            .iter()
            .any(|g| crate::glob::covers(g, file))
        {
            continue;
        }
        found.extend(tree.branch_norms(node.num));
        if node.kind == Kind::Constraint && tree.norm_place(node) != NormPlace::ClosedWork {
            found.push(node);
        }
    }
    found
}

/// What the tool hook has to say for this payload, or `None`.
fn note_for(cwd: &std::path::Path, a: &Args) -> Option<String> {
    let raw = super::hook_stdin();
    if raw.is_empty() {
        return None;
    }
    let input: serde_json::Value = serde_json::from_str(raw).ok()?;
    let opencode = a.opt("context") == Some(super::opening::OPENCODE_CONTEXT);
    let paths = paths_in(&input, opencode);
    if paths.is_empty() {
        return None;
    }
    let located = crate::store::locate(cwd).ok()??;
    let store = crate::store::Store::open(located.root.clone()).ok()?;
    let lane = hook_lane(&located);
    let mut tree = crate::index::load(&store, false).ok()?;
    tree.for_lane(&lane);

    let now = a
        .opt("now")
        .map(str::to_string)
        .unwrap_or_else(crate::clock::now_rfc3339);
    let date = crate::clock::date_of(&now);
    let session = HookSession::of(&input, opencode);
    let seen_file = seen_path(&state_key(&located.root, &lane, &session.0));
    let mut left_out = crate::brief::delivered_norms(&tree, &date);
    left_out.extend(read_seen(&seen_file));

    let mut first: Option<String> = None;
    let mut norms: BTreeSet<u64> = BTreeSet::new();
    for path in paths {
        let Some(file) = relative_to(&path, &located.root) else {
            continue;
        };
        let covered: Vec<u64> = norms_governing(&tree, &file)
            .into_iter()
            .map(|n| n.num)
            .filter(|num| !left_out.contains(num))
            .collect();
        if !covered.is_empty() {
            first.get_or_insert(file);
            norms.extend(covered);
        }
    }
    let file = first?;
    let more = norms.len().saturating_sub(LIMIT);
    let shown: Vec<&Node> = norms
        .iter()
        .take(LIMIT)
        .filter_map(|num| tree.node_by_num(*num))
        .collect();
    let mut seen = read_seen(&seen_file);
    seen.extend(shown.iter().map(|n| n.num));
    write_seen(&seen_file, &seen);

    let mut text = format!("vivac: norms of the work that governs {file}:\n");
    for norm in shown {
        text.push_str(&crate::brief::norm_row(&tree, norm));
        text.push('\n');
    }
    if more > 0 {
        text.push_str(&format!("  + {more} more   vivac rules\n"));
    }
    Some(text)
}

/// The session the payload names, in the field its harness uses.
struct HookSession(Option<String>);

impl HookSession {
    fn of(input: &serde_json::Value, opencode: bool) -> HookSession {
        let key = if opencode { "sessionID" } else { "session_id" };
        HookSession(
            input
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
        )
    }
}

/// `session tool --hook`. Always exits 0 and never blocks the tool: Claude
/// Code and Codex take the note_for as extra context of the call, and
/// OpenCode's plugin appends the printed text to the tool's result.
pub fn tool(cwd: &std::path::Path, a: &Args) {
    let Some(text) = note_for(cwd, a) else {
        return;
    };
    if a.opt("context") == Some(super::opening::OPENCODE_CONTEXT) {
        print!("{text}");
        return;
    }
    let response = serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "additionalContext": text.trim_end_matches('\n'),
        }
    });
    crate::output::outln!("{response}");
}
