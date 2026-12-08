//! The closed list of signing domain names in `docs/TEAM-SIGNING.md`, kept
//! closed by a scan of the repository, and the refusal of every listed name by
//! the codec. This crate is never published, so it may read the repository; the
//! published codec does not.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use vivac_team_core::signing::{
    device_table, root_table, DeviceTeamMessage, OrganizationAcceptance,
};

const DIRECTORIES: [&str; 6] = ["src", "crates", "tools", "tests", "docs", ".github"];
const PREFIX: &[u8] = b"vivac.";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn strict_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
}

fn broad_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-')
}

/// The end of the match that `vivac\.<class>*\.[vV][0-9]+` makes starting at
/// `start`, where `start` is the position of `vivac.`: the class runs as
/// far as it can, then gives back until `.v` and a digit follow.
fn version_end(text: &[u8], start: usize, class: fn(u8) -> bool, minimum: usize) -> Option<usize> {
    let from = start + PREFIX.len();
    let run = text[from..].iter().take_while(|byte| class(**byte)).count();
    let versioned = |at: usize| {
        text[from + at] == b'.'
            && matches!(text.get(from + at + 1), Some(b'v' | b'V'))
            && text.get(from + at + 2).is_some_and(u8::is_ascii_digit)
    };
    let cut = (minimum..run).rev().find(|at| versioned(*at))?;
    let digits = text[from + cut + 2..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    Some(from + cut + 2 + digits)
}

fn matches_in(text: &[u8], class: fn(u8) -> bool, minimum: usize) -> Vec<String> {
    let mut found = Vec::new();
    let mut at = 0;
    while at + PREFIX.len() <= text.len() {
        if text[at..].starts_with(PREFIX) {
            if let Some(end) = version_end(text, at, class, minimum) {
                found.push(String::from_utf8_lossy(&text[at..end]).into_owned());
                at = end;
                continue;
            }
        }
        at += 1;
    }
    found
}

/// Every match of `vivac\.[a-z0-9-]+(\.[a-z0-9-]+)*\.v[0-9]+`.
fn strict_matches(text: &[u8]) -> Vec<String> {
    // The class run must also be a chain of non-empty segments separated by dots.
    matches_in(text, |byte| strict_byte(byte) || byte == b'.', 1)
        .into_iter()
        .filter(|found| is_strict(found))
        .collect()
}

/// Every match of `vivac\.[A-Za-z0-9_.-]*\.[vV][0-9]+`.
fn broad_matches(text: &[u8]) -> Vec<String> {
    matches_in(text, broad_byte, 0)
}

/// Whether the whole text matches the strict pattern.
fn is_strict(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("vivac.") else {
        return false;
    };
    let Some((name, version)) = rest.rsplit_once('.') else {
        return false;
    };
    let digits = version.strip_prefix('v');
    digits.is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        && !name.is_empty()
        && name
            .split('.')
            .all(|segment| !segment.is_empty() && segment.bytes().all(strict_byte))
}

fn section<'a>(document: &'a str, from: &str, to: &str) -> &'a str {
    let start = document.find(from).expect("section start") + from.len();
    let end = start + document[start..].find(to).expect("section end");
    &document[start..end]
}

fn contract() -> String {
    fs::read_to_string(repository().join("docs/TEAM-SIGNING.md")).unwrap()
}

fn domains_in(text: &str) -> BTreeSet<String> {
    strict_matches(text.as_bytes()).into_iter().collect()
}

fn allowed() -> BTreeSet<String> {
    let document = contract();
    domains_in(section(&document, "## Allowed messages", "## Dispatch"))
}

fn refused() -> BTreeSet<String> {
    let document = contract();
    domains_in(section(
        &document,
        "## What the team path never signs",
        "**Keeping the list closed.**",
    ))
}

