mod common;
use common::Sandbox;
use serde_json::{json, Value};

const NATIVE: &str = ".agents/agents/reviewer.md";
const CLAUDE: &str = ".claude/agents/reviewer.md";
const BODY: &str =
    "# Reviewer\n\nInspect every requested path.\n```text\nReturn file and line evidence.\n```\n";

fn run(c: &Sandbox, args: &[&str], expected: i32) -> Value {
    let (text, code) = c.run(args);
    assert_eq!(code, expected, "{text}");
    serde_json::from_str(&text).unwrap()
}

fn write(c: &Sandbox, path: &str, text: &str) {
    let file = c.0.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

fn native(c: &Sandbox) {
    write(
        c,
        NATIVE,
        &format!("---\nname: reviewer\ndescription: Inspect the scoped change.\nmodel: pro\ntools:\n  - read_file\n  - run_command\nsubagent: true\n---\n{BODY}"),
    );
}

fn claude(c: &Sandbox) {
    write(
        c,
        CLAUDE,
        &format!("---\nname: reviewer\ndescription: Inspect the scoped change.\nmodel: sonnet\n---\n{BODY}"),
    );
}

fn unmanaged<'a>(inventory: &'a Value, path: &str) -> &'a Value {
    inventory["unmanaged"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["path"] == path)
        .unwrap_or_else(|| panic!("missing {path}: {inventory}"))
}

fn reference(row: &Value) -> Value {
    json!({"harness":row["harness"],"path":row["path"],"digest":row["digest"]})
}

fn transfer(c: &Sandbox, selection: &Value) {
    let text = selection.to_string();
    let preview = run(c, &["agents", "plan", "--selection", &text], 0);
    run(
        c,
        &[
            "agents",
            "apply",
            "--selection",
            &text,
            "--plan-digest",
            preview["plan_digest"].as_str().unwrap(),
            "--yes",
        ],
        0,
    );
}

