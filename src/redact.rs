//! The redaction guard. Security pillar, and it holds a veto.
//!
//! This tree is a map of where a system is weak and not yet fixed. What
//! never gets in never leaks. Three things never get in: keys, personal
//! data, and file contents.
//!
//! All three are checked here: the first two by pattern, the third by
//! refusing a write that opens a fenced code block.
//!
//! **In doubt it refuses and says why. It never stores in silence.**
//! There is no `--force`: if the guard gets it wrong, reword the sentence.
//! A manual escape hatch would be the road by which the very thing this
//! exists to keep out would eventually get in.

/// What the guard found. It never carries the whole secret.
#[derive(Debug)]
pub struct Finding {
    pub rule: &'static str,
    pub field: String,
    pub sample: String,
    pub advice: &'static str,
}

/// Prefixes published by whoever issues the credential. Zero ambiguity: if
/// they show up, it is a key. The number is the minimum count of characters
/// that must follow the prefix for it to count.
const PREFIXES: &[(&str, usize)] = &[
    ("sqa_", 20),
    ("squ_", 20),
    ("sqp_", 20),
    ("ghp_", 30),
    ("gho_", 30),
    ("ghu_", 30),
    ("ghs_", 30),
    ("ghr_", 30),
    ("github_pat_", 20),
    ("glpat-", 15),
    ("sk-ant-", 20),
    ("sk-", 20),
    ("xoxb-", 15),
    ("xoxp-", 15),
    ("xoxa-", 15),
    ("xoxs-", 15),
    ("xapp-", 15),
    ("AIza", 30),
    ("ya29.", 20),
    ("npm_", 30),
    ("dop_v1_", 20),
    ("doo_v1_", 20),
    ("hf_", 30),
    ("sk_live_", 20),
    ("pk_live_", 20),
    ("rk_live_", 20),
    ("SG.", 30),
];

/// AWS access keys: fixed prefix and an exact length of 20.
const AWS: &[&str] = &["AKIA", "ASIA", "AIDA", "AROA", "AGPA", "ANPA", "ANVA"];

pub(crate) const ADVICE_KEY: &str = "Write down which credential it was and where it lives, never \
     its value. E.g.: rotate the CI token, it is in the SONAR_TOKEN secret.";
const ADVICE_PII: &str = "Refer to the role, not to the person nor to their path. \
     E.g.: the PR reviewer, the user home directory.";
const ADVICE_ENTROPY: &str = "If it is not a key, give it a name instead of pasting the \
     value. If it is one, it does not get in: store where it lives, not what it is.";
const ADVICE_HIDDEN: &str = "Invisible characters can hide text from whoever reads the tree. \
     Remove them and write it again.";
const ADVICE_BODY: &str = "Name the file and what was decided about it, never its content. \
     A path and a sentence survive the paste; the body of the file does not.";

/// Checks one field. `None` means it may be written.
pub fn check_field(field: &str, text: &str) -> Option<Finding> {
    if let Some(sample) = find_hidden(text) {
        return Some(Finding {
            rule: "invisible character",
            field: field.to_string(),
            sample,
            advice: ADVICE_HIDDEN,
        });
    }
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        return Some(Finding {
            rule: "private key in PEM format",
            field: field.to_string(),
            sample: "-----BEGIN ... PRIVATE KEY-----".into(),
            advice: ADVICE_KEY,
        });
    }
    if let Some(fence) = detect_fence(text) {
        return Some(Finding {
            rule: "fenced code block (file contents)",
            field: field.to_string(),
            sample: fence.sample(),
            advice: ADVICE_BODY,
        });
    }
    tokens(text)
        .find_map(|tok| check_token(field, tok))
        .or_else(|| check_credentials(field, text))
}

/// Whether `c` is invisible or changes how the text reads without showing:
/// control characters except tab and line breaks, format characters, and the
/// marks that change how the character before them is drawn.
fn is_hidden(c: char) -> bool {
    matches!(c as u32,
        0x0..=0x8 | 0xB | 0xC | 0xE..=0x1F | 0x7F..=0x9F
        | 0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F
        | 0x890..=0x891 | 0x8E2 | 0x180E | 0x200B..=0x200F
        | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F
        | 0xFE00..=0xFE0F | 0xFEFF | 0xFFF9..=0xFFFB
        | 0x110BD | 0x110CD | 0x13430..=0x1343F
        | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0001
        | 0xE0020..=0xE007F | 0xE0100..=0xE01EF)
}

