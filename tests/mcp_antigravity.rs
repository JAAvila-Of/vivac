//! `vivac mcp --context antigravity` (`d4551`): one server process for every
//! conversation of the Antigravity app, started outside any tree, answering
//! each call from the tree its conversation's hooks kept.
//!
//! Every test owns a `VIVAC_HOME` and a user home of its own (`c3455`).

mod common;

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");

const HELLO: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"antigravity-client","version":"1"}}}"#;

fn unique(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "vivac-agy-mcp-{name}-{}-{n}-{ts}",
        std::process::id()
    ))
}

/// A machine of its own: a `VIVAC_HOME`, a user home, and a folder outside
/// every tree where the app's server is started.
struct Machine {
    base: PathBuf,
    home: PathBuf,
    outside: PathBuf,
}

impl Machine {
    fn new(name: &str) -> Machine {
        let base = unique(name);
        let machine = Machine {
            home: base.join("home"),
            outside: base.join("app-install-folder"),
            base,
        };
        std::fs::create_dir_all(&machine.outside).unwrap();
        machine
    }

    fn command(&self, dir: &Path) -> Command {
        let mut command = Command::new(BIN);
        command
            .current_dir(dir)
            .envs(common::isolation_at(&self.home))
            .env("TZ", "UTC")
            .env_remove("CLAUDE_PROJECT_DIR")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("ANTIGRAVITY_CONVERSATION_ID")
            .env_remove("OPENCODE_SESSION_ID");
        command
    }

    fn run(&self, dir: &Path, args: &[&str], stdin: Option<&str>) -> (String, i32) {
        let mut child = self
            .command(dir)
            .args(args)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(text) = stdin {
            let _ = child.stdin.take().unwrap().write_all(text.as_bytes());
        }
        let o = child.wait_with_output().unwrap();
        (
            String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr),
            o.status.code().unwrap_or(-1),
        )
    }

    /// A planted workspace whose one front is called `title`.
    fn tree(&self, name: &str, title: &str) -> PathBuf {
        let root = self.base.join(name);
        std::fs::create_dir_all(root.join(".agents")).unwrap();
        let (out, code) = self.run(&root, &["init", "--yes"], None);
        assert_eq!(code, 0, "{out}");
        let (out, code) = self.run(
            &root,
            &["push", title, "--why", "a reason to be here"],
            None,
        );
        assert_eq!(code, 0, "{out}");
        root
    }

    /// The SessionStart hook of `conversation`, from the workspace `root`:
    /// what makes the hooks keep its folder.
    fn start(&self, root: &Path, session: &str) {
        let cwd = serde_json::to_string(&root.display().to_string()).unwrap();
        let payload = format!(
            r#"{{"conversationId":"{session}","cwd":{cwd},"hookEventName":"SessionStart","rootConversationId":"{session}","workspacePaths":[{cwd}]}}"#
        );
        let (out, code) = self.run(
            &root.join(".agents"),
            &["session", "start", "--hook", "--context", "antigravity"],
            Some(&payload),
        );
        assert_eq!(code, 0, "{out}");
    }

    /// The kept files, with their modification times.
    fn kept(&self) -> Vec<(PathBuf, std::time::SystemTime)> {
        let mut kept: Vec<_> = std::fs::read_dir(self.home.join("sessions"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().len() == 64)
            .map(|e| (e.path(), e.metadata().unwrap().modified().unwrap()))
            .collect();
        kept.sort();
        kept
    }

    fn server(&self, args: &[&str]) -> Server {
        let mut child = self
            .command(&self.outside)
            .arg("mcp")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Server {
            child,
            input,
            output,
        }
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.base).ok();
    }
}

struct Server {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Server {
    fn ask(&mut self, line: &str) -> Value {
        writeln!(self.input, "{line}").unwrap();
        self.input.flush().unwrap();
        let mut buf = String::new();
        self.output.read_line(&mut buf).unwrap();
        assert!(!buf.is_empty(), "the server closed without answering");
        serde_json::from_str(&buf).unwrap_or_else(|e| panic!("not JSON-RPC: {e}\n{buf}"))
    }

