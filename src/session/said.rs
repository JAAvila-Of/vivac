//! What the person typed, kept for a week so a norm can quote it (`d4595`).
//!
//! A norm has authority only when it carries `said`: a verbatim, contiguous
//! span of a message the person typed in this tree's recent sessions, as
//! vivac's own prompt hook received it. The agent cannot write to this store,
//! so it cannot forge what it quotes. The store is one file per tree, because
//! the MCP servers of Claude Code and Codex cannot tell which session a call
//! belongs to.
//!
//! **Never written to the event log and never printed.** What reaches the log
//! is only the span a norm quotes. A store that cannot be written only means
//! that nothing can be attested, so every failure here is silent.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

/// The fewest characters a quote may have once normalized: characters, not
/// words, so the rule holds in Chinese and Japanese too.
const MIN_CHARS: usize = 12;

/// How long a message stays quotable.
const KEEP_SECS: u64 = 7 * 86_400;

/// The most records and the most bytes a store keeps, newest first.
const KEEP_RECORDS: usize = 500;
const KEEP_BYTES: usize = 1024 * 1024;

const HEADER: &str = "{\"v\":1}";
const OPEN: &str = "<pasted_content id=\"";

/// Put where a pasted span was, so the typed words on its two sides can never
/// be read as one quote. It is a control character, which the redaction guard
/// refuses in anything an agent writes.
const GAP: char = '\u{0}';