/// The tracked files of the contract's set: the listed directories and the
/// files at the root. Untracked files and build output are outside by
/// construction. Anything the scan cannot trust fails instead of being
/// skipped: no git, a missing directory, a tracked symlink.
fn scanned_files() -> Vec<PathBuf> {
    let root = repository();
    for directory in DIRECTORIES {
        assert!(root.join(directory).is_dir(), "{directory} is missing");
    }
    let listing = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["ls-files", "-z", "-s"])
        .output()
        .expect("git must be available to list the tracked files");
    assert!(listing.status.success(), "git ls-files failed");
    let mut found = Vec::new();
    for entry in listing.stdout.split(|byte| *byte == 0) {
        if entry.is_empty() {
            continue;
        }
        let entry = std::str::from_utf8(entry).expect("tracked paths are text");
        let (header, path) = entry.split_once('\t').expect("a stage line has a tab");
        let in_set = match path.split_once('/') {
            Some((first, _)) => DIRECTORIES.contains(&first),
            None => true,
        };
        if !in_set {
            continue;
        }
        let mode = header.split(' ').next().unwrap();
        assert_ne!(mode, "120000", "{path} is a tracked symlink");
        found.push(root.join(path));
    }
    found
}

#[test]
fn the_allowed_tables_of_the_contract_are_the_codecs_tables() {
    let in_code: BTreeSet<String> = device_table()
        .iter()
        .chain(root_table())
        .map(|(_, domain)| {
            let (zero, name) = domain.split_last().unwrap();
            assert_eq!(*zero, 0);
            String::from_utf8(name.to_vec()).unwrap()
        })
        .collect();
    assert_eq!(allowed(), in_code);
    assert_eq!(in_code.len(), 7);
}

#[test]
fn no_domain_is_both_allowed_and_refused() {
    let listed = refused();
    let both: Vec<_> = allowed()
        .into_iter()
        .filter(|domain| listed.contains(domain))
        .collect();
    assert!(both.is_empty(), "{both:?}");
}

#[test]
fn every_versioned_domain_in_the_repository_is_allowed_or_listed() {
    let known: BTreeSet<String> = allowed().union(&refused()).cloned().collect();
    let mut offenders = Vec::new();
    let files = scanned_files();
    let contract = repository().join("docs/TEAM-SIGNING.md");
    assert!(
        files
            .iter()
            .any(|path| path.ends_with("docs/TEAM-SIGNING.md")),
        "the scan does not see the contract"
    );
    let mut seen = BTreeSet::new();
    for path in files {
        let bytes = fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        for found in strict_matches(&bytes) {
            seen.insert(found.clone());
            if !known.contains(&found) {
                offenders.push(format!("{}: {found}", path.display()));
            }
        }
        for found in broad_matches(&bytes) {
            if !is_strict(&found) {
                offenders.push(format!("{}: not canonical: {found}", path.display()));
            }
        }
    }
    assert!(offenders.is_empty(), "{offenders:#?}");
    // A scan that reads nothing finds nothing: it must see every allowed
    // domain, which the contract itself names.
    assert!(contract.is_file());
    for domain in allowed() {
        assert!(seen.contains(&domain), "the scan never saw {domain}");
    }
}

/// Sample text is assembled from pieces so this file holds no versioned name
/// of its own for the scan to find.
fn sample(pieces: &[&str]) -> String {
    pieces.concat()
}

#[test]
fn the_scan_reads_names_as_the_contract_states() {
    let name = |text: &str| strict_matches(text.as_bytes());
    let change = sample(&["vivac.team.change", ".v3"]);
    assert_eq!(
        name(&sample(&["a ", &change, " b"])),
        std::slice::from_ref(&change)
    );
    let service = sample(&["vivac.device-key", ".v1"]);
    assert_eq!(name(&sample(&["org.", &service, "`"])), [service]);
    let first = sample(&["vivac.a", ".v1"]);
    let second = sample(&["vivac.b", ".v22"]);
    assert_eq!(
        name(&sample(&[&first, ".json"])),
        std::slice::from_ref(&first)
    );
    assert_eq!(name(&sample(&[&first, " ", &second])), [first, second]);
    assert!(name(&sample(&["vivac", ".v1"])).is_empty());
    assert!(name("vivac.team.change").is_empty());
    assert!(name(&sample(&["vivac..a", ".v1"])).is_empty());
    assert!(name(&sample(&["vivac.team.change", "V3"])).is_empty());
}