    fn tools(&mut self) -> Vec<String> {
        let r = self.ask(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
        let mut names: Vec<String> = r["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("no tool list in {r}"))
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        names.sort();
        names
    }

    /// A `vivac_brief` call carrying the ids the app puts in `_meta`.
    fn brief(&mut self, session: Option<&str>, root_session: Option<&str>) -> Value {
        let mut fields = serde_json::Map::new();
        if let Some(id) = session {
            fields.insert("antigravity.google/conversation_id".into(), json!(id));
        }
        if let Some(id) = root_session {
            fields.insert("antigravity.google/root_conversation_id".into(), json!(id));
        }
        let call = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "vivac_brief",
                "arguments": {},
                "_meta": fields,
            }
        });
        self.ask(&call.to_string())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn text_of(reply: &Value) -> String {
    reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text content in {reply}"))
        .to_string()
}

fn is_error(reply: &Value) -> bool {
    reply["result"]["isError"] == json!(true)
}

#[test]
fn started_outside_a_tree_it_lists_every_tool_and_answers_from_the_kept_folder() {
    let m = Machine::new("outside");
    let tree = m.tree("alpha", "Alpha front for the app");
    m.start(&tree, "conv-alpha");

    // What a server inside the tree offers, to compare against.
    let mut plain_in_tree = m
        .command(&tree)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut reference = Server {
        input: plain_in_tree.stdin.take().unwrap(),
        output: BufReader::new(plain_in_tree.stdout.take().unwrap()),
        child: plain_in_tree,
    };
    reference.ask(HELLO);
    let all_tools = reference.tools();
    assert!(all_tools.len() > 5, "{all_tools:?}");

    let mut s = m.server(&["--context", "antigravity"]);
    let hello = s.ask(HELLO);
    assert!(
        hello["result"]["instructions"]
            .as_str()
            .unwrap_or_default()
            .contains("vivac_brief"),
        "{hello}"
    );
    assert_eq!(s.tools(), all_tools);

    let reply = s.brief(Some("conv-alpha"), None);
    assert!(!is_error(&reply), "{reply}");
    assert!(
        text_of(&reply).contains("Alpha front for the app"),
        "{reply}"
    );
}

#[test]
fn each_session_gets_its_own_tree_and_an_unknown_one_gets_none() {
    let m = Machine::new("two");
    let alpha = m.tree("alpha", "Alpha front for the app");
    let beta = m.tree("beta", "Beta front for the app");
    m.start(&alpha, "conv-alpha");
    m.start(&beta, "conv-beta");

    let mut s = m.server(&["--context", "antigravity"]);
    s.ask(HELLO);

    let a = text_of(&s.brief(Some("conv-alpha"), None));
    assert!(
        a.contains("Alpha front") && !a.contains("Beta front"),
        "{a}"
    );
    let b = text_of(&s.brief(Some("conv-beta"), None));
    assert!(
        b.contains("Beta front") && !b.contains("Alpha front"),
        "{b}"
    );
    // Back to the first one, from the same process.
    let again = text_of(&s.brief(Some("conv-alpha"), None));
    assert!(again.contains("Alpha front"), "{again}");

    // No "last used tree" for a conversation nobody kept.
    let unknown = s.brief(Some("conv-unknown"), Some("root-unknown"));
    assert!(is_error(&unknown), "{unknown}");
    assert!(
        text_of(&unknown).contains("vivac tree was found"),
        "{unknown}"
    );
    let anonymous = s.brief(None, None);
    assert!(is_error(&anonymous), "{anonymous}");

    // A subagent conversation: its own id is unknown, its root is kept.
    let sub = s.brief(Some("conv-child"), Some("conv-beta"));
    assert!(!is_error(&sub), "{sub}");
    assert!(text_of(&sub).contains("Beta front"), "{sub}");
}

#[test]
fn without_a_kept_folder_the_server_cwd_tree_is_the_fallback() {
    let m = Machine::new("cwd");
    let tree = m.tree("alpha", "Alpha front for the app");
    let mut child = m
        .command(&tree)
        .args(["mcp", "--context", "antigravity"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut s = Server {
        input: child.stdin.take().unwrap(),
        output: BufReader::new(child.stdout.take().unwrap()),
        child,
    };
    s.ask(HELLO);
    let reply = s.brief(Some("conv-unknown"), None);
    assert!(!is_error(&reply), "{reply}");
    assert!(text_of(&reply).contains("Alpha front"), "{reply}");
}

#[test]
fn a_resolved_session_never_touches_its_kept_file() {
    let m = Machine::new("mtime");
    let tree = m.tree("alpha", "Alpha front for the app");
    m.start(&tree, "conv-alpha");
    let kept = m.kept();
    assert_eq!(kept.len(), 1, "{kept:?}");
    // An hour in the past: a refresh would bring it back to now.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&kept[0].0)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let before = m.kept();

    let mut s = m.server(&["--context", "antigravity"]);
    s.ask(HELLO);
    for _ in 0..2 {
        let reply = s.brief(Some("conv-alpha"), Some("conv-alpha"));
        assert!(!is_error(&reply), "{reply}");
    }
    let unknown = s.brief(Some("conv-unknown"), None);
    assert!(is_error(&unknown), "{unknown}");
    assert_eq!(m.kept(), before);
}

#[test]
fn any_other_context_is_refused() {
    let m = Machine::new("refused");
    for args in [
        vec!["mcp", "--context", "codex"],
        vec!["mcp", "--context"],
        vec!["mcp", "--bogus"],
    ] {
        let (out, code) = m.run(&m.outside, &args, None);
        assert_ne!(code, 0, "{args:?}: {out}");
        assert!(out.contains("mcp does not take"), "{args:?}: {out}");
    }
}

#[test]
fn plain_mcp_outside_a_tree_still_offers_no_tools() {
    let m = Machine::new("plain");
    let mut s = m.server(&[]);
    s.ask(HELLO);
    assert!(s.tools().is_empty());
    let reply = s.brief(Some("conv-alpha"), None);
    assert!(is_error(&reply), "{reply}");
}
