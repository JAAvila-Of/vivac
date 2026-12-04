//! Harness formats stay behind a capability boundary.

pub use super::catalog::ModelCatalog;
use super::types::{contract_text, Assignment, Candidate, Definition};
use crate::failure::Failure;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path};

const MAX_NATIVE_BYTES: u64 = 1024 * 1024;

pub trait Adapter {
    fn name(&self) -> &str;
    fn version(&self) -> &str;
    fn precedence(&self) -> &str;
    fn directory(&self) -> &str;
    fn extension(&self) -> &str;
    fn capabilities(&self) -> &[&str];
    /// The effort levels the format accepts, `inherit` first.
    fn efforts(&self) -> &[&str];
    /// Offered values for one execution setting; empty when it is free-form.
    fn presets(&self, _key: &str) -> &[&str] {
        &[]
    }
    fn model_catalog(&self, _root: &Path) -> ModelCatalog {
        ModelCatalog::unavailable()
    }
    fn inspect(&self, root: &Path, relative: &str) -> Result<Candidate, Failure>;
    fn render(
        &self,
        agent: &str,
        revision: &str,
        definition: &Definition,
        assignment: &Assignment,
        prompt: Option<&str>,
    ) -> Result<String, Failure>;
    fn validate(&self, assignment: &Assignment) -> Result<(), Failure>;
    fn prompt_source(&self, text: &str) -> Result<(String, Option<String>), Failure>;

    fn paths(&self, root: &Path) -> Result<Vec<String>, Failure> {
        safe_path(root, self.directory(), self.directory())?;
        let directory = root.join(self.directory());
        if !directory.exists() {
            // A dangling link must not masquerade as an absent directory.
            if fs::symlink_metadata(&directory).is_ok() {
                return Err(Failure::usage("Agent directories must not be links."));
            }
            return Ok(Vec::new());
        }
        let entries = fs::read_dir(&directory)?;
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.path().extension().and_then(|s| s.to_str()) != Some(self.extension()) {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                return Err(Failure::usage("An agent filename is not valid UTF-8."));
            };
            let relative = format!("{}/{name}", self.directory());
            safe_path(root, &relative, self.directory())?;
            paths.push(relative);
        }
        paths.sort();
        Ok(paths)
    }

    fn discover(&self, root: &Path) -> Result<Vec<Candidate>, Failure> {
        self.paths(root)?
            .iter()
            .map(|path| self.inspect(root, path))
            .collect()
    }
}

pub fn all() -> Vec<Box<dyn Adapter>> {
    {
        #[cfg(test)]
        {
            vec![
                Box::new(Codex),
                Box::new(ClaudeCode),
                Box::new(Antigravity),
                Box::new(Opencode),
                Box::new(Example),
            ]
        }
        #[cfg(not(test))]
        {
            vec![
                Box::new(Codex),
                Box::new(ClaudeCode),
                Box::new(Antigravity),
                Box::new(Opencode),
            ]
        }
    }
}

pub fn get(name: &str) -> Option<Box<dyn Adapter>> {
    all().into_iter().find(|adapter| adapter.name() == name)
}

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn read_prompt(root: &Path, harness: &str, relative: &str) -> Result<String, Failure> {
    read_source(root, harness, relative).map(|source| source.0)
}

pub(crate) fn backup_native_from_bytes(
    harness: &str,
    relative: &str,
    bytes: &[u8],
) -> Result<(Candidate, Option<String>), Failure> {
    let refused = || Failure::Model("Required native agent bytes are invalid or sensitive.".into());
    let adapter = get(harness).ok_or_else(refused)?;
    if bytes.len() as u64 > MAX_NATIVE_BYTES {
        return Err(refused());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| refused())?;
    if crate::redact::check_prompt(text).is_some() {
        return Err(refused());
    }
    let mut candidate = empty_candidate(harness, relative, bytes);
    let (values, prompt, core, settings, effort) = match harness {
        "codex" => {
            let values = toml::from_str::<toml::Table>(text).map_err(|_| refused())?;
            let values: BTreeMap<String, Value> = serde_json::to_value(values)
                .and_then(serde_json::from_value)
                .map_err(|_| refused())?;
            let prompt = values
                .get("developer_instructions")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if values.get("description").and_then(Value::as_str).is_none() || prompt.is_none() {
                candidate.problem =
                    Some("Codex agent description or instructions are missing.".into());
            }
            (
                values,
                prompt,
                &[
                    "name",
                    "description",
                    "model",
                    "model_reasoning_effort",
                    "developer_instructions",
                ][..],
                CODEX_SETTINGS,
                "model_reasoning_effort",
            )
        }
        "claude-code" => {
            let rest = text
                .strip_prefix("---\r\n")
                .or_else(|| text.strip_prefix("---\n"))
                .ok_or_else(refused)?;
            let mut offset = 0;
            let mut sections = None;
            for line in rest.split_inclusive('\n') {
                if line.trim_end_matches(['\r', '\n']) == "---" {
                    sections = Some((&rest[..offset], &rest[offset + line.len()..]));
                    break;
                }
                offset += line.len();
            }
            let (header, body) = sections.ok_or_else(refused)?;
            let values: BTreeMap<String, Value> =
                serde_norway::from_str(header).map_err(|_| refused())?;
            if values.get("description").and_then(Value::as_str).is_none() {
                candidate.problem = Some("Claude Code agent description is missing.".into());
            }
            (
                values,
                Some(body.to_owned()),
                &["name", "description", "model", "effort"][..],
                CLAUDE_SETTINGS,
                "effort",
            )
        }
        "antigravity" => {
            let (header, body) = split_frontmatter(text).ok_or_else(refused)?;
            let values: BTreeMap<String, Value> =
                serde_norway::from_str(header).map_err(|_| refused())?;
            if values.get("description").and_then(Value::as_str).is_none() {
                candidate.problem = Some("Antigravity agent description is missing.".into());
            }
            (
                values,
                Some(body.to_owned()),
                &["name", "description", "model"][..],
                ANTIGRAVITY_SETTINGS,
                NO_EFFORT_KEY,
            )
        }
        "opencode" => {
            let (header, body) = split_frontmatter(text).ok_or_else(refused)?;
            let mut values: BTreeMap<String, Value> =
                serde_norway::from_str(header).map_err(|_| refused())?;
            name_by_stem(&mut values, relative);
            if values.get("description").and_then(Value::as_str).is_none() {
                candidate.problem = Some("OpenCode agent description is missing.".into());
            }
            (
                values,
                Some(body.to_owned()),
                &["name", "description", "model"][..],
                OPENCODE_SETTINGS,
                NO_EFFORT_KEY,
            )
        }
        #[cfg(test)]
        "example" => {
            let values: BTreeMap<String, Value> =
                serde_json::from_str(text).map_err(|_| refused())?;
            let prompt = values
                .get("instructions")
                .and_then(Value::as_str)
                .map(str::to_owned);
            (
                values,
                prompt,
                &["name", "model", "effort", "instructions"][..],
                &[][..],
                "effort",
            )
        }
        _ => return Err(refused()),
    };
    for (key, value) in &values {
        if crate::redact::check_prompt(key).is_some() || !backup_safe_value(value) {
            return Err(refused());
        }
    }
    metadata(&mut candidate, &values, core, settings, effort);
    validate_candidate(adapter.as_ref(), &mut candidate);
    Ok((candidate, prompt))
}

fn backup_safe_value(value: &Value) -> bool {
    match value {
        Value::String(text) => crate::redact::check_prompt(text).is_none(),
        Value::Array(values) => values.iter().all(backup_safe_value),
        Value::Object(values) => values.iter().all(|(key, value)| {
            crate::redact::check_prompt(key).is_none() && backup_safe_value(value)
        }),
        _ => true,
    }
}

pub fn read_source(
    root: &Path,
    harness: &str,
    relative: &str,
) -> Result<(String, String, String), Failure> {
    let adapter =
        get(harness).ok_or_else(|| Failure::usage("Unsupported prompt source harness."))?;
    let bytes = read_native(root, relative, adapter.directory())?;
    let text =
        std::str::from_utf8(&bytes).map_err(|_| Failure::usage("Prompt source is not UTF-8."))?;
    let (prompt, description) = adapter.prompt_source(text)?;
    if prompt.trim().is_empty() {
        return Err(Failure::usage("Native prompt is empty."));
    }
    if let Some(finding) = crate::redact::check_prompt(&prompt) {
        return Err(Failure::Redaction(Box::new(finding)));
    }
    Ok((
        prompt,
        description.ok_or_else(|| Failure::usage("Native description is missing."))?,
        digest(&bytes),
    ))
}

