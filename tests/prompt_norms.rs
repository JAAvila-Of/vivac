//! The norms a message brings with it: when the text the person wrote names a
//! node of the tree by its alias, the open norms of that work reach the
//! session through the prompt hook, once, and the text itself is never kept.

mod common;
use common::Sandbox;

/// Two lines of work, with the focus left on the first:
///
/// ```text
/// g1 Root goal
///   t2 Branch A      focus
///     c3 Norm of A
/// g4 Other goal
///   t5 Branch B
///     c6 Norm of B
///   c7 Norm of other goal
/// ```
fn two_lines(name: &str) -> Sandbox {
    let s = Sandbox::new_seeded(name);
    s.ok(&["push", "Root goal", "--why", "seed"]);
    s.ok(&["push", "Branch A", "--why", "first"]);
    norm(&s, "Norm of A", "t2");
    s.ok(&["push", "Other goal", "--why", "second", "--root"]);
    s.ok(&["push", "Branch B", "--why", "second branch"]);
    norm(&s, "Norm of B", "t5");
    norm(&s, "Norm of other goal", "g4");
    s.ok(&["focus", "t2"]);
    s
}

fn norm(s: &Sandbox, title: &str, parent: &str) {
    s.norm_ok(&[
        "add",
        title,
        "--parent",
        parent,
        "--type",
        "constraint",
        "--why",
        "test",
    ]);
}

/// The prompt hook with `message` in the field Claude Code and Codex use.
fn say(s: &Sandbox, session: &str, message: &str) -> String {
    let payload = serde_json::json!({
        "hook_event_name": "UserPromptSubmit",
        "session_id": session,
        "prompt": message,
    })
    .to_string();
    let (out, code) = s.run_stdin(&["session", "prompt", "--hook"], &payload);
    assert_eq!(code, 0, "{out}");
    out
}

#[test]
fn naming_a_task_brings_the_norms_of_its_branch() {
    let s = two_lines("pn-task");
    let out = say(&s, "s1", "please look at t5 again");
    assert!(
        out.starts_with("vivac: norms of the work this message names:\n"),
        "{out}"
    );
    assert!(
        out.contains("  c6     «Norm of B, a norm of this work»   (under t5 Branch B)\n"),
        "{out}"
    );
    assert!(
        out.contains("  c7     «Norm of other goal»   (under g4 Other goal)\n"),
        "{out}"
    );
    assert!(!out.contains("Norm of A"), "{out}");
}

#[test]
fn naming_a_norm_brings_that_norm() {
    let s = two_lines("pn-norm");
    let out = say(&s, "s1", "what does c6 forbid?");
    assert!(out.contains("c6     «Norm of B"), "{out}");
}

#[test]
fn naming_a_closed_task_brings_only_norms_of_its_open_ancestors() {
    let s = two_lines("pn-closed");
    s.ok(&["done", "t5", "finished", "--force"]);
    let out = say(&s, "s1", "t5");
    assert!(out.contains("c7     «Norm of other goal"), "{out}");
    assert!(!out.contains("Norm of B"), "{out}");
}

#[test]
fn a_number_of_another_type_is_not_an_alias() {
    let s = two_lines("pn-type");
    // Node 6 is a constraint, and node 2 a task: `t6` and `c2` name nothing.
    let none = say(&s, "s0", "nothing here");
    assert_eq!(say(&s, "s1", "t6 and c2 and d5"), none);
    assert_eq!(none, "");
}

#[test]
fn norms_the_brief_brings_are_left_out() {
    let s = two_lines("pn-brief");
    // Work scope: `c3` hangs from `t2`, which is on the focus line.
    assert_eq!(say(&s, "s1", "t2"), "");
    // Legacy scope: the brief carries what hangs from a root goal too, so
    // `c7` is left out and `c6` is not.
    s.ok(&["scope", "legacy"]);
    assert_eq!(say(&s, "s2", "t2"), "");
    let out = say(&s, "s2", "t5");
    assert!(out.contains("c6     «Norm of B"), "{out}");
    assert!(!out.contains("Norm of other goal"), "{out}");
}

