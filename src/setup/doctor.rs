//! Project configuration and observed hook execution are different evidence.
//! This command never uses the normal loader, runs a harness, or repairs files.

use crate::args::Args;
use crate::event::Body;
use crate::failure::Failure;
use crate::output::outln;
use crate::style::{self, Stream};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

#[derive(Serialize)]
struct Check {
    name: String,
    status: &'static str,
    detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fix: Option<String>,
    /// A warning about something that was looked at, rather than something
    /// that could not be: it reads `[warning]` instead of `[unverified]`. The
    /// JSON status is the same.
    #[serde(skip)]
    checked: bool,
}

#[derive(Default, Serialize)]
struct Report {
    checks: Vec<Check>,
}

impl Report {
    fn add(&mut self, name: &str, status: &'static str, detail: &str, fix: Option<&str>) {
        self.checks.push(Check {
            name: name.into(),
            status,
            detail: detail.into(),
            fix: fix.map(str::to_string),
            checked: false,
        });
    }

    /// A warning about something checked and found.
    fn warn_checked(&mut self, name: &str, detail: &str, fix: &str) {
        self.add(name, "warning", detail, Some(fix));
        if let Some(check) = self.checks.last_mut() {
            check.checked = true;
        }
    }

    fn print(&self, json: bool) -> i32 {
        let errors = self.checks.iter().filter(|c| c.status == "error").count();
        if json {
            outln!(
                "{}",
                serde_json::json!({"checks": self.checks, "errors": errors})
            );
        } else {
            outln!("  {}", style::bold(Stream::Out, "vivac doctor"));
            for c in &self.checks {
                let mark = match c.status {
                    "ok" => style::good(Stream::Out, "[ok]"),
                    "error" => style::gone(Stream::Out, "[error]"),
                    _ if c.checked => style::warn(Stream::Out, "[warning]"),
                    _ => style::warn(Stream::Out, "[unverified]"),
                };
                let line = format!("{}: {}", c.name, c.detail);
                let lead = format!("  {mark} ");
                let width = style::width(Stream::Out).unwrap_or(80);
                let indent = match c.status {
                    "ok" => 7,
                    "error" => 10,
                    _ if c.checked => 12,
                    _ => 15,
                };
                for (i, part) in style::wrap_title(indent, &line, width).iter().enumerate() {
                    outln!(
                        "{}{}",
                        if i == 0 {
                            lead.clone()
                        } else {
                            " ".repeat(indent)
                        },
                        part
                    );
                }
                if let Some(fix) = &c.fix {
                    for part in style::wrap_title(4, fix, width) {
                        outln!("    {part}");
                    }
                }
            }
            outln!();
            for part in style::wrap_title(2, &format!("{errors} configuration, read or hook error(s). Unverified checks are not proof of failure."), style::width(Stream::Out).unwrap_or(80)) {
                outln!("  {part}");
            }
        }
        i32::from(errors > 0)
    }
}

/// Read errors never include file contents or parser excerpts in the output.
fn read(path: &Path, label: &str, fix: &str, report: &mut Report) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(s) => Some(s),
        Err(e) => {
            let detail = if e.kind() == std::io::ErrorKind::NotFound {
                "file is missing"
            } else {
                "file cannot be read as UTF-8"
            };
            report.add(label, "error", detail, Some(fix));
            None
        }
    }
}

fn read_json(path: &Path, label: &str, fix: &str, report: &mut Report) -> Option<Value> {
    let s = read(path, label, fix, report)?;
    match serde_json::from_str::<Value>(&s) {
        Ok(v) if v.is_object() => Some(v),
        _ => {
            report.add(label, "error", "expected a JSON object", Some(fix));
            None
        }
    }
}

