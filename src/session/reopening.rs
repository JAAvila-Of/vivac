//! Handing Antigravity's opening over again when a conversation goes on.
//!
//! Antigravity has no event for a resume or a compact, and what its hooks
//! inject stays in the conversation only until one of the two happens. Two
//! things tell them apart from an ordinary turn, and both are read at the
//! first model call of a turn:
//!
//! - a resume runs the conversation in another `agy` process (`d4204`), see
//!   [`super::process`];
//! - a compact leaves a line with the type `CHECKPOINT` in the transcript
//!   (`d4203`).
//!
//! What is kept between turns is one small file per conversation outside the
//! tree, with the same mechanism as the opening's marks: the name comes from a
//! hash and the identifier never reaches it. It holds the process identity and
//! how far into the transcript the last turn read.
//!
//! **The transcript's path and its content are never kept and never printed.**
//! The path carries the home folder and the content is the conversation. Only
//! the `type` of each new line is deserialized, and only whether one of them
//! says `CHECKPOINT` leaves this module, together with an offset.

use std::io::{BufRead, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::process::{self, Identity};
use super::{build_opening, opening, opening_mark, Opened};
use crate::args::Args;

const MARK_KIND: &str = "redelivery";

/// The conversation a payload belongs to and where its transcript is, for a
/// conversation of its own. A subagent's payload names another conversation
/// as its root and gets nothing here.
struct Turn {
    session: String,
    transcript: Option<String>,
}

impl Turn {
    fn read() -> Option<Turn> {
        let input: serde_json::Value =
            serde_json::from_str(super::hook_stdin()).unwrap_or(serde_json::Value::Null);
        let field = |key: &str| input.get(key).and_then(serde_json::Value::as_str);
        let session = field("conversationId").filter(|id| !id.is_empty())?;
        if field("rootConversationId").is_some_and(|root| root != session) {
            return None;
        }
        Some(Turn {
            session: session.to_string(),
            transcript: field("transcriptPath").map(str::to_string),
        })
    }

    fn path(&self) -> PathBuf {
        opening_mark(MARK_KIND, &self.session)
    }
}

/// What the last turn left: the identity of the process it ran under, `None`
/// when it could not be read, and how many bytes of the transcript it had
/// seen.
#[derive(Debug, PartialEq)]
struct State {
    identity: Option<Identity>,
    offset: u64,
}

impl State {
    /// `v1 <pid> <created> <offset>`. A file that is missing or unreadable
    /// is no state at all. Pid `0` is how a process nobody could
    /// identify is written.
    fn parse(text: &str) -> Option<State> {
        let mut words = text.split_whitespace();
        if words.next() != Some("v1") {
            return None;
        }
        let mut number = || words.next()?.parse::<u64>().ok();
        let (pid, started, offset) = (number()?, number()?, number()?);
        let identity = match u32::try_from(pid).ok()? {
            0 => None,
            pid => Some(Identity { pid, started }),
        };
        Some(State { identity, offset })
    }

    fn read(path: &Path) -> Option<State> {
        State::parse(&std::fs::read_to_string(path).ok()?)
    }

    fn text(&self) -> String {
        let (pid, started) = self.identity.map_or((0, 0), |i| (i.pid, i.started));
        format!("v1 {pid} {started} {}", self.offset)
    }

    /// Best effort: a state that is not written costs one more opening
    /// handed over, never the turn.
    fn write(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        std::fs::write(path, self.text()).ok();
    }
}

/// The transcript, when `path` is an absolute path to a regular file. The
/// file is looked at before it is opened, so a pipe never makes the hook wait.
fn open_transcript(path: &str) -> Option<std::fs::File> {
    let path = Path::new(path);
    if !path.is_absolute() || !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

/// What reading the lines a transcript gained says.
#[derive(Debug, PartialEq)]
struct Reading {
    checkpoint: bool,
    offset: u64,
}

/// Only the `type` of a line is read; serde skips every other key without
/// keeping it.
#[derive(Deserialize)]
struct LineKind {
    #[serde(rename = "type")]
    kind: String,
}

fn says_checkpoint(line: &[u8]) -> bool {
    serde_json::from_slice::<LineKind>(line).is_ok_and(|line| line.kind == "CHECKPOINT")
}

/// Reads the complete lines of `source` from `offset`, from the start when it
/// has shrunk below it. A line that is not JSON is skipped, and a last line
/// still being written is left for the next turn.
fn read_lines(mut source: impl BufRead + Seek, size: u64, offset: u64) -> std::io::Result<Reading> {
    let start = if size < offset { 0 } else { offset };
    source.seek(SeekFrom::Start(start))?;
    let (mut end, mut checkpoint) = (start, false);
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = match source.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        if line.last() != Some(&b'\n') {
            break;
        }
        end += read as u64;
        checkpoint |= says_checkpoint(&line);
    }
    Ok(Reading {
        checkpoint,
        offset: end,
    })
}

/// What the transcript gained since `offset`, `None` when it cannot be read.
fn read_transcript(path: Option<&str>, offset: u64) -> Option<Reading> {
    let file = open_transcript(path?)?;
    let size = file.metadata().ok()?.len();
    read_lines(std::io::BufReader::new(file), size, offset).ok()
}

/// What the first model call of a turn hands over besides what it always
/// does: the opening again, after a resume or a compact since the last
/// turn, and nothing otherwise. Leaves the state of the conversation for
/// the next turn either way. Never fails: whatever cannot be read says
/// nothing happened.
pub(super) fn opening_for_turn(cwd: &Path, a: &Args) -> Option<String> {
    let turn = Turn::read()?;
    let located = crate::store::locate(cwd).ok()??;
    let path = turn.path();
    let previous = State::read(&path);
    let seen = previous.as_ref().map_or(0, |state| state.offset);
    let reading = read_transcript(turn.transcript.as_deref(), seen);
    let identity = process::harness_identity();
    let before = previous.as_ref().and_then(|state| state.identity);
    let source = if reading.as_ref().is_some_and(|r| r.checkpoint) {
        Some("compact")
    } else if identity.is_some() && identity != before {
        Some("resume")
    } else {
        None
    };
    let text = source.map(|source| {
        let attempt = crate::store::Store::open(located.root.clone())
            .and_then(|store| {
                crate::ops::Ctx::load_for_opening(store, crate::ops::Whose::Resolved(&located))
            })
            .and_then(|mut ctx| {
                let project = crate::render::project_name(&ctx.store.root);
                build_opening(
                    &mut ctx,
                    a,
                    &project,
                    (source, Some(turn.session.clone())),
                    Some(&turn.session),
                    false,
                )
            });
        match attempt {
            Ok(Opened::Ready(text)) => text,
            Ok(Opened::TooLarge) => opening::ANTIGRAVITY_TOO_LARGE.to_string(),
            Err(_) => opening::ANTIGRAVITY_PREPARATION_FAILED.to_string(),
        }
    });
    State {
        identity: identity.or(before),
        offset: reading.map_or(seen, |r| r.offset),
    }
    .write(&path);
    text
}

/// What a conversation's first hook leaves, so the next turn can tell
/// whether anything happened since: this process's identity and the size the
/// transcript has now, `0` when it cannot be read.
pub(super) fn keep_start() {
    let Some(turn) = Turn::read() else {
        return;
    };
    let offset = turn
        .transcript
        .as_deref()
        .and_then(open_transcript)
        .and_then(|file| file.metadata().ok())
        .map_or(0, |metadata| metadata.len());
    State {
        identity: process::harness_identity(),
        offset,
    }
    .write(&turn.path());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str, size: u64, offset: u64) -> Reading {
        read_lines(std::io::Cursor::new(text.as_bytes()), size, offset).unwrap()
    }

    #[test]
    fn the_state_survives_a_round_trip_and_zero_means_no_identity() {
        let known = State {
            identity: Some(Identity {
                pid: 4242,
                started: 987_654,
            }),
            offset: 31,
        };
        assert_eq!(known.text(), "v1 4242 987654 31");
        assert_eq!(State::parse(&known.text()), Some(known));
        let unknown = State {
            identity: None,
            offset: 5,
        };
        assert_eq!(unknown.text(), "v1 0 0 5");
        assert_eq!(State::parse(&unknown.text()), Some(unknown));
    }

    #[test]
    fn an_unreadable_state_is_no_state() {
        for text in [
            "",
            "v2 1 2 3",
            "v1 1 2",
            "v1 a 2 3",
            "v1 1 2 -3",
            "4242 1 2 3",
        ] {
            assert_eq!(State::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn only_the_type_of_a_line_says_checkpoint() {
        assert!(says_checkpoint(br#"{"type":"CHECKPOINT","content":"x"}"#));
        assert!(says_checkpoint(
            b"{\"content\":{\"type\":\"USER_INPUT\"},\"type\":\"CHECKPOINT\"}\r\n"
        ));
        assert!(!says_checkpoint(
            br#"{"type":"USER_INPUT","content":"CHECKPOINT"}"#
        ));
        assert!(!says_checkpoint(br#"{"content":{"type":"CHECKPOINT"}}"#));
        assert!(!says_checkpoint(br#"{"type":7}"#));
        assert!(!says_checkpoint(b"CHECKPOINT"));
    }

    #[test]
    fn reading_stops_at_the_last_complete_line() {
        let text = "{\"type\":\"USER_INPUT\"}\n{\"type\":\"CHECKPOINT\"}\n{\"type\":\"CHE";
        let first = "{\"type\":\"USER_INPUT\"}\n".len() as u64;
        let all = lines(text, text.len() as u64, 0);
        assert_eq!(
            all,
            Reading {
                checkpoint: true,
                offset: first + 22
            }
        );
        let only_first = lines(&text[..first as usize], first, 0);
        assert_eq!(
            only_first,
            Reading {
                checkpoint: false,
                offset: first
            }
        );
    }

    #[test]
    fn a_checkpoint_before_the_offset_is_not_seen() {
        let text = "{\"type\":\"CHECKPOINT\"}\n{\"type\":\"USER_INPUT\"}\n";
        let behind = "{\"type\":\"CHECKPOINT\"}\n".len() as u64;
        let seen = lines(text, text.len() as u64, behind);
        assert_eq!(
            seen,
            Reading {
                checkpoint: false,
                offset: text.len() as u64
            }
        );
    }

    #[test]
    fn a_truncated_file_is_read_from_the_start() {
        let text = "{\"type\":\"CHECKPOINT\"}\n";
        let seen = lines(text, text.len() as u64, 10_000);
        assert_eq!(
            seen,
            Reading {
                checkpoint: true,
                offset: text.len() as u64
            }
        );
    }

    #[test]
    fn a_line_that_is_not_json_is_skipped() {
        let text = "not json at all\n{\"type\":\n[1,2]\n{\"type\":\"CHECKPOINT\"}\n";
        assert!(lines(text, text.len() as u64, 0).checkpoint);
        let none = "not json at all\n{\"type\":\"USER_INPUT\"}\n";
        assert!(!lines(none, none.len() as u64, 0).checkpoint);
    }

    #[test]
    fn a_path_that_is_not_absolute_or_not_a_file_is_not_a_transcript() {
        assert!(open_transcript("transcript.jsonl").is_none());
        assert!(open_transcript("").is_none());
        let dir = std::env::temp_dir();
        assert!(open_transcript(dir.to_str().unwrap()).is_none());
        assert!(read_transcript(None, 0).is_none());
    }
}
