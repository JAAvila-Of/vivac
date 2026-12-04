mod common;
use common::Sandbox;
use serde_json::{json, Value};

const NATIVE: &str = ".opencode/agents/reviewer.md";
const CLAUDE: &str = ".claude/agents/reviewer.md";
const BODY: &str =
    "# Reviewer\n\nInspect every requested path.\n```text\nReturn file and line evidence.\n```\n";
const MOVE: &str = "flat .opencode/agents/<name>.md";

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
        &format!("---\nname: reviewer\ndescription: Inspect the scoped change.\nmodel: anthropic/claude-sonnet-5-5\nmode: subagent\n---\n{BODY}"),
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

fn selection(source: &Value, model: &str, settings: Value) -> Value {
    json!({"why":"Preserve the reviewed agent","items":[{"agent":null,"source":source,
        "destinations":[{"assignment":{"harness":"opencode","name":"reviewer","model":model,"effort":"inherit","settings":settings},
            "path":NATIVE,"digest":null}]}]})
}

#[test]
fn inventory_finds_native_agents_and_reports_the_harness() {
    let c = Sandbox::new_seeded("opencode-inventory");
    c.ok(&["setup", "opencode", "--yes"]);
    native(&c);
    let before = c.log();
    let inventory = run(&c, &["agents", "inventory"], 0);
    assert_eq!(before, c.log());
    let row = unmanaged(&inventory, NATIVE);
    assert_eq!(row["harness"], "opencode");
    assert_eq!(row["name"], "reviewer");
    assert_eq!(row["model"], "anthropic/claude-sonnet-5-5");
    assert_eq!(row["effort"], "inherit");
    assert_eq!(row["settings"], json!({"mode":"subagent"}));
    assert!(row["problem"].is_null(), "{row}");
    assert!(!inventory
        .to_string()
        .contains("Inspect every requested path"));
    let harness = inventory["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["harness"] == "opencode")
        .unwrap();
    assert_eq!(harness["configured"], true);
    assert_eq!(harness["directory"], ".opencode/agents");
    assert_eq!(harness["extension"], "md");
    assert_eq!(harness["efforts"], json!(["inherit"]));
    assert_eq!(
        harness["capabilities"],
        json!(["model", "mode", "hidden", "steps", "color", "permissions"])
    );
    let catalog = &harness["model_catalog"];
    assert_eq!(catalog["status"], "unavailable");
    assert_eq!(catalog["models"], json!([]));
    let note = catalog["note"].as_str().unwrap();
    assert!(note.contains("no local model list"), "{note}");
    assert!(note.contains("provider/model"), "{note}");
    assert!(note.contains("#variant"), "{note}");
}

#[test]
fn a_file_without_a_name_is_known_by_its_stem() {
    let c = Sandbox::new_seeded("opencode-stem");
    c.ok(&["setup", "opencode", "--yes"]);
    write(
        &c,
        ".opencode/agents/planner.md",
        &format!("---\ndescription: Plan the change.\n---\n{BODY}"),
    );
    // A file name that is not a plain slug keeps the existing name refusal.
    write(
        &c,
        ".opencode/agents/bad name.md",
        &format!("---\ndescription: Plan the change.\n---\n{BODY}"),
    );
    let inventory = run(&c, &["agents", "inventory"], 0);
    let row = unmanaged(&inventory, ".opencode/agents/planner.md");
    assert_eq!(row["name"], "planner");
    assert!(row["problem"].is_null(), "{row}");
    assert_eq!(row["model"], "inherit");
    let bad_name = unmanaged(&inventory, ".opencode/agents/bad name.md");
    assert_eq!(bad_name["problem"], "Missing or unsupported agent name.");
}

#[test]
fn a_missing_description_is_a_problem() {
    let c = Sandbox::new_seeded("opencode-description");
    c.ok(&["setup", "opencode", "--yes"]);
    write(&c, NATIVE, &format!("---\nname: reviewer\n---\n{BODY}"));
    let inventory = run(&c, &["agents", "inventory"], 0);
    assert_eq!(
        unmanaged(&inventory, NATIVE)["problem"],
        "OpenCode agent description is missing."
    );
}

#[test]
fn a_model_variant_is_kept_whole() {
    let c = Sandbox::new_seeded("opencode-variant");
    c.ok(&["setup", "opencode", "--yes"]);
    write(
        &c,
        NATIVE,
        &format!("---\nname: reviewer\ndescription: Inspect.\nmodel: anthropic/claude-sonnet-5-5#high\n---\n{BODY}"),
    );
    let inventory = run(&c, &["agents", "inventory"], 0);
    let row = unmanaged(&inventory, NATIVE);
    assert_eq!(row["model"], "anthropic/claude-sonnet-5-5#high");
    assert!(row["problem"].is_null(), "{row}");
    let harness = inventory["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["harness"] == "opencode")
        .unwrap();
    assert!(harness["models"]
        .as_array()
        .unwrap()
        .contains(&json!("anthropic/claude-sonnet-5-5#high")));
}

#[test]
fn every_setting_survives_a_round_trip() {
    let c = Sandbox::new_seeded("opencode-settings");
    c.ok(&["setup", "opencode", "--yes"]);
    claude(&c);
    let inventory = run(&c, &["agents", "inventory"], 0);
    let source = reference(unmanaged(&inventory, CLAUDE));
    let settings = json!({
        "mode":"all","hidden":true,"steps":12,"color":"#ff6b6b",
        "permissions":[
            {"action":"edit","resource":"src/**","effect":"ask"},
            {"action":"bash","resource":"*","effect":"deny"}
        ]
    });
    transfer(
        &c,
        &selection(&source, "openai/gpt-5#low", settings.clone()),
    );
    let inventory = run(&c, &["agents", "inventory"], 0);
    let agent = &inventory["agents"][0];
    let row = agent["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["harness"] == "opencode")
        .unwrap();
    assert_eq!(row["settings"], settings);
    assert_eq!(row["model"], "openai/gpt-5#low");
    assert_eq!(row["unsupported"], json!([]));
    assert!(row["problem"].is_null(), "{row}");
}

#[test]
fn legacy_and_foreign_keys_are_reported_and_never_dropped() {
    let c = Sandbox::new_seeded("opencode-unsupported");
    c.ok(&["setup", "opencode", "--yes"]);
    write(
        &c,
        NATIVE,
        &format!("---\nname: reviewer\ndescription: Inspect.\ntemperature: 0.2\ntop_p: 0.9\ntools:\n  write: false\npermission:\n  edit: deny\nmaxSteps: 4\nprompt: other.txt\ndisable: true\ndisabled: true\noptions:\n  a: 1\nvariant: high\nrequest: {{}}\nsystem: be brief\nvendor_note: kept\n---\n{BODY}"),
    );
    let inventory = run(&c, &["agents", "inventory"], 0);
    let row = unmanaged(&inventory, NATIVE);
    assert_eq!(
        row["unsupported"],
        json!([
            "disable",
            "disabled",
            "maxSteps",
            "options",
            "permission",
            "prompt",
            "request",
            "system",
            "temperature",
            "tools",
            "top_p",
            "variant",
            "vendor_note"
        ])
    );
    assert_eq!(row["effort"], "inherit");
}

#[test]
fn invalid_native_settings_are_flagged_not_dropped() {
    let c = Sandbox::new_seeded("opencode-invalid");
    c.ok(&["setup", "opencode", "--yes"]);
    for (stem, line) in [
        ("badmode", "mode: worker"),
        ("noslash", "model: sonnet"),
        ("badcolor", "color: red"),
        ("badsteps", "steps: 0"),
        ("badhidden", "hidden: \"yes\""),
        (
            "badeffect",
            "permissions:\n  - {action: edit, resource: \"*\", effect: maybe}",
        ),
    ] {
        write(
            &c,
            &format!(".opencode/agents/{stem}.md"),
            &format!("---\ndescription: Inspect.\n{line}\n---\n{BODY}"),
        );
    }
    let inventory = run(&c, &["agents", "inventory"], 0);
    for stem in [
        "badmode",
        "noslash",
        "badcolor",
        "badsteps",
        "badhidden",
        "badeffect",
    ] {
        let row = unmanaged(&inventory, &format!(".opencode/agents/{stem}.md"));
        assert!(row["problem"].is_string(), "{stem}: {row}");
    }
}

#[test]
fn a_destination_refuses_what_opencode_would_drop() {
    let c = Sandbox::new_seeded("opencode-refusals");
    c.ok(&["setup", "opencode", "--yes"]);
    claude(&c);
    let inventory = run(&c, &["agents", "inventory"], 0);
    let source = reference(unmanaged(&inventory, CLAUDE));
    let permission = |effect: &str| json!([{"action":"edit","resource":"*","effect":effect}]);
    // The same selection with accepted values is planned, so the refusals
    // below are about the values and not about the shape of the request.
    run(
        &c,
        &[
            "agents",
            "plan",
            "--selection",
            &selection(&source, "a/b#x", json!({"mode":"all","steps":2})).to_string(),
        ],
        0,
    );
    let cases = [
        ("sonnet", json!({})),
        ("anthropic/", json!({})),
        ("/model", json!({})),
        ("a/b#x#y", json!({})),
        ("a/b c", json!({})),
        ("a/b#", json!({})),
        ("a/b", json!({"mode":"worker"})),
        ("a/b", json!({"hidden":"true"})),
        ("a/b", json!({"steps":0})),
        ("a/b", json!({"steps":"3"})),
        ("a/b", json!({"color":"red"})),
        ("a/b", json!({"color":"#fff"})),
        ("a/b", json!({"permissions":permission("maybe")})),
        (
            "a/b",
            json!({"permissions":[{"action":"edit","resource":"*"}]}),
        ),
        (
            "a/b",
            json!({"permissions":[{"action":"edit","resource":"*","effect":"allow","extra":1}]}),
        ),
        (
            "a/b",
            json!({"permissions":[{"action":"","resource":"*","effect":"allow"}]}),
        ),
        ("a/b", json!({"temperature":0.2})),
    ];
    for (model, settings) in cases {
        let before = c.log();
        let (text, code) = c.run(&[
            "agents",
            "plan",
            "--selection",
            &selection(&source, model, settings.clone()).to_string(),
        ]);
        assert_ne!(code, 0, "{model} {settings}: {text}");
        assert_eq!(before, c.log());
        assert!(!c.0.join(NATIVE).exists());
    }
}

#[test]
fn a_destination_refuses_an_effort_the_harness_cannot_accept() {
    let c = Sandbox::new_seeded("opencode-effort");
    c.ok(&["setup", "opencode", "--yes"]);
    claude(&c);
    let inventory = run(&c, &["agents", "inventory"], 0);
    let source = reference(unmanaged(&inventory, CLAUDE));
    let mut chosen = selection(&source, "a/b", json!({}));
    chosen["items"][0]["destinations"][0]["assignment"]["effort"] = json!("high");
    let (text, code) = c.run(&["agents", "plan", "--selection", &chosen.to_string()]);
    assert_ne!(code, 0, "{text}");
    assert!(text.contains("effort"), "{text}");
    assert!(!c.0.join(NATIVE).exists());
}

#[test]
fn files_opencode_loads_but_vivac_cannot_keep_are_reported_with_a_problem() {
    let c = Sandbox::new_seeded("opencode-misplaced");
    c.ok(&["setup", "opencode", "--yes"]);
    let text = format!("---\nname: other\ndescription: Inspect.\n---\n{BODY}");
    let paths = [
        ".opencode/agent/legacy.md",
        ".opencode/agent/LOUD.MD",
        ".opencode/agent/team/deep.md",
        ".opencode/agents/team/nested.md",
        ".opencode/agents/team/UPPER.MD",
        ".opencode/agents/shout.MD",
    ];
    for path in paths {
        write(&c, path, &text);
    }
    write(&c, ".opencode/agents/fine.md", &text);
    // Files OpenCode does not load stay out.
    write(&c, ".opencode/agent/notes.txt", "x");
    write(&c, ".opencode/agents/team/notes.txt", "x");
    let inventory = run(&c, &["agents", "inventory"], 0);
    for path in paths {
        let row = unmanaged(&inventory, path);
        assert_eq!(row["harness"], "opencode", "{row}");
        let problem = row["problem"].as_str().unwrap_or_else(|| panic!("{row}"));
        assert!(problem.contains(MOVE), "{problem}");
    }
    assert!(unmanaged(&inventory, ".opencode/agents/fine.md")["problem"].is_null());
    let count = inventory["unmanaged"].as_array().unwrap().len();
    assert_eq!(count, paths.len() + 1, "{inventory}");
    // None of them can be adopted: a plan naming one is refused.
    let source = reference(unmanaged(&inventory, ".opencode/agent/legacy.md"));
    let (text, code) = c.run(&[
        "agents",
        "plan",
        "--selection",
        &selection(&source, "a/b", json!({})).to_string(),
    ]);
    assert_ne!(code, 0, "{text}");
}

#[test]
fn a_claude_agent_transfers_to_opencode_and_back_with_explicit_assignments() {
    let c = Sandbox::new_seeded("opencode-transfer");
    c.ok(&["setup", "opencode", "--yes"]);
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
            &json!({"references":[source],"harnesses":["opencode"]}).to_string(),
        ],
        0,
    );
    assert_eq!(assist["harnesses"][0]["harness"], "opencode");
    assert_eq!(
        assist["sources"][0]["destinations"][0]["unrepresentable_settings"],
        json!([])
    );
    let before = c.log();
    let chosen = selection(
        &source,
        "anthropic/claude-sonnet-5-5#high",
        json!({"mode":"subagent","color":"#ff6b6b"}),
    );
    transfer(&c, &chosen);
    assert_ne!(before, c.log());
    let text = std::fs::read_to_string(c.0.join(NATIVE)).unwrap();
    let (frontmatter, rest) = text
        .strip_prefix("---\n")
        .unwrap()
        .split_once("\n---\n")
        .unwrap();
    assert_eq!(rest, BODY);
    assert!(frontmatter.contains("adapter=opencode-agent-v1"), "{text}");
    assert!(
        frontmatter.contains("model: anthropic/claude-sonnet-5-5#high"),
        "{text}"
    );
    assert!(frontmatter.contains("mode: subagent"), "{text}");
    assert!(frontmatter.contains("name: reviewer"), "{text}");
    assert!(!frontmatter.contains("effort"), "{text}");
    assert!(!c.log().contains("Inspect every requested path"));
    assert!(!c.log().contains("Return file and line evidence"));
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
    let opencode = find("opencode");
    assert_eq!(opencode["settings"]["color"], "#ff6b6b");
    assert!(opencode["problem"].is_null(), "{opencode}");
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
    let (changed, claude_row) = (find("opencode"), find("claude-code"));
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
fn automatic_custody_imports_a_native_agent_at_session_start() {
    let c = Sandbox::new_seeded("opencode-reconcile");
    c.ok(&["setup", "opencode", "--yes"]);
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
    assert_eq!(status["agents"][0]["mappings"][0]["harness"], "opencode");
    assert!(!c.log().contains("Inspect every requested path"));
}

#[test]
fn doctor_reports_opencode_agent_files_like_the_other_harnesses() {
    let c = Sandbox::new_seeded("opencode-doctor");
    c.ok(&["setup", "opencode", "--yes"]);
    native(&c);
    let (text, _) = c.run(&["doctor", "--json", "opencode"]);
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