pub fn safe_path(
    root: &Path,
    relative: &str,
    directory: &str,
) -> Result<std::path::PathBuf, Failure> {
    let path = Path::new(relative);
    if relative.contains('\\')
        || path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || !(relative == directory || relative.starts_with(&format!("{directory}/")))
    {
        return Err(Failure::usage(
            "Agent paths must stay inside the adapter's project directory.",
        ));
    }
    if let Some(finding) = crate::redact::check_field("agent path", relative) {
        return Err(Failure::Redaction(Box::new(finding)));
    }
    let mut current = root.to_path_buf();
    if is_link(&fs::symlink_metadata(root)?) {
        return Err(Failure::usage(
            "Agent roots must not be symbolic links or reparse points.",
        ));
    }
    for part in path.components() {
        current.push(part.as_os_str());
        match fs::symlink_metadata(&current) {
            Ok(metadata) if is_link(&metadata) => {
                return Err(Failure::usage(
                    "Agent paths must not cross symbolic links or reparse points.",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(root.join(path))
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_type().is_symlink() || metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn read_native(root: &Path, relative: &str, directory: &str) -> Result<Vec<u8>, Failure> {
    let path = safe_path(root, relative, directory)?;
    let metadata = fs::metadata(&path)?;
    if !metadata.is_file() || metadata.len() > MAX_NATIVE_BYTES {
        return Err(Failure::usage(
            "An agent must be a regular file of at most 1 MiB.",
        ));
    }
    let bytes = fs::read(&path)?;
    if bytes.len() as u64 > MAX_NATIVE_BYTES {
        return Err(Failure::usage(
            "An agent grew beyond the 1 MiB limit while it was read.",
        ));
    }
    Ok(bytes)
}

fn empty_candidate(harness: &str, path: &str, bytes: &[u8]) -> Candidate {
    Candidate {
        harness: harness.into(),
        path: path.into(),
        digest: digest(bytes),
        name: None,
        model: None,
        effort: None,
        settings: BTreeMap::new(),
        unsupported: Vec::new(),
        problem: None,
    }
}

fn slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn validate_common(
    assignment: &Assignment,
    harness: &str,
    efforts: &[&str],
) -> Result<(), Failure> {
    if assignment.harness != harness || !slug(&assignment.name) {
        return Err(Failure::usage(
            "An assignment needs a supported harness and a plain agent name.",
        ));
    }
    if assignment.model.is_empty()
        || assignment.model.len() > 200
        || assignment.model.chars().any(char::is_control)
    {
        return Err(Failure::usage(
            "An assignment needs an explicit model or inherit.",
        ));
    }
    if !efforts.contains(&assignment.effort.as_str()) {
        return Err(Failure::usage(
            "The adapter does not support this effort level.",
        ));
    }
    for (key, value) in &assignment.settings {
        if let Some(finding) = crate::redact::check_field("agent setting name", key) {
            return Err(Failure::Redaction(Box::new(finding)));
        }
        check_value(value)?;
    }
    for value in [&assignment.name, &assignment.model, &assignment.effort] {
        if let Some(finding) = crate::redact::check_field("agent assignment", value) {
            return Err(Failure::Redaction(Box::new(finding)));
        }
    }
    Ok(())
}

pub fn check_value(value: &Value) -> Result<(), Failure> {
    match value {
        Value::String(text) => {
            if let Some(finding) = crate::redact::check_field("agent setting", text) {
                return Err(Failure::Redaction(Box::new(finding)));
            }
        }
        Value::Array(entries) => {
            for entry in entries {
                check_value(entry)?;
            }
        }
        Value::Object(entries) => {
            for (key, entry) in entries {
                if let Some(finding) = crate::redact::check_field("agent setting name", key) {
                    return Err(Failure::Redaction(Box::new(finding)));
                }
                check_value(entry)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn metadata(
    candidate: &mut Candidate,
    values: &BTreeMap<String, Value>,
    core: &[&str],
    settings: &[&str],
    effort: &str,
) {
    candidate.name = values
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_owned);
    candidate.model = values
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or(Some("inherit".into()));
    candidate.effort = values
        .get(effort)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or(Some("inherit".into()));
    if ["name", "model", effort]
        .iter()
        .any(|key| values.get(*key).is_some_and(|value| !value.is_string()))
    {
        candidate.problem = Some("Unsupported agent metadata types.".into());
    }
    for (key, value) in values {
        if settings.contains(&key.as_str()) {
            candidate.settings.insert(key.clone(), value.clone());
        } else if !core.contains(&key.as_str()) {
            candidate.unsupported.push(
                if crate::redact::check_field("agent field", key).is_none() {
                    key.clone()
                } else {
                    "withheld field".into()
                },
            );
        }
    }
    if candidate.name.as_deref().is_none_or(|name| !slug(name)) {
        candidate.problem = Some("Missing or unsupported agent name.".into());
    }
    let mut safe = candidate.settings.values().all(|v| check_value(v).is_ok());
    for value in [&candidate.name, &candidate.model, &candidate.effort]
        .into_iter()
        .flatten()
    {
        safe &= crate::redact::check_field("agent metadata", value).is_none();
    }
    if !safe {
        candidate.name = None;
        candidate.model = None;
        candidate.effort = None;
        candidate.settings.clear();
        candidate.problem = Some("Agent metadata was withheld by the redaction guard.".into());
    }
}

/// The header between the first two `---` lines and what follows them.
fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let rest = text
        .strip_prefix("---\r\n")
        .or_else(|| text.strip_prefix("---\n"))?;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return Some((&rest[..offset], &rest[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

const CODEX_SETTINGS: &[&str] = &["sandbox_mode"];
const CLAUDE_SETTINGS: &[&str] = &[
    "tools",
    "disallowedTools",
    "permissionMode",
    "maxTurns",
    "background",
    "omitClaudeMd",
    "isolation",
];
const ANTIGRAVITY_SETTINGS: &[&str] = &[
    "tools",
    "subagent",
    "mainAgent",
    "excludeDefaultComponents",
    "enable_mcp_tools",
];
const ANTIGRAVITY_TOOLS: &[&str] = &[
    "read_file",
    "edit_file",
    "write_file",
    "run_command",
    "manage_task",
    "search_web",
    "invoke_subagent",
];
const OPENCODE_SETTINGS: &[&str] = &["mode", "hidden", "steps", "color", "permissions"];
const OPENCODE_MODES: &[&str] = &["primary", "subagent", "all"];
const OPENCODE_EFFECTS: &[&str] = &["allow", "ask", "deny"];
const OPENCODE_AGENTS: &str = ".opencode/agents";
const OPENCODE_LEGACY: &str = ".opencode/agent";
/// Antigravity and OpenCode agents have no effort key, so no field is read as
/// one: an `effort` field in a file is reported as unsupported instead.
const NO_EFFORT_KEY: &str = "";
const CODEX_EFFORTS: &[&str] = &[
    "inherit", "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];
const CLAUDE_EFFORTS: &[&str] = &["inherit", "low", "medium", "high", "xhigh", "max"];
const FLAGS: &[&str] = &["false", "true"];

pub struct Codex;
impl Adapter for Codex {
    fn model_catalog(&self, root: &Path) -> ModelCatalog {
        super::catalog::codex(root)
    }
    fn prompt_source(&self, text: &str) -> Result<(String, Option<String>), Failure> {
        let table = toml::from_str::<toml::Table>(text)
            .map_err(|_| Failure::usage("Native prompt could not be read."))?;
        let description = table
            .get("description")
            .and_then(toml::Value::as_str)
            .map(str::to_owned);
        let prompt = table
            .get("developer_instructions")
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Failure::usage("Native prompt could not be read."))?;
        Ok((prompt, description))
    }
    fn name(&self) -> &str {
        "codex"
    }
    fn version(&self) -> &str {
        "codex-agent-v1"
    }
    fn precedence(&self) -> &str {
        "Project agent definition; invocation and runtime overrides require separate evidence."
    }
    fn directory(&self) -> &str {
        ".codex/agents"
    }
    fn extension(&self) -> &str {
        "toml"
    }
    fn capabilities(&self) -> &[&str] {
        &["model", "effort", "sandbox_mode"]
    }
    fn efforts(&self) -> &[&str] {
        CODEX_EFFORTS
    }
    fn presets(&self, key: &str) -> &[&str] {
        match key {
            "sandbox_mode" => &["read-only", "workspace-write", "danger-full-access"],
            _ => &[],
        }
    }
    fn validate(&self, assignment: &Assignment) -> Result<(), Failure> {
        validate_common(assignment, self.name(), self.efforts())?;
        for (key, value) in &assignment.settings {
            if key != "sandbox_mode"
                || !matches!(
                    value.as_str(),
                    Some("read-only" | "workspace-write" | "danger-full-access")
                )
            {
                return Err(Failure::usage("Unsupported Codex agent setting."));
            }
        }
        Ok(())
    }
    fn inspect(&self, root: &Path, relative: &str) -> Result<Candidate, Failure> {
        let bytes = read_native(root, relative, self.directory())?;
        let mut candidate = empty_candidate(self.name(), relative, &bytes);
        let parsed = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|s| toml::from_str::<toml::Table>(s).ok());
        if let Some(values) = parsed {
            let values = serde_json::to_value(values)
                .ok()
                .and_then(|v| serde_json::from_value::<BTreeMap<String, Value>>(v).ok());
            if let Some(values) = values {
                metadata(
                    &mut candidate,
                    &values,
                    &[
                        "name",
                        "description",
                        "model",
                        "model_reasoning_effort",
                        "developer_instructions",
                    ],
                    CODEX_SETTINGS,
                    "model_reasoning_effort",
                );
                if values.get("description").and_then(Value::as_str).is_none()
                    || values
                        .get("developer_instructions")
                        .and_then(Value::as_str)
                        .is_none()
                {
                    candidate.problem =
                        Some("Codex agent description or instructions are missing.".into());
                }
            } else {
                candidate.problem = Some("Unsupported Codex metadata types.".into());
            }
        } else {
            candidate.problem = Some("Invalid Codex agent TOML or UTF-8.".into());
        }
        validate_candidate(self, &mut candidate);
        Ok(candidate)
    }
    fn render(
        &self,
        agent: &str,
        revision: &str,
        definition: &Definition,
        assignment: &Assignment,
        prompt: Option<&str>,
    ) -> Result<String, Failure> {
        self.validate(assignment)?;
        let mut values = assignment.settings.clone();
        values.insert("name".into(), Value::String(assignment.name.clone()));
        values.insert(
            "description".into(),
            Value::String(definition.contract.purpose.clone()),
        );
        values.insert(
            "developer_instructions".into(),
            Value::String(
                prompt
                    .map(str::to_owned)
                    .unwrap_or_else(|| contract_text(&definition.contract)),
            ),
        );
        if assignment.model != "inherit" {
            values.insert("model".into(), Value::String(assignment.model.clone()));
        }
        if assignment.effort != "inherit" {
            values.insert(
                "model_reasoning_effort".into(),
                Value::String(assignment.effort.clone()),
            );
        }
        let body = toml::to_string_pretty(&values)
            .map_err(|_| Failure::usage("The agent assignment cannot be rendered as TOML."))?;
        Ok(format!(
            "# vivac agent={agent} revision={revision} adapter={}\n{body}",
            self.version()
        ))
    }
}

pub struct ClaudeCode;
impl Adapter for ClaudeCode {
    fn model_catalog(&self, root: &Path) -> ModelCatalog {
        super::catalog::claude(root)
    }
    fn prompt_source(&self, text: &str) -> Result<(String, Option<String>), Failure> {
        let rest = text
            .strip_prefix("---\r\n")
            .or_else(|| text.strip_prefix("---\n"))
            .ok_or_else(|| Failure::usage("Native prompt frontmatter is missing."))?;
        let mut offset = 0;
        let mut body = None;
        let mut description = None;
        for line in rest.split_inclusive('\n') {
            offset += line.len();
            if line.trim_end_matches(['\r', '\n']) == "---" {
                let values: BTreeMap<String, Value> =
                    serde_norway::from_str(&rest[..offset - line.len()])
                        .map_err(|_| Failure::usage("Native description could not be read."))?;
                description = values
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                body = Some(rest[offset..].to_string());
                break;
            }
        }
        let body =
            body.ok_or_else(|| Failure::usage("Native prompt frontmatter is incomplete."))?;
        Ok((body, description))
    }
    fn name(&self) -> &str {
        "claude-code"
    }
    fn version(&self) -> &str {
        "claude-agent-v1"
    }
    fn precedence(&self) -> &str {
        "Project agents take precedence over user agents with the same name; invocation overrides require separate evidence."
    }
    fn directory(&self) -> &str {
        ".claude/agents"
    }
    fn extension(&self) -> &str {
        "md"
    }
    fn capabilities(&self) -> &[&str] {
        &[
            "model",
            "effort",
            "tools",
            "disallowedTools",
            "permissionMode",
            "maxTurns",
            "background",
            "omitClaudeMd",
            "isolation",
        ]
    }
    fn efforts(&self) -> &[&str] {
        CLAUDE_EFFORTS
    }
    fn presets(&self, key: &str) -> &[&str] {
        match key {
            "permissionMode" => &[
                "default",
                "acceptEdits",
                "auto",
                "dontAsk",
                "bypassPermissions",
                "plan",
                "manual",
            ],
            "background" | "omitClaudeMd" => FLAGS,
            "isolation" => &["worktree"],
            _ => &[],
        }
    }
    fn validate(&self, assignment: &Assignment) -> Result<(), Failure> {
        validate_common(assignment, self.name(), self.efforts())?;
        for (key, value) in &assignment.settings {
            let valid = match key.as_str() {
                "tools" | "disallowedTools" => value.as_str().is_some(),
                "permissionMode" => matches!(
                    value.as_str(),
                    Some(
                        "default"
                            | "acceptEdits"
                            | "auto"
                            | "dontAsk"
                            | "bypassPermissions"
                            | "plan"
                            | "manual"
                    )
                ),
                "maxTurns" => value.as_u64().is_some_and(|n| n > 0),
                "background" | "omitClaudeMd" => value.as_bool().is_some(),
                "isolation" => value.as_str() == Some("worktree"),
                _ => false,
            };
            if !valid {
                return Err(Failure::usage("Unsupported Claude Code agent setting."));
            }
        }
        Ok(())
    }
    fn inspect(&self, root: &Path, relative: &str) -> Result<Candidate, Failure> {
        let bytes = read_native(root, relative, self.directory())?;
        let mut candidate = empty_candidate(self.name(), relative, &bytes);
        let yaml = std::str::from_utf8(&bytes).ok().and_then(|s| {
            let s = s
                .strip_prefix("---\r\n")
                .or_else(|| s.strip_prefix("---\n"))?;
            let mut offset = 0;
            for line in s.split_inclusive('\n') {
                if line.trim_end_matches(['\r', '\n']) == "---" {
                    return Some(&s[..offset]);
                }
                offset += line.len();
            }
            None
        });
        if let Some(values) =
            yaml.and_then(|s| serde_norway::from_str::<BTreeMap<String, Value>>(s).ok())
        {
            metadata(
                &mut candidate,
                &values,
                &["name", "description", "model", "effort"],
                CLAUDE_SETTINGS,
                "effort",
            );
            if values.get("description").and_then(Value::as_str).is_none() {
                candidate.problem = Some("Claude Code agent description is missing.".into());
            }
        } else {
            candidate.problem = Some("Invalid Claude Code agent frontmatter or UTF-8.".into());
        }
        validate_candidate(self, &mut candidate);
        Ok(candidate)
    }
    fn render(
        &self,
        agent: &str,
        revision: &str,
        definition: &Definition,
        assignment: &Assignment,
        prompt: Option<&str>,
    ) -> Result<String, Failure> {
        self.validate(assignment)?;
        let mut values = assignment.settings.clone();
        values.insert("name".into(), Value::String(assignment.name.clone()));
        values.insert(
            "description".into(),
            Value::String(definition.contract.purpose.clone()),
        );
        values.insert("model".into(), Value::String(assignment.model.clone()));
        if assignment.effort != "inherit" {
            values.insert("effort".into(), Value::String(assignment.effort.clone()));
        }
        let yaml = serde_norway::to_string(&values)
            .map_err(|_| Failure::usage("The agent assignment cannot be rendered as YAML."))?;
        if let Some(prompt) = prompt {
            return Ok(format!(
                "---\n# vivac agent={agent} revision={revision} adapter={}\n{yaml}---\n{prompt}",
                self.version()
            ));
        }
        Ok(format!(
            "---\n{yaml}---\n<!-- vivac agent={agent} revision={revision} adapter={} -->\n\n{}",
            self.version(),
            contract_text(&definition.contract)
        ))
    }
}

pub struct Antigravity;
impl Adapter for Antigravity {
    fn model_catalog(&self, _root: &Path) -> ModelCatalog {
        super::catalog::antigravity()
    }
    fn prompt_source(&self, text: &str) -> Result<(String, Option<String>), Failure> {
        let (header, body) = split_frontmatter(text)
            .ok_or_else(|| Failure::usage("Native prompt frontmatter is missing."))?;
        let values: BTreeMap<String, Value> = serde_norway::from_str(header)
            .map_err(|_| Failure::usage("Native description could not be read."))?;
        let description = values
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Ok((body.to_owned(), description))
    }
    fn name(&self) -> &str {
        "antigravity"
    }
    fn version(&self) -> &str {
        "antigravity-agent-v1"
    }
    fn precedence(&self) -> &str {
        "Project agent definition; invocation and runtime overrides require separate evidence."
    }
    fn directory(&self) -> &str {
        ".agents/agents"
    }
    fn extension(&self) -> &str {
        "md"
    }
    fn capabilities(&self) -> &[&str] {
        &[
            "model",
            "tools",
            "subagent",
            "mainAgent",
            "excludeDefaultComponents",
            "enable_mcp_tools",
        ]
    }
    fn efforts(&self) -> &[&str] {
        &["inherit"]
    }
    fn presets(&self, key: &str) -> &[&str] {
        match key {
            "tools" => ANTIGRAVITY_TOOLS,
            "subagent" | "mainAgent" | "excludeDefaultComponents" | "enable_mcp_tools" => FLAGS,
            _ => &[],
        }
    }
    fn validate(&self, assignment: &Assignment) -> Result<(), Failure> {
        validate_common(assignment, self.name(), self.efforts())?;
        // Antigravity names a tier, never a model, and these four are all it
        // takes. Anything else would be written and then ignored by the agent.
        if !["inherit", "flash_lite", "flash", "pro"].contains(&assignment.model.as_str()) {
            return Err(Failure::usage(
                "Antigravity agents take the model inherit, flash_lite, flash or pro.",
            ));
        }
        for (key, value) in &assignment.settings {
            let valid = match key.as_str() {
                "tools" => value.as_array().is_some_and(|names| {
                    names
                        .iter()
                        .all(|name| name.as_str().is_some_and(|name| !name.is_empty()))
                }),
                "subagent" | "mainAgent" | "excludeDefaultComponents" | "enable_mcp_tools" => {
                    value.as_bool().is_some()
                }
                _ => false,
            };
            if !valid {
                return Err(Failure::usage("Unsupported Antigravity agent setting."));
            }
        }
        Ok(())
    }
    fn inspect(&self, root: &Path, relative: &str) -> Result<Candidate, Failure> {
        let bytes = read_native(root, relative, self.directory())?;
        let mut candidate = empty_candidate(self.name(), relative, &bytes);
        let header = std::str::from_utf8(&bytes)
            .ok()
            .and_then(split_frontmatter)
            .map(|(header, _)| header);
        if let Some(values) =
            header.and_then(|s| serde_norway::from_str::<BTreeMap<String, Value>>(s).ok())
        {
            metadata(
                &mut candidate,
                &values,
                &["name", "description", "model"],
                ANTIGRAVITY_SETTINGS,
                NO_EFFORT_KEY,
            );
            if values.get("description").and_then(Value::as_str).is_none() {
                candidate.problem = Some("Antigravity agent description is missing.".into());
            }
        } else {
            candidate.problem = Some("Invalid Antigravity agent frontmatter or UTF-8.".into());
        }
        validate_candidate(self, &mut candidate);
        Ok(candidate)
    }
    fn render(
        &self,
        agent: &str,
        revision: &str,
        definition: &Definition,
        assignment: &Assignment,
        prompt: Option<&str>,
    ) -> Result<String, Failure> {
        self.validate(assignment)?;
        let mut values = assignment.settings.clone();
        values.insert("name".into(), Value::String(assignment.name.clone()));
        values.insert(
            "description".into(),
            Value::String(definition.contract.purpose.clone()),
        );
        if assignment.model != "inherit" {
            values.insert("model".into(), Value::String(assignment.model.clone()));
        }
        let yaml = serde_norway::to_string(&values)
            .map_err(|_| Failure::usage("The agent assignment cannot be rendered as YAML."))?;
        if let Some(prompt) = prompt {
            return Ok(format!(
                "---\n# vivac agent={agent} revision={revision} adapter={}\n{yaml}---\n{prompt}",
                self.version()
            ));
        }
        Ok(format!(
            "---\n{yaml}---\n<!-- vivac agent={agent} revision={revision} adapter={} -->\n\n{}",
            self.version(),
            contract_text(&definition.contract)
        ))
    }
}

pub struct Opencode;
impl Adapter for Opencode {
    fn model_catalog(&self, _root: &Path) -> ModelCatalog {
        super::catalog::opencode()
    }
    fn prompt_source(&self, text: &str) -> Result<(String, Option<String>), Failure> {
        let (header, body) = split_frontmatter(text)
            .ok_or_else(|| Failure::usage("Native prompt frontmatter is missing."))?;
        let values: BTreeMap<String, Value> = serde_norway::from_str(header)
            .map_err(|_| Failure::usage("Native description could not be read."))?;
        let description = values
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Ok((body.to_owned(), description))
    }
    fn name(&self) -> &str {
        "opencode"
    }
    fn version(&self) -> &str {
        "opencode-agent-v1"
    }
    fn precedence(&self) -> &str {
        "Project agent definition; invocation and runtime overrides require separate evidence."
    }
    fn directory(&self) -> &str {
        OPENCODE_AGENTS
    }
    fn extension(&self) -> &str {
        "md"
    }
    fn capabilities(&self) -> &[&str] {
        &["model", "mode", "hidden", "steps", "color", "permissions"]
    }
    fn efforts(&self) -> &[&str] {
        &["inherit"]
    }
    fn presets(&self, key: &str) -> &[&str] {
        match key {
            "mode" => OPENCODE_MODES,
            "hidden" => FLAGS,
            _ => &[],
        }
    }
    fn validate(&self, assignment: &Assignment) -> Result<(), Failure> {
        validate_common(assignment, self.name(), self.efforts())?;
        // OpenCode drops an agent whose model has no provider, without a word.
        if assignment.model != "inherit" && !opencode_model(&assignment.model) {
            return Err(Failure::usage(
                "OpenCode agents take the model inherit or provider/model with an optional #variant.",
            ));
        }
        for (key, value) in &assignment.settings {
            let valid = match key.as_str() {
                "mode" => value
                    .as_str()
                    .is_some_and(|mode| OPENCODE_MODES.contains(&mode)),
                "hidden" => value.as_bool().is_some(),
                "steps" => value.as_u64().is_some_and(|steps| steps > 0),
                "color" => value.as_str().is_some_and(opencode_color),
                "permissions" => opencode_permissions(value),
                _ => false,
            };
            if !valid {
                return Err(Failure::usage("Unsupported OpenCode agent setting."));
            }
        }
        Ok(())
    }
    /// Every file OpenCode loads: the flat folder, the folders inside it and the
    /// legacy folder, in any case of the extension.
    fn paths(&self, root: &Path) -> Result<Vec<String>, Failure> {
        let mut paths = Vec::new();
        for directory in [OPENCODE_AGENTS, OPENCODE_LEGACY] {
            collect_agent_files(root, directory, directory, &mut paths)?;
        }
        paths.sort();
        Ok(paths)
    }
    fn inspect(&self, root: &Path, relative: &str) -> Result<Candidate, Failure> {
        let directory = if relative.starts_with(&format!("{OPENCODE_LEGACY}/")) {
            OPENCODE_LEGACY
        } else {
            OPENCODE_AGENTS
        };
        let bytes = read_native(root, relative, directory)?;
        let mut candidate = empty_candidate(self.name(), relative, &bytes);
        let header = std::str::from_utf8(&bytes)
            .ok()
            .and_then(split_frontmatter)
            .map(|(header, _)| header);
        if let Some(mut values) =
            header.and_then(|s| serde_norway::from_str::<BTreeMap<String, Value>>(s).ok())
        {
            name_by_stem(&mut values, relative);
            metadata(
                &mut candidate,
                &values,
                &["name", "description", "model"],
                OPENCODE_SETTINGS,
                NO_EFFORT_KEY,
            );
            if values.get("description").and_then(Value::as_str).is_none() {
                candidate.problem = Some("OpenCode agent description is missing.".into());
            }
        } else {
            candidate.problem = Some("Invalid OpenCode agent frontmatter or UTF-8.".into());
        }
        if !is_flat_agent(relative) {
            candidate.problem = Some(
                "OpenCode loads this agent, but vivac keeps agents only as a flat .opencode/agents/<name>.md file; move it there."
                    .into(),
            );
        }
        validate_candidate(self, &mut candidate);
        Ok(candidate)
    }
    fn render(
        &self,
        agent: &str,
        revision: &str,
        definition: &Definition,
        assignment: &Assignment,
        prompt: Option<&str>,
    ) -> Result<String, Failure> {
        self.validate(assignment)?;
        let mut values = assignment.settings.clone();
        values.insert("name".into(), Value::String(assignment.name.clone()));
        values.insert(
            "description".into(),
            Value::String(definition.contract.purpose.clone()),
        );
        if assignment.model != "inherit" {
            values.insert("model".into(), Value::String(assignment.model.clone()));
        }
        let yaml = serde_norway::to_string(&values)
            .map_err(|_| Failure::usage("The agent assignment cannot be rendered as YAML."))?;
        if let Some(prompt) = prompt {
            return Ok(format!(
                "---\n# vivac agent={agent} revision={revision} adapter={}\n{yaml}---\n{prompt}",
                self.version()
            ));
        }
        Ok(format!(
            "---\n{yaml}---\n<!-- vivac agent={agent} revision={revision} adapter={} -->\n\n{}",
            self.version(),
            contract_text(&definition.contract)
        ))
    }
}

/// An agent without a `name` is known by its file name, as OpenCode does.
fn name_by_stem(values: &mut BTreeMap<String, Value>, relative: &str) {
    if values.contains_key("name") {
        return;
    }
    if let Some(stem) = Path::new(relative).file_stem().and_then(|s| s.to_str()) {
        values.insert("name".into(), Value::String(stem.into()));
    }
}

/// Only a lowercase `.md` file directly in the agents folder can be kept.
fn is_flat_agent(relative: &str) -> bool {
    relative
        .strip_prefix(&format!("{OPENCODE_AGENTS}/"))
        .is_some_and(|name| !name.contains('/') && name.ends_with(".md"))
}

/// `provider/model` with an optional `#variant`, and nothing else. The model
/// may hold slashes of its own, as `openrouter/google/<model>` does: OpenCode
/// splits at the first one.
fn opencode_model(model: &str) -> bool {
    if model.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let (name, variant) = match model.split_once('#') {
        Some((name, variant)) => (name, Some(variant)),
        None => (model, None),
    };
    if variant.is_some_and(|variant| variant.is_empty() || variant.contains('#')) {
        return false;
    }
    name.split_once('/')
        .is_some_and(|(provider, id)| !provider.is_empty() && !id.is_empty())
}

/// A six digit hexadecimal value; OpenCode ignores a theme name.
fn opencode_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Each entry holds exactly an action, a resource and an effect.
fn opencode_permissions(value: &Value) -> bool {
    value.as_array().is_some_and(|entries| {
        entries.iter().all(|entry| {
            entry.as_object().is_some_and(|fields| {
                fields.len() == 3
                    && ["action", "resource"].iter().all(|key| {
                        fields
                            .get(*key)
                            .and_then(Value::as_str)
                            .is_some_and(|text| !text.is_empty())
                    })
                    && fields
                        .get("effect")
                        .and_then(Value::as_str)
                        .is_some_and(|effect| OPENCODE_EFFECTS.contains(&effect))
            })
        })
    })
}

/// Agent files under one folder at any depth, in any case of the
/// extension. A link is refused, never followed.
fn collect_agent_files(
    root: &Path,
    top: &str,
    relative: &str,
    found: &mut Vec<String>,
) -> Result<(), Failure> {
    safe_path(root, relative, top)?;
    let directory = root.join(relative);
    if !directory.exists() {
        // A dangling link must not masquerade as an absent directory.
        if fs::symlink_metadata(&directory).is_ok() {
            return Err(Failure::usage("Agent directories must not be links."));
        }
        return Ok(());
    }
    for entry in fs::read_dir(&directory)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            return Err(Failure::usage("An agent filename is not valid UTF-8."));
        };
        let metadata = entry.metadata()?;
        if is_link(&metadata) {
            return Err(Failure::usage(
                "Agent paths must not cross symbolic links or reparse points.",
            ));
        }
        let child = format!("{relative}/{name}");
        if metadata.is_dir() {
            collect_agent_files(root, top, &child, found)?;
        } else if metadata.is_file()
            && Path::new(&name)
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            safe_path(root, &child, top)?;
            found.push(child);
        }
    }
    Ok(())
}

fn validate_candidate(adapter: &dyn Adapter, candidate: &mut Candidate) {
    if candidate.problem.is_some() {
        return;
    }
    let assignment = Assignment {
        harness: candidate.harness.clone(),
        name: candidate.name.clone().unwrap_or_default(),
        model: candidate.model.clone().unwrap_or_default(),
        effort: candidate.effort.clone().unwrap_or_default(),
        settings: candidate.settings.clone(),
    };
    if adapter.validate(&assignment).is_err() {
        candidate.problem =
            Some("The native assignment has unsupported settings or effort.".into());
    }
}

#[cfg(test)]
pub struct Example;
#[cfg(test)]
impl Adapter for Example {
    fn prompt_source(&self, text: &str) -> Result<(String, Option<String>), Failure> {
        let values: Value = serde_json::from_str(text)
            .map_err(|_| Failure::usage("Native prompt could not be read."))?;
        let prompt = values["instructions"]
            .as_str()
            .ok_or_else(|| Failure::usage("Native prompt could not be read."))?;
        Ok((prompt.into(), Some("Example agent contract.".into())))
    }
    fn name(&self) -> &str {
        "example"
    }
    fn version(&self) -> &str {
        "example-v1"
    }
    fn precedence(&self) -> &str {
        "Project definitions only."
    }
    fn directory(&self) -> &str {
        ".example/agents"
    }
    fn extension(&self) -> &str {
        "json"
    }
    fn capabilities(&self) -> &[&str] {
        &["model", "effort"]
    }
    fn efforts(&self) -> &[&str] {
        CLAUDE_EFFORTS
    }
    fn validate(&self, _: &Assignment) -> Result<(), Failure> {
        Ok(())
    }
    fn inspect(&self, root: &Path, path: &str) -> Result<Candidate, Failure> {
        let bytes = read_native(root, path, self.directory())?;
        let mut candidate = empty_candidate(self.name(), path, &bytes);
        let values = serde_json::from_slice(&bytes).unwrap();
        metadata(
            &mut candidate,
            &values,
            &["name", "model", "effort", "instructions"],
            &[],
            "effort",
        );
        if root.join(".test-race").exists() {
            let mut changed = bytes;
            changed.push(b'\n');
            fs::write(root.join(path), changed)?;
        }
        Ok(candidate)
    }
    fn render(
        &self,
        _: &str,
        _: &str,
        definition: &Definition,
        assignment: &Assignment,
        prompt: Option<&str>,
    ) -> Result<String, Failure> {
        Ok(serde_json::json!({"name": assignment.name, "model": assignment.model, "effort": assignment.effort, "instructions": prompt.map(str::to_owned).unwrap_or_else(|| contract_text(&definition.contract))}).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_byte_parser_preserves_native_candidates_and_fenced_prompts() {
        let root =
            std::env::temp_dir().join(format!("vivac-backup-adapter-parity-{}", crate::id::ulid()));
        fs::create_dir_all(&root).unwrap();
        for adapter in all() {
            let assignment = Assignment {
                harness: adapter.name().into(),
                name: "reviewer".into(),
                model: "inherit".into(),
                effort: effort_of(adapter.as_ref()).into(),
                settings: BTreeMap::new(),
            };
            for prompt in [
                None,
                Some("Inspect the scope.\n```text\nReturn complete evidence.\n```\n"),
                Some(""),
            ] {
                let text = adapter
                    .render(
                        "agent-id",
                        "revision-id",
                        &definition(),
                        &assignment,
                        prompt,
                    )
                    .unwrap();
                let path = format!("{}/reviewer.{}", adapter.directory(), adapter.extension());
                fs::create_dir_all(root.join(adapter.directory())).unwrap();
                fs::write(root.join(&path), &text).unwrap();
                let expected = adapter.inspect(&root, &path).unwrap();
                fs::write(
                    root.join(&path),
                    b"Later filesystem bytes must not be read.",
                )
                .unwrap();
                let actual =
                    backup_native_from_bytes(adapter.name(), &path, text.as_bytes()).unwrap();
                assert_eq!(actual.0, expected);
                if let Some(prompt) = prompt {
                    assert_eq!(actual.1.as_deref(), Some(prompt));
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    /// `high` where the format accepts an effort, `inherit` where not.
    fn effort_of(adapter: &dyn Adapter) -> &'static str {
        if adapter.efforts().contains(&"high") {
            "high"
        } else {
            "inherit"
        }
    }

    fn definition() -> Definition {
        Definition {
            prompt: None,
            schema_version: 1,
            name: "reviewer".into(),
            retired: false,
            contract: super::super::types::Contract {
                purpose: "Review quoted \"names\" and paths.".into(),
                duties: vec!["Return evidence.".into()],
                limits: vec!["Do not publish.".into()],
                acceptance: vec!["Cite the changed lines.".into()],
            },
            assignments: vec![],
        }
    }
    #[test]
    fn both_native_formats_round_trip_without_copying_a_prompt_into_metadata() {
        let root = std::env::temp_dir().join(format!("vivac-agent-adapters-{}", crate::id::ulid()));
        fs::create_dir_all(&root).unwrap();
        for adapter in all() {
            let assignment = Assignment {
                harness: adapter.name().into(),
                name: "reviewer".into(),
                model: "inherit".into(),
                effort: effort_of(adapter.as_ref()).into(),
                settings: BTreeMap::new(),
            };
            let text = adapter
                .render("agent-id", "revision-id", &definition(), &assignment, None)
                .unwrap();
            let path = format!("{}/reviewer.{}", adapter.directory(), adapter.extension());
            fs::create_dir_all(root.join(adapter.directory())).unwrap();
            fs::write(root.join(&path), text).unwrap();
            let candidate = adapter.inspect(&root, &path).unwrap();
            assert_eq!(candidate.name.as_deref(), Some("reviewer"));
            assert_eq!(candidate.model.as_deref(), Some("inherit"));
            assert_eq!(
                candidate.effort.as_deref(),
                Some(effort_of(adapter.as_ref()))
            );
            assert!(candidate.problem.is_none(), "{:?}", candidate.problem);
            assert!(candidate.unsupported.is_empty());
            assert!(!serde_json::to_string(&candidate)
                .unwrap()
                .contains("Return evidence"));
            let prompt = "Inspect the scope.\r\n```text\r\nReturn complete evidence.\r\n```\r\n";
            let text = adapter
                .render(
                    "agent-id",
                    "revision-id",
                    &definition(),
                    &assignment,
                    Some(prompt),
                )
                .unwrap();
            fs::write(root.join(&path), text).unwrap();
            assert_eq!(read_prompt(&root, adapter.name(), &path).unwrap(), prompt);
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unsupported_capabilities_are_refused_instead_of_dropped() {
        let mut assignment = Assignment {
            harness: "codex".into(),
            name: "reviewer".into(),
            model: "inherit".into(),
            effort: "high".into(),
            settings: BTreeMap::new(),
        };
        assignment
            .settings
            .insert("hooks".into(), Value::Object(Default::default()));
        assert!(Codex.validate(&assignment).is_err());
        assignment.harness = "claude-code".into();
        assignment.settings.clear();
        assignment.effort = "ultra".into();
        assert!(ClaudeCode.validate(&assignment).is_err());
    }
    #[test]
    fn inspection_preserves_unsupported_fields_and_withholds_malformed_source() {
        let root = std::env::temp_dir().join(format!("vivac-inspection-{}", crate::id::ulid()));
        fs::create_dir_all(root.join(".claude/agents")).unwrap();
        let path = ".claude/agents/reviewer.md";
        fs::write(root.join(path), "---\nname: reviewer\ndescription: Review\nmodel: inherit\neffort: high\nmemory: project\n---\nPrivate instructions that must not be imported.\n").unwrap();
        let candidate = ClaudeCode.inspect(&root, path).unwrap();
        assert_eq!(candidate.unsupported, ["memory"]);
        assert!(!serde_json::to_string(&candidate)
            .unwrap()
            .contains("Private instructions"));
        fs::write(
            root.join(path),
            "---\nname: [malformed\nPrivate source text\n---\n",
        )
        .unwrap();
        let candidate = ClaudeCode.inspect(&root, path).unwrap();
        assert!(candidate.problem.is_some());
        assert!(!serde_json::to_string(&candidate)
            .unwrap()
            .contains("Private source text"));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn paths_cannot_escape_or_cross_links() {
        let root = std::env::temp_dir();
        for path in [
            "../secret",
            ".codex/agents/../../secret",
            ".codex\\agents\\a.toml",
            "other/a.toml",
        ] {
            assert!(safe_path(&root, path, ".codex/agents").is_err());
        }
    }
    #[test]
    fn another_adapter_uses_the_same_discovery_contract() {
        let root =
            std::env::temp_dir().join(format!("vivac-example-adapter-{}", crate::id::ulid()));
        fs::create_dir_all(root.join(Example.directory())).unwrap();
        let assignment = Assignment {
            harness: "example".into(),
            name: "reviewer".into(),
            model: "chosen-model".into(),
            effort: "high".into(),
            settings: BTreeMap::new(),
        };
        fs::write(
            root.join(".example/agents/reviewer.json"),
            Example
                .render("id", "revision", &definition(), &assignment, None)
                .unwrap(),
        )
        .unwrap();
        fs::write(root.join(".example/agents/ignored.txt"), "unrelated").unwrap();
        let candidates = Example.discover(&root).unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].harness, "example");
        assert_eq!(candidates[0].model.as_deref(), Some("chosen-model"));
        assert_eq!(candidates[0].effort.as_deref(), Some("high"));
        fs::remove_dir_all(root).unwrap();
    }

    fn with_model(model: &str, settings: &[(&str, Value)]) -> Assignment {
        Assignment {
            harness: "antigravity".into(),
            name: "reviewer".into(),
            model: model.into(),
            effort: "inherit".into(),
            settings: settings
                .iter()
                .map(|(key, value)| ((*key).into(), value.clone()))
                .collect(),
        }
    }

    fn written(assignment: &Assignment, prompt: Option<&str>) -> (std::path::PathBuf, Candidate) {
        let root = std::env::temp_dir().join(format!("vivac-antigravity-{}", crate::id::ulid()));
        fs::create_dir_all(root.join(".agents/agents")).unwrap();
        let text = Antigravity
            .render("agent-id", "revision-id", &definition(), assignment, prompt)
            .unwrap();
        let path = ".agents/agents/reviewer.md";
        fs::write(root.join(path), text).unwrap();
        let candidate = Antigravity.inspect(&root, path).unwrap();
        (root, candidate)
    }

    #[test]
    fn antigravity_writes_each_model_name_and_omits_inherit() {
        for model in ["flash_lite", "flash", "pro", "inherit"] {
            let assignment = with_model(model, &[]);
            let text = Antigravity
                .render("agent-id", "revision-id", &definition(), &assignment, None)
                .unwrap();
            assert_eq!(text.contains("model:"), model != "inherit", "{text}");
            assert!(text.contains("adapter=antigravity-agent-v1"), "{text}");
            let (root, candidate) = written(&assignment, Some("Inspect the scope.\n"));
            assert_eq!(candidate.model.as_deref(), Some(model));
            assert_eq!(candidate.effort.as_deref(), Some("inherit"));
            assert!(candidate.problem.is_none(), "{:?}", candidate.problem);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn antigravity_accepts_only_its_four_models() {
        for model in ["inherit", "flash_lite", "flash", "pro"] {
            assert!(
                Antigravity.validate(&with_model(model, &[])).is_ok(),
                "{model}"
            );
        }
        for model in ["sonnet", "gpt-5", "Flash", "flash-lite", ""] {
            assert!(
                Antigravity.validate(&with_model(model, &[])).is_err(),
                "{model}"
            );
        }
    }

    #[test]
    fn antigravity_accepts_only_the_inherit_effort() {
        let mut assignment = with_model("pro", &[]);
        assert!(Antigravity.validate(&assignment).is_ok());
        for effort in ["low", "high", "max", ""] {
            assignment.effort = effort.into();
            assert!(Antigravity.validate(&assignment).is_err(), "{effort}");
        }
    }

    #[test]
    fn antigravity_refuses_settings_of_the_wrong_type_or_name() {
        let list = Value::from(vec!["read_file", "run_command"]);
        for (key, value) in [
            ("tools", list.clone()),
            ("subagent", Value::Bool(true)),
            ("mainAgent", Value::Bool(false)),
            ("excludeDefaultComponents", Value::Bool(true)),
            ("enable_mcp_tools", Value::Bool(false)),
        ] {
            assert!(
                Antigravity
                    .validate(&with_model("pro", &[(key, value)]))
                    .is_ok(),
                "{key}"
            );
        }
        for (key, value) in [
            ("tools", Value::String("read_file".into())),
            ("tools", Value::from(vec![""])),
            ("tools", Value::from(vec![1])),
            ("subagent", Value::String("true".into())),
            ("enable_mcp_tools", Value::from(1)),
            ("skills", list.clone()),
            ("hooks", Value::String("hooks.json".into())),
            ("unknown", Value::Bool(true)),
        ] {
            assert!(
                Antigravity
                    .validate(&with_model("pro", &[(key, value)]))
                    .is_err(),
                "{key}"
            );
        }
    }

    #[test]
    fn antigravity_round_trip_keeps_the_type_of_every_setting() {
        let settings = [
            ("tools", Value::from(vec!["read_file", "invoke_subagent"])),
            ("subagent", Value::Bool(false)),
            ("enable_mcp_tools", Value::Bool(true)),
        ];
        let assignment = with_model("flash", &settings);
        let (root, candidate) = written(&assignment, Some("Inspect the scope.\n"));
        assert!(candidate.problem.is_none(), "{:?}", candidate.problem);
        assert!(candidate.unsupported.is_empty());
        assert_eq!(candidate.settings, assignment.settings);
        let path = ".agents/agents/reviewer.md";
        let bytes = fs::read(root.join(path)).unwrap();
        let backup = backup_native_from_bytes("antigravity", path, &bytes).unwrap();
        assert_eq!(backup.0, candidate);
        assert_eq!(backup.1.as_deref(), Some("Inspect the scope.\n"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn antigravity_keeps_a_heading_as_part_of_the_prompt() {
        let root = std::env::temp_dir().join(format!("vivac-antigravity-{}", crate::id::ulid()));
        fs::create_dir_all(root.join(".agents/agents")).unwrap();
        let path = ".agents/agents/reviewer.md";
        fs::write(
            root.join(path),
            "---\nname: reviewer\ndescription: Review.\n---\n# Reviewer\n\nInspect.\n",
        )
        .unwrap();
        assert_eq!(
            read_prompt(&root, "antigravity", path).unwrap(),
            "# Reviewer\n\nInspect.\n"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn antigravity_reports_foreign_fields_as_unsupported() {
        let root = std::env::temp_dir().join(format!("vivac-antigravity-{}", crate::id::ulid()));
        fs::create_dir_all(root.join(".agents/agents")).unwrap();
        let path = ".agents/agents/reviewer.md";
        fs::write(
            root.join(path),
            "---\nname: reviewer\ndescription: Review.\nskills:\n  - ../skills\nvendor_note: kept\neffort: high\n---\nInspect.\n",
        )
        .unwrap();
        let candidate = Antigravity.inspect(&root, path).unwrap();
        assert_eq!(candidate.unsupported, ["effort", "skills", "vendor_note"]);
        assert_eq!(candidate.effort.as_deref(), Some("inherit"));
        fs::write(root.join(path), "---\nname: reviewer\n---\nInspect.\n").unwrap();
        let candidate = Antigravity.inspect(&root, path).unwrap();
        assert!(candidate.problem.is_some());
        fs::remove_dir_all(root).unwrap();
    }

    fn opencode_with(model: &str, settings: &[(&str, Value)]) -> Assignment {
        Assignment {
            harness: "opencode".into(),
            name: "reviewer".into(),
            model: model.into(),
            effort: "inherit".into(),
            settings: settings
                .iter()
                .map(|(key, value)| ((*key).into(), value.clone()))
                .collect(),
        }
    }

    fn opencode_root() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("vivac-opencode-{}", crate::id::ulid()));
        fs::create_dir_all(root.join(".opencode/agents")).unwrap();
        root
    }

    fn permission(effect: &str) -> Value {
        serde_json::json!([{"action": "edit", "resource": "src/**", "effect": effect}])
    }

    #[test]
    fn opencode_accepts_inherit_or_a_provider_and_model_with_one_optional_variant() {
        for model in [
            "inherit",
            "anthropic/claude-sonnet-5-5",
            "anthropic/claude-sonnet-5-5#high",
            "unknown-provider/x",
            "ollama/llama3:8b#fast",
            "openrouter/google/gemini-x#high",
        ] {
            assert!(
                Opencode.validate(&opencode_with(model, &[])).is_ok(),
                "{model}"
            );
        }
        for model in [
            "sonnet",
            "",
            "/model",
            "provider/",
            "a/b#x#y",
            "a#x/b",
            "a/b#",
            "#high",
            "a/b c",
            "a/b\t",
            "a /b",
            "a/b\n#x",
            " a/b",
        ] {
            assert!(
                Opencode.validate(&opencode_with(model, &[])).is_err(),
                "{model:?}"
            );
        }
    }

    #[test]
    fn opencode_refusal_names_the_accepted_model_form() {
        let Err(Failure::Usage(message)) = Opencode.validate(&opencode_with("sonnet", &[])) else {
            panic!("a model without a slash must be refused");
        };
        assert!(message.contains("provider/model"), "{message}");
        assert!(message.contains("#variant"), "{message}");
    }

    #[test]
    fn opencode_accepts_only_the_inherit_effort() {
        let mut assignment = opencode_with("a/b", &[]);
        assert!(Opencode.validate(&assignment).is_ok());
        for effort in ["low", "high", ""] {
            assignment.effort = effort.into();
            assert!(Opencode.validate(&assignment).is_err(), "{effort}");
        }
    }

    #[test]
    fn opencode_checks_the_type_and_value_of_every_setting() {
        for (key, value) in [
            ("mode", Value::String("primary".into())),
            ("mode", Value::String("subagent".into())),
            ("mode", Value::String("all".into())),
            ("hidden", Value::Bool(true)),
            ("steps", Value::from(3)),
            ("color", Value::String("#ff6b6b".into())),
            ("color", Value::String("#ABCDEF".into())),
            ("permissions", permission("allow")),
            ("permissions", permission("ask")),
            ("permissions", permission("deny")),
            ("permissions", Value::Array(Vec::new())),
        ] {
            assert!(
                Opencode
                    .validate(&opencode_with("a/b", &[(key, value.clone())]))
                    .is_ok(),
                "{key} {value}"
            );
        }
        for (key, value) in [
            ("mode", Value::String("worker".into())),
            ("mode", Value::String("Primary".into())),
            ("mode", Value::Bool(true)),
            ("hidden", Value::String("true".into())),
            ("hidden", Value::from(1)),
            ("steps", Value::from(0)),
            ("steps", Value::from(-2)),
            ("steps", Value::from(1.5)),
            ("steps", Value::String("3".into())),
            ("color", Value::String("red".into())),
            ("color", Value::String("ff6b6b".into())),
            ("color", Value::String("#fff".into())),
            ("color", Value::String("#ff6b6bff".into())),
            ("color", Value::String("#gggggg".into())),
            ("color", Value::Bool(true)),
            ("permissions", permission("maybe")),
            ("permissions", Value::String("allow".into())),
            ("permissions", serde_json::json!({"edit": "allow"})),
            ("permissions", serde_json::json!(["edit"])),
            (
                "permissions",
                serde_json::json!([{"action": "edit", "resource": "*"}]),
            ),
            (
                "permissions",
                serde_json::json!([{"action": "", "resource": "*", "effect": "allow"}]),
            ),
            (
                "permissions",
                serde_json::json!([{"action": "edit", "resource": "", "effect": "allow"}]),
            ),
            (
                "permissions",
                serde_json::json!([{"action": 1, "resource": "*", "effect": "allow"}]),
            ),
            (
                "permissions",
                serde_json::json!([{"action": "e", "resource": "*", "effect": "allow", "x": 1}]),
            ),
            ("temperature", Value::from(0.2)),
            ("tools", serde_json::json!({"write": false})),
            ("disabled", Value::Bool(true)),
            ("unknown", Value::Bool(true)),
        ] {
            assert!(
                Opencode
                    .validate(&opencode_with("a/b", &[(key, value.clone())]))
                    .is_err(),
                "{key} {value}"
            );
        }
    }

    #[test]
    fn opencode_renders_name_description_model_and_settings() {
        let settings = [
            ("mode", Value::String("subagent".into())),
            ("color", Value::String("#ff6b6b".into())),
        ];
        let assignment = opencode_with("anthropic/claude-sonnet-5-5#high", &settings);
        let text = Opencode
            .render(
                "agent-id",
                "revision-id",
                &definition(),
                &assignment,
                Some("Inspect the scope.\n"),
            )
            .unwrap();
        assert!(
            text.starts_with(
                "---\n# vivac agent=agent-id revision=revision-id adapter=opencode-agent-v1\n"
            ),
            "{text}"
        );
        assert!(text.contains("name: reviewer\n"), "{text}");
        assert!(text.contains("description: "), "{text}");
        assert!(
            text.contains("model: anthropic/claude-sonnet-5-5#high\n"),
            "{text}"
        );
        assert!(text.contains("mode: subagent\n"), "{text}");
        assert!(!text.contains("effort"), "{text}");
        assert!(text.ends_with("---\nInspect the scope.\n"), "{text}");
        let inherited = Opencode
            .render(
                "agent-id",
                "revision-id",
                &definition(),
                &opencode_with("inherit", &[]),
                None,
            )
            .unwrap();
        assert!(!inherited.contains("model:"), "{inherited}");
        assert!(inherited.contains("name: reviewer\n"), "{inherited}");
        assert!(
            inherited.contains(
                "<!-- vivac agent=agent-id revision=revision-id adapter=opencode-agent-v1 -->"
            ),
            "{inherited}"
        );
    }

    #[test]
    fn opencode_round_trip_keeps_the_type_of_every_setting() {
        let settings = [
            ("mode", Value::String("all".into())),
            ("hidden", Value::Bool(false)),
            ("steps", Value::from(8)),
            ("color", Value::String("#00ff7f".into())),
            ("permissions", permission("ask")),
        ];
        let assignment = opencode_with("openai/gpt-5#low", &settings);
        let root = opencode_root();
        let text = Opencode
            .render(
                "agent-id",
                "revision-id",
                &definition(),
                &assignment,
                Some("Inspect the scope.\n"),
            )
            .unwrap();
        let path = ".opencode/agents/reviewer.md";
        fs::write(root.join(path), &text).unwrap();
        let candidate = Opencode.inspect(&root, path).unwrap();
        assert!(candidate.problem.is_none(), "{:?}", candidate.problem);
        assert!(candidate.unsupported.is_empty());
        assert_eq!(candidate.settings, assignment.settings);
        assert_eq!(candidate.model.as_deref(), Some("openai/gpt-5#low"));
        let backup = backup_native_from_bytes("opencode", path, text.as_bytes()).unwrap();
        assert_eq!(backup.0, candidate);
        assert_eq!(backup.1.as_deref(), Some("Inspect the scope.\n"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opencode_names_a_file_without_a_name_by_its_stem() {
        let root = opencode_root();
        let path = ".opencode/agents/planner.md";
        let text = "---\ndescription: Plan.\n---\nPlan the change.\n";
        fs::write(root.join(path), text).unwrap();
        let candidate = Opencode.inspect(&root, path).unwrap();
        assert_eq!(candidate.name.as_deref(), Some("planner"));
        assert!(candidate.problem.is_none(), "{:?}", candidate.problem);
        let backup = backup_native_from_bytes("opencode", path, text.as_bytes()).unwrap();
        assert_eq!(backup.0, candidate);
        // The name in the header wins over the file name.
        let text = "---\nname: lead\ndescription: Plan.\n---\nPlan the change.\n";
        fs::write(root.join(path), text).unwrap();
        assert_eq!(
            Opencode.inspect(&root, path).unwrap().name.as_deref(),
            Some("lead")
        );
        // A file name that is not a plain slug is still refused.
        let bad_name = ".opencode/agents/bad name.md";
        fs::write(root.join(bad_name), "---\ndescription: Plan.\n---\nPlan.\n").unwrap();
        let candidate = Opencode.inspect(&root, bad_name).unwrap();
        assert_eq!(
            candidate.problem.as_deref(),
            Some("Missing or unsupported agent name.")
        );
        // A header name that is not a plain slug is refused too.
        fs::write(
            root.join(path),
            "---\nname: Team Lead!\ndescription: Plan.\n---\nPlan.\n",
        )
        .unwrap();
        assert_eq!(
            Opencode.inspect(&root, path).unwrap().problem.as_deref(),
            Some("Missing or unsupported agent name.")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opencode_keeps_a_heading_as_part_of_the_prompt() {
        let root = opencode_root();
        let path = ".opencode/agents/reviewer.md";
        fs::write(
            root.join(path),
            "---\nname: reviewer\ndescription: Review.\n---\n# Reviewer\n\nInspect.\n",
        )
        .unwrap();
        assert_eq!(
            read_prompt(&root, "opencode", path).unwrap(),
            "# Reviewer\n\nInspect.\n"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opencode_reports_legacy_and_foreign_keys_as_unsupported() {
        let root = opencode_root();
        let path = ".opencode/agents/reviewer.md";
        fs::write(
            root.join(path),
            "---\nname: reviewer\ndescription: Review.\ntemperature: 0.1\ntop_p: 0.5\ntools:\n  write: false\npermission:\n  edit: deny\nmaxSteps: 3\nprompt: x\ndisable: true\ndisabled: true\noptions: {}\nvariant: high\nrequest: {}\nsystem: s\nother: 1\n---\nInspect.\n",
        )
        .unwrap();
        let candidate = Opencode.inspect(&root, path).unwrap();
        assert_eq!(
            candidate.unsupported,
            [
                "disable",
                "disabled",
                "maxSteps",
                "options",
                "other",
                "permission",
                "prompt",
                "request",
                "system",
                "temperature",
                "tools",
                "top_p",
                "variant"
            ]
        );
        assert!(candidate.settings.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opencode_lists_every_file_it_loads_and_flags_what_it_cannot_keep() {
        let root = opencode_root();
        let header = "---\nname: x\ndescription: Review.\n---\nInspect.\n";
        let files = [
            (".opencode/agents/flat.md", true),
            (".opencode/agents/loud.MD", false),
            (".opencode/agents/mixed.Md", false),
            (".opencode/agents/team/a.md", false),
            (".opencode/agents/team/deep/b.MD", false),
            (".opencode/agent/old.md", false),
            (".opencode/agent/SHOUT.MD", false),
            (".opencode/agent/team/c.md", false),
        ];
        for (path, _) in files {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), header).unwrap();
        }
        for skipped in [
            ".opencode/agents/notes.txt",
            ".opencode/agents/team/notes.txt",
            ".opencode/agent/readme.markdown",
            ".opencode/other/z.md",
        ] {
            fs::create_dir_all(root.join(skipped).parent().unwrap()).unwrap();
            fs::write(root.join(skipped), header).unwrap();
        }
        let found = Opencode.discover(&root).unwrap();
        let mut seen: Vec<_> = found.iter().map(|c| c.path.clone()).collect();
        seen.sort();
        let mut expected: Vec<_> = files.iter().map(|(path, _)| (*path).to_owned()).collect();
        expected.sort();
        assert_eq!(seen, expected);
        for (path, flat) in files {
            let candidate = found.iter().find(|c| c.path == path).unwrap();
            assert_eq!(candidate.harness, "opencode");
            match (!flat, candidate.problem.as_deref()) {
                (true, Some(problem)) => {
                    assert!(
                        problem.contains("flat .opencode/agents/<name>.md"),
                        "{problem}"
                    )
                }
                (false, None) => {}
                (_, problem) => panic!("{path}: {problem:?}"),
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn opencode_refuses_links_in_every_folder_it_reads() {
        for (folder, name) in [
            (".opencode/agent", "legacy"),
            (".opencode/agents/team", "nested"),
        ] {
            let root = opencode_root();
            let outside = root.join("outside");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("x.md"), "---\ndescription: d\n---\nbody\n").unwrap();
            fs::create_dir_all(root.join(folder).parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&outside, root.join(folder)).unwrap();
            assert!(Opencode.discover(&root).is_err(), "{name}");
            fs::remove_dir_all(root).unwrap();
        }
        let root = opencode_root();
        let outside = root.join("outside.md");
        fs::write(&outside, "---\ndescription: d\n---\nbody\n").unwrap();
        std::os::unix::fs::symlink(&outside, root.join(".opencode/agents/link.MD")).unwrap();
        assert!(Opencode.discover(&root).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