fn hooks(root: &Value, harness: &str, report: &mut Report) {
    let fix = format!("Run vivac setup {harness} --dry-run in the lane folder; review any conflicts before applying setup.");
    if root.get("disableAllHooks").and_then(Value::as_bool) == Some(true) {
        report.add(
            harness,
            "error",
            "hooks are disabled by project configuration",
            Some("Enable hooks in the project's settings, then restart the harness."),
        );
    }
    let (tool_matcher, previous_matchers) = if harness == "codex" {
        (
            super::codex::TOOL_MATCHER,
            &super::codex::PREVIOUS_TOOL_MATCHERS,
        )
    } else {
        (
            super::claude_code::TOOL_MATCHER,
            &super::claude_code::PREVIOUS_TOOL_MATCHERS,
        )
    };
    for (event, word) in [
        ("SessionStart", "start"),
        ("SubagentStart", "start"),
        ("UserPromptSubmit", "guard"),
        ("UserPromptSubmit", "prompt"),
        ("PreToolUse", "tool"),
        ("Stop", "end"),
        ("SessionEnd", "ended"),
    ] {
        if harness != "claude-code" && word == "ended" {
            continue;
        }
        if harness == "codex" && word == "guard" {
            continue;
        }
        let name = if word == "guard" {
            format!("{harness} UserPromptSubmit guard")
        } else {
            format!("{harness} {event}")
        };
        if harness == "codex" && event == "SubagentStart" {
            let text = serde_json::to_string(root).expect("JSON value");
            let parsed = super::json::parse(&text).expect("JSON value");
            let state = super::codex::validate_subagent_structure(&parsed)
                .and_then(|()| super::codex::opening_state(&parsed, event));
            let exact = matches!(state, Ok((super::claude_code::HookState::Exact, false)));
            report.add(&name, if exact { "ok" } else { "warning" },
                if exact {
                    "Expected command is configured. Codex 0.163.0 does not stop subagents on rejected context; provider reception is unverified."
                } else {
                    "Missing, custom, duplicate or malformed SubagentStart configuration; provider reception is unverified."
                }, if exact { None } else { Some(&fix) });
            continue;
        }
        let expected = if harness == "codex" && event == "SessionStart" {
            "vivac session start --hook --context codex".to_string()
        } else if harness == "claude-code" && word == "start" {
            "vivac session start --hook --context claude-fallback".to_string()
        } else {
            format!("vivac session {word} --hook")
        };
        let entries = root
            .get("hooks")
            .and_then(|v| v.get(event))
            .and_then(Value::as_array);
        if harness == "codex" && event == "SessionStart" {
            let openings = entries
                .into_iter()
                .flatten()
                .flat_map(|entry| {
                    entry
                        .get("hooks")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                })
                .filter(|handler| {
                    handler
                        .get("command")
                        .and_then(Value::as_str)
                        .is_some_and(|command| {
                            super::claude_code::is_session_command(command, "start")
                        })
                })
                .count();
            if openings > 1 {
                report.add(
                    &name,
                    "warning",
                    "duplicate opening commands; transport not verified",
                    Some(&fix),
                );
                continue;
            }
        }
        let mut exact = entries.into_iter().flatten().any(|entry| {
            // The default start matcher covers every supported opening. A
            // narrower or custom matcher needs a person to judge its scope.
            let scope = match entry.get("matcher") {
                None => true,
                Some(Value::String(matcher)) => {
                    matcher.is_empty()
                        || matcher == "*"
                        || (event == "SessionStart" && matcher == "startup|resume|clear|compact")
                        || (event == "PreToolUse" && matcher == tool_matcher)
                }
                _ => false,
            };
            scope
                && entry
                    .get("hooks")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|h| {
                        h.get("type").and_then(Value::as_str) == Some("command")
                            && h.get("command").and_then(Value::as_str) == Some(expected.as_str())
                            && matches!(h.get("async"), None | Some(Value::Bool(false)))
                            && (harness != "codex"
                                || event != "SessionStart"
                                || h.get("additionalContextLimit").and_then(Value::as_u64)
                                    == Some(0))
                    })
        });
        if word == "guard"
            && entries
                .into_iter()
                .flatten()
                .flat_map(|entry| {
                    entry
                        .get("hooks")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                })
                .any(|handler| {
                    handler
                        .get("command")
                        .and_then(Value::as_str)
                        .is_some_and(|command| {
                            super::claude_code::is_session_command(command, "guard")
                                && (command != expected
                                    || handler.get("type").and_then(Value::as_str)
                                        != Some("command"))
                        })
                })
        {
            exact = false;
        }
        if exact {
            report.add(
                &name,
                "ok",
                "expected command is configured; execution is checked separately",
                None,
            );
        } else {
            // Reuse setup's recognition of an alternative vivac command,
            // without echoing that command (it may contain private data).
            let text = serde_json::to_string(root).expect("JSON value");
            let parsed = super::json::parse(&text).expect("JSON value");
            let state = super::claude_code::hook_state(&parsed, event, word, &expected);
            // The tool hook an earlier setup wrote, with the matcher it had
            // then: it does not cover the tools that read files by their name.
            let previous_entry = word == "tool"
                && matches!(state, super::claude_code::HookState::Exact)
                && entries.into_iter().flatten().any(|entry| {
                    entry
                        .get("matcher")
                        .and_then(Value::as_str)
                        .is_some_and(|matcher| previous_matchers.contains(&matcher))
                });
            if previous_entry {
                report.add(
                    &name,
                    "warning",
                    "the tool hook is the one an earlier setup wrote, with a matcher that leaves out the shell; setup replaces it",
                    Some(&fix),
                );
                continue;
            }
            match state {
                // The hooks an earlier setup did not write: older installs
                // are warned, and nothing else about them changes.
                super::claude_code::HookState::Missing if word == "tool" || word == "ended" => report.add(
                    &name,
                    "warning",
                    "expected hook is missing; an earlier setup did not write it",
                    Some(&fix),
                ),
                super::claude_code::HookState::Missing => {
                    report.add(&name, "error", "expected hook is missing", Some(&fix))
                }
                _ => report.add(
                    &name,
                    if word == "guard" { "error" } else { "warning" },
                    if harness == "codex" && event == "SessionStart" {
                        "custom or legacy command, matcher, context limit or execution mode; transport not verified"
                    } else {
                        "custom command, matcher or execution mode; not verified"
                    },
                    Some(&fix),
                ),
            }
        }
    }
    if harness == "claude-code" {
        let legacy = root
            .get("hooks")
            .and_then(|hooks| hooks.get("SessionStart"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .flat_map(|group| {
                group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
            })
            .any(|handler| {
                handler
                    .get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|command| {
                        super::claude_code::is_session_command(command, "start")
                            && command != "vivac session start --hook --context claude-fallback"
                    })
            });
        if legacy {
            report.add("claude-code SessionStart", "warning", "a legacy or custom opening command remains and may still execute; reception is not verified", Some(&fix));
        }
    }
}