#[test]
fn a_norm_comes_once_per_session() {
    let s = two_lines("pn-once");
    let first = say(&s, "s1", "t5");
    assert!(first.contains("c6"), "{first}");
    assert_eq!(say(&s, "s1", "t5 again"), "");
    assert_eq!(say(&s, "s1", "c6"), "");
}

#[test]
fn a_new_session_gets_it_again() {
    let s = two_lines("pn-again");
    let first = say(&s, "s1", "t5");
    assert_eq!(say(&s, "s2", "t5"), first);
}

#[test]
fn five_at_most_and_the_rest_counted() {
    let s = two_lines("pn-five");
    for n in 0..5 {
        norm(&s, &format!("Extra {n}"), "t5");
    }
    // c6 and c7, then c8 to c12: seven in all.
    let first = say(&s, "s1", "t5");
    assert_eq!(first.matches("\n  c").count(), 5, "{first}");
    assert!(first.ends_with("  + 2 more   vivac rules\n"), "{first}");
    assert!(first.contains("c10"), "{first}");
    assert!(!first.contains("c11"), "{first}");
    // What was shown is not shown again; what was left over comes next.
    let second = say(&s, "s1", "t5");
    assert!(second.contains("c11") && second.contains("c12"), "{second}");
    assert!(!second.contains("more"), "{second}");
    assert_eq!(say(&s, "s1", "t5"), "");
}

#[test]
fn no_alias_means_the_same_output_byte_for_byte() {
    let s = two_lines("pn-plain");
    s.run_stdin(
        &["session", "start", "--hook"],
        r#"{"hook_event_name":"SessionStart","source":"startup","session_id":"s1"}"#,
    );
    let bare = s
        .run_stdin(
            &["session", "prompt", "--hook"],
            r#"{"hook_event_name":"UserPromptSubmit","session_id":"s1"}"#,
        )
        .0;
    for message in ["", "hello there", "t999 and c1000", "src/t5.rs #t5 xt5"] {
        assert_eq!(say(&s, "s1", message), bare, "{message}");
    }
    // Not even a payload that is not JSON changes anything.
    let (out, code) = s.run_stdin(&["session", "prompt", "--hook"], "t5 \u{0} not json");
    assert_eq!((out.as_str(), code), (bare.as_str(), 0));
}

#[test]
fn a_huge_message_and_an_invalid_one_do_not_fail_the_hook() {
    let s = two_lines("pn-huge");
    let large = "word ".repeat(30_000) + "t5";
    let out = say(&s, "s1", &large);
    assert!(out.contains("c6"), "{out}");
    // Not UTF-8: the hook still answers and exits 0.
    let mut payload = br#"{"session_id":"s2","prompt":"t5 "#.to_vec();
    payload.extend_from_slice(&[0xff, 0xfe]);
    payload.extend_from_slice(br#""}"#);
    let (out, code) = run_bytes(&s, &["session", "prompt", "--hook"], &payload);
    assert_eq!(code, 0, "{out}");
}

fn run_bytes(s: &Sandbox, args: &[&str], stdin: &[u8]) -> (String, i32) {
    use std::io::Write;
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_vivac"))
        .current_dir(&s.0)
        .envs(s.isolation())
        .env("TZ", "UTC")
        .env_remove("CLAUDE_PROJECT_DIR")
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).ok();
    let o = child.wait_with_output().unwrap();
    (
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr),
        o.status.code().unwrap_or(-1),
    )
}