/// A neighbour that makes a joiner or a drawing mark legitimate: it exists, it is
/// not ASCII, it is not whitespace and it is not invisible itself.
fn plain_char(c: Option<&char>) -> bool {
    c.is_some_and(|c| !c.is_ascii() && !c.is_whitespace() && !is_hidden(*c))
}

/// The first invisible character in `text`, as `U+XXXX at character N`.
/// A joiner passes between two plain non-ASCII characters (emoji, and the
/// scripts that need it), or after a drawing mark that itself follows one,
/// as in an emoji drawn in colour and then joined; a drawing mark passes
/// right after a plain non-ASCII character; anything else invisible is found. The text itself is never returned.
fn find_hidden(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    chars.iter().enumerate().find_map(|(i, &c)| {
        if !is_hidden(c) {
            return None;
        }
        let before = i.checked_sub(1).and_then(|j| chars.get(j));
        let allowed = match c as u32 {
            0x200C | 0x200D => {
                let drawn = |j: usize| {
                    matches!(chars[j] as u32, 0xFE0E | 0xFE0F)
                        && j.checked_sub(1).is_some_and(|k| plain_char(chars.get(k)))
                };
                (plain_char(before) || i.checked_sub(1).is_some_and(drawn))
                    && plain_char(chars.get(i + 1))
            }
            0xFE0E | 0xFE0F => plain_char(before),
            _ => false,
        };
        (!allowed).then(|| format!("U+{:04X} at character {}", c as u32, i + 1))
    })
}

/// Checks several fields at once. Returns the first that fails, which is all
/// that is needed: the operation is refused whole.
pub fn check_fields(fields: &[(&str, &str)]) -> Option<Finding> {
    fields.iter().find_map(|(c, t)| check_field(c, t))
}

/// Native prompt transfer checks sensitive values without putting file contents in the log.
pub(crate) fn check_prompt(text: &str) -> Option<Finding> {
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        return Some(Finding {
            rule: "private key in PEM format",
            field: "agent prompt".into(),
            sample: "-----BEGIN ... PRIVATE KEY-----".into(),
            advice: ADVICE_KEY,
        });
    }
    tokens(text)
        .find_map(|tok| check_token("agent prompt", tok))
        .or_else(|| check_credentials("agent prompt", text))
}

/// Words that name a credential when a name ends with them: `password`,
/// `REDIS_PASSWORD`, `clientSecret`, `GITHUB_TOKEN`, `contraseña`.
const CREDENTIAL_WORDS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "passphrase",
    "secret",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "contraseña",
];

/// How many words after one naming a credential a value is still read as
/// being its value: far enough for `the Redis password of the container
/// (value)`, close enough that a credential word does not lower the bar for
/// the rest of a long paragraph.
const NEAR: usize = 8;

/// What a credential name tells the guard about the text that follows it.
/// These are the checks that need the sentence and not just one token.
///
/// - **A value assigned to it**, `NAME=value` or `NAME: value`. A word
///   (`token: no`) or a reference (`$VAR`, `%VAR%`, `<...>`, `{...}`, `***`)
///   says where the secret lives and gets through; a value with a digit or a
///   sign in it does not, which catches the passwords people make up
///   (a word and a year) that no entropy measure would.
/// - **A random-looking value close after it**, from eight characters, where
///   with no such word only sixteen or more would fall.
///
/// Replayed over the 411 441 fields of twelve real trees (`d4561`), neither
/// refuses anything in their whole history. A rule that took any value with
/// a digit after a credential word refused 252 of them, nearly all names of
/// variables and flags.
fn check_credentials(field: &str, text: &str) -> Option<Finding> {
    let finding = |tok: &str| Finding {
        rule: "credential value next to its name",
        field: field.to_string(),
        sample: mask(tok),
        advice: ADVICE_KEY,
    };
    if let Some(value) = assigned_value(text) {
        return Some(finding(value));
    }
    let words: Vec<&str> = tokens(text).collect();
    words
        .iter()
        .enumerate()
        .filter(|(_, tok)| names_credential(tok))
        .find_map(|(i, _)| {
            words
                .iter()
                .skip(i + 1)
                .take(NEAR)
                .find(|tok| looks_generated(tok, 8, &NEAR_A_NAME))
        })
        .map(|tok| finding(tok))
}

pub(crate) fn names_credential(word: &str) -> bool {
    let name = word.split('=').next().unwrap_or(word).to_lowercase();
    CREDENTIAL_WORDS.iter().any(|w| name.ends_with(w))
}