/// Antigravity keeps its three pieces under `.agents/`: the hook group, the
/// server and the migration skill. Whether a hook runs is not read here, and
/// neither is whether the app or the editor asks to trust the workspace first.
fn antigravity(here: &Path, fix: &str, report: &mut Report) {
    if let Some(root) = read_json(
        &here.join(".agents/hooks.json"),
        ".agents/hooks.json",
        fix,
        report,
    ) {
        let group = root.get("vivac").filter(|group| group.is_object());
        if group.is_none_or(|group| group.get("enabled").and_then(Value::as_bool) != Some(true)) {
            report.add(
                "antigravity hook group",
                "error",
                "the \"vivac\" group is missing or not enabled",
                Some(fix),
            );
        }
        for (event, command) in super::antigravity::EVENTS {
            let name = format!("antigravity {event}");
            let entries = group
                .and_then(|group| group.get(event))
                .and_then(Value::as_array);
            let exact = entries.into_iter().flatten().any(|entry| {
                entry.get("type").and_then(Value::as_str) == Some("command")
                    && entry.get("command").and_then(Value::as_str) == Some(command)
                    && entry.get("timeout").and_then(Value::as_u64)
                        == Some(super::antigravity::HOOK_TIMEOUT)
            });
            let running_vivac = entries.into_iter().flatten().any(|entry| {
                entry
                    .get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|command| {
                        super::claude_code::is_session_command(command, "start")
                            || super::claude_code::is_session_command(command, "prompt")
                            || super::claude_code::is_session_command(command, "end")
                    })
            });
            if exact {
                report.add(
                    &name,
                    "ok",
                    "expected command is configured; execution is checked separately",
                    None,
                );
            } else if running_vivac {
                report.add(
                    &name,
                    "warning",
                    "custom command or timeout; not verified",
                    Some(fix),
                );
            } else {
                report.add(&name, "error", "expected hook is missing", Some(fix));
            }
        }
        // The tool hook is grouped: a matcher, and the hooks it runs.
        let name = format!("antigravity {}", super::antigravity::TOOL_EVENT);
        let groups = group
            .and_then(|group| group.get(super::antigravity::TOOL_EVENT))
            .and_then(Value::as_array);
        let runs_tool = |entry: &Value, exact: bool| {
            entry
                .get("hooks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|hook| {
                    let command = hook.get("command").and_then(Value::as_str);
                    if exact {
                        hook.get("type").and_then(Value::as_str) == Some("command")
                            && command == Some(super::antigravity::TOOL_COMMAND)
                            && hook.get("timeout").and_then(Value::as_u64)
                                == Some(super::antigravity::HOOK_TIMEOUT)
                    } else {
                        command.is_some_and(|command| {
                            super::claude_code::is_session_command(command, "tool")
                        })
                    }
                })
        };
        if groups.into_iter().flatten().any(|entry| {
            entry.get("matcher").and_then(Value::as_str) == Some(super::antigravity::TOOL_MATCHER)
                && runs_tool(entry, true)
        }) {
            report.add(
                &name,
                "ok",
                "expected command is configured; execution is checked separately",
                None,
            );
        } else if groups
            .into_iter()
            .flatten()
            .any(|entry| runs_tool(entry, false))
        {
            report.add(
                &name,
                "warning",
                "custom command, matcher or timeout; not verified",
                Some(fix),
            );
        } else {
            report.add(
                &name,
                "warning",
                "expected hook is missing; an earlier setup did not write it",
                Some(fix),
            );
        }
    }
    if let Some(v) = read_json(
        &here.join(".agents/mcp_config.json"),
        ".agents/mcp_config.json",
        fix,
        report,
    ) {
        let parsed = super::json::parse(&v.to_string()).expect("JSON value");
        match super::claude_code::mcp_state(&parsed) {
            super::claude_code::McpState::Ours | super::claude_code::McpState::OtherName(_) => {
                report.add(
                    "antigravity MCP",
                    "ok",
                    "vivac mcp is configured; server connectivity is not probed",
                    None,
                )
            }
            _ => report.add(
                "antigravity MCP",
                "error",
                "expected vivac mcp entry is missing or conflicting",
                Some(fix),
            ),
        }
    }
    if let Some(text) = read(
        &here.join(super::codex::SKILL_LABEL),
        super::codex::SKILL_LABEL,
        fix,
        report,
    ) {
        let current = matches!(
            super::claude_code::skill_state(&text),
            super::claude_code::SkillState::Same
        );
        report.add(
            "antigravity skill",
            if current { "ok" } else { "warning" },
            if current {
                "the migration skill is the one this version writes"
            } else {
                "the migration skill is edited or from another version; not verified"
            },
            if current { None } else { Some(fix) },
        );
    }
}

