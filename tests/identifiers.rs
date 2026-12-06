//! What a stranger reads when they open the source: the names in the code.
//!
//! `english.rs` guards the chrome the binary prints. This guards the other
//! public surface. The project's rule is that everything a third party can
//! read is written in English, and identifiers are on that list.
//!
//! It exists because the rule leaked a second time, and quietly. `d45`
//! renamed the visible surface -- flags, log fields, help, types -- and
//! stopped at the skin: twenty-seven identifiers went on reading in Spanish
//! through three published releases, and the suite stayed green for every one
//! of them.
//!
//! **The list is an allow-list, and that is the whole point.** A list of the
//! Spanish words somebody already caught goes green over the next one nobody
//! thought of. That is not a worry, it is a measurement: the output guard's
//! vocabulary is derived from every word the binary ever printed in Spanish,
//! and it recognised **ten of those twenty-seven**. `cima`, `crudo`, `hoy`
//! and `mayus` walked straight through, because a word has to have been
//! printed to be on that list and these were never printed.
//!
//! Reading the identifiers by hand does not close it either, and that is
//! measured too. A pass that listed every `let`, every `fn` and every
//! parameter found twenty-three of the twenty-seven. The four it could not
//! see were `PREFIJOS`, `CORTES`, `BORDES` and `PRESUPUESTO`: the pattern
//! doing the reading started at a lower case letter, so a constant was
//! invisible to it by construction. This guard lower cases everything before
//! it compares, which is how it found them.
//!
//! So the question is inverted. Every word of every identifier has to appear
//! in `tests/data/identifier-vocabulary.txt`, and a word gets in by being
//! written down on purpose.
//!
//! The vocabulary's own honesty rests on two checks rather than on trust.
//! `the_vocabulary_carries_no_spanish` refuses anything the output guard
//! bans, so this list cannot widen that one. And the match has to be exact in
//! both directions, so a word cannot linger with a licence after the last
//! identifier that used it is gone.

#[path = "common/literal_spans.rs"]
mod literal_spans;

use std::collections::{BTreeMap, BTreeSet};

const VOCABULARY: &str = "tests/data/identifier-vocabulary.txt";
const SPANISH: &str = "tests/data/spanish-vocabulary.txt";

