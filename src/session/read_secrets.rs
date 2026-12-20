//! Fingerprints of the secrets an agent read, kept for a week (`d4600`).
//!
//! When a tool is about to read a configuration file that usually holds
//! secrets, the tool hook reads the file too, pulls out the values that look
//! like secrets and keeps a fingerprint of each: its length and 32 bits of a
//! keyed hash. When a text is later written to the tree, every window
//! of the text of a length in the store is hashed, and a window whose
//! fingerprint is in the store is checked against the file it came from. A
//! window that equals one of the file's values refuses the write.
//!
//! It stops an agent that copies a value it read, as it is. It does not stop
//! a value that was changed on the way (encoded, reversed, split), a secret
//! that came from the environment, or an agent that removes the store: it is
//! one more layer, not a border.
//!
//! **Never written to the event log and never printed.** The store holds a
//! length, 32 bits and a path, and that is not enough to work out a value. A
//! store that cannot be read or written only means that nothing is checked,
//! so every failure while keeping is silent. A failure while checking is the
//! other way round: a fingerprint that matches a file that can no longer be
//! read refuses, because in doubt the guard refuses.

use super::said::{store_path, write_atomic};
use crate::redact::{
    looks_generated, mask, names_credential, suspicious_entropy, Finding, ADVICE_KEY, NEAR_A_NAME,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How long a fingerprint stays.
const KEEP_SECS: u64 = 7 * 86_400;

/// The most records and the most bytes a store keeps, newest first.
const KEEP_RECORDS: usize = 4096;
const KEEP_BYTES: usize = 512 * 1024;

/// The biggest file the hook reads.
const MAX_FILE: u64 = 256 * 1024;

/// The fewest bytes a value kept for its name may have.
const MIN_NAMED: usize = 6;

/// The most bytes of a value kept, the same cap `looks_generated` has: a longer
/// one is no password, and each length in the store costs every later write.
const MAX_VALUE: usize = 512;

/// The number the arithmetic of the hash is reduced by, `2^61 - 1`.
const PRIME: u64 = (1 << 61) - 1;

/// What a store file says it is: a file of another version reads as empty.
const VERSION: u32 = 2;

/// The bytes of a value its tag is made of: the fewest a value has.
const TAG_BYTES: usize = MIN_NAMED;

const RULE: &str = "value read from a secrets file";

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Record {
    t: u64,
    n: usize,
    h: u32,
    /// A tag of the value's first bytes, so a window is found without trying
    /// every length the store has.
    p: u16,
    src: String,
}

#[derive(Serialize, Deserialize)]
struct Header {
    v: u32,
    key: String,
}

/// What a store file holds: the key its hashes were made with and the
/// records, oldest first.
struct Store {
    key: u64,
    records: Vec<Record>,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// ---- the hash ------------------------------------------------------------

fn mul(a: u64, b: u64) -> u64 {
    let product = u128::from(a) * u128::from(b);
    let sum = (product as u64 & PRIME) + (product >> 61) as u64;
    let sum = (sum & PRIME) + (sum >> 61);
    if sum >= PRIME {
        sum - PRIME
    } else {
        sum
    }
}

fn base_of(key: u64) -> u64 {
    2 + key % (PRIME - 2)
}

/// The 16 bits of a hash that tag a value: bits 32 to 47, not the lowest bits
/// the fingerprint keeps.
fn tag_of(hash: u64) -> u16 {
    ((hash >> 32) & 0xffff) as u16
}

/// The 32 bits the store keeps of a hash.
fn low_bits(hash: u64) -> u32 {
    (hash & 0xffff_ffff) as u32
}

/// The hash of `bytes`: each byte times a power of `base`, added up and reduced by [`PRIME`].
fn hash_of(bytes: &[u8], base: u64) -> u64 {
    bytes.iter().fold(0, |hash, &b| {
        let next = mul(hash, base) + u64::from(b);
        if next >= PRIME {
            next - PRIME
        } else {
            next
        }
    })
}

/// The hash of every prefix of a text and the powers of the base, so that the
/// hash of any window of it takes one product, whatever its length.
struct Prefixes {
    prefix: Vec<u64>,
    power: Vec<u64>,
}

impl Prefixes {
    /// `bytes`, ready for windows of up to `longest` bytes.
    fn of(bytes: &[u8], base: u64, longest: usize) -> Prefixes {
        let mut prefix = Vec::with_capacity(bytes.len() + 1);
        prefix.push(0);
        let mut hash = 0;
        for &b in bytes {
            hash = mul(hash, base) + u64::from(b);
            if hash >= PRIME {
                hash -= PRIME;
            }
            prefix.push(hash);
        }
        let mut power = Vec::with_capacity(longest + 1);
        power.push(1);
        for at in 0..longest {
            power.push(mul(power[at], base));
        }
        Prefixes { prefix, power }
    }

    /// The hash of the `n` bytes from `start`.
    fn window(&self, start: usize, n: usize) -> u64 {
        let before = mul(self.prefix[start], self.power[n]);
        let end = self.prefix[start + n];
        if end >= before {
            end - before
        } else {
            end + PRIME - before
        }
    }
}

// ---- which files and which values -----------------------------------------

/// The last component of a path written with either slash.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Whether a file of this name usually holds secrets: by name alone, whatever
/// its folder and whatever the case.
fn is_sensitive(name: &str) -> bool {
    let name = name.to_lowercase();
    let ends = |tails: &[&str]| tails.iter().any(|tail| name.ends_with(tail));
    name.ends_with(".env")
        || name.starts_with(".env.")
        || (name.starts_with("appsettings") && ends(&[".json"]))
        || (name.starts_with("application") && ends(&[".properties", ".yml", ".yaml"]))
        || (name.starts_with("secrets") && ends(&[".json", ".yaml", ".yml"]))
        || name.contains("credentials")
        || ((name.starts_with("docker-compose") || name.starts_with("compose"))
            && ends(&[".yml", ".yaml"]))
}

/// A value that points at where a secret lives, or is not one: a variable, a
/// placeholder, a path or a URL, a number.
fn is_reference(value: &str) -> bool {
    value.starts_with(['$', '%', '<', '{', '*'])
        || value.contains(['/', '\\'])
        || value
            .chars()
            .all(|c| c.is_ascii_digit() || c.is_ascii_punctuation() || c.is_whitespace())
}

fn keeps(name: &str, value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value.len() > MAX_VALUE || is_reference(value) {
        return false;
    }
    (names_credential(name) && value.chars().count() >= MIN_NAMED)
        || looks_generated(value, 16, &NEAR_A_NAME)
        || suspicious_entropy(value)
}

/// `NAME`, a separator and the rest of the line, for the forms
/// `NAME=VALUE`, `export NAME=VALUE`, `- NAME=VALUE`, `NAME: VALUE`,
/// `"NAME": "VALUE"` and `NAME = VALUE`.
fn assignment(line: &str) -> Option<(&str, String)> {
    let mut line = line.trim_start();
    if let Some(rest) = line.strip_prefix("- ") {
        line = rest.trim_start();
    }
    if let Some(rest) = line.strip_prefix("export ") {
        line = rest.trim_start();
    }
    let quote = line.chars().next().filter(|c| matches!(c, '"' | '\''));
    let body = if quote.is_some() { &line[1..] } else { line };
    let end = body
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.')))
        .unwrap_or(body.len());
    let name = &body[..end];
    if name.is_empty() {
        return None;
    }
    let mut rest = &body[end..];
    // A whole entry in quotes (`- "NAME=VALUE"`) closes after the value.
    let mut closing = None;
    if let Some(q) = quote {
        match rest.strip_prefix(q) {
            Some(after) => rest = after,
            None => closing = Some(q),
        }
    }
    let rest = rest.trim_start().strip_prefix(['=', ':'])?.trim_start();
    Some((name, value_of(rest, closing)))
}

/// The value at the start of `rest`: between quotes up to the closing one, or
/// up to the end of the line without a ` #` comment and a final comma.
fn value_of(rest: &str, closing: Option<char>) -> String {
    if let Some(q) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        let inner = &rest[1..];
        let mut end = inner.len();
        let mut skip = false;
        for (at, c) in inner.char_indices() {
            if skip {
                skip = false;
            } else if c == '\\' {
                skip = true;
            } else if c == q {
                end = at;
                break;
            }
        }
        let value = &inner[..end];
        return if q == '"' {
            value.replace("\\\"", "\"")
        } else {
            value.to_string()
        };
    }
    let mut value = rest;
    if value.starts_with('#') {
        return String::new();
    }
    if let Some(at) = value.find(" #") {
        value = &value[..at];
    }
    let mut value = value.trim_end();
    value = value.strip_suffix(',').unwrap_or(value).trim_end();
    if let Some(q) = closing {
        value = value.strip_suffix(q).unwrap_or(value);
    }
    value.to_string()
}

/// The values of `text` that look like secrets, once each. Line by line and
/// by structure: it knows no language.
fn values_in(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some((name, value)) = assignment(line) else {
            continue;
        };
        if keeps(name, &value) {
            found.push(value.trim().to_string());
        }
        // A connection string: `Server=x;User=y;Password=z`.
        if value.contains(';') && value.contains('=') {
            for pair in value.split(';') {
                let Some((key, part)) = pair.split_once('=') else {
                    continue;
                };
                let part = part.trim().trim_matches(['"', '\'']);
                if keeps(key.trim(), part) {
                    found.push(part.to_string());
                }
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

// ---- the store ------------------------------------------------------------

fn read_store(path: &Path) -> Option<Store> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    let header: Header = serde_json::from_str(lines.next()?).ok()?;
    if header.v != VERSION || header.key.len() != 16 {
        return None;
    }
    let key = u64::from_str_radix(&header.key, 16).ok()?;
    let mut last: Option<(&str, String)> = None;
    let records = lines
        .filter_map(|line| {
            parse_record(line, &mut last).or_else(|| serde_json::from_str::<Record>(line).ok())
        })
        .collect();
    Some(Store { key, records })
}

/// The number at the start of `text`, and what follows it.
fn number(text: &str) -> Option<(u64, &str)> {
    let end = text.bytes().position(|b| !b.is_ascii_digit())?;
    Some((text[..end].parse().ok()?, &text[end..]))
}

/// A line as this module writes it, read without a general parser: a store of
/// 4096 records is read by every write. The records of one file are together
/// and share their path, so a path is decoded once for a run of them. Any
/// other line is left to the general parser.
fn parse_record<'a>(line: &'a str, last: &mut Option<(&'a str, String)>) -> Option<Record> {
    let (t, rest) = number(line.strip_prefix("{\"t\":")?)?;
    let (n, rest) = number(rest.strip_prefix(",\"n\":")?)?;
    let (h, rest) = number(rest.strip_prefix(",\"h\":")?)?;
    let (p, rest) = number(rest.strip_prefix(",\"p\":")?)?;
    let raw = rest.strip_prefix(",\"src\":")?.strip_suffix('}')?;
    let src = match last {
        Some((known, value)) if *known == raw => value.clone(),
        _ => {
            let value: String = serde_json::from_str(raw).ok()?;
            *last = Some((raw, value.clone()));
            value
        }
    };
    Some(Record {
        t,
        n: usize::try_from(n).ok()?,
        h: u32::try_from(h).ok()?,
        p: u16::try_from(p).ok()?,
        src,
    })
}

fn write_store(path: &Path, store: &Store) -> std::io::Result<()> {
    let header = Header {
        v: VERSION,
        key: format!("{:016x}", store.key),
    };
    let mut text = serde_json::to_string(&header)?;
    text.push('\n');
    for record in &store.records {
        text.push_str(&serde_json::to_string(record)?);
        text.push('\n');
    }
    write_atomic(path, &text)
}

/// The records worth keeping at `now`: nothing older than a week, at most
/// [`KEEP_RECORDS`] and [`KEEP_BYTES`], dropping the oldest first.
fn retained(mut records: Vec<Record>, now: u64) -> Vec<Record> {
    records.retain(|r| r.t.saturating_add(KEEP_SECS) > now);
    records.sort_by_key(|r| r.t);
    if records.len() > KEEP_RECORDS {
        records.drain(..records.len() - KEEP_RECORDS);
    }
    let size = |r: &Record| serde_json::to_string(r).map_or(0, |s| s.len() + 1);
    let mut total = 64 + records.iter().map(size).sum::<usize>();
    let mut drop_front = 0;
    while total > KEEP_BYTES && drop_front < records.len() {
        total -= size(&records[drop_front]);
        drop_front += 1;
    }
    records.drain(..drop_front);
    records
}

fn new_key() -> Option<u64> {
    let mut bytes = [0_u8; 8];
    getrandom::getrandom(&mut bytes).ok()?;
    Some(u64::from_le_bytes(bytes))
}

/// Keeps the fingerprints of `values`, which `src` held, in the store at
/// `path`. The same value of the same file only refreshes its time.
fn keep_values_at(path: &Path, files: &[(String, Vec<String>)], now: u64) {
    if files.iter().all(|(_, values)| values.is_empty()) {
        return;
    }
    let Some(mut store) = read_store(path).or_else(|| {
        Some(Store {
            key: new_key()?,
            records: Vec::new(),
        })
    }) else {
        return;
    };
    let base = base_of(store.key);
    for (src, values) in files {
        for value in values {
            let record = Record {
                t: now,
                n: value.len(),
                h: low_bits(hash_of(value.as_bytes(), base)),
                p: tag_of(hash_of(&value.as_bytes()[..TAG_BYTES], base)),
                src: src.clone(),
            };
            match store
                .records
                .iter_mut()
                .find(|r| (r.n, r.h, &r.src) == (record.n, record.h, &record.src))
            {
                Some(known) => known.t = now,
                None => store.records.push(record),
            }
        }
    }
    store.records = retained(std::mem::take(&mut store.records), now);
    write_store(path, &store).ok();
}

// ---- reading the payload --------------------------------------------------

/// The words of a shell command: split at spaces and at `| ; & < > ( ) ,`,
/// with the quotes taken off. The shell is not parsed.
fn words_of(command: &str) -> Vec<String> {
    command
        .replace(['\'', '"', '`'], "")
        .split(|c: char| c.is_whitespace() || "|;&<>(),".contains(c))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// The headers of a Codex diff that name a file.
const DIFF_HEADERS: [&str; 4] = [
    "*** Add File: ",
    "*** Update File: ",
    "*** Delete File: ",
    "*** Move to: ",
];

/// The paths a tool call names or mentions, as the harness wrote them and the
/// folder the relative ones are against.
fn named_paths(input: &Value, context: Option<&str>, fallback: &Path) -> (Vec<String>, PathBuf) {
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_string);
    let folder =
        |value: Option<String>| value.map_or_else(|| fallback.to_path_buf(), PathBuf::from);
    match context {
        Some("opencode") => {
            let session = text(input.get("directory"));
            let command_dir = text(input.get("workdir")).filter(|w| Path::new(w).is_absolute());
            let base = folder(command_dir.or(session));
            let tool = text(input.get("tool")).unwrap_or_default();
            let paths = match tool.as_str() {
                "read" | "write" | "edit" | "grep" => text(input.get("path")).into_iter().collect(),
                "shell" => words_of(&text(input.get("command")).unwrap_or_default()),
                _ => Vec::new(),
            };
            (paths, base)
        }
        Some("antigravity") => {
            let call = input.get("toolCall");
            let args = call.and_then(|c| c.get("args"));
            let base = folder(text(input.get("cwd")));
            let paths = match text(call.and_then(|c| c.get("name"))).as_deref() {
                Some("read_file") => text(args.and_then(|a| a.get("Path"))).into_iter().collect(),
                Some("run_command") => {
                    words_of(&text(args.and_then(|a| a.get("CommandLine"))).unwrap_or_default())
                }
                _ => Vec::new(),
            };
            (paths, base)
        }
        _ => {
            let fields = input.get("tool_input");
            let field = |key: &str| text(fields.and_then(|f| f.get(key)));
            let base = folder(text(input.get("cwd")));
            let paths = match text(input.get("tool_name")).as_deref() {
                Some("Read" | "Write" | "Edit" | "MultiEdit") => {
                    field("file_path").into_iter().collect()
                }
                Some("NotebookEdit") => field("notebook_path").into_iter().collect(),
                Some("Grep") => field("path").into_iter().collect(),
                Some("Bash" | "PowerShell") => words_of(&field("command").unwrap_or_default()),
                Some("apply_patch") => field("command")
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|line| {
                        DIFF_HEADERS
                            .iter()
                            .find_map(|header| line.strip_prefix(header))
                    })
                    .map(|path| path.trim().to_string())
                    .collect(),
                _ => Vec::new(),
            };
            (paths, base)
        }
    }
}

/// The files of this tool call whose name says they usually hold secrets, as
/// absolute paths. Nothing is opened here.
///
/// PowerShell takes `\` as a separator on Linux and macOS too, where it is an
/// ordinary character of a file name. There a path with one is also tried with
/// `/` in its place; whichever does not exist is dropped when it is read.
fn sensitive_paths(input: &Value, context: Option<&str>, fallback: &Path) -> Vec<PathBuf> {
    let (paths, base) = named_paths(input, context, fallback);
    paths
        .into_iter()
        .filter(|path| is_sensitive(file_name(path)))
        .flat_map(|path| {
            let slashed = (!cfg!(windows) && path.contains('\\')).then(|| path.replace('\\', "/"));
            std::iter::once(path).chain(slashed)
        })
        .map(|path| {
            let path = PathBuf::from(path);
            if path.is_absolute() {
                path
            } else {
                base.join(path)
            }
        })
        .collect()
}

/// The values of one file, or none when it is not a regular file of a size
/// the hook reads.
fn values_of_file(path: &Path) -> Option<Vec<String>> {
    let info = std::fs::metadata(path).ok()?;
    if !info.is_file() || info.len() > MAX_FILE {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    Some(values_in(&String::from_utf8_lossy(&bytes)))
}

/// What the tool hook does with a payload: when it names a file that usually
/// holds secrets, reads it and keeps the fingerprints of its values in the
/// store of the tree that holds `cwd`. Never blocks, never prints, never
/// fails; with no such file it opens nothing, not even the tree.
pub(super) fn keep_reads(cwd: &Path, context: Option<&str>, payload: &str) {
    let Ok(input) = serde_json::from_str::<Value>(payload) else {
        return;
    };
    let paths = sensitive_paths(&input, context, cwd);
    if paths.is_empty() {
        return;
    }
    let Ok(Some(located)) = crate::store::locate(cwd) else {
        return;
    };
    let files: Vec<(String, Vec<String>)> = paths
        .iter()
        .filter_map(|path| {
            let values = values_of_file(path)?;
            let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
            Some((full.to_string_lossy().into_owned(), values))
        })
        .collect();
    keep_values_at(&store_path(&located.root, "read"), &files, now_secs());
}

// ---- checking a write -----------------------------------------------------

/// The refusal for the first field that holds a value some file this tree's
/// agents read held, or `None`.
pub(crate) fn check(root: &Path, fields: &[(&str, &str)]) -> Option<Finding> {
    check_at(&store_path(root, "read"), fields, now_secs())
}

/// The records by tag. Most windows are not in it, so a bit for each tag
/// answers that without a search.
struct Index<'a> {
    seen: Vec<u64>,
    entries: Vec<(u16, &'a Record)>,
}

impl<'a> Index<'a> {
    fn of(records: impl Iterator<Item = &'a Record>) -> Index<'a> {
        let mut entries: Vec<(u16, &Record)> = records.map(|r| (r.p, r)).collect();
        entries.sort_by_key(|(tag, _)| *tag);
        let mut seen = vec![0_u64; 1024];
        for (tag, _) in &entries {
            seen[usize::from(*tag) / 64] |= 1 << (tag % 64);
        }
        Index { seen, entries }
    }

    /// The records with this tag.
    fn get(&self, tag: u16) -> &[(u16, &'a Record)] {
        if self.seen[usize::from(tag) / 64] >> (tag % 64) & 1 == 0 {
            return &[];
        }
        let from = self.entries.partition_point(|(t, _)| *t < tag);
        let to = self.entries.partition_point(|(t, _)| *t <= tag);
        &self.entries[from..to]
    }
}

/// Every window of `len` bytes the store has a fingerprint for: one pass of
/// windows of [`TAG_BYTES`], and only for the records whose tag a window has,
/// the hash of the whole value's length from there. `each` gets the start and
/// the record, and answers whether to stop.
fn hits<'a>(
    index: &Index<'a>,
    prefixes: &Prefixes,
    len: usize,
    mut each: impl FnMut(usize, &'a Record) -> bool,
) {
    if len < TAG_BYTES {
        return;
    }
    for start in 0..=len - TAG_BYTES {
        for (_, record) in index.get(tag_of(prefixes.window(start, TAG_BYTES))) {
            if start + record.n <= len
                && low_bits(prefixes.window(start, record.n)) == record.h
                && each(start, record)
            {
                return;
            }
        }
    }
}

fn check_at(path: &Path, fields: &[(&str, &str)], now: u64) -> Option<Finding> {
    let store = read_store(path)?;
    let live: Vec<&Record> = store
        .records
        .iter()
        .filter(|r| r.t.saturating_add(KEEP_SECS) > now)
        .collect();
    if live.is_empty() {
        return None;
    }
    let index = Index::of(live.iter().copied());
    let base = base_of(store.key);
    let mut files: HashMap<String, Option<Vec<String>>> = HashMap::new();
    let longest = live.iter().map(|r| r.n).max().unwrap_or(0);
    for (field, text) in fields {
        let bytes = text.as_bytes();
        let prefixes = Prefixes::of(bytes, base, longest.min(bytes.len()).max(TAG_BYTES));
        let mut refusal = None;
        hits(&index, &prefixes, bytes.len(), |start, record| {
            let window = &bytes[start..start + record.n];
            refusal = confirm(record, window, field, &mut files);
            refusal.is_some()
        });
        if refusal.is_some() {
            return refusal;
        }
    }
    None
}

/// Whether `window` really is a value of the file `record` came from, and the
/// refusal that says so. A file that cannot be read any more cannot say it
/// was a collision, so it refuses.
fn confirm(
    record: &Record,
    window: &[u8],
    field: &str,
    files: &mut HashMap<String, Option<Vec<String>>>,
) -> Option<Finding> {
    let values = files
        .entry(record.src.clone())
        .or_insert_with(|| {
            let bytes = std::fs::read(&record.src).ok()?;
            Some(values_in(&String::from_utf8_lossy(&bytes)))
        })
        .as_ref();
    let held = values.is_none_or(|values| values.iter().any(|v| v.as_bytes() == window));
    held.then(|| Finding {
        rule: RULE,
        field: field.to_string(),
        sample: format!(
            "{} (read from {})",
            mask(&String::from_utf8_lossy(window)),
            file_name(&record.src)
        ),
        advice: ADVICE_KEY,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vivac-read-unit-{name}-{}-{}",
            std::process::id(),
            now_secs()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_window_hash_agrees_with_hashing_each_window() {
        let base = base_of(0x1234_5678_9abc_def0);
        let bytes = b"abc DEF ghi 123 xyzzy abc";
        let prefixes = Prefixes::of(bytes, base, bytes.len());
        for n in [1, 3, 7, bytes.len()] {
            for start in 0..=bytes.len() - n {
                assert_eq!(
                    prefixes.window(start, n),
                    hash_of(&bytes[start..start + n], base),
                    "{start} {n}"
                );
            }
        }
    }

    #[test]
    fn a_name_alone_decides_the_class() {
        for name in [
            ".env",
            ".ENV.local",
            "prod.env",
            "appsettings.Development.json",
            "application-dev.yml",
            "application.properties",
            "secrets.json",
            "aws-credentials",
            "Credentials.xml",
            "docker-compose.override.yaml",
            "compose.yml",
        ] {
            assert!(is_sensitive(name), "{name}");
        }
        for name in [
            "config.json",
            "environment.ts",
            "app.yml",
            "readme.md",
            "id_rsa",
        ] {
            assert!(!is_sensitive(name), "{name}");
        }
    }

    #[test]
    fn values_come_out_of_every_form() {
        let text = "\
# a comment
REDIS_PASSWORD=Fake7Pass!x9
export API_TOKEN='Fake8Token#y2'
- DB_PASSWORD=Fake9Word@z3
- \"MQ_PASSWORD=Fake1Pass$w4\"
password: Fake2Pass%v5 # trailing
\"clientSecret\": \"Fake3Pass^u6\",
db.password = Fake4Pass&t7
HOST=redis-01
PORT=6379
URL=https://example.invalid/x
TOKEN=${FROM_ENV}
";
        let values = values_in(text);
        for want in [
            "Fake7Pass!x9",
            "Fake8Token#y2",
            "Fake9Word@z3",
            "Fake1Pass$w4",
            "Fake2Pass%v5",
            "Fake3Pass^u6",
            "Fake4Pass&t7",
        ] {
            assert!(values.iter().any(|v| v == want), "{want} in {values:?}");
        }
        assert_eq!(values.len(), 7, "{values:?}");
    }

    #[test]
    fn a_value_over_the_cap_is_not_kept() {
        let long = "aB3".repeat(171);
        assert_eq!(long.len(), 513);
        assert!(values_in(&format!("DB_PASSWORD={}\n", &long[..512])).len() == 1);
        assert!(values_in(&format!("DB_PASSWORD={long}\n")).is_empty());
    }

    #[test]
    fn a_connection_string_gives_its_parts_and_a_generated_value_needs_no_name() {
        let text = "{\n  // note\n  \"Db\": \"Server=db1;User=app;Password=Fake5Pass~s8;\",\n  \"blob\": \"Xk7fQ2mZp9RtLw4sVb8NcD3y\"\n}\n";
        let values = values_in(text);
        assert!(values.contains(&"Fake5Pass~s8".to_string()), "{values:?}");
        assert!(
            values.contains(&"Xk7fQ2mZp9RtLw4sVb8NcD3y".to_string()),
            "{values:?}"
        );
        assert!(!values.contains(&"db1".to_string()), "{values:?}");
    }

    #[test]
    fn a_window_that_equals_a_value_refuses_and_a_collision_passes() {
        let dir = scratch("check");
        let file = dir.join(".env");
        std::fs::write(&file, "REDIS_PASSWORD=Fake7Pass!x9\nHOST=redis-01\n").unwrap();
        let store = dir.join("read-test");
        let src = file.to_string_lossy().into_owned();
        keep_values_at(
            &store,
            &[(src.clone(), values_in("REDIS_PASSWORD=Fake7Pass!x9"))],
            100,
        );
        let found = check_at(&store, &[("note", "use Fake7Pass!x9 for it")], 101).unwrap();
        assert_eq!(found.rule, RULE);
        assert!(
            found.sample.ends_with("(read from .env)"),
            "{}",
            found.sample
        );
        assert!(!found.sample.contains("Fake7Pass!x9"));
        assert!(check_at(&store, &[("note", "nothing to see")], 101).is_none());
        // The file lost the value: what matched was a collision or is gone.
        std::fs::write(&file, "REDIS_PASSWORD=Other8Pass!x9\n").unwrap();
        assert!(check_at(&store, &[("note", "use Fake7Pass!x9 for it")], 101).is_none());
        // The file is gone: in doubt, refuse.
        std::fs::remove_file(&file).unwrap();
        assert!(check_at(&store, &[("note", "use Fake7Pass!x9 for it")], 101).is_some());
        // A week later it is forgotten.
        assert!(check_at(
            &store,
            &[("note", "use Fake7Pass!x9 for it")],
            101 + KEEP_SECS
        )
        .is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_line_reader_and_serde_agree_on_a_record() {
        let record = Record {
            t: 12,
            n: 9,
            h: 4_000_000_000,
            p: 65_535,
            src: "C:\\work\\.env \"x\"".to_string(),
        };
        let line = serde_json::to_string(&record).unwrap();
        let mut last = None;
        assert!(parse_record(&line, &mut last) == Some(record.clone()));
        assert!(parse_record(&line, &mut last) == Some(record.clone()));
        assert!(serde_json::from_str::<Record>(&line).unwrap() == record);
        for bad in [
            "{\"t\":1,\"n\":2,\"h\":3}",
            "{\"n\":2,\"t\":1,\"h\":3,\"src\":\"x\"}",
            "{\"t\":1,\"n\":2,\"h\":99999999999,\"src\":\"x\"}",
        ] {
            assert!(parse_record(bad, &mut None).is_none(), "{bad}");
        }
    }

    /// What the per-length sweep found: every window of every length of the
    /// store, hashed whole.
    fn sweep(records: &[Record], bytes: &[u8], base: u64) -> Vec<(usize, usize)> {
        let mut found = Vec::new();
        for record in records {
            for start in 0..=bytes.len().saturating_sub(record.n) {
                if start + record.n <= bytes.len()
                    && low_bits(hash_of(&bytes[start..start + record.n], base)) == record.h
                {
                    found.push((start, record.n));
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn the_tag_index_finds_what_the_sweep_by_length_finds() {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % bound
        };
        let base = base_of(0x0fed_cba9_8765_4321);
        let letters = b"abcAB12";
        for round in 0..200 {
            let values: Vec<Vec<u8>> = (0..1 + next(12))
                .map(|_| {
                    (0..6 + next(20))
                        .map(|_| letters[next(7) as usize])
                        .collect()
                })
                .collect();
            let records: Vec<Record> = values
                .iter()
                .map(|v| Record {
                    t: 1,
                    n: v.len(),
                    h: low_bits(hash_of(v, base)),
                    p: tag_of(hash_of(&v[..TAG_BYTES], base)),
                    src: "/x/.env".to_string(),
                })
                .collect();
            let mut field: Vec<u8> = (0..next(80)).map(|_| letters[next(7) as usize]).collect();
            // A value at the very start, one at the very end, and one inside.
            match round % 3 {
                0 => field.splice(0..0, values[0].iter().copied()).for_each(drop),
                1 => field.extend_from_slice(&values[values.len() - 1]),
                _ => {
                    let at = field.len() / 2;
                    field
                        .splice(at..at, values[0].iter().copied())
                        .for_each(drop);
                }
            }
            let index = Index::of(records.iter());
            let prefixes = Prefixes::of(&field, base, field.len());
            let mut seen = Vec::new();
            hits(&index, &prefixes, field.len(), |start, record| {
                seen.push((start, record.n));
                false
            });
            seen.sort();
            let want = sweep(&records, &field, base);
            assert_eq!(seen, want, "round {round}");
            assert!(
                !want.is_empty(),
                "round {round}: the planted value is not found"
            );
        }
    }

    #[test]
    fn a_store_of_an_earlier_version_reads_as_empty() {
        let dir = scratch("v1");
        let store = dir.join("read-test");
        std::fs::write(
            &store,
            "{\"v\":1,\"key\":\"0123456789abcdef\"}\n{\"t\":5,\"n\":9,\"h\":1,\"src\":\"/x\"}\n",
        )
        .unwrap();
        assert!(read_store(&store).is_none());
        keep_values_at(
            &store,
            &[("/x/.env".to_string(), vec!["Fake7Pass!x9".to_string()])],
            9,
        );
        assert_eq!(read_store(&store).unwrap().records.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_store_never_holds_the_value() {
        let dir = scratch("opaque");
        let store = dir.join("read-test");
        keep_values_at(
            &store,
            &[("/x/.env".to_string(), vec!["Fake7Pass!x9".to_string()])],
            5,
        );
        let raw = std::fs::read_to_string(&store).unwrap();
        assert!(!raw.contains("Fake7Pass"), "{raw}");
        assert!(raw.starts_with("{\"v\":2,\"key\":\""), "{raw}");
        // The same value of the same file refreshes the record.
        keep_values_at(
            &store,
            &[("/x/.env".to_string(), vec!["Fake7Pass!x9".to_string()])],
            9,
        );
        let kept = read_store(&store).unwrap();
        assert_eq!(kept.records.len(), 1);
        assert_eq!(kept.records[0].t, 9);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn retention_drops_the_old_and_the_surplus() {
        let now = 10 * KEEP_SECS;
        let record = |t: u64, n: usize| Record {
            t,
            n,
            h: 0,
            p: 0,
            src: "/x/.env".to_string(),
        };
        let mut records = vec![record(now - KEEP_SECS, 1)];
        records.extend((0..5000).map(|n| record(now - 1000 + n as u64, n)));
        let kept = retained(records, now);
        assert_eq!(kept.len(), KEEP_RECORDS);
        assert_eq!(kept.last().unwrap().n, 4999);
        assert!(kept.iter().all(|r| r.t + KEEP_SECS > now));
    }

    #[test]
    fn the_shell_is_split_not_parsed() {
        assert_eq!(
            words_of("cat ./config/.env | head;echo \"a b\" 'x.env'"),
            ["cat", "./config/.env", "head", "echo", "a", "b", "x.env"]
        );
    }

    #[test]
    fn each_harness_names_its_files_in_its_own_fields() {
        use serde_json::json;
        let work = std::env::temp_dir().join("vivac-read-unit-work");
        let dir = work.to_string_lossy().into_owned();
        let paths = |input: Value, context: Option<&str>| sensitive_paths(&input, context, &work);
        let env = work.join("config/.env");
        assert_eq!(
            paths(
                json!({"tool_name": "Bash", "cwd": dir, "tool_input": {"command": "cat config/.env"}}),
                None
            ),
            vec![env.clone()]
        );
        assert_eq!(
            paths(
                json!({"tool_name": "Grep", "cwd": dir, "tool_input": {"path": "config/.env"}}),
                None
            ),
            vec![env.clone()]
        );
        let diff = "*** Begin Patch\n*** Update File: config/.env\n*** End Patch";
        assert_eq!(
            paths(
                json!({"tool_name": "apply_patch", "cwd": dir, "tool_input": {"command": diff}}),
                None
            ),
            vec![env.clone()]
        );
        assert_eq!(
            paths(
                json!({"tool": "shell", "directory": dir, "workdir": "rel", "command": "cat config/.env"}),
                Some("opencode")
            ),
            vec![env.clone()]
        );
        let absolute = env.to_string_lossy().into_owned();
        assert_eq!(
            paths(
                json!({"cwd": dir, "toolCall": {"name": "read_file", "args": {"Path": absolute}}}),
                Some("antigravity")
            ),
            vec![env]
        );
        assert!(paths(
            json!({"tool_name": "Bash", "tool_input": {"command": "ls src"}}),
            None
        )
        .is_empty());
    }
}