/// OpenCode keeps its pieces in a plugin, `opencode.json` and the skills
/// under `.agents/`. Whether the plugin loads, and whether OpenCode asks to
/// trust the project first, is not read here.
fn opencode(here: &Path, fix: &str, report: &mut Report) {
    if let Some(text) = read(
        &here.join(super::opencode::PLUGIN_LABEL),
        super::opencode::PLUGIN_LABEL,
        fix,
        report,
    ) {
        match super::opencode::plugin_state(&text) {
            super::opencode::PluginState::Current => report.add(
                "opencode plugin",
                "ok",
                "the plugin is the one this version writes; loading is checked separately",
                None,
            ),
            super::opencode::PluginState::Previous => report.add(
                "opencode plugin",
                "warning",
                "the plugin is the one an earlier version wrote; setup replaces it",
                Some(fix),
            ),
            super::opencode::PluginState::Foreign => report.add(
                "opencode plugin",
                "warning",
                "the plugin is edited or not written by setup; not verified",
                Some(fix),
            ),
        }
    }
    if let Some(v) = read_json(
        &here.join(super::opencode::CONFIG_LABEL),
        super::opencode::CONFIG_LABEL,
        fix,
        report,
    ) {
        let parsed = super::json::parse(&v.to_string()).expect("JSON value");
        if super::opencode::server_is_current(&parsed) {
            report.add(
                "opencode MCP",
                "ok",
                "vivac mcp is configured; server connectivity is not probed",
                None,
            );
        } else {
            report.add(
                "opencode MCP",
                "error",
                "expected vivac mcp entry is missing or conflicting",
                Some(fix),
            );
        }
    }
    if let Some(text) = read(
        &here.join(super::codex::SKILL_LABEL),
        super::codex::SKILL_LABEL,
        fix,
        report,
    ) {
        let current = matches!(
            super::claude_code::skill_state(&text),
            super::claude_code::SkillState::Same
        );
        report.add(
            "opencode skill",
            if current { "ok" } else { "warning" },
            if current {
                "the migration skill is the one this version writes"
            } else {
                "the migration skill is edited or from another version; not verified"
            },
            if current { None } else { Some(fix) },
        );
    }
}