#[test]
fn inventory_finds_native_agents_and_reports_the_harness() {
    let c = Sandbox::new_seeded("antigravity-inventory");
    c.ok(&["setup", "antigravity", "--yes"]);
    native(&c);
    let before = c.log();
    let inventory = run(&c, &["agents", "inventory"], 0);
    assert_eq!(before, c.log());
    let row = unmanaged(&inventory, NATIVE);
    assert_eq!(row["harness"], "antigravity");
    assert_eq!(row["name"], "reviewer");
    assert_eq!(row["model"], "pro");
    assert_eq!(row["effort"], "inherit");
    assert_eq!(
        row["settings"]["tools"],
        json!(["read_file", "run_command"])
    );
    assert_eq!(row["settings"]["subagent"], true);
    assert!(row["problem"].is_null(), "{row}");
    assert!(!inventory
        .to_string()
        .contains("Inspect every requested path"));
    let harness = inventory["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["harness"] == "antigravity")
        .unwrap();
    assert_eq!(harness["configured"], true);
    assert_eq!(harness["directory"], ".agents/agents");
    assert_eq!(harness["extension"], "md");
    assert_eq!(harness["efforts"], json!(["inherit"]));
    assert_eq!(
        harness["capabilities"],
        json!([
            "model",
            "tools",
            "subagent",
            "mainAgent",
            "excludeDefaultComponents",
            "enable_mcp_tools"
        ])
    );
    let catalog = &harness["model_catalog"];
    assert_eq!(catalog["status"], "documented");
    let models: Vec<_> = catalog["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|model| model["id"].as_str().unwrap())
        .collect();
    assert_eq!(models, ["flash_lite", "flash", "pro"]);
    assert!(catalog["models"]
        .as_array()
        .unwrap()
        .iter()
        .all(|model| model["efforts"] == json!([])));
}

#[test]
fn unsupported_native_fields_are_reported_and_never_dropped() {
    let c = Sandbox::new_seeded("antigravity-unsupported");
    c.ok(&["setup", "antigravity", "--yes"]);
    write(
        &c,
        NATIVE,
        &format!("---\nname: reviewer\ndescription: Inspect.\nskills:\n  - ../skills\nvendor_note: kept\neffort: high\n---\n{BODY}"),
    );
    let inventory = run(&c, &["agents", "inventory"], 0);
    let row = unmanaged(&inventory, NATIVE);
    assert_eq!(
        row["unsupported"],
        json!(["effort", "skills", "vendor_note"])
    );
    assert_eq!(row["effort"], "inherit");
}

#[test]
fn a_claude_agent_transfers_to_antigravity_and_back_with_explicit_assignments() {
    let c = Sandbox::new_seeded("antigravity-transfer");
    c.ok(&["setup", "antigravity", "--yes"]);
    c.ok(&["setup", "claude-code", "--yes"]);
    claude(&c);
    let inventory = run(&c, &["agents", "inventory"], 0);
    let source = reference(unmanaged(&inventory, CLAUDE));
    let assist = run(
        &c,
        &[
            "agents",
            "assist",
            "--selection",
            &json!({"references":[source],"harnesses":["antigravity"]}).to_string(),
        ],
        0,
    );
    assert_eq!(assist["harnesses"][0]["harness"], "antigravity");
    assert_eq!(
        assist["sources"][0]["destinations"][0]["unrepresentable_settings"],
        json!([])
    );
    let before = c.log();
    let selection = json!({"why":"Preserve the reviewed agent","items":[{"agent":null,"source":source,
        "destinations":[{"assignment":{"harness":"antigravity","name":"reviewer","model":"flash","effort":"inherit","settings":{"tools":["read_file","search_web"],"enable_mcp_tools":false}},
            "path":NATIVE,"digest":null}]}]});
    transfer(&c, &selection);
    assert_ne!(before, c.log());
    let text = std::fs::read_to_string(c.0.join(NATIVE)).unwrap();
    let (frontmatter, rest) = text
        .strip_prefix("---\n")
        .unwrap()
        .split_once("\n---\n")
        .unwrap();
    assert_eq!(rest, BODY);
    assert!(
        frontmatter.contains("adapter=antigravity-agent-v1"),
        "{text}"
    );
    assert!(frontmatter.contains("model: flash"), "{text}");
    assert!(frontmatter.contains("enable_mcp_tools: false"), "{text}");
    assert!(!frontmatter.contains("effort"), "{text}");
    assert!(!c.log().contains("Inspect every requested path"));
    assert!(!c.log().contains("Return file and line evidence"));
    let inventory = run(&c, &["agents", "inventory"], 0);
    let agent = &inventory["agents"][0];
    let native = agent["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["harness"] == "antigravity")
        .unwrap();
    assert_eq!(
        native["settings"]["tools"],
        json!(["read_file", "search_web"])
    );
    let changed = text.replace(
        "Inspect every requested path.",
        "Inspect the changed paths.",
    );
    std::fs::write(c.0.join(NATIVE), changed).unwrap();
    let inventory = run(&c, &["agents", "inventory"], 0);
    let agent = &inventory["agents"][0];
    let find = |harness: &str| {
        agent["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["harness"] == harness)
            .unwrap()
            .clone()
    };
    let (changed, claude_row) = (find("antigravity"), find("claude-code"));
    let back = json!({"why":"Use the reviewed native revision","items":[{"agent":agent["agent"],
        "source":reference(&changed),
        "destinations":[{"assignment":{"harness":"claude-code","name":"reviewer","model":"sonnet","effort":"inherit","settings":{}},
            "path":claude_row["path"],"digest":claude_row["digest"]}]}]});
    transfer(&c, &back);
    let claude_text = std::fs::read_to_string(c.0.join(CLAUDE)).unwrap();
    assert!(
        claude_text.contains("Inspect the changed paths."),
        "{claude_text}"
    );
    let (checked, code) = c.run(&["check"]);
    assert_eq!(code, 0, "{checked}");
}

#[test]
fn a_destination_refuses_an_effort_the_harness_cannot_accept() {
    let c = Sandbox::new_seeded("antigravity-effort");
    c.ok(&["setup", "antigravity", "--yes"]);
    claude(&c);
    let inventory = run(&c, &["agents", "inventory"], 0);
    let source = reference(unmanaged(&inventory, CLAUDE));
    let selection = json!({"why":"Preserve the reviewed agent","items":[{"agent":null,"source":source,
        "destinations":[{"assignment":{"harness":"antigravity","name":"reviewer","model":"pro","effort":"high","settings":{}},
            "path":NATIVE,"digest":null}]}]});
    let before = c.log();
    let (text, code) = c.run(&["agents", "plan", "--selection", &selection.to_string()]);
    assert_ne!(code, 0, "{text}");
    assert!(text.contains("effort"), "{text}");
    assert_eq!(before, c.log());
    assert!(!c.0.join(NATIVE).exists());
}

#[test]
fn automatic_custody_imports_a_native_agent_at_session_start() {
    let c = Sandbox::new_seeded("antigravity-reconcile");
    c.ok(&["setup", "antigravity", "--yes"]);
    run(
        &c,
        &[
            "agents",
            "reconcile",
            "--mode",
            "automatic",
            "--yes",
            "--why",
            "Keep project agents synchronized continuously",
        ],
        0,
    );
    native(&c);
    let (text, code) = c.run_stdin(&["session", "start", "--hook"], "{}");
    assert_eq!(code, 0, "{text}");
    let status = run(&c, &["agents", "status"], 1);
    assert!(
        status["unmanaged"].as_array().unwrap().is_empty(),
        "{status}"
    );
    assert_eq!(status["agents"][0]["name"], "reviewer");
    assert_eq!(status["agents"][0]["mappings"][0]["harness"], "antigravity");
    assert!(!c.log().contains("Inspect every requested path"));
}

#[test]
fn doctor_reports_antigravity_agent_files_like_the_other_harnesses() {
    let c = Sandbox::new_seeded("antigravity-doctor");
    c.ok(&["setup", "antigravity", "--yes"]);
    native(&c);
    let (text, _) = c.run(&["doctor", "--json", "antigravity"]);
    let report: Value = serde_json::from_str(&text).expect(&text);
    let custody = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["name"] == "agent custody")
        .unwrap();
    assert_eq!(custody["status"], "warning", "{custody}");
    assert!(custody["detail"].as_str().unwrap().contains("1 unmanaged"));
    assert!(!report.to_string().contains("Inspect every requested path"));
    // Asking about another harness leaves these files out.
    c.ok(&["setup", "codex", "--yes"]);
    let (text, _) = c.run(&["doctor", "--json", "codex"]);
    let report: Value = serde_json::from_str(&text).expect(&text);
    let custody = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["name"] == "agent custody")
        .unwrap();
    assert_eq!(custody["status"], "ok", "{custody}");
}