/// The first value assigned to a credential name in `text`, if one is not a
/// word or a reference.
fn assigned_value(text: &str) -> Option<&str> {
    let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    text.char_indices()
        .filter(|(_, c)| *c == '=' || *c == ':')
        .find_map(|(at, sep)| {
            let before = text[..at].trim_end().trim_end_matches(['"', '\'']);
            let start = before
                .char_indices()
                .rev()
                .find(|(_, c)| !is_name(*c))
                .map_or(0, |(i, c)| i + c.len_utf8());
            let name = &before[start..];
            if name.is_empty() || !names_credential(name) {
                return None;
            }
            let after = text[at + sep.len_utf8()..]
                .trim_start()
                .trim_start_matches(['"', '\'']);
            let value = after.split(is_token_separator).next().unwrap_or("");
            secret_value(value).then_some(value)
        })
}

/// A value that is neither a word nor a reference to where the secret lives.
/// A path is a reference too. A hex string is not, here: a SHA is let through
/// elsewhere because it names a commit, and one assigned to a credential name
/// is the credential.
fn secret_value(value: &str) -> bool {
    const SIGNS: &[char] = &['!', '@', '#', '%', '^', '&', '*', '+', '=', '~', '?', '|'];
    value.chars().count() >= 6
        && !value.starts_with(['$', '%', '<', '{', '*'])
        && !value.contains(['/', '\\'])
        && value.chars().any(char::is_alphabetic)
        && value
            .chars()
            .any(|c| c.is_ascii_digit() || SIGNS.contains(&c))
}

/// An open fence, enough of it to describe without repeating it: which
/// character opened it, the info string (a language tag, usually), and how
/// many lines the block runs -- to the matching close if there is one, to
/// the end of the text if there is not.
struct Fence {
    marker: char,
    tag: String,
    lines: usize,
}

/// The language tag is the caller's own text, so it is capped rather than
/// carried whole: enough to name the language, not enough to smuggle a line
/// of the body through the info string.
const TAG_LIMIT: usize = 16;

impl Fence {
    fn sample(&self) -> String {
        let marker: String = std::iter::repeat_n(self.marker, 3).collect();
        format!("{marker}{}, {} lines", self.tag, self.lines)
    }
}

/// The mechanical proxy for "no file contents": a line that opens with three
/// or more backticks or tildes, indented by at most three spaces -- a
/// CommonMark fenced code block. Opening is enough; the fence does not have
/// to close.
///
/// **What it does not promise.** A paste with the fence stripped out gets
/// through untouched, and so does one indented by four spaces or more --
/// CommonMark itself stops calling that a fence at four. Neither is an
/// oversight. This guard has no override (see the module doc), so a rule
/// with no way around it can only afford zero false positives, and three
/// fence characters at the very start of a line is close to that: writing
/// it is declaring a code block, not writing prose that happens to look
/// like one. A threshold on line count would not be: it is a number
/// invented today that some day rejects a legitimate note with no way to
/// write it.
fn detect_fence(text: &str) -> Option<Fence> {
    let lines: Vec<&str> = text.split('\n').collect();
    for (i, line) in lines.iter().enumerate() {
        let Some((marker, run, tag)) = open_fence(line) else {
            continue;
        };
        let end = lines
            .iter()
            .skip(i + 1)
            .position(|l| is_fence_close(l, marker, run))
            .map(|p| i + 1 + p)
            .unwrap_or(lines.len() - 1);
        return Some(Fence {
            marker,
            tag: tag.trim().chars().take(TAG_LIMIT).collect(),
            lines: end - i + 1,
        });
    }
    None
}