#[derive(Serialize, Deserialize)]
struct Record {
    t: u64,
    text: String,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `temp/vivac/<kind>-<hash>`: the first event's id and the canonical folder,
/// the same idea as `state_key` without lane or session. `said` and the
/// fingerprints of what an agent read share the key, and differ in the name.
pub(super) fn store_path(root: &Path, kind: &str) -> PathBuf {
    let project_id = crate::store::first_event_id(root).unwrap_or_default();
    let folder = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let key = format!("{project_id}\u{0}{}", folder.to_string_lossy());
    let hash = crate::setup::fnv1a64(key.as_bytes());
    std::env::temp_dir()
        .join("vivac")
        .join(format!("{kind}-{hash:016x}"))
}

/// The message with every pasted span taken out. Claude Code delivers pasted
/// text between `<pasted_content id="xxxx">` and `</pasted_content id="xxxx">`,
/// the same four lower-case hex digits on both. A tag that is never closed
/// takes everything after it. A [`GAP`] stands where a span was.
fn cut_tags(message: &str) -> String {
    let mut out = String::new();
    let mut rest = message;
    while let Some(at) = rest.find(OPEN) {
        let after = &rest[at + OPEN.len()..];
        let id = after.get(..4);
        let tag = id.filter(|id| {
            id.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                && after.get(4..6) == Some("\">")
        });
        let Some(id) = tag else {
            out.push_str(&rest[..at + OPEN.len()]);
            rest = after;
            continue;
        };
        out.push_str(&rest[..at]);
        out.push(GAP);
        let body = &after[6..];
        let close = format!("</pasted_content id=\"{id}\">");
        match body.find(&close) {
            Some(end) => rest = &body[end + close.len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// NFKC, then Unicode lower case, then every run of whitespace as one space,
/// then trimmed.
fn normalize(text: &str) -> String {
    let folded: String = text.nfkc().collect::<String>().to_lowercase();
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The records worth keeping at `now`: nothing older than a week, at most
/// [`KEEP_RECORDS`] and [`KEEP_BYTES`], dropping the oldest first.
fn retained(mut records: Vec<Record>, now: u64) -> Vec<Record> {
    records.retain(|r| r.t.saturating_add(KEEP_SECS) > now);
    if records.len() > KEEP_RECORDS {
        records.drain(..records.len() - KEEP_RECORDS);
    }
    let size = |r: &Record| serde_json::to_string(r).map_or(0, |s| s.len() + 1);
    let mut total = HEADER.len() + 1 + records.iter().map(size).sum::<usize>();
    let mut drop_front = 0;
    while total > KEEP_BYTES && drop_front < records.len() {
        total -= size(&records[drop_front]);
        drop_front += 1;
    }
    records.drain(..drop_front);
    records
}

fn read_records(path: &Path) -> Vec<Record> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Vec::new();
    }
    lines
        .filter_map(|line| serde_json::from_str::<Record>(line).ok())
        .collect()
}

fn write_records(path: &Path, records: &[Record]) -> std::io::Result<()> {
    let mut text = String::from(HEADER);
    text.push('\n');
    for record in records {
        text.push_str(&serde_json::to_string(record)?);
        text.push('\n');
    }
    write_atomic(path, &text)
}

/// `text` as the whole of `path`: written beside it and renamed over it, so a
/// reader sees the old file or the new one. Private to the owner on Unix.
pub(super) fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(format!(
        ".{}.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("said"),
        std::process::id()
    ));
    {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(text.as_bytes())?;
    }
    std::fs::rename(&temp, path).inspect_err(|_| {
        std::fs::remove_file(&temp).ok();
    })
}

fn keep_at(path: &Path, message: &str, now: u64) {
    let text = cut_tags(message);
    if normalize(&text.replace(GAP, "")).is_empty() {
        return;
    }
    let mut records = read_records(path);
    records.push(Record { t: now, text });
    write_records(path, &retained(records, now)).ok();
}

fn appears_at(path: &Path, span: &str, now: u64) -> bool {
    if span.contains(GAP) {
        return false;
    }
    let span = normalize(span);
    if span.chars().count() < MIN_CHARS {
        return false;
    }
    read_records(path)
        .iter()
        .filter(|r| r.t.saturating_add(KEEP_SECS) > now)
        .any(|r| normalize(&r.text).contains(&span))
}

/// Keeps what the person typed, for the tree at `root`. Best effort.
pub(crate) fn keep(root: &Path, message: &str) {
    keep_at(&store_path(root, "said"), message, now_secs());
}

/// Whether `span` is, once normalized, at least twelve characters of one
/// message the person typed in this tree in the last seven days.
pub(crate) fn appears(root: &Path, span: &str) -> bool {
    appears_at(&store_path(root, "said"), span, now_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(t: u64, text: &str) -> Record {
        Record {
            t,
            text: text.to_string(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vivac-said-unit-{name}-{}-{}",
            std::process::id(),
            now_secs()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("said-test")
    }

    #[test]
    fn a_span_between_tags_is_taken_out_tags_and_all() {
        let text = cut_tags(
            "before <pasted_content id=\"ab12\">secret</pasted_content id=\"ab12\"> after",
        );
        assert_eq!(text, format!("before {GAP} after"));
        assert!(!text.contains("secret"));
    }

    #[test]
    fn an_open_or_mismatched_tag_takes_the_rest() {
        assert_eq!(
            cut_tags("typed <pasted_content id=\"ab12\">tail"),
            format!("typed {GAP}")
        );
        assert_eq!(
            cut_tags("typed <pasted_content id=\"ab12\">a</pasted_content id=\"cd34\"> more"),
            format!("typed {GAP}")
        );
    }

    #[test]
    fn text_that_only_looks_like_a_tag_stays() {
        for text in [
            "<pasted_content id=\"AB12\">x</pasted_content id=\"AB12\">",
            "<pasted_content id=\"ab1\">x",
            "<pasted_content id=\"ab12\" >x",
            "<pasted_content>x</pasted_content>",
        ] {
            assert_eq!(cut_tags(text), text, "{text}");
        }
        let two = cut_tags(
            "a <pasted_content id=\"0001\">x</pasted_content id=\"0001\"> b <pasted_content id=\"0002\">y</pasted_content id=\"0002\"> c",
        );
        assert_eq!(two, format!("a {GAP} b {GAP} c"));
    }

    #[test]
    fn normalize_folds_case_form_and_whitespace() {
        assert_eq!(normalize("  Yes,\u{a0} STORE\n\tit  "), "yes, store it");
        assert_eq!(normalize("\u{ff21}\u{ff22}"), "ab");
        assert_eq!(normalize("Cafe\u{301}"), normalize("Caf\u{e9}"));
    }

    #[test]
    fn retention_drops_the_old_and_the_surplus_and_the_oversized() {
        let now = 10 * KEEP_SECS;
        let mut records = vec![record(now - KEEP_SECS, "exactly a week old")];
        records.extend((0..600).map(|n| record(now - 1000 + n, &format!("message {n}"))));
        let kept = retained(records, now);
        assert_eq!(kept.len(), KEEP_RECORDS);
        assert_eq!(kept[0].text, "message 100");
        assert_eq!(kept.last().unwrap().text, "message 599");

        let long = "x".repeat(400_000);
        let kept = retained((0..5).map(|n| record(now - 5 + n, &long)).collect(), now);
        assert_eq!(kept.len(), 2);
        let huge = record(now, &"x".repeat(2 * KEEP_BYTES));
        assert!(retained(vec![huge], now).is_empty());
    }

    #[test]
    fn a_quote_is_one_span_of_one_message_of_the_week() {
        let path = scratch("quote");
        let now = 1_000_000;
        keep_at(&path, "Yes,   STORE it\n as a Rule please", now);
        keep_at(&path, "never send keys outside", now + 1);
        assert!(appears_at(&path, "yes, store it as a rule", now + 2));
        assert!(!appears_at(
            &path,
            "store it as a rule never send keys",
            now + 2
        ));
        assert!(!appears_at(&path, "yes, store", now + 2), "ten characters");
        assert!(!appears_at(&path, "", now + 2));
        assert!(!appears_at(
            &path,
            "never send keys outside",
            now + KEEP_SECS + 2
        ));
        assert!(!appears_at(&path, &format!("rule {GAP} please"), now + 2));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn text_between_tags_is_never_stored() {
        let path = scratch("pasted");
        keep_at(
            &path,
            "typed words here <pasted_content id=\"ab12\">pasted words here</pasted_content id=\"ab12\">",
            5,
        );
        let stored = std::fs::read_to_string(&path).unwrap();
        assert!(!stored.contains("pasted words"), "{stored}");
        assert!(appears_at(&path, "typed words here", 6));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn a_store_this_version_cannot_read_is_an_empty_one() {
        let path = scratch("foreign");
        std::fs::write(&path, "{\"v\":2}\n{\"t\":5,\"text\":\"later format\"}\n").unwrap();
        assert!(read_records(&path).is_empty());
        keep_at(&path, "a message of this version", 6);
        assert_eq!(read_records(&path).len(), 1);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn a_message_with_nothing_typed_leaves_no_record() {
        let path = scratch("nothing");
        keep_at(
            &path,
            "<pasted_content id=\"ab12\">all pasted</pasted_content id=\"ab12\">",
            5,
        );
        assert!(!path.exists());
        keep_at(&path, "   ", 5);
        assert!(!path.exists());
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }
}
