//! The norms a message brings with it (`d4415`).
//!
//! When the person's message names a node of the tree by its alias -- `t12`,
//! `c41` -- vivac knows exactly which work the session is about, and the
//! open norms of that work reach it even though the brief, written at the
//! start of the session, did not carry them. Nothing here judges relevance:
//! an alias either names a node of its type or it does not.
//!
//! **The text of the message is never kept.** [`message_aliases`] reads it
//! out of the payload, keeps the letter and the number of each alias and lets
//! the rest go; nothing downstream sees the text, and nothing is written but
//! the numbers of the norms already delivered, in [`seen_path`].

use super::{hook_lane, opening, state_key, HookInput};
use crate::args::Args;
use crate::model::{Node, Tree};
use std::collections::BTreeSet;

/// Norms delivered in one answer. The rest are counted, not listed.
const LIMIT: usize = 5;

/// The longest title a row carries for the norm and for the work it hangs
/// from, so a row stays on one line.
const TITLE_WIDTH: usize = 60;
const PARENT_WIDTH: usize = 32;

/// The text of the message, by harness: Claude Code, Codex and OpenCode send
/// it as `prompt`; Antigravity sends it as `lastUserInput`, and only the call
/// numbered `0` of a turn carries what the person wrote.
fn message_of(input: &serde_json::Value, context: Option<&str>) -> Option<String> {
    let field = if context == Some(opening::ANTIGRAVITY_CONTEXT) {
        if input
            .get("invocationNum")
            .and_then(serde_json::Value::as_u64)
            != Some(0)
        {
            return None;
        }
        "lastUserInput"
    } else {
        "prompt"
    };
    input
        .get(field)
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

/// Whether `c` ends a word for the purpose of finding an alias. Anything that
/// glues an alias to what is around it -- a letter, a digit, `_`, `/`, `\`,
/// `-`, `#`, `@` -- does not, so a path, a URL, a hash or an identifier never
/// names a node.
fn ends_word(c: char) -> bool {
    c.is_whitespace() || "()[]{}<>\"'`,;:!?*".contains(c) || (!c.is_ascii() && !c.is_alphanumeric())
}

/// The aliases a text names, as `(type letter, number)` and nothing else:
/// a whole word, a type letter and a number without leading zeros. A full
/// stop ends the word only before a space or at the end. Whether the node
/// exists is the tree's to say.
pub(super) fn aliases_in(text: &str) -> BTreeSet<(char, u64)> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = BTreeSet::new();
    let mut at = 0;
    while at < chars.len() {
        let letter = chars[at].to_ascii_lowercase();
        let starts = "gtdqcfapr".contains(letter)
            && chars[at].is_ascii()
            && (at == 0 || ends_word(chars[at - 1]));
        if !starts {
            at += 1;
            continue;
        }
        let mut end = at + 1;
        while end < chars.len() && chars[end].is_ascii_digit() {
            end += 1;
        }
        let digits: String = chars[at + 1..end].iter().collect();
        let closes = match chars.get(end) {
            None => true,
            Some('.') => chars.get(end + 1).is_none_or(|c| c.is_whitespace()),
            Some(&c) => ends_word(c),
        };
        if closes && !digits.is_empty() && !digits.starts_with('0') {
            if let Ok(num) = digits.parse::<u64>() {
                found.insert((letter, num));
            }
        }
        at = end.max(at + 1);
    }
    found
}

/// The aliases of the message this hook was handed, and only they.
fn message_aliases(a: &Args) -> BTreeSet<(char, u64)> {
    let raw = super::hook_stdin();
    if raw.is_empty() {
        return BTreeSet::new();
    }
    let Ok(input) = serde_json::from_str::<serde_json::Value>(raw) else {
        return BTreeSet::new();
    };
    message_of(&input, a.opt("context"))
        .map(|text| aliases_in(&text))
        .unwrap_or_default()
}

/// Where the numbers of the norms this session was already given live: next to
/// the prompt's own bookkeeping (`cooldown_path`), under the same key, and named
/// from a hash for the same reason.
fn seen_path(key: &str) -> std::path::PathBuf {
    let hash = crate::setup::fnv1a64(key.as_bytes());
    std::env::temp_dir()
        .join("vivac")
        .join(format!("norms-{hash:016x}"))
}

/// `v1 12 40 77`. A file this version cannot read is an empty memory.
fn read_seen(path: &std::path::Path) -> BTreeSet<u64> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return BTreeSet::new();
    };
    let mut words = text.split_whitespace();
    if words.next() != Some("v1") {
        return BTreeSet::new();
    }
    let nums: Vec<Option<u64>> = words.map(|w| w.parse().ok()).collect();
    if nums.iter().any(Option::is_none) {
        return BTreeSet::new();
    }
    nums.into_iter().flatten().collect()
}