/// A line opens a fence when, after at most three leading spaces, it starts
/// with a run of three or more of the same fence character. Returns the
/// character, how many of it opened the fence, and whatever text follows on
/// the line -- the info string.
fn open_fence(line: &str) -> Option<(char, usize, &str)> {
    let indent = line.chars().take_while(|c| *c == ' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let marker = rest.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let run = rest.chars().take_while(|c| *c == marker).count();
    (run >= 3).then(|| (marker, run, &rest[run..]))
}

/// A line closes a fence when it matches the same shape as the opening --
/// at most three leading spaces, a run of the same character at least as
/// long -- with nothing but whitespace after it.
fn is_fence_close(line: &str, marker: char, min_run: usize) -> bool {
    let indent = line.chars().take_while(|c| *c == ' ').count();
    if indent > 3 {
        return false;
    }
    let rest = &line[indent..];
    let run = rest.chars().take_while(|c| *c == marker).count();
    run >= min_run && rest[run..].chars().all(char::is_whitespace)
}

pub(crate) fn check_token(field: &str, tok: &str) -> Option<Finding> {
    let finding = |rule, advice| {
        Some(Finding {
            rule,
            field: field.to_string(),
            sample: mask(tok),
            advice,
        })
    };

    for (p, min) in PREFIXES {
        if tok.starts_with(p) && tok.len() >= p.len() + min {
            return finding("known credential prefix", ADVICE_KEY);
        }
    }
    if tok.len() == 20
        && AWS.iter().any(|p| tok.starts_with(p))
        && tok
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return finding("AWS access key", ADVICE_KEY);
    }
    if is_jwt(tok) {
        return finding("JSON Web Token", ADVICE_KEY);
    }
    if is_email(tok) {
        return finding("email address (personal data)", ADVICE_PII);
    }
    if is_home_path(tok) {
        return finding("path to a user home directory (personal data)", ADVICE_PII);
    }
    if suspicious_entropy(tok) {
        return finding("high-entropy string with no known shape", ADVICE_ENTROPY);
    }
    if looks_generated(tok, 16, &ON_ITS_OWN) {
        return finding("random-looking string with no known shape", ADVICE_ENTROPY);
    }
    None
}

pub(crate) fn is_token_separator(c: char) -> bool {
    const SEPARATORS: &[char] = &[
        ',', ';', '"', '\'', '(', ')', '[', ']', '{', '}', '<', '>', '`',
    ];
    c.is_whitespace() || SEPARATORS.contains(&c)
}

/// Splits on whitespace and on the signs that are never part of a
/// credential. Dashes, dots, slashes and underscores are kept, because they are.
pub(crate) fn tokens(text: &str) -> impl Iterator<Item = &str> {
    const EDGES: &[char] = &['.', ':', '!', '?'];
    text.split(is_token_separator)
        .map(|t| t.trim_matches(|c: char| EDGES.contains(&c)))
        .filter(|t| !t.is_empty())
}

fn is_jwt(tok: &str) -> bool {
    if !tok.starts_with("eyJ") {
        return false;
    }
    let parts: Vec<&str> = tok.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| p.len() >= 8) && parts[1].starts_with("eyJ")
}