fn harness(here: &Path, name: &str, report: &mut Report) {
    let fix = format!("Run vivac setup {name} --dry-run in the lane folder; review the plan before applying setup.");
    if name == "opencode" {
        opencode(here, &fix, report);
        return;
    }
    if name == "antigravity" {
        antigravity(here, &fix, report);
        return;
    }
    let hook_file = if name == "codex" {
        ".codex/hooks.json"
    } else {
        ".claude/settings.json"
    };
    if let Some(v) = read_json(&here.join(hook_file), hook_file, &fix, report) {
        hooks(&v, name, report);
    }
    if name == "claude-code" {
        let bundle = super::opening_bundle::inspect(here, &super::opening_bundle::CATALOG);
        let current = matches!(bundle, Ok(super::opening_bundle::Inspection::Intact { version, .. }) if version.version == super::opening_bundle::CURRENT.version && version.files == super::opening_bundle::CURRENT.files);
        report.add("claude-code opening bundle", if current { "ok" } else { "error" }, if current { "current owned SessionStart and SubagentStart handlers are intact; module loading and provider reception are unverified" } else { "the current owned opening bundle is missing, edited or conflicting" }, if current { None } else { Some(&fix) });
        let local = here.join(".claude/settings.local.json");
        if local.exists() {
            if let Some(v) = read_json(&local, ".claude/settings.local.json", "Inspect the project's .claude/settings.local.json; it can override shared hook settings.", report) {
                if v.get("disableAllHooks").and_then(Value::as_bool) == Some(true) {
                    report.add("claude-code local hooks", "error", "hooks are disabled by local project settings", Some("Enable hooks in .claude/settings.local.json, then restart Claude Code."));
                }
            }
        }
        if let Some(v) = read_json(&here.join(".mcp.json"), ".mcp.json", &fix, report) {
            let parsed = super::json::parse(&v.to_string()).expect("JSON value");
            match super::claude_code::mcp_state(&parsed) {
                super::claude_code::McpState::Ours | super::claude_code::McpState::OtherName(_) => {
                    report.add(
                        "claude-code MCP",
                        "ok",
                        "vivac mcp is configured; server connectivity is not probed",
                        None,
                    )
                }
                _ => report.add(
                    "claude-code MCP",
                    "error",
                    "expected vivac mcp entry is missing or conflicting",
                    Some(&fix),
                ),
            }
        }
    } else if let Some(text) = read(
        &here.join(".codex/config.toml"),
        ".codex/config.toml",
        &fix,
        report,
    ) {
        // Do not mistake the mere presence of markers for valid TOML. This
        // verifies only the unmodified block setup writes, not the whole file.
        let normalized = text.replace("\r\n", "\n");
        let count = normalized.matches("[mcp_servers.vivac]").count();
        if count == 1 && normalized.contains(super::codex::CONFIG_CONTENT.trim_end()) {
            report.add("codex MCP", "ok", "setup's server block is present; surrounding TOML and server connectivity are not verified", None);
        } else {
            report.add(
                "codex MCP",
                "warning",
                "setup's server block is absent or modified; custom TOML is not verified",
                Some(&fix),
            );
        }
        report.add(
            "codex trust",
            "warning",
            "project trust and hook approval cannot be read from project files",
            Some(
                "Open this project in Codex, approve its project configuration and inspect /hooks.",
            ),
        );
    }
}