/// Best effort: a memory that cannot be written only repeats a norm.
fn write_seen(path: &std::path::Path, seen: &BTreeSet<u64>) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    let nums: Vec<String> = seen.iter().map(u64::to_string).collect();
    std::fs::write(path, format!("v1 {}", nums.join(" "))).ok();
}

/// The numbers of the norms the brief already carries in this tree's scope,
/// so a message never repeats them.
fn brief_norms(tree: &Tree, date: &str) -> BTreeSet<u64> {
    match tree.scope() {
        crate::event::Scope::Work => {
            let w = crate::brief::work_norms(tree, date);
            w.project
                .iter()
                .chain(w.of_this_work.iter())
                .map(|n| n.num)
                .collect()
        }
        crate::event::Scope::Legacy => {
            let lineage: Vec<&Node> = match tree.stack().last() {
                Some(&num) => tree.ancestors(num),
                None => Vec::new(),
            };
            crate::brief::constraints(tree, &lineage, date)
                .iter()
                .map(|n| n.num)
                .collect()
        }
    }
}

/// One row of the answer: the norm and the work it hangs from.
pub(crate) fn norm_row(tree: &Tree, norm: &Node) -> String {
    let under = norm
        .parent
        .and_then(|p| tree.node_by_num(p))
        .map(|p| {
            format!(
                "   (under {} {})",
                p.alias(),
                crate::brief::clip(p.title(tree), PARENT_WIDTH)
            )
        })
        .unwrap_or_default();
    format!(
        "  {:<6} {}{under}",
        norm.alias(),
        crate::brief::clip(norm.title(tree), TITLE_WIDTH)
    )
}

/// What a message adds to the turn: the open norms of every branch it names,
/// less what the brief carries and what this session was already given, at
/// most [`LIMIT`] of them in number order. `None` when the message names
/// nothing, and then nothing else has been read or written.
pub(super) fn prompt_norms(
    cwd: &std::path::Path,
    a: &Args,
    session: &Option<String>,
) -> Option<String> {
    let aliases = message_aliases(a);
    if aliases.is_empty() {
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

    let path = seen_path(&state_key(&located.root, &lane, session));
    let mut left_out = brief_norms(&tree, &date);
    left_out.extend(read_seen(&path));

    let mut norms: Vec<&Node> = Vec::new();
    for (letter, num) in aliases {
        let Some(node) = tree.node_by_num(num).filter(|n| n.kind.prefix() == letter) else {
            continue;
        };
        for norm in tree.branch_norms(node.num) {
            if !left_out.contains(&norm.num) && !norms.iter().any(|n| n.num == norm.num) {
                norms.push(norm);
            }
        }
    }
    if norms.is_empty() {
        return None;
    }
    norms.sort_by_key(|n| n.num);

    let more = norms.len().saturating_sub(LIMIT);
    norms.truncate(LIMIT);
    let mut seen = read_seen(&path);
    seen.extend(norms.iter().map(|n| n.num));
    write_seen(&path, &seen);

    let mut text = String::from("vivac: norms of the work this message names:\n");
    for norm in &norms {
        text.push_str(&norm_row(&tree, norm));
        text.push('\n');
    }
    if more > 0 {
        text.push_str(&format!("  + {more} more   vivac rules\n"));
    }
    Some(text)
}

/// [`prompt_norms`] for the hook that reads its own session.
pub(super) fn for_hook(cwd: &std::path::Path, a: &Args) -> Option<String> {
    prompt_norms(cwd, a, &HookInput::read(a).session)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<String> {
        aliases_in(text)
            .into_iter()
            .map(|(l, n)| format!("{l}{n}"))
            .collect()
    }

    #[test]
    fn a_whole_word_names_an_alias() {
        assert_eq!(found("see t12, and (C41). Also q7."), ["c41", "q7", "t12"]);
        assert_eq!(found("t5:"), ["t5"]);
        assert_eq!(found("`d9`"), ["d9"]);
        assert_eq!(found("T12\nf3"), ["f3", "t12"]);
    }

    #[test]
    fn an_alias_inside_another_word_is_not_one() {
        for text in [
            "src/t12.rs",
            "#t12",
            "abc123f4",
            "a/t12",
            "t12x",
            "xt12",
            "t12_b",
            "t12-b",
            "t012",
            "t0",
            "t",
            "https://example.test/t12",
            "t12.rs",
            "x@t12",
        ] {
            assert!(found(text).is_empty(), "{text}: {:?}", found(text));
        }
    }

    #[test]
    fn a_large_number_is_not_an_alias_and_does_not_fail() {
        assert!(found("t99999999999999999999999").is_empty());
        let large = "word ".repeat(30_000) + "t3";
        assert_eq!(found(&large), ["t3"]);
    }
}