#[test]
fn antigravity_reads_last_user_input() {
    let s = two_lines("pn-agy");
    let cwd = s.0.display().to_string();
    let turn = |n: u64, text_field: &str| {
        let payload = serde_json::json!({
            "hookEventName": "PreInvocation",
            "conversationId": "agy1",
            "rootConversationId": "agy1",
            "cwd": cwd,
            "invocationNum": n,
            text_field: "t5",
        })
        .to_string();
        s.run_stdin(
            &["session", "prompt", "--hook", "--context", "antigravity"],
            &payload,
        )
    };
    // `prompt` is not Antigravity's field, and a later call of a turn carries
    // no message of the person's.
    assert!(!turn(0, "prompt").0.contains("Norm of B"));
    assert!(!turn(1, "lastUserInput").0.contains("Norm of B"));
    let (out, code) = turn(0, "lastUserInput");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Norm of B"), "{out}");
}

#[test]
fn opencode_reads_prompt() {
    let s = two_lines("pn-opencode");
    let payload = serde_json::json!({
        "sessionID": "oc1",
        "directory": s.0.display().to_string(),
        "prompt": "t5",
    })
    .to_string();
    let (out, code) = s.run_stdin(
        &["session", "prompt", "--hook", "--context", "opencode"],
        &payload,
    );
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("c6     «Norm of B"), "{out}");
}

/// Every file under `dir` that holds `needle`.
fn files_containing(dir: &std::path::Path, needle: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_containing(&path, needle));
        } else if let Ok(bytes) = std::fs::read(&path) {
            if bytes.windows(needle.len()).any(|w| w == needle.as_bytes()) {
                found.push(path);
            }
        }
    }
    found
}

#[test]
fn prompt_text_is_never_written() {
    let s = two_lines("pn-sentinel");
    let sentinel = format!(
        "SENTINEL-{}-{:x}",
        std::process::id(),
        s.0.as_os_str().len()
    );
    s.run_stdin(
        &["session", "start", "--hook"],
        r#"{"hook_event_name":"SessionStart","source":"startup","session_id":"s1"}"#,
    );
    let out = say(&s, "s1", &format!("{sentinel} about t5 and c6"));
    assert!(out.contains("Norm of B"), "{out}");
    assert!(!out.contains(&sentinel), "{out}");
    // Stdout above is the one place it could have shown up in the answer;
    // these are the places it must not be.
    assert!(files_containing(&s.0.join(".vivac"), &sentinel).is_empty());
    assert!(files_containing(s.global_home(), &sentinel).is_empty());
    // The one place it may be is the store of what the person typed, which is
    // what lets a norm quote it (`d4595`); the tree's other state never has it.
    for file in files_containing(&std::env::temp_dir().join("vivac"), &sentinel) {
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("said-"), "{file:?}");
    }
    // Nor in a refusal: a message with no tree around it still prints nothing.
    let lost = Sandbox::new_empty("pn-sentinel-lost");
    let (out, code) = lost.run_stdin(
        &["session", "prompt", "--hook"],
        &format!(r#"{{"session_id":"s1","prompt":"{sentinel} t5"}}"#),
    );
    assert_eq!((out.as_str(), code), ("", 0));
}

#[test]
fn push_and_focus_still_list_the_same_norms() {
    let s = two_lines("pn-spine");
    let out = s.ok(&["focus", "t5"]);
    assert!(
        out.contains(
            "  norms of this work:\n    c6     «Norm of B, a norm of this work»\n    c7     «Norm of other goal»\n"
        ),
        "{out}"
    );
    // A push under the focus joins the line with one new node, and that
    // node has no norms yet.
    let out = s.ok(&["push", "Deeper", "--why", "below"]);
    assert!(!out.contains("norms of this work"), "{out}");
    norm(&s, "Norm of deeper", "t8");
    s.ok(&["focus", "t5"]);
    // Only the node that joined the line brings its norms: `c6` and `c7`
    // hang from nodes the line already had.
    let out = s.ok(&["focus", "t8"]);
    assert!(
        out.contains("  norms of this work:\n    c9     «Norm of deeper»\n"),
        "{out}"
    );
    assert!(!out.contains("c6") && !out.contains("c7"), "{out}");
}