pub(crate) fn configured(here: &Path, name: &str) -> bool {
    let files: &[&str] = match name {
        "codex" => &[".codex/hooks.json", ".codex/config.toml"],
        "claude-code" => &[".claude/settings.json", ".mcp.json"],
        "antigravity" => &[".agents/hooks.json", ".agents/mcp_config.json"],
        // Only the plugin, as above: plenty of projects keep an opencode.json
        // without vivac.
        "opencode" => &[super::opencode::PLUGIN_LABEL],
        _ => return false,
    };
    for relative in files {
        let directory = relative.split('/').next().unwrap();
        let Ok(path) = crate::agents::adapters::safe_path(here, relative, directory) else {
            return false;
        };
        if !std::fs::metadata(path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= 1024 * 1024)
        {
            return false;
        }
    }
    let local = ".claude/settings.local.json";
    if name == "claude-code" && here.join(local).exists() {
        let Ok(path) = crate::agents::adapters::safe_path(here, local, ".claude") else {
            return false;
        };
        if !std::fs::metadata(path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= 1024 * 1024)
        {
            return false;
        }
    }
    let mut report = Report::default();
    harness(here, name, &mut report);
    report
        .checks
        .iter()
        .filter(|check| check.name != "codex trust")
        .all(|check| check.status == "ok")
}

fn opencode_jsonc_in_user_folder() -> bool {
    super::opencode_user::config_dir().is_some_and(|dir| dir.join("opencode.jsonc").exists())
}

/// The harness's name for people when its own folder is on this machine,
/// which is the one sign of it vivac reads without running it, and nothing
/// of its user-level setup is there.
fn installed_without_vivac(name: &str) -> Option<&'static str> {
    let (display, dir, set_up): (_, _, fn(&Path) -> bool) = match name {
        "claude-code" => (
            "Claude Code",
            super::claude_user::config_dir(),
            super::claude_user::set_up_in,
        ),
        "codex" => ("Codex", super::codex_user::home_dir(), |dir| {
            super::codex::set_up_in(dir, &super::codex::USER, false)
        }),
        "antigravity" => (
            "Antigravity",
            super::antigravity_user::config_dir(),
            |dir| super::antigravity::set_up_in(dir, &super::antigravity::USER, false),
        ),
        "opencode" => ("OpenCode", super::opencode_user::config_dir(), |dir| {
            super::opencode::set_up_in(dir, &super::opencode::USER)
        }),
        _ => return None,
    };
    // A user setup that is there but stale is not "no vivac": refresh is
    // what it needs, and this line would send the person the wrong way.
    dir.filter(|dir| std::fs::metadata(dir).is_ok_and(|metadata| metadata.is_dir()))
        .filter(|dir| !set_up(dir))
        .map(|_| display)
}