fn is_email(tok: &str) -> bool {
    let Some((user, domain)) = tok.split_once('@') else {
        return false;
    };
    if user.is_empty() {
        return false;
    }
    let Some((host, tld)) = domain.rsplit_once('.') else {
        return false;
    };
    !host.is_empty()
        && (2..=24).contains(&tld.len())
        && tld.bytes().all(|b| b.is_ascii_alphabetic())
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// A home path carries the name of whoever owns it, which is personal data.
/// `~` does not: it resolves on the reader's machine and identifies nobody.
fn is_home_path(tok: &str) -> bool {
    let lower = tok.to_ascii_lowercase().replace('\\', "/");
    ["/users/", "/home/"].iter().any(|p| {
        lower
            .find(p)
            .map(|i| lower[i + p.len()..].split('/').next().unwrap_or("").len() > 1)
            .unwrap_or(false)
    })
}

/// The uncertain heuristic, and for that reason the most conservative of the five.
///
/// Entropy alone does not separate a secret from a long identifier:
/// `PermissionServiceAdapter.cs:278` scores almost the same as a key of the
/// same length. Two more filters are needed, and both came out of a test in
/// this very batch demanding them:
///
/// - **credential alphabet**: credentials are written in base64 or hex, with
///   no dots and no colons. A `File.cs:278` is ruled out by shape alone,
///   without looking at entropy.
/// - **vowel ratio**: in a random string vowels sit around 16 %; in something
///   somebody wrote to be read, 35 % or more. It is the cheapest
///   discriminant that separates `MeetingV2PolicyMaskCalculator` from
///   `Xk7fQ2mZp9RtLw4sVb8N`.
pub(crate) fn suspicious_entropy(tok: &str) -> bool {
    if !(24..=512).contains(&tok.len()) || known_shape(tok) || !credential_alphabet(tok) {
        return false;
    }
    let digit = tok.bytes().any(|b| b.is_ascii_digit());
    let lower = tok.bytes().any(|b| b.is_ascii_lowercase());
    let upper = tok.bytes().any(|b| b.is_ascii_uppercase());
    digit && lower && upper && vowels(tok) < 0.26 && shannon(tok) >= 3.8
}

/// How random a string has to look to fall as a credential.
///
/// Below 24 characters entropy alone ranks a generated password and a name
/// like `Benchmark2026121RESULTS` the same. What separates them is how often
/// the kind of character changes: a generated value of base64 jumps between
/// capitals, small letters and digits on about two characters of three,
/// and a name written by somebody changes kind once per word. `runs` is the
/// share of characters that start a new run of one kind; `entropy` is the
/// share of the most a string of that length can have.
pub(crate) struct Randomness {
    runs: f64,
    vowels: f64,
    entropy: f64,
}

/// For a string with no word naming a credential before it. Six refusals in
/// the whole history of twelve real trees, all of them hardware model
/// numbers, a machine name and a document id (`d4561`).
const ON_ITS_OWN: Randomness = Randomness {
    runs: 0.5,
    vowels: 0.26,
    entropy: 0.9,
};

/// For a value close after a word naming a credential, which already says
/// what kind of thing follows.
pub(crate) const NEAR_A_NAME: Randomness = Randomness {
    runs: 0.4,
    vowels: 0.34,
    entropy: 0.85,
};

/// A generated value: capitals, small letters and digits, mixed as a random
/// source mixes them. It catches most generated passwords and keys, not all:
/// one that happens to come out with few changes of kind, or with no digit,
/// gets through, and saying otherwise would be pretending.
pub(crate) fn looks_generated(tok: &str, min: usize, bar: &Randomness) -> bool {
    let n = tok.len();
    if !(min..=512).contains(&n) || known_shape(tok) || !credential_alphabet(tok) {
        return false;
    }
    let digit = tok.bytes().any(|b| b.is_ascii_digit());
    let lower = tok.bytes().any(|b| b.is_ascii_lowercase());
    let upper = tok.bytes().any(|b| b.is_ascii_uppercase());
    let ceiling = (n.min(64) as f64).log2();
    digit
        && lower
        && upper
        && vowels(tok) < bar.vowels
        && class_runs(tok) as f64 >= bar.runs * n as f64
        && shannon(tok) >= bar.entropy * ceiling
}

/// How many runs of one kind of character `tok` has: `Ab12c` has four.
fn class_runs(tok: &str) -> usize {
    let kind = |b: u8| match b {
        b'A'..=b'Z' => 0,
        b'a'..=b'z' => 1,
        b'0'..=b'9' => 2,
        _ => 3,
    };
    let bytes = tok.as_bytes();
    1 + bytes
        .windows(2)
        .filter(|w| kind(w[0]) != kind(w[1]))
        .count()
}

fn credential_alphabet(tok: &str) -> bool {
    tok.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+' | b'=' | b'~'))
}

fn vowels(tok: &str) -> f64 {
    let n = tok.bytes().filter(|b| b.is_ascii_alphabetic()).count();
    if n == 0 {
        return 0.0;
    }
    let v = tok.bytes().filter(|b| b"aeiouAEIOU".contains(b)).count();
    v as f64 / n as f64
}

/// Long random-looking things that are not secrets and turn up constantly in
/// a real provenance tree: SHAs, UUIDs, ULIDs, paths and URLs.
fn known_shape(tok: &str) -> bool {
    let no_dashes: String = tok.chars().filter(|c| *c != '-').collect();
    if !no_dashes.is_empty() && no_dashes.bytes().all(|b| b.is_ascii_hexdigit()) {
        return true; // SHA, checksum, UUID
    }
    if tok.len() == 26
        && tok
            .bytes()
            .all(|b| b.is_ascii_digit() || (b.is_ascii_lowercase() && !b"ilou".contains(&b)))
    {
        return true; // ULID
    }
    if is_opencode_id(tok) {
        return true;
    }
    tok.contains('/') || tok.contains('\\')
}

/// An OpenCode session identifier: `ses_`, twelve hex digits taken from the
/// clock and fourteen random base-62 characters. It names a session on one
/// machine and opens nothing, like the UUIDs the other harnesses send.
fn is_opencode_id(tok: &str) -> bool {
    let Some(rest) = tok.strip_prefix("ses_").map(str::as_bytes) else {
        return false;
    };
    rest.len() == 26
        && rest[..12].iter().all(u8::is_ascii_hexdigit)
        && rest[12..].iter().all(u8::is_ascii_alphanumeric)
}

fn shannon(s: &str) -> f64 {
    let mut count = [0u32; 256];
    for b in s.as_bytes() {
        count[*b as usize] += 1;
    }
    let n = s.len() as f64;
    -count
        .iter()
        .filter(|c| **c > 0)
        .map(|c| {
            let p = f64::from(*c) / n;
            p * p.log2()
        })
        .sum::<f64>()
}

/// Shows what it is without reproducing it. It goes to the screen, which is
/// already less bad than storing it, but there is no need to show it whole.
///
/// A short value shows less of itself: a quarter of it, never more than four.
pub(crate) fn mask(tok: &str) -> String {
    let n = tok.chars().count();
    let visible: String = tok.chars().take((n / 4).min(4)).collect();
    format!("{visible}******** ({n} characters)")
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "  Refused: {}\n\n      field   {}\n      found   {}\n\n  {}",
            self.rule, self.field, self.sample, self.advice
        )
    }
}

