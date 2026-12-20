//! The norms of the files an agent is about to read or edit (`d4418`).
//!
//! A norm declares the files it is about by `governs`, so when a tool is about
//! to touch one, vivac knows exactly which norms are the file's. The hook
//! only adds a note: it never denies, and it prints nothing when there is
//! nothing to say, outside a tree and on any input it cannot read.
//!
//! **The path is never kept.** It is read from the payload's own
//! fields, turned in memory into the path `governs` is written against
//! (`canonical`), matched against the globs and dropped. A shell command is never read for paths.

use super::canonical::{canonical_path, is_absolute};
use super::norms::{read_seen, seen_path, write_seen};
use super::{hook_lane, state_key};
use crate::args::Args;
use crate::event::Kind;
use crate::model::{Node, NormPlace, Tree};
use std::collections::BTreeSet;

/// Norms delivered in one answer. The rest are counted, not listed.
const LIMIT: usize = 5;

/// The tools of Claude Code whose payload names the file in a field of its own.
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
        if node.kind == Kind::Constraint
            && node.in_force()
            && tree.norm_place(node) != NormPlace::ClosedWork
        {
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
    // `d4462`: a finished lane's hooks say nothing.
    if crate::ops::lane_finished_on(located.finished(), &tree, &lane).is_some() {
        return None;
    }
    let declared = |lane: &str| {
        tree.lanes
            .get(lane)
            .map(|s| s.repos.clone())
            .unwrap_or_default()
    };
    let lane_repos = declared(&lane);
    let main_repos = declared(crate::lane::MAIN);
    // Read off files, the way every other question about a worktree is:
    // nothing here starts git.
    let site_of = |path: &str| {
        let worktree = crate::anchor::linked_worktree(std::path::Path::new(path).parent()?)?;
        let main_copy = crate::anchor::main_copy_of(&worktree)?;
        Some((worktree, main_copy))
    };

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
        let Some(file) = canonical_path(
            &path,
            &located.lane_dir,
            &lane_repos,
            &main_repos,
            &located.root,
            &site_of,
        ) else {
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

/// Whether the OpenCode plugin marked the payload as one of a child session.
fn is_child(raw: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw)
        .is_ok_and(|input| input.get("child").and_then(serde_json::Value::as_bool) == Some(true))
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
    // Before the norms, and apart from them: it keeps what a file that usually
    // holds secrets holds, and never says anything (`d4600`).
    super::read_secrets::keep_reads(cwd, a.opt("context"), super::hook_stdin());
    // A child session of OpenCode takes fingerprints and nothing else: its
    // plugin says so, and no norm is delivered to it.
    if a.opt("context") == Some(super::opening::OPENCODE_CONTEXT) && is_child(super::hook_stdin()) {
        return;
    }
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