pub(crate) fn run(cwd: &Path, args: &Args) -> Result<i32, Failure> {
    let chosen = args.positional(0);
    if !args.extra(1).is_empty()
        || chosen
            .is_some_and(|h| !matches!(h, "claude-code" | "codex" | "antigravity" | "opencode"))
    {
        return Err(Failure::usage(
            "usage: vivac doctor [claude-code|codex|antigravity|opencode] [--json]",
        ));
    }
    let mut report = Report::default();
    let located = match crate::store::locate(cwd) {
        Ok(Some(l)) => l,
        Ok(None) => {
            report.add("tree", "error", "no tree found from this folder", Some("Run vivac init in the project, or vivac init --join <project> in a folder belonging to an existing tree."));
            return Ok(report.print(args.has("json")));
        }
        Err(_) => {
            report.add("tree", "error", "tree or lane could not be resolved", Some("Inspect .vivac/config and .vivac/lane; restore missing files or the linked tree before running setup."));
            return Ok(report.print(args.has("json")));
        }
    };
    let config = located.root.join(".vivac/config");
    let mut events = None;
    if read(
        &config,
        ".vivac/config",
        "Restore the project's .vivac/config; doctor does not regenerate it.",
        &mut report,
    )
    .is_some()
    {
        match crate::store::Store::open_from_elsewhere(located.root.clone()) {
            Ok(st) => {
                if !st.log().is_file() {
                    report.add("tree", "error", "event log is missing", Some("Restore .vivac/events from a known good copy."));
                } else {
                    match st.read_all() {
                        Ok((log, broken)) => {
                            if broken == 0 {
                                report.add("tree", "ok", "config and event log are readable; use vivac check for tree invariants", None);
                            } else {
                                report.add("tree", "error", &format!("{broken} unreadable event line(s)"), Some("Run vivac check to inspect the tree; restore damaged event lines from a known good copy."));
                            }
                            events = Some(log);
                        }
                        Err(_) => report.add("tree", "error", "event log could not be read by this version", Some("Check file access and whether the tree requires a newer vivac.")),
                    }
                }
            }
            Err(_) => report.add("tree", "error", "config could not be read by this version", Some("Restore a valid .vivac/config or update vivac if the tree requires a newer version.")),
        }
    }
    let here = &located.lane_dir;
    let mut found = false;
    for name in ["claude-code", "codex", "antigravity", "opencode"] {
        let exists = if name == "codex" {
            here.join(".codex/hooks.json").exists() || here.join(".codex/config.toml").exists()
        } else if name == "antigravity" {
            here.join(".agents/hooks.json").exists()
                || here.join(".agents/mcp_config.json").exists()
        } else if name == "opencode" {
            // Only the plugin: plenty of projects keep an opencode.json without vivac.
            here.join(super::opencode::PLUGIN_LABEL).exists()
        } else {
            here.join(".claude/settings.json").exists()
                || here.join(".claude/settings.local.json").exists()
                || here.join(".mcp.json").exists()
        };
        // Files are not enough: a folder whose files hold nothing of setup's is
        // not set up. Files the inspection cannot read stay present, so the
        // project checks report them.
        let present = exists
            && !super::Harness::from_word(name)
                .is_some_and(|harness| super::refresh::holds_nothing_of_setup(harness, here));
        if name == "claude-code"
            && !present
            && (chosen.is_none() || chosen == Some(name))
            && super::claude_user::installed()
        {
            found = true;
            report.add(
                "claude-code",
                "ok",
                "user-level setup: the hooks and the opening bundle that starts the server are in Claude Code's configuration folder; no project files are needed",
                None,
            );
            continue;
        }
        if name == "codex"
            && !present
            && (chosen.is_none() || chosen == Some(name))
            && super::codex_user::installed()
        {
            found = true;
            report.add(
                "codex",
                "ok",
                "user-level setup: the hooks and the server are in Codex's home folder; no project files are needed",
                None,
            );
            continue;
        }
        if name == "antigravity"
            && !present
            && (chosen.is_none() || chosen == Some(name))
            && super::antigravity_user::installed()
        {
            found = true;
            report.add(
                "antigravity",
                "ok",
                "user-level setup: the hooks and the server are in Antigravity's configuration folder; no project files are needed",
                None,
            );
            continue;
        }
        if name == "antigravity"
            && !present
            && (chosen.is_none() || chosen == Some(name))
            && super::antigravity_user::server_stale()
        {
            found = true;
            report.add(
                "antigravity",
                "warning",
                "user-level setup: the server entry was written by an earlier vivac and starts without tools in the app",
                Some("vivac setup antigravity --user"),
            );
            continue;
        }
        if name == "opencode"
            && !present
            && (chosen.is_none() || chosen == Some(name))
            && super::opencode_user::installed()
        {
            found = true;
            report.add(
                "opencode",
                "ok",
                "user-level setup: the plugin and the server are in OpenCode's configuration folder; no project files are needed",
                None,
            );
            continue;
        }
        if chosen == Some(name) || (chosen.is_none() && present) {
            found = true;
            harness(here, name, &mut report);
        } else if chosen.is_none() {
            // Not set up here nor for the user: worth a line only where the
            // harness itself is on this machine.
            if let Some(display) = installed_without_vivac(name) {
                let detail = format!(
                    "{display} is installed on this machine and vivac is not set up for it"
                );
                // Setup refuses beside an `opencode.jsonc`, so sending the
                // person to it would send them to a refusal.
                if name == "opencode" && opencode_jsonc_in_user_folder() {
                    report.warn_checked(
                        name,
                        &format!("{detail}; setup does not write beside its opencode.jsonc"),
                        "Move what opencode.jsonc holds into opencode.json as plain JSON and remove it, then run vivac setup opencode --user.",
                    );
                } else {
                    report.warn_checked(name, &detail, &format!("vivac setup {name} --user"));
                }
            }
        }
    }
    if !found {
        report.add(
            "harness",
            "error",
            "no project configuration found in the lane folder",
            Some("Run vivac setup claude-code, vivac setup codex, vivac setup antigravity or vivac setup opencode in the lane folder."),
        );
    }
    let lane = located
        .lane
        .as_ref()
        .map(|l| l.id.as_str())
        .unwrap_or(crate::lane::MAIN);
    if let Some(log) = events {
        match log
            .iter()
            .rev()
            .find(|e| e.lane == lane && matches!(e.payload, Body::SessionStarted { .. }))
        {
            Some(e) if crate::clock::epoch_seconds(&e.ts).is_some() => report.add(
                "observed SessionStart",
                "ok",
                &format!(
                    "brief emission recorded at {}; shared lane evidence, harness not identified",
                    e.ts
                ),
                None,
            ),
            _ => report.add(
                "observed SessionStart",
                "warning",
                "no recorded opening in this lane; configuration alone does not prove execution",
                Some("Restart the harness in this project, then run vivac doctor again."),
            ),
        }
    }
    match crate::session::close_evidence(&located) {
        Some((at, detail, status)) => report.add("observed Stop", status, &format!("{at}: {detail}; shared lane evidence on this machine, harness not identified"), if status == "ok" { None } else { Some("Run vivac session end --dry-run to inspect the close hook's result.") }),
        None => report.add("observed Stop", "warning", "no readable close-hook record for this lane on this machine", Some("Let a turn finish in the harness, then run vivac doctor again; vivac session end --dry-run explains the close hook.")),
    }
    match crate::agents::diagnosis(cwd, chosen) {
        Ok(agents) => {
            let count = |key: &str| agents[key].as_array().map_or(0, Vec::len);
            let errors = count("errors");
            let unmanaged = count("unmanaged");
            let unverified = count("unverified");
            report.add(
                "agent custody",
                if errors > 0 { "error" } else if unmanaged > 0 { "warning" } else { "ok" },
                &format!("{errors} custody error(s), {unmanaged} unmanaged agent file(s)"),
                if errors + unmanaged > 0 { Some("Run vivac agents to inspect differences, then vivac agents sync to review configuration changes.") } else { None },
            );
            let active_mappings = agents["agents"].as_array().map_or(0, |agents| {
                agents
                    .iter()
                    .filter(|agent| agent["retired"] != true)
                    .map(|agent| agent["mappings"].as_array().map_or(0, Vec::len))
                    .sum::<usize>()
            });
            let runtime_detail = if unverified > 0 {
                format!("{unverified} assignment(s) lack matching current selection reports; native configuration does not prove runtime selection")
            } else if active_mappings == 0 {
                "No active managed assignments to inspect; native configuration does not prove runtime selection".to_string()
            } else {
                "Reported selections match the configured assignments; reports do not independently verify runtime".to_string()
            };
            report.add(
                "agent runtime",
                if unverified > 0 { "warning" } else { "ok" },
                &runtime_detail,
                if unverified > 0 { Some("Run vivac agents status to inspect runtime evidence. Confirm effective selections using reliable harness evidence. Synchronizing configuration does not prove runtime selection.") } else { None },
            );
        }
        Err(_) => report.add(
            "agent custody",
            "error",
            "agent custody could not be inspected; file contents withheld",
            Some("Run vivac agents to inspect discovery and custody errors."),
        ),
    }
    Ok(report.print(args.has("json")))
}