impl Finding {
    /// `Display` above, styled for a terminal: the same words, in the
    /// same places, with `print_to_stderr`'s own colours added on top
    /// (`d795`). `Display` stays plain on purpose -- this crate's own unit
    /// tests build a `Finding` directly, with no process environment
    /// behind them to drive `style::enabled`, and keeping the styling in
    /// a function of its own is what lets them stay that way.
    pub fn styled(&self, stream: crate::style::Stream) -> String {
        use crate::style::{bold, dim, gone, path, warn};
        format!(
            "  {} {}\n\n      {}   {}\n      {}   {}\n\n  {}",
            bold(stream, &gone(stream, "Refused:")),
            bold(stream, self.rule),
            dim(stream, "field"),
            path(stream, &self.field),
            dim(stream, "found"),
            warn(stream, &self.sample),
            self.advice
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refuses(t: &str) -> bool {
        check_field("title", t).is_some()
    }

    fn hidden_sample(text: &str) -> String {
        let f = check_field("title", text).expect("refused");
        assert_eq!(f.rule, "invisible character");
        f.sample
    }

    #[test]
    fn tag_characters_are_refused() {
        assert_eq!(hidden_sample("ab\u{E0041}c"), "U+E0041 at character 3");
    }

    #[test]
    fn a_direction_switch_is_refused() {
        assert_eq!(hidden_sample("a\u{202E}b"), "U+202E at character 2");
    }

    #[test]
    fn zero_width_space_is_refused() {
        assert_eq!(hidden_sample("abc\u{200B}"), "U+200B at character 4");
    }

    #[test]
    fn byte_order_mark_is_refused() {
        assert_eq!(hidden_sample("\u{FEFF}start"), "U+FEFF at character 1");
    }

    #[test]
    fn a_hidden_dash_is_refused() {
        assert_eq!(hidden_sample("co\u{AD}op"), "U+00AD at character 3");
    }

    #[test]
    fn nul_and_escape_are_refused() {
        assert_eq!(hidden_sample("a\u{0}b"), "U+0000 at character 2");
        assert_eq!(hidden_sample("ab\u{1B}[0m"), "U+001B at character 3");
    }

    #[test]
    fn plain_text_with_accents_and_a_newline_passes() {
        assert!(!refuses("Decisión sobre la niñez\ty el año\r\nlínea dos\n"));
    }

    #[test]
    fn emoji_joiner_sequence_and_presentation_selector_pass() {
        assert!(!refuses(
            "family \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} ok"
        ));
        assert!(!refuses("love \u{2764}\u{FE0F} ok"));
        assert!(!refuses("heart on fire \u{2764}\u{FE0F}\u{200D}\u{1F525}"));
        assert!(!refuses("flag \u{1F3F3}\u{FE0F}\u{200D}\u{1F308}"));
    }

    #[test]
    fn a_half_space_in_a_script_that_needs_it_passes() {
        assert!(!refuses(
            "\u{645}\u{6CC}\u{200C}\u{62E}\u{648}\u{627}\u{647}\u{645}"
        ));
    }

    #[test]
    fn a_joiner_repeated_is_refused() {
        let f = hidden_sample("\u{1F468}\u{200D}\u{200D}\u{1F469}");
        assert_eq!(f, "U+200D at character 2");
    }

    #[test]
    fn a_joiner_at_the_edges_is_refused() {
        assert!(refuses("\u{200D}\u{1F469}"));
        assert!(refuses("\u{1F469}\u{200D}"));
    }

    #[test]
    fn a_joiner_between_ascii_letters_is_refused() {
        assert!(refuses("a\u{200D}b"));
    }

    #[test]
    fn a_presentation_selector_needs_a_non_ascii_character_before_it() {
        assert!(refuses("a\u{FE0F}"));
        assert!(refuses("a\u{FE0F}\u{200D}\u{1F525}"));
        assert!(refuses("\u{2764}\u{200D}\u{FE0F}\u{200D}\u{1F525}"));
        assert!(refuses("\u{2764}\u{FE0F}\u{FE0F}"));
        assert!(refuses("\u{2764}\u{FE00}"));
    }

    #[test]
    fn an_extra_selector_is_refused_anywhere() {
        assert!(refuses("\u{2764}\u{E0100}"));
        assert!(refuses("\u{E0100}"));
    }

    #[test]
    fn hidden_characters_are_checked_before_tokens() {
        let f = check_field("title", "ghp_16C7e42F292c6912E7710c838347Ae178B4a\u{200B}").unwrap();
        assert_eq!(f.rule, "invisible character");
    }

    #[test]
    fn known_keys() {
        assert!(refuses(
            "the token is sqa_9f3c1d7e5b2a48c6d0e1f2a3b4c5d6e7f8091a2b"
        ));
        assert!(refuses("ghp_16C7e42F292c6912E7710c838347Ae178B4a"));
        assert!(refuses(
            "usar sk-ant-api03-abcdefghijklmnopqrstuvwxyz012345"
        ));
        assert!(refuses("AKIAIOSFODNN7EXAMPLE"));
        assert!(refuses("xoxb-2444-8172-abcdefghijkl"));
        assert!(refuses("-----BEGIN RSA PRIVATE KEY-----"));
    }

    #[test]
    fn jwt() {
        assert!(refuses(
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dBjftJeZ4CVPmB92K27uhbUJU1p1r"
        ));
    }

    #[test]
    fn personal_data() {
        assert!(refuses("preguntarle a alguien@ejemplo.com"));
        assert!(refuses("it lives in C:\\Users\\somename\\projects"));
        assert!(refuses("/home/unnombre/.config/vivac"));
        assert!(refuses("/Users/unnombre/Library"));
    }

    #[test]
    fn what_has_to_get_through() {
        // Ordinary prose from a real tree.
        assert!(!refuses("Port to Rust in the public vivac/ repo"));
        assert!(!refuses(
            "csharpsquid:S1192 literals duplicados entre archivos"
        ));
        assert!(!refuses("PermissionServiceAdapter.cs:278 is out of scope"));
        // Technical references that look random and are not secrets.
        assert!(!refuses("commit e90b4832f1a4c6d8b0e2f4a6c8d0e2f4a6c8d0e2"));
        assert!(!refuses("node 01j8xq2m4k7pabcdefghijklmn"));
        assert!(!refuses("id 550e8400-e29b-41d4-a716-446655440000"));
        assert!(!refuses("session ses_0a1b2c3d4e5fQx7Rk2Wm9TzP4v"));
        // The same length with a multibyte character is not one, and must not panic.
        assert!(!is_opencode_id("ses_0a1b2c3d4eñQx7Rk2Wm9TzP4v"));
        assert!(!refuses(
            "ver https://github.com/rust-lang/rust/issues/12345"
        ));
        // The tilde identifies nobody: it resolves on the reading machine.
        assert!(!refuses("the hook lives in ~/.claude/settings.json"));
        // Long camelCase names, the likeliest source of a false positive.
        assert!(!refuses("MeetingPolicyMaskCalculatorFactoryProvider"));
        assert!(!refuses("ApplyVisibilityPolicyPerMeetingHandler"));
        assert!(!refuses("ReunionV2PolicyMaskCalculatorFactory"));
    }

    #[test]
    fn the_entropy_heuristic_still_hunts() {
        // No known prefix: only the shape is left. These have to fall.
        assert!(refuses("Xk7fQ2mZp9RtLw4sVb8NcJ3hGd6y"));
        assert!(refuses("p8KdReQvXnLYtSbGmZwHfJcT3x9Wq2Vz"));
    }

    #[test]
    fn a_value_assigned_to_a_credential_name_falls() {
        assert!(refuses("set REDIS_PASSWORD=Summer2024 in the env file"));
        assert!(refuses("password: hunter2!"));
        assert!(refuses("la contraseña: Primavera2026"));
        assert!(refuses("{\"clientSecret\": \"k3ys-and-more\"}"));
        assert!(refuses("call it with ?access_token=abc123def"));
    }

    #[test]
    fn what_a_credential_name_may_be_followed_by() {
        // Words, flags and references say where the secret lives, not what it is.
        assert!(!refuses("token: no"));
        assert!(!refuses("requireClientSecret: false"));
        assert!(!refuses("REDIS_PASSWORD=$REDIS_PASSWORD"));
        assert!(!refuses("API_KEY=%API_KEY% in cmd.exe"));
        assert!(!refuses("password: <the one in the vault>"));
        assert!(!refuses("password=*** in the log"));
        assert!(!refuses("secret: read_only_scope"));
        assert!(!refuses("token: 1263 in the brief"));
    }

    #[test]
    fn a_random_value_near_a_credential_word_falls() {
        assert!(refuses(
            "the container uses the Redis password (Hq7Zt2Mw9Kx4)"
        ));
        assert!(refuses("usa la contraseña de Aspire (Wd8kQ2zN5xRm)"));
        assert!(refuses("GITHUB_TOKEN rotated, the new one is Tr7mK2xQ9wLz"));
    }

    #[test]
    fn what_may_sit_near_a_credential_word() {
        assert!(!refuses(
            "the password prompt reads it from TTY0 with echo off"
        ));
        assert!(!refuses("token budget: brief 1263 tokens, PR1234 merged"));
        assert!(!refuses("store the secret in VaultSecretV2Store"));
        assert!(!refuses("password rotated in t4540 and d4561"));
    }

    #[test]
    fn a_random_string_from_sixteen_characters_falls() {
        // A generated password with no word naming it, in a 22-character
        // base64url shape: the case that got through before.
        assert!(refuses("Redis (Kq7Zt2Mw9Kx4Bv8NcJ3hGd) updated"));
        assert!(refuses("Xk7fQ2mZp9RtLw4s"));
    }

    #[test]
    fn short_identifiers_still_get_through() {
        assert!(!refuses("Benchmark2026121RESULTS"));
        assert!(!refuses("AppSettingsV2Provider"));
        assert!(!refuses("NativeTRX2026a0b1"));
        assert!(!refuses("windows_x86_64_msvc"));
    }

    #[test]
    fn a_short_secret_is_masked_harder() {
        let h = check_field("title", "password: hunter2!").unwrap();
        assert!(!h.sample.contains("hunt"));
        assert!(h.sample.ends_with("(8 characters)"));
    }

    #[test]
    fn the_sample_does_not_carry_the_secret() {
        let h = check_field("title", "sqa_9f3c1d7e5b2a48c6d0e1f2a3b4c5d6e7f8091a2b").unwrap();
        assert!(!h.sample.contains("9f3c1d7e"));
        assert!(h.sample.starts_with("sqa_"));
    }

    #[test]
    fn it_returns_the_first_field_that_fails() {
        let h = check_fields(&[
            ("title", "all fine"),
            ("why", "ghp_16C7e42F292c6912E7710c838347Ae178B4a"),
        ]);
        assert_eq!(h.unwrap().field, "why");
    }

    #[test]
    fn fenced_code_is_refused() {
        assert!(refuses("```rust\nfn parse() -> bool {\n    true\n}\n```"));
        assert!(refuses("~~~\nsome code\n~~~"));
        // CommonMark still counts a fence indented by up to three spaces.
        assert!(refuses("   ```\ncode\n```"));
    }

    #[test]
    fn code_that_is_not_fenced_gets_through() {
        // A single backtick is inline code, not a fence, and the project's
        // own prose is full of it.
        assert!(!refuses("run `cargo test` before pushing"));
        // Three backticks not at the start of a line are not a fence either.
        assert!(!refuses("it prints ```like this``` inline, not fenced"));
    }

    #[test]
    fn the_fence_sample_does_not_carry_the_body() {
        let h = check_field(
            "note",
            "```rust\nfn super_secret_function_name() -> u8 { 42 }\n```",
        )
        .unwrap();
        assert!(!h.sample.contains("super"));
        assert!(!h.sample.contains("secret"));
        assert!(!h.sample.contains("function"));
        assert_eq!(h.sample, "```rust, 3 lines");
    }

    #[test]
    fn the_fence_is_found_past_the_first_line() {
        let h = check_field("note", "Some prose here.\n```\ncode line\n```");
        assert!(h.is_some());
    }
}