/// `era`, `doe`, `yoe`, `doy` and `mp` are Howard Hinnant's own names in the
/// `civil_from_days` algorithm, which `clock.rs` implements. Renaming them
/// would make it unrecognisable against its reference, and that costs more
/// than the collision does. `era` is the only one of the five that the
/// Spanish vocabulary happens to contain.
///
/// `ser` is `serde` and `serde_json`'s own module name (`serde::ser`,
/// `serde_json::ser::PrettyFormatter`), reached from `src/setup/json.rs`:
/// not a word this crate chose, and not one it can rename.
///
/// `base` is the base name of a path or a command line's first word, in
/// `src/setup/claude_code.rs` -- ordinary English that happens to also spell
/// the Spanish word for the same idea.
///
/// `todo` was here for `std`'s own `todo!()`, reached from the placeholders
/// `t594` left behind in `tests/iquorum.rs`. The last of those got a body
/// in tranche 5, so the crate no longer reaches that macro at all and the
/// exception went with it.
///
/// `dos` names the Windows error-code family in the native binding
/// `RtlNtStatusToDosErrorNoTeb`, reached from `src/artifacts/native.rs`.
const KNOWN_ENGLISH: &[&str] = &["era", "ser", "base", "dos"];

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read_list(rel: &str) -> BTreeSet<String> {
    std::fs::read_to_string(root().join(rel))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Every Rust file the repository publishes, found by walking `src` and
/// `tests` all the way down, and the same two directories of every package
/// under `crates`. A subdirectory or a package added later needs nothing added
/// here to be seen: it was invisible once, by construction, and that is the
/// bug this walk exists to close.
fn sources() -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut pending: Vec<std::path::PathBuf> = vec![root().join("src"), root().join("tests")];
    if let Ok(packages) = std::fs::read_dir(root().join("crates")) {
        for package in packages.flatten() {
            pending.push(package.path().join("src"));
            pending.push(package.path().join("tests"));
        }
    }
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                pending.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// The source with every comment and every literal removed.
///
/// Prose and printed strings are guarded elsewhere, and they are written in
/// sentences rather than in identifiers: folding them in here would drag the
/// whole English language into the vocabulary. Char literals go too, and
/// dropping them by span rather than by re-scanning is what keeps a `'"'`
/// from opening a string that never closes and swallowing the rest of the
/// file -- the parsing that decides that lives in `literal_spans` now, not
/// here.
fn code_only(src: &str) -> String {
    let chars: Vec<char> = src.chars().collect();
    let mut drop = vec![false; chars.len()];
    for (a, e) in literal_spans::literal_spans(src) {
        drop[a..e].fill(true);
    }
    for (a, e) in literal_spans::comment_spans(src) {
        drop[a..e].fill(true);
    }
    chars
        .iter()
        .zip(drop)
        .filter(|(_, d)| !*d)
        .map(|(c, _)| *c)
        .collect()
}

/// Splits an identifier into words: on `_`, and where a lower case letter is
/// followed by an upper case one. `HashMap` gives `hash` and `map`, while
/// `json` stays whole -- splitting at every capital would shred an acronym
/// into single letters. Everything comes out in lower case, so `PREFIJOS` is
/// caught by the same line of the list that catches `prefijos`.
fn split_into(ident: &str, out: &mut BTreeSet<String>) {
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in ident.chars() {
        if c == '_' {
            if !cur.is_empty() {
                out.insert(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
            out.insert(std::mem::take(&mut cur));
        }
        prev_lower = c.is_ascii_lowercase();
        cur.push(c.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        out.insert(cur);
    }
}

/// Every word used inside an identifier anywhere the crate publishes, each
/// one against the first file that uses it.
///
/// The file is what turns a failure into a fix. A bare list of words sends
/// you grepping, and the first four this guard ever caught were spelt only in
/// capitals, so the obvious grep came back empty on all four.
///
/// Single letters and all-digit fragments are dropped: `i`, `n` and the `64`
/// of `u64` say nothing about which language anybody was writing in.
fn words_in_code() -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for path in sources() {
        let where_at = path
            .strip_prefix(root())
            .unwrap_or(&path)
            .display()
            .to_string()
            .replace('\\', "/");
        let code = code_only(&std::fs::read_to_string(&path).unwrap());
        let mut ident = String::new();
        for c in code.chars().chain(std::iter::once(' ')) {
            if c.is_ascii_alphanumeric() || c == '_' {
                ident.push(c);
                continue;
            }
            // A run that opens with a digit is a numeric literal and not an
            // identifier, because Rust does not allow one: `0u64`, `38usize`
            // and `0x1f` are not words in any language.
            if !ident.is_empty() && !ident.starts_with(|c: char| c.is_ascii_digit()) {
                let mut words = BTreeSet::new();
                split_into(&ident, &mut words);
                for w in words {
                    if w.len() > 1 && !w.chars().all(|c| c.is_ascii_digit()) {
                        out.entry(w).or_insert_with(|| where_at.clone());
                    }
                }
            }
            ident.clear();
        }
    }
    out
}

/// The vocabulary has to match the tree **exactly**, in both directions.
///
/// The missing half is the guard. The surplus half is not bookkeeping: a word
/// left in the file after the identifier that used it is gone is a name
/// already blessed, waiting for whoever reaches for it next. One arrived
/// within an hour of this file being written, swept in from a stale packaged
/// copy of 0.1.0 sitting under `target/`, and it would have sat there
/// permitting the Spanish for *budget* for good.
#[test]
fn every_identifier_reads_as_english() {
    let used = words_in_code();
    let listed = read_list(VOCABULARY);
    let missing: Vec<(&String, &String)> =
        used.iter().filter(|(w, _)| !listed.contains(*w)).collect();
    let surplus: Vec<&String> = listed.iter().filter(|w| !used.contains_key(*w)).collect();
    if missing.is_empty() && surplus.is_empty() {
        return;
    }
    let mut msg = String::from("\n  The identifier vocabulary does not match the tree.\n\n");
    if !missing.is_empty() {
        msg.push_str(&format!(
            "  {} word(s) used in the code and not in the file:\n",
            missing.len()
        ));
        for (w, file) in &missing {
            msg.push_str(&format!("      {w:<24} {file}\n"));
        }
        msg.push('\n');
    }
    if !surplus.is_empty() {
        msg.push_str(&format!(
            "  {} word(s) in the file that no identifier uses any more:\n      {}\n\n",
            surplus.len(),
            surplus
                .iter()
                .map(|w| w.as_str())
                .collect::<Vec<_>>()
                .join("\n      ")
        ));
    }
    msg.push_str(
        "  Read them before accepting them. Everything public is written in English,\n  \
         so a word that is not gets an identifier renamed rather than a line added.\n  \
         `python tools/identifier-vocabulary.py` rewrites the file from the block below.\n\n",
    );
    msg.push_str("--- BEGIN VOCABULARY ---\n");
    for w in used.keys() {
        msg.push_str(w);
        msg.push('\n');
    }
    msg.push_str("--- END VOCABULARY ---\n");
    panic!("{msg}");
}

#[test]
fn the_vocabulary_carries_no_spanish() {
    let spanish = read_list(SPANISH);
    let blessed: Vec<String> = read_list(VOCABULARY)
        .into_iter()
        .filter(|w| spanish.contains(w) && !KNOWN_ENGLISH.contains(&w.as_str()))
        .collect();
    assert!(
        blessed.is_empty(),
        "\n  The identifier vocabulary blesses {} word(s) the output guard bans:\n\n      {}\n\n  \
         A guard does not get to widen its own list. Rename the identifier -- or, if the\n  \
         word really is English in this context, say so in KNOWN_ENGLISH with the reason.\n",
        blessed.len(),
        blessed.join("\n      ")
    );
}

#[test]
fn the_vocabulary_is_sorted_and_says_nothing_twice() {
    let raw = std::fs::read_to_string(root().join(VOCABULARY)).unwrap();
    let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut tidy = lines.clone();
    tidy.sort_unstable();
    tidy.dedup();
    assert_eq!(
        lines, tidy,
        "\n  {VOCABULARY} is out of order or repeats itself. A list nobody can scan is a\n  \
         list nobody checks. `python tools/identifier-vocabulary.py` rewrites it.\n"
    );
}

/// `f197`: `src/web` renders pure functions of domain data -- model, render,
/// changes, event, project, failure -- to `String`, the same functions
/// `why --full` already calls. None of the tree-walking logic lives behind
/// the face, which is what keeps changing the face later cheap rather than a
/// rewrite.
///
/// The risk was never the HTML: it is a renderer that, some week from now,
/// resolves a fact it is missing by asking the store directly instead of
/// through the functions the render layer already calls. That is the seam
/// welding shut. This does not parse Rust -- it reuses `sources()` and
/// `code_only()` from above and looks for the realistic ways that seam gets
/// opened: `crate::store` written anywhere, and `super::store` (which also
/// catches `super::super::store`, the form a file nested under `src/web`
/// would need).
///
/// **What it does not promise.** It bans the direct path, and there is one
/// indirect path that exists on purpose: `mod.rs` holds a
/// `crate::project::Registry`, and `Project::open` reaches the store behind
/// it. Somebody has to open the log, and the router is where `f197` already
/// puts that job -- `mod.rs` and `gate.rs` are the parts it expects to
/// survive a change of face, and the three renderers are the parts it
/// expects to throw away. So a green run here says the renderers take no
/// second path to disk of their own. It does not say `src/web` never reaches
/// one.
#[test]
fn web_never_touches_the_store() {
    let web = root().join("src").join("web");
    let offenders: Vec<(String, &'static str)> = sources()
        .into_iter()
        .filter(|p| p.starts_with(&web))
        .filter_map(|p| {
            let code = code_only(&std::fs::read_to_string(&p).unwrap());
            let form = if code.contains("crate::store") {
                Some("crate::store")
            } else if code.contains("super::store") {
                Some("super::store")
            } else {
                None
            };
            form.map(|f| {
                let where_at = p
                    .strip_prefix(root())
                    .unwrap_or(&p)
                    .display()
                    .to_string()
                    .replace('\\', "/");
                (where_at, f)
            })
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "\n  {} file(s) under src/web reach into crate::store:\n\n      {}\n\n  \
         `src/web` renders pure functions of domain data to String -- the same functions\n  \
         `why --full` already calls -- and that is the seam that keeps changing the face\n  \
         cheap later. A renderer that reads the store on its own has started welding the\n  \
         presentation to the data. Resolve what is missing through the functions the render\n  \
         layer already calls instead of adding a second path to disk.\n",
        offenders.len(),
        offenders
            .iter()
            .map(|(w, f)| format!("{w} ({f})"))
            .collect::<Vec<_>>()
            .join("\n      ")
    );
}