#[test]
fn the_broad_pattern_flags_names_the_strict_one_lets_through() {
    let upper = ["vivac.team.", "Change", ".v3"].concat();
    let with_symbol = ["vivac.team.", "bad_name", ".v1"].concat();
    let upper_version = ["vivac.team.name.", "V2"].concat();
    for text in [upper, with_symbol, upper_version] {
        let found = broad_matches(text.as_bytes());
        assert_eq!(found, std::slice::from_ref(&text));
        assert!(!is_strict(&found[0]), "{text}");
        assert!(strict_matches(text.as_bytes()).is_empty(), "{text}");
    }
    let fine = broad_matches(b"vivac.team.change.v3");
    assert!(is_strict(&fine[0]));
}

fn identifier(seed: char) -> String {
    format!("01jx00000000000000000000{seed}{seed}")
}

fn valid_messages() -> Vec<Vec<u8>> {
    let ids = |count: usize| {
        ['a', 'b', 'c', 'd', 'e']
            .iter()
            .take(count)
            .map(|seed| identifier(*seed))
            .collect::<String>()
            .into_bytes()
    };
    let domain = |code: u8| {
        device_table()
            .iter()
            .chain(root_table())
            .find(|entry| entry.0 == code)
            .unwrap()
            .1
    };
    let digest = [9_u8; 32];
    let mut change = ids(5);
    change.extend_from_slice(&[0; 8]);
    change.extend_from_slice(&digest);
    change.push(6);
    change.extend_from_slice(&ids(1));
    change.push(1);
    let mut revocation = ids(5);
    revocation.extend_from_slice(&[0; 8]);
    revocation.extend_from_slice(&digest);
    revocation.extend_from_slice(&ids(2));
    let bodies = [
        (1, digest.to_vec()),
        (2, [ids(5), digest.to_vec()].concat()),
        (3, [ids(4), digest.to_vec()].concat()),
        (4, [ids(4), vec![9; 96]].concat()),
        (5, change),
        (6, revocation),
        (16, [ids(2), digest.to_vec()].concat()),
    ];
    bodies
        .into_iter()
        .map(|(code, body)| [domain(code), body.as_slice()].concat())
        .collect()
}

#[test]
fn the_messages_used_below_are_valid_for_their_own_domains() {
    let messages = valid_messages();
    for message in &messages[..6] {
        DeviceTeamMessage::decode(message).unwrap();
        assert!(OrganizationAcceptance::decode(message).is_err());
    }
    OrganizationAcceptance::decode(&messages[6]).unwrap();
    assert!(DeviceTeamMessage::decode(&messages[6]).is_err());
}

#[test]
fn every_listed_domain_is_refused_by_both_tables_with_any_length() {
    let listed = refused();
    assert!(listed.len() > 50, "the list holds {} domains", listed.len());
    let bodies: Vec<Vec<u8>> = valid_messages()
        .iter()
        .map(|message| {
            let zero = message.iter().position(|byte| *byte == 0).unwrap();
            message[zero + 1..].to_vec()
        })
        .collect();
    for name in &listed {
        for zero in [&[0_u8][..], &[][..]] {
            let domain = [name.as_bytes(), zero].concat();
            let mut candidates: Vec<Vec<u8>> = bodies
                .iter()
                .map(|body| [domain.as_slice(), body].concat())
                .collect();
            candidates.extend((0..=300).map(|length| [domain.clone(), vec![7; length]].concat()));
            for message in candidates {
                assert!(DeviceTeamMessage::decode(&message).is_err(), "{name}");
                assert!(OrganizationAcceptance::decode(&message).is_err(), "{name}");
            }
        }
    }
}
