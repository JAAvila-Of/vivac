//! The store: one directory, several files.
//!
//! ```text
//! .vivac/
//!   events    append-only log, one JSON per line   <- SOURCE OF TRUTH
//!   config    project_id and opaque actor
//!   lane      which lane this folder is (`t594` §2.3), when it is one
//!   index     derived projection of `events`       <- DISPOSABLE, REGENERABLE
//! ```
//!
//! `index` is not SQLite and not a second home for any state `events` does
//! not already hold: deleting it changes no command's output, only how long
//! building a `Tree` takes. `index.rs` owns its format and every rule about
//! when it is trusted, refreshed or thrown away; this module only names
//! where it lives.

use crate::anchor;
use crate::failure::Failure;
use crate::{clock, id};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const DIR: &str = ".vivac";
pub const LOG: &str = "events";
pub const CONFIG: &str = "config";
pub const INDEX: &str = "index";
pub const LOCK: &str = "lock";
/// The lane file's own name (`d595`). `lane::FILE` reexports it, so the
/// literal is written here and nowhere else.
pub const LANE: &str = "lane";

/// How long a writer waits for another one before it gives up (`d598`).
pub(crate) const LOCK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);
/// How long it keeps retrying with a bare yield before it starts sleeping a
/// millisecond between tries: a handoff between two writers takes
/// microseconds, and a sleep would round that up to a timer tick.
const LOCK_SPIN: std::time::Duration = std::time::Duration::from_millis(50);

/// Whether this process has made either of the two writes the copy warning
/// (`registry::warn_if_wrote`) cares about: an event appended (`append`,
/// below) or a `.vivac/lane` file written (`lane::write`). The warning
/// hangs off this fact and off nothing else -- not which verb ran, and not
/// whether the verb is merely capable of writing (`t594`). A usage
/// failure that never reaches either write leaves this
/// `false`, and a write through any path -- an ordinary `push`, `setup
/// --join`, `relocate` -- sets it the same way.
static WROTE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Marks the one fact `WROTE` exists to carry. Called from `append`,
/// below, and from `lane::write`; nowhere else.
pub(crate) fn mark_write() {
    WROTE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether `mark_write` has run at least once in this process.
pub(crate) fn wrote() -> bool {
    WROTE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the brief has already put the copy notice in front of whoever
/// is reading, somewhere earlier in this same process. `session start`
/// prints it this way before it ever writes anything (`t594`):
/// the stderr echo checks this so that a folder which already saw the block once, on `stdout`, never sees it said again on `stderr`
/// for the very same reason.
static SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Marks the one fact `SHOWN` exists to carry. Called from `brief`'s own
/// rendering, and nowhere else.
pub(crate) fn mark_shown() {
    SHOWN.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether `mark_shown` has run at least once in this process.
pub(crate) fn shown() -> bool {
    SHOWN.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether this process is a resident server (`vivac mcp`) rather than a
/// one-shot command. Its own `stderr` reaches nobody once it is running
/// headless -- never a terminal a person is reading, never the stream an
/// agent parses either -- so the copy warning is not this process's own to
/// print on that stream at all: its seat is the brief instead, recomputed
/// fresh on every `vivac_brief` call for as long as the server lives
/// (`t594`).
static RESIDENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Declares this process resident. Called once, from `mcp::serve`, before
/// it starts answering calls.
pub(crate) fn mark_resident() {
    RESIDENT.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether `mark_resident` has run in this process.
pub(crate) fn is_resident() -> bool {
    RESIDENT.load(std::sync::atomic::Ordering::Relaxed)
}

/// `t594` §4.9: every `.vivac/` ignores itself. One line, `*`, which a git
/// reads as "everything here, this file included", so no file of the
/// user's is touched and a clone never carries a copy of the log.
pub const GITIGNORE: &str = ".gitignore";

/// Where the global store lives, read from the environment.
///
/// `VIVAC_HOME` names the directory itself, the same shape as `CARGO_HOME`:
/// unset, it defaults to `$HOME/.cargo` and, set, *is* the directory. A Rust
/// developer already knows the rule.
///
/// Under `cfg(test)`, an unset `VIVAC_HOME` is refused outright rather than
/// answered with this machine's real home. `tests/` binaries are separate
/// processes that always set `VIVAC_HOME` through `Sandbox` before spawning
/// the compiled tool, so nothing there can reach this; a unit test inside
/// `src/` shares this very process, and reading past a missing
/// `VIVAC_HOME` here is exactly what let two of them write six entries
/// into this machine's real `~/.vivac/projects`, in a version an installed
/// release could not read, over two rounds of this same task before
/// anyone noticed. A quiet fallback is what made that invisible; refusing
/// loudly is what makes it impossible instead of merely unlikely.
pub fn store_dir() -> Option<PathBuf> {
    let vivac_home = std::env::var_os("VIVAC_HOME");
    #[cfg(test)]
    if non_blank(vivac_home.as_deref()).is_none() {
        panic!(
            "store::store_dir() called with no VIVAC_HOME set. A test that reaches \
             this would read or write this machine's real registry. Set VIVAC_HOME to \
             a fresh temporary directory before calling anything that resolves the \
             store -- store::locate, registry::note and its own callers, relocate -- \
             the same way every test under tests/ already does through Sandbox."
        );
    }
    resolve_store_dir(
        vivac_home.as_deref(),
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("USERPROFILE").as_deref(),
    )
}

/// Pure: given the three variables, where does the store go?
///
/// Split from `store_dir` so the tests never mutate the environment.
/// `std::env::set_var` is process-global and the test harness runs threads in
/// parallel; two tests setting `VIVAC_HOME` would race and the failure would
/// be intermittent, which is worse than no test at all.
pub(crate) fn resolve_store_dir(
    vivac_home: Option<&OsStr>,
    home: Option<&OsStr>,
    userprofile: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(v) = non_blank(vivac_home) {
        return Some(PathBuf::from(v));
    }
    resolve_home_dir(home, userprofile).map(|h| h.join(DIR))
}

/// Where the user's home directory is, from the environment: `HOME` and
/// then `USERPROFILE`, the same two variables `store_dir` falls back to once
/// `VIVAC_HOME` is not set. Split out so `setup` can refuse to run there
/// without a second search of its own (`t579` §4.1).
pub fn home_dir() -> Option<PathBuf> {
    resolve_home_dir(
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("USERPROFILE").as_deref(),
    )
}

/// Pure half of `home_dir`, for the same reason `resolve_store_dir` is split
/// from `store_dir`.
fn resolve_home_dir(home: Option<&OsStr>, userprofile: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(h) = non_blank(home) {
        return Some(PathBuf::from(h));
    }
    if let Some(u) = non_blank(userprofile) {
        return Some(PathBuf::from(u));
    }
    None
}

/// The home folder the agent harnesses read their own folders from. On Windows
/// every harness reads `USERPROFILE` and none reads `HOME`, so `USERPROFILE`
/// comes first there; elsewhere it is `home_dir`. The store keeps following
/// `HOME` (`d4547`): only folders that belong to a harness use this.
pub fn harness_home_dir() -> Option<PathBuf> {
    resolve_harness_home_dir(
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("USERPROFILE").as_deref(),
        cfg!(windows),
    )
}

/// Pure half of `harness_home_dir`, split so the tests never mutate the
/// environment.
fn resolve_harness_home_dir(
    home: Option<&OsStr>,
    userprofile: Option<&OsStr>,
    windows: bool,
) -> Option<PathBuf> {
    if windows {
        resolve_home_dir(userprofile, home)
    } else {
        resolve_home_dir(home, userprofile)
    }
}

/// `None` for a variable that is unset, empty or made only of whitespace: an
/// exported-but-empty variable is a common shell accident, and treating it as
/// "the store is at the filesystem root" would be actively harmful.
fn non_blank(v: Option<&OsStr>) -> Option<&OsStr> {
    let v = v?;
    match v.to_str() {
        Some(s) if s.trim().is_empty() => None,
        _ => Some(v),
    }
}

/// `config`'s `version`, once it is known to be one of the three shapes this
/// release can act on. `d444`: a tree that gains its first pillar or rule
/// turns this from `One` to `Locked`, in place, before the event that
/// creates it is appended -- and a release earlier than that fails to parse
/// `Locked`'s own sentence, which is the whole point. `Lanes` does the same
/// the moment a tree gains a lane.
///
/// No `#[derive(Serialize, Deserialize)]`: none of the three is an enum tag
/// in the usual sense, one is the bare integer `1` and the other two are
/// strings, and `check_config_version` -- not this type -- is what tells a
/// genuinely unknown version apart from one of these three.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigVersion {
    One,
    Locked,
    Lanes,
    Agents,
    AgentAutomation,
    Artifacts,
    ArtifactPolicy,
}

impl ConfigVersion {
    fn rank(self) -> u8 {
        match self {
            Self::One => 0,
            Self::Locked => 1,
            Self::Lanes => 2,
            Self::Agents => 3,
            Self::AgentAutomation => 4,
            Self::Artifacts => 5,
            Self::ArtifactPolicy => 6,
        }
    }
}

/// The sentence a config's `version` becomes the moment its tree gains a
/// pillar or a rule. Literal and without a number: release-plz decides the
/// number when it publishes, and every release from here on reads the
/// sentence exactly as it reads `1`. `d444`.
pub const LOCK_SENTENCE: &str =
    "this tree holds pillars and rules, and this vivac is too old to read them: update vivac";

/// What a tree's `config` version becomes the moment it holds lanes. Same
/// mechanism as `d444`'s own sentence and for the same reason: a release
/// that does not know lanes must stop with a sentence a person can act on,
/// not read half a tree and act on it.
///
/// 0.12 reads both sentences, so a tree that holds pillars and lanes says
/// this one and loses nothing.
pub const LANE_SENTENCE: &str =
    "this tree holds lanes, and this vivac is too old to read them: update vivac";
pub const AGENT_SENTENCE: &str =
    "this tree holds agent custody, and this vivac is too old to read it: update vivac";

pub const AGENT_AUTOMATION_SENTENCE: &str =
    "this tree holds automatic agent reconciliation, and this vivac is too old to read it: update vivac";

pub const ARTIFACT_SENTENCE: &str =
    "this tree holds artifact custody, and this vivac is too old to read it: update vivac";
pub const ARTIFACT_POLICY_SENTENCE: &str =
    "this tree holds artifact inspection policy, and this vivac is too old to read it: update vivac";

impl Serialize for ConfigVersion {
    fn serialize<S>(&self, s: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            ConfigVersion::One => s.serialize_u32(1),
            ConfigVersion::Locked => s.serialize_str(LOCK_SENTENCE),
            ConfigVersion::Lanes => s.serialize_str(LANE_SENTENCE),
            ConfigVersion::Agents => s.serialize_str(AGENT_SENTENCE),
            ConfigVersion::AgentAutomation => s.serialize_str(AGENT_AUTOMATION_SENTENCE),
            ConfigVersion::Artifacts => s.serialize_str(ARTIFACT_SENTENCE),
            ConfigVersion::ArtifactPolicy => s.serialize_str(ARTIFACT_POLICY_SENTENCE),
        }
    }
}

impl<'de> Deserialize<'de> for ConfigVersion {
    /// Only ever reached once `check_config_version` has already let the raw
    /// value through: a `1`, the lock sentence, or the lane sentence.
    /// Anything else refuses generically here, which is `d444`'s "as today"
    /// for a version this deserializer was never meant to explain --
    /// negative, a float, an object, `null`.
    fn deserialize<D>(d: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let v = serde_json::Value::deserialize(d)?;
        match &v {
            serde_json::Value::Number(n) if n.as_u64() == Some(1) => Ok(ConfigVersion::One),
            serde_json::Value::String(s) if s == LOCK_SENTENCE => Ok(ConfigVersion::Locked),
            serde_json::Value::String(s) if s == LANE_SENTENCE => Ok(ConfigVersion::Lanes),
            serde_json::Value::String(s) if s == AGENT_SENTENCE => Ok(ConfigVersion::Agents),
            serde_json::Value::String(s) if s == AGENT_AUTOMATION_SENTENCE => {
                Ok(ConfigVersion::AgentAutomation)
            }
            serde_json::Value::String(s) if s == ARTIFACT_SENTENCE => Ok(ConfigVersion::Artifacts),
            serde_json::Value::String(s) if s == ARTIFACT_POLICY_SENTENCE => {
                Ok(ConfigVersion::ArtifactPolicy)
            }
            _ => Err(serde::de::Error::custom("unsupported config version")),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Config {
    pub version: ConfigVersion,
    pub project_id: String,
    /// Opaque identifier for this install. **It carries no email and no name**:
    /// the security pillar forbids it, and vetoes `MODEL.md` §3.4.
    pub actor: String,
    /// `d916`: whether the other projects on this machine may read this
    /// tree. `None` and `Some(true)` are open; only `Some(false)` closes it.
    /// A tree planted today does not write the field, and reopening removes
    /// it, so an open config is byte for byte what it was before this
    /// existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_artifact_consent"
    )]
    pub allow_insecure_artifacts: Option<bool>,
}

fn deserialize_artifact_consent<'de, D>(deserializer: D) -> Result<Option<bool>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    match value {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::Bool(enabled) => Ok(Some(enabled)),
        serde_json::Value::Number(number) if number.as_u64() == Some(0) => Ok(Some(false)),
        serde_json::Value::Number(number) if number.as_u64() == Some(1) => Ok(Some(true)),
        _ => Err(serde::de::Error::custom(
            "allow_insecure_artifacts must be a boolean, 0, 1 or null",
        )),
    }
}

impl Config {
    fn new_seeded() -> Config {
        Config {
            version: ConfigVersion::One,
            project_id: id::ulid(),
            actor: format!("a_{}", &id::ulid()[..12]),
            share: None,
            allow_insecure_artifacts: None,
        }
    }

    pub fn shares(&self) -> bool {
        self.share != Some(false)
    }

    pub fn allows_insecure_artifacts(&self) -> bool {
        self.allow_insecure_artifacts == Some(true)
    }

    /// Whether a read that comes from the project `own` (its `project_id`,
    /// or `None` from a directory with no tree) has to leave this tree
    /// alone (`d916`). Compared by `project_id`, never by path, and a closed
    /// tree only ever closes to *other* projects.
    pub fn closed_to(&self, own: Option<&str>) -> bool {
        !self.shares() && own != Some(self.project_id.as_str())
    }
}

/// The `project_id` of the tree at `root`, read from its config alone: no
/// fold, and unlike `Store::open` it never writes a config that is missing.
/// `None` for anything it cannot read, which callers take as "no project of
/// my own" and so as the stricter answer (`d916`).
pub fn project_id_of(root: &Path) -> Option<String> {
    let raw = fs::read_to_string(root.join(DIR).join(CONFIG)).ok()?;
    read_config(&raw).ok().map(|c| c.project_id)
}

pub struct Store {
    pub root: PathBuf,
    pub config: Config,
    /// Whether `events` was already there the moment this store opened it.
    /// A process that opens a tree whose log is already gone still recreates
    /// it on the next append, the same as planting would. What this guards
    /// against is narrower: a process that had the log open while it was
    /// there, and then had it moved out from underneath it, fails instead
    /// of silently starting a fresh one in its place.
    log_present: bool,
    capture_log: Option<CaptureLog>,
    #[cfg(windows)]
    log_reader: Option<File>,
    #[cfg(windows)]
    reader_identity: Option<(u64, [u8; 16])>,
    #[cfg(windows)]
    needs_refold: bool,
}

struct CaptureLog {
    reader: File,
    identity: Option<(u64, [u8; 16])>,
    checkpoint: CaptureCheckpoint,
    rejected: bool,
    opening_prefix: Option<OpeningPrefix>,
}

#[derive(Default)]
struct OpeningPrefix {
    offset: u64,
    digest: Sha256,
}

impl OpeningPrefix {
    fn extend_to(&mut self, reader: &mut File, end: u64) -> std::io::Result<()> {
        let mut remaining = end
            .checked_sub(self.offset)
            .ok_or_else(capture_reload_error)?;
        reader.seek(SeekFrom::Start(self.offset))?;
        let mut bytes = [0u8; OPENING_READ_BYTES];
        while remaining > 0 {
            let count = remaining.min(bytes.len() as u64) as usize;
            reader.read_exact(&mut bytes[..count])?;
            self.digest.update(&bytes[..count]);
            self.offset += count as u64;
            remaining -= count as u64;
        }
        Ok(())
    }
}

struct OpeningReader<'a> {
    reader: &'a File,
    prefix: OpeningPrefix,
}

impl Read for OpeningReader<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        let count = self.reader.read(bytes)?;
        self.prefix.digest.update(&bytes[..count]);
        self.prefix.offset += count as u64;
        Ok(count)
    }
}

fn opening_changed_error() -> std::io::Error {
    std::io::Error::other(
        "The event log changed while loading the opening context; retry loading it.",
    )
}

fn validate_opening_file(file: &File, path: &Path) -> std::io::Result<()> {
    let current = File::open(path)?;
    if log_identity(file)? != log_identity(&current)? {
        return Err(opening_changed_error());
    }
    Ok(())
}

type OpeningFold = (crate::model::Tree, (u64, Option<std::time::SystemTime>));

#[derive(Clone, Copy)]
struct CaptureCheckpoint {
    offset: u64,
    line_start: u64,
    digest: [u8; 32],
    terminated: bool,
    blank: bool,
}

impl Default for CaptureCheckpoint {
    fn default() -> Self {
        Self {
            offset: 0,
            line_start: 0,
            digest: Sha256::digest([]).into(),
            terminated: true,
            blank: true,
        }
    }
}

impl CaptureCheckpoint {
    fn observe(&mut self, bytes: &[u8]) {
        self.line_start = self.offset;
        self.offset += bytes.len() as u64;
        self.digest = Sha256::digest(bytes).into();
        self.terminated = bytes.last() == Some(&b'\n');
        self.blank = std::str::from_utf8(bytes).is_ok_and(|line| line.trim().is_empty());
    }
}

fn opening_checkpoint(
    file: &mut File,
    length: u64,
    last_line_start: u64,
) -> std::io::Result<CaptureCheckpoint> {
    let count = length
        .checked_sub(last_line_start)
        .ok_or_else(capture_reload_error)?;
    if count > CAPTURE_LINE_LIMIT as u64 {
        return Err(capture_reload_error());
    }
    if count == 0 {
        return Ok(CaptureCheckpoint::default());
    }
    file.seek(SeekFrom::Start(last_line_start))?;
    let mut bytes = vec![0; count as usize];
    file.read_exact(&mut bytes)?;
    let mut checkpoint = CaptureCheckpoint {
        offset: last_line_start,
        ..CaptureCheckpoint::default()
    };
    checkpoint.observe(&bytes);
    if !checkpoint.terminated
        && checkpoint.offset - checkpoint.line_start >= CAPTURE_LINE_LIMIT as u64
    {
        return Err(capture_reload_error());
    }
    Ok(checkpoint)
}

const OPENING_READ_BYTES: usize = 256 * 1024;
const CAPTURE_TAIL_BYTES: usize = 64 * 1024;
const CAPTURE_TAIL_EVENTS: usize = 64;

fn capture_reload_error() -> std::io::Error {
    std::io::Error::other(
        "Artifact capture cannot refresh this log safely; reload a fresh capture context.",
    )
}

fn capture_writer(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).append(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.access_mode(0x0012_0194);
    }
    options.open(path)
}

fn hash_log_range(reader: &mut File, start: u64, end: u64) -> std::io::Result<Sha256> {
    let length = end.checked_sub(start).ok_or_else(capture_reload_error)?;
    if length > CAPTURE_LINE_LIMIT as u64 {
        return Err(capture_reload_error());
    }
    reader.seek(SeekFrom::Start(start))?;
    let mut remaining = length;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    while remaining > 0 {
        let count = remaining.min(buffer.len() as u64) as usize;
        reader.read_exact(&mut buffer[..count])?;
        digest.update(&buffer[..count]);
        remaining -= count as u64;
    }
    Ok(digest)
}

impl CaptureLog {
    fn verify_writer(&self, writer: &File, length: u64) -> std::io::Result<()> {
        if self.rejected
            || self.identity.is_none()
            || Some(log_identity(writer)?) != self.identity
            || self.reader.metadata()?.len() != length
            || length < self.checkpoint.offset
        {
            return Err(capture_reload_error());
        }
        Ok(())
    }

    fn refresh(&mut self, path: &Path) -> Result<Vec<crate::event::Event>, Failure> {
        let writer = capture_writer(path)?;
        let length = writer.metadata()?.len();
        self.verify_writer(&writer, length)?;
        let checkpoint = self.checkpoint;
        let prefix = hash_log_range(&mut self.reader, checkpoint.line_start, checkpoint.offset)?;
        let actual: [u8; 32] = prefix.clone().finalize().into();
        if actual != checkpoint.digest || length - checkpoint.offset > CAPTURE_TAIL_BYTES as u64 {
            return Err(capture_reload_error().into());
        }
        if length == checkpoint.offset {
            return Ok(Vec::new());
        }
        self.reader.seek(SeekFrom::Start(checkpoint.offset))?;
        let mut tail = Vec::with_capacity(CAPTURE_TAIL_BYTES + 1);
        (&mut self.reader)
            .take((CAPTURE_TAIL_BYTES + 1) as u64)
            .read_to_end(&mut tail)?;
        if tail.len() > CAPTURE_TAIL_BYTES
            || tail.len() as u64 != length - checkpoint.offset
            || tail.last() != Some(&b'\n')
            || (!checkpoint.terminated && (!checkpoint.blank || tail.first() != Some(&b'\n')))
        {
            return Err(capture_reload_error().into());
        }
        let mut events = Vec::with_capacity(CAPTURE_TAIL_EVENTS);
        let mut excessive = false;
        let broken = visit_events(&mut std::io::Cursor::new(&tail), true, |event| {
            if events.len() < CAPTURE_TAIL_EVENTS {
                events.push(event);
            } else {
                excessive = true;
            }
        })
        .map_err(|_| capture_reload_error())?;
        if broken != 0 || excessive {
            return Err(capture_reload_error().into());
        }
        let last_start = tail[..tail.len() - 1]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |position| position + 1);
        let next = if last_start == 0 && !checkpoint.terminated {
            if checkpoint.offset - checkpoint.line_start + tail.len() as u64
                > CAPTURE_LINE_LIMIT as u64
            {
                return Err(capture_reload_error().into());
            }
            let mut digest = prefix;
            digest.update(&tail);
            CaptureCheckpoint {
                offset: length,
                line_start: checkpoint.line_start,
                digest: digest.finalize().into(),
                terminated: true,
                blank: true,
            }
        } else {
            let mut next = CaptureCheckpoint {
                offset: checkpoint.offset + last_start as u64,
                ..checkpoint
            };
            next.observe(&tail[last_start..]);
            next
        };
        self.checkpoint = next;
        Ok(events)
    }
}

#[cfg(unix)]
fn log_identity(file: &File) -> std::io::Result<(u64, [u8; 16])> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    let mut identifier = [0u8; 16];
    identifier[..8].copy_from_slice(&metadata.ino().to_le_bytes());
    Ok((metadata.dev(), identifier))
}

#[cfg(not(any(unix, windows)))]
fn log_identity(_: &File) -> std::io::Result<(u64, [u8; 16])> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Physical log identity is unavailable.",
    ))
}

#[cfg(windows)]
fn log_identity(file: &File) -> std::io::Result<(u64, [u8; 16])> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO,
    };
    let mut info = FILE_ID_INFO::default();
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((info.VolumeSerialNumber, info.FileId.Identifier))
}

/// Walks up from `from_dir` looking for a `.vivac/`. No daemon and no environment
/// variable: the same rule as git, already in everyone's fingers.
///
/// The global store is a `.vivac/` as well, and it sits in the home directory,
/// so without this it answers the walk: any directory under a home and outside
/// a project resolves to the home itself, and a `push` there writes into the
/// global store instead of refusing. `d206` already said the upward search must
/// not find it, and this is that sentence. It asks what the directory holds
/// rather than where it sits, because `VIVAC_HOME` can move the store and a
/// rule that compared paths would fail exactly when somebody moved it.
///
/// The same question settles two more cases the same way (`f719`), and
/// neither is decided by guessing. A `.vivac/` that holds neither a tree
/// (`already_planted`) nor a lane file is not a map -- exactly what an
/// `--undo` that took a lane's own folder back used to leave behind, and
/// also what a half-deleted tree leaves behind, and the bytes on disk
/// cannot tell the two apart. With nothing above it either, there is
/// nothing to confuse it with: the walk passes it by, finds no map at
/// all, and `Ok(None)` reaches the ordinary "no store" answer, same as an
/// empty `.vivac/` always has (`f566`). With a real map above it, though,
/// stopping at the hollow one would silently treat somebody's half-gone
/// tree as its own -- `f566`'s own fear -- and passing it by would just as
/// silently fold this folder into the tree above, orphaning whatever it
/// was for -- `f719`'s own measurement. Both are a guess dressed as an
/// answer, so this refuses instead, the same as a half-written Codex
/// marker block does rather than guessing where it was meant to close.
pub fn find_root(from_dir: &Path) -> Result<Option<PathBuf>, Failure> {
    find_root_impl(from_dir, true)
}

/// [`find_root`], but passing a hollow `.vivac/` by instead of refusing
/// over it: `init`'s own walk (`d734`), scoped here rather than in
/// `find_root` itself so every other command keeps `f719`'s refusal
/// exactly as it always has. The hollow one's own remedy already reads
/// "Make it a tree of its own: vivac init" (`hollow_vivac_refusal`), and
/// `init` is the one command whose job is exactly that -- with a plan
/// that shows the tree above (`above_warning`) and asks before writing,
/// the choice is the person's, not a guess `f719` still refuses to make
/// for a command that only reads. `refuse_hollow` false means
/// `find_root_impl` never raises `Err` itself, but the return type still
/// carries one: `Located`'s own walk, past this point, still can.
pub fn find_root_for_planting(from_dir: &Path) -> Result<Option<PathBuf>, Failure> {
    find_root_impl(from_dir, false)
}

/// `find_root`'s own walk, shared with [`find_root_for_planting`]:
/// `refuse_hollow` is the only difference between the two, checked in
/// exactly one place, `d734`'s own guard against the two drifting apart
/// the way two hand copies would (`f724`).
fn find_root_impl(from_dir: &Path, refuse_hollow: bool) -> Result<Option<PathBuf>, Failure> {
    let mut d = from_dir.to_path_buf();
    let mut passed_a_hollow_one = false;
    loop {
        let candidate = d.join(DIR);
        if candidate.is_dir() && !crate::registry::marks_global_store(&candidate) {
            if already_planted(&d) || candidate.join(LANE).is_file() {
                if passed_a_hollow_one {
                    if !refuse_hollow {
                        // `init`: the hollow one already answered "plant
                        // here" for whichever folder is `from_dir`, not
                        // "join what is above it" -- the same folder the
                        // hollow one's own remedy names as "this folder".
                        return Ok(None);
                    }
                    return Err(hollow_vivac_refusal(&d));
                }
                return Ok(Some(d));
            }
            if !refuse_hollow {
                return Ok(None);
            }
            passed_a_hollow_one = true;
        }
        if !d.pop() {
            return Ok(None);
        }
    }
}

/// The same product-wide ceiling `f720` gave the setup plan (`PLAN_WIDTH`,
/// `claude_code.rs`) and the registry gives its own notices (`NOTICE_WIDTH`,
/// `registry.rs`): no printed line is wider than this, the indent counted
/// in. `hollow_vivac_refusal` is the one place in this module that embeds
/// text of unbounded length -- a folder name a person chose -- so it is the
/// one place here that needs it.
const REFUSAL_WIDTH: usize = 76;
const REFUSAL_INDENT: &str = "  ";

/// `f719`'s third case: a hollow `.vivac/` sat somewhere below `tree_above`
/// in the walk that found it -- holding neither a tree nor a lane. Which
/// of the two the hollow one belongs to is not on the filesystem to read,
/// so this names both ways out rather than picking one. The hollow
/// folder's own path is not named in the text: the sentence already says
/// "this folder", which is wherever the command was run from, and that is
/// not always the hollow folder itself -- a subfolder with no `.vivac/` of
/// its own, sitting under one that is hollow, reaches this exactly the
/// same way.
///
/// The paragraph goes through `render::wrap` rather than a hand-split
/// literal (`f720`, measured a second time here): `tree_above`'s own name
/// is a folder name a person chose, with no bound on how long it runs, and
/// splicing it into lines split by hand is wrong by construction the
/// moment that name is not the one this was tried against. The two lines
/// after it are not prose but the two ways out, one of them a command, and
/// a command broken across two lines is not one anybody can paste -- the
/// same exemption `sub_line` already has, so they are pushed whole.
fn hollow_vivac_refusal(tree_above: &Path) -> Failure {
    let name = tree_above
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .and_then(|n| match crate::redact::check_field("folder name", &n) {
            Some(_) => None,
            None => Some(n),
        });
    let label = crate::registry::label_for(name.as_deref());
    let prose = format!(
        "This folder has a .vivac/ that is neither a tree nor a lane: no log, no \
         config, no lane file. A tree sits above it, in {label}. Which of the two \
         this folder belongs to is a guess, and this tool does not guess."
    );
    let mut lines =
        crate::render::wrap(&prose, REFUSAL_WIDTH - REFUSAL_INDENT.len(), REFUSAL_INDENT);
    lines.push(String::new());
    lines.push(format!(
        "{REFUSAL_INDENT}Make it a tree of its own:  vivac init"
    ));
    lines.push(format!(
        "{REFUSAL_INDENT}Or hand it back to the tree above by deleting the empty .vivac/ here."
    ));
    Failure::Model(lines.join("\n"))
}

/// What resolving a working folder answers: not just where the tree is,
/// but whose thread this folder is.
#[derive(Debug)]
pub struct Located {
    /// The folder whose `.vivac/` holds `events` and `config`.
    pub root: PathBuf,
    /// The folder whose thread this is. Equal to `root` for a tree whose
    /// own folder is its founding lane, which is every tree today.
    ///
    /// The folder a lane file gets written to, which is setup's job (`t594`
    /// §4.5). Resolution answers it here so that nobody has to walk up
    /// twice.
    pub lane_dir: PathBuf,
    /// The lane as `.vivac/lane` names it. `None` when the folder holding
    /// the tree carries no lane file: the implicit `main` of rule 2.
    pub lane: Option<crate::lane::Lane>,
    /// The root of the linked worktree the command was run inside, when
    /// there is one. Whether it is a lane of its own is not a question the
    /// filesystem can answer -- it depends on the repositories the lane
    /// declared, which are in the log -- so it is answered elsewhere.
    ///
    /// A submodule inside a linked worktree comes out as that worktree, not
    /// as `None`: `anchor::linked_worktree` keeps looking above a
    /// submodule's own `.git` -- a file with no `commondir` -- for the
    /// worktree that contains it, rather than stopping at the submodule's
    /// own identity the way the anchor's other questions correctly do
    /// (`f606`).
    pub worktree: Option<PathBuf>,
    /// The real working directory, when resolution answered for another
    /// folder: a session's kept folder, for a hook or a manual command
    /// (`d4146`, `d4165`). The lane is the one of the folder resolved; this
    /// is where the work was actually being done, and only the anchors of a
    /// stop read it (`d4159`). `None` whenever resolution stayed put.
    pub visited: Option<PathBuf>,
}

impl Located {
    /// The day this folder's own `.vivac/lane` says its lane was finished.
    /// Only the folder's half: the tree's own record is the other, and
    /// either one is enough for a finished lane to stop writing.
    pub fn finished(&self) -> Option<&str> {
        self.lane.as_ref().and_then(|l| l.finished.as_deref())
    }
}

/// Resolves `from_dir` to the tree it belongs to and the lane it is.
///
/// Walks up looking for a `.vivac/`, the same walk `find_root` always did,
/// and reads only small files past that: a lane file, and the log's own
/// first line when a lane's project has to be checked against an ancestor.
/// **No git and no folded log**: this runs on every process start, and the
/// write budget it shares the process with is 5 ms.
///
/// `None` for exactly the case `find_root` used to answer that way: no
/// `.vivac/` anywhere above `from_dir`, nor -- for a linked worktree --
/// above the main copy its history lives in either.
pub fn locate(from_dir: &Path) -> Result<Option<Located>, Failure> {
    locate_from(from_dir, store_dir().as_deref())
}

/// [`locate`], but for `init`'s own resolution (`d734`): the same walk,
/// through `find_root_for_planting` rather than `find_root`, so a hollow
/// `.vivac/` is passed by instead of refused over -- see that function's
/// own doc for why, and for whom. Used only by `setup::resolve_roots`.
pub fn locate_for_planting(from_dir: &Path) -> Result<Option<Located>, Failure> {
    locate_from_with(from_dir, store_dir().as_deref(), find_root_for_planting)
}

/// `locate`'s own algorithm, with the registry's directory taken as an
/// argument rather than read from the environment: `store_dir` reads
/// `VIVAC_HOME`, and mutating that in a test races every other test in the
/// same process, the same reason `resolve_store_dir` above is split from
/// `store_dir`.
fn locate_from(from_dir: &Path, registry_dir: Option<&Path>) -> Result<Option<Located>, Failure> {
    locate_from_with(from_dir, registry_dir, find_root)
}

/// `locate_from`'s own body, and [`locate_for_planting`]'s: which of the
/// two walks over a `.vivac/` -- `find_root`'s or
/// `find_root_for_planting`'s -- is the one parameter the two do not
/// share, so this is the one place either ever has to change (`f724`).
fn locate_from_with(
    from_dir: &Path,
    registry_dir: Option<&Path>,
    find_root: impl Fn(&Path) -> Result<Option<PathBuf>, Failure> + Copy,
) -> Result<Option<Located>, Failure> {
    let worktree = anchor::linked_worktree(from_dir);
    let mut found = locate_here(from_dir, registry_dir, find_root)?;
    if found.is_none() {
        // `git worktree add ../feature`: the worktree lives outside the
        // folder that holds the product, and nothing above it will ever
        // carry a `.vivac/` of the tree's own.
        if let Some(worktree_root) = &worktree {
            if let Some(main_root) = anchor::main_copy_of(worktree_root) {
                found = locate_here(&main_root, registry_dir, find_root)?;
            }
        }
    }
    Ok(found.map(|mut l| {
        l.worktree = worktree;
        l
    }))
}

/// The upward walk for the nearest `.vivac/`, and what it means once found:
/// a lane to resolve, or the implicit `main` every tree with none is.
fn locate_here(
    from_dir: &Path,
    registry_dir: Option<&Path>,
    find_root: impl Fn(&Path) -> Result<Option<PathBuf>, Failure>,
) -> Result<Option<Located>, Failure> {
    let Some(d) = find_root(from_dir)? else {
        return Ok(None);
    };
    match crate::lane::read(&d.join(DIR))? {
        Some(l) => resolve_lane(&d, l, registry_dir).map(Some),
        None => Ok(Some(Located {
            root: d.clone(),
            lane_dir: d,
            lane: None,
            worktree: None,
            visited: None,
        })),
    }
}

/// Where the tree is for a folder that carries `.vivac/lane`: itself, when
/// it holds `events` or `config` **and** its own first event is the lane's
/// own project; otherwise the nearest ancestor with the same two things
/// true of it -- a folder that fails the second half, itself included, is
/// some other tree's and is walked past, not stopped at -- and only then
/// the registry, keyed by that same project.
///
/// The revalidation on `lane_dir` itself is not optional the way it might
/// look: a folder can carry both a lane file and a live `config` without
/// the two agreeing. `Store::open` writes a fresh, empty `config` the
/// moment one is missing, and a concurrent reader can land here in the
/// narrow window `relocate` opens between renaming the origin's `config`
/// away and its `events` -- no crash required, just a read. Trusting
/// `already_planted` alone there would read that orphaned config as this
/// folder's own tree and answer an empty one; checking its first event
/// against what the lane file names is what tells the two apart.
fn resolve_lane(
    lane_dir: &Path,
    lane: crate::lane::Lane,
    registry_dir: Option<&Path>,
) -> Result<Located, Failure> {
    if already_planted(lane_dir)
        && first_event_id(lane_dir).as_deref() == Some(lane.project.as_str())
    {
        return Ok(Located {
            root: lane_dir.to_path_buf(),
            lane_dir: lane_dir.to_path_buf(),
            lane: Some(lane),
            worktree: None,
            visited: None,
        });
    }
    let mut up = lane_dir.to_path_buf();
    while up.pop() {
        if already_planted(&up) && first_event_id(&up).as_deref() == Some(lane.project.as_str()) {
            return Ok(Located {
                root: up,
                lane_dir: lane_dir.to_path_buf(),
                lane: Some(lane),
                worktree: None,
                visited: None,
            });
        }
    }
    if let Some(registry_dir) = registry_dir {
        if let Some(root) = crate::registry::root_of(registry_dir, &lane.project) {
            return Ok(Located {
                root,
                lane_dir: lane_dir.to_path_buf(),
                lane: Some(lane),
                worktree: None,
                visited: None,
            });
        }
    }
    // `t594`: writing this folder's own `.vivac/lane` is
    // what takes away the one path that used to resolve it. A linked
    // worktree with *no* lane file at all never reaches this function --
    // `locate_here` answers `None` for it, and `locate_from`'s own
    // fallback retries from the worktree's main copy. Once a lane file
    // exists here, resolution comes through this function instead, and
    // that fallback is never reached: neither the ancestor walk above nor
    // the registry knows anything about a path found by retrying from a
    // main copy. So this tries the retry itself, last, with the same
    // fingerprint check the ancestor walk above already uses -- a main
    // copy of some other repository entirely does not carry this lane's
    // `project` as its first event, so it is walked past rather than
    // mistaken for the right one. The registry stays a convenience that
    // can fail quietly (`registry::note` swallows its own errors): this
    // is what keeps a folder from going unusable just because it could
    // not be written to.
    if let Some(worktree_root) = crate::anchor::linked_worktree(lane_dir) {
        if let Some(main_root) = crate::anchor::main_copy_of(&worktree_root) {
            let mut up = main_root;
            loop {
                if already_planted(&up)
                    && first_event_id(&up).as_deref() == Some(lane.project.as_str())
                {
                    return Ok(Located {
                        root: up,
                        lane_dir: lane_dir.to_path_buf(),
                        lane: Some(lane),
                        worktree: None,
                        visited: None,
                    });
                }
                if !up.pop() {
                    break;
                }
            }
        }
    }
    Err(Failure::tree_not_found())
}

pub(crate) fn resolve_lane_marker(
    lane_dir: &Path,
    raw: &str,
    registry_dir: Option<&Path>,
) -> Result<Located, Failure> {
    resolve_lane(lane_dir, crate::lane::parse(raw)?, registry_dir)
}

/// Whether `root/.vivac/` already holds a tree worth opening rather than
/// creating: a config or a log. `f566`: an empty `.vivac/` -- one that exists
/// as a directory but holds neither -- is planted like a new one, and `init`
/// and `setup` share this one check rather than each guessing it their own
/// way.
pub fn already_planted(root: &Path) -> bool {
    let dir = root.join(DIR);
    dir.join(CONFIG).is_file() || dir.join(LOG).is_file()
}

/// `t594` §4.9: every `.vivac/` ignores itself, tree or lane. Creates the
/// directory if it is not there, and writes nothing over a file that
/// already exists -- somebody may have added a line of their own.
pub fn write_gitignore(vivac_dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(vivac_dir)?;
    let ignore = vivac_dir.join(GITIGNORE);
    if !ignore.exists() {
        fs::write(&ignore, "*\n")?;
    }
    Ok(())
}

/// Replaces the file at `path` whole, and durably (`d946`): the bytes go to
/// the temporary file `tmp`, which is synced, closed and renamed over the
/// target, and the parent directory is synced so the rename itself survives
/// a power cut. Every file that is written rarely
/// -- `config`, `lane`, the registry -- goes through here; setup reserves its
/// own unique sibling and tracks whether a failed write was published so its
/// transaction can restore that target too. The append path never syncs, because
/// a sync there costs a spinning disk about 20 ms per write.
///
/// The rename is `std::fs::rename` on every platform. On Windows it replaces
/// a target another process holds open, and `MoveFileExW` with write-through
/// does not, so the durability comes from syncing the directory afterwards
/// instead (`d960`, `f959`). A failure in that sync is returned like any
/// other, after the target has already been replaced.
///
/// The caller picks a fixed temporary name, which is reserved exclusively.
/// An existing file, link or directory is a collision: reservation fails
/// without touching it or the target. Only a successfully reserved temporary
/// is cleaned up after a write or rename failure. A failed cleanup names that
/// owned temporary in the error instead of claiming it was removed.
pub(crate) fn replace_whole(path: &Path, tmp: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)
        .map_err(|error| {
            std::io::Error::new(
                error.kind(),
                format!(
                    "Could not reserve temporary file {} ({error})",
                    tmp.display()
                ),
            )
        })?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written.and_then(|()| fs::rename(tmp, path)) {
        if let Err(cleanup) = remove_replacement_temporary(tmp) {
            if cleanup.kind() != std::io::ErrorKind::NotFound {
                return Err(std::io::Error::new(
                    error.kind(),
                    format!(
                        "{error}; could not remove owned temporary file {} ({cleanup})",
                        tmp.display()
                    ),
                ));
            }
        }
        return Err(error);
    }
    sync_dir(parent)
}

fn remove_replacement_temporary(path: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if REPLACEMENT_CLEANUP_FAILURE.with(|failure| failure.replace(false)) {
        return Err(std::io::Error::other(
            "injected replacement cleanup failure",
        ));
    }
    fs::remove_file(path)
}

#[cfg(test)]
thread_local! {
    static REPLACEMENT_CLEANUP_FAILURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Syncs a file that already holds what it should, before it is renamed into
/// place (`d946`). Opened for writing because Windows refuses to flush a
/// handle that cannot write.
pub(crate) fn sync_file(path: &Path) -> std::io::Result<()> {
    OpenOptions::new().write(true).open(path)?.sync_all()
}

/// Syncs a directory so a rename inside it is durable.
#[cfg(unix)]
pub(crate) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Syncs a directory so a rename inside it is durable (`d960`). Windows
/// opens a directory only when asked for backup semantics, and flushes only
/// a handle that can write, so it is opened for writing with that flag:
/// a read-only handle is refused with access denied. Measured on the
/// spinning disk this project's trees live on, it costs about 7 ms at the
/// median, and every caller is a rare, whole-file write.
#[cfg(windows)]
pub(crate) fn sync_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    // `FILE_FLAG_BACKUP_SEMANTICS`, without which a directory will not open.
    const FLAG_TO_OPEN_A_DIRECTORY: u32 = 0x0200_0000;
    OpenOptions::new()
        .write(true)
        .custom_flags(FLAG_TO_OPEN_A_DIRECTORY)
        .open(dir)?
        .sync_all()
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn sync_dir(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Builds `vivac_dir` whole rather than empty-then-filled, for the one case
/// it does not exist yet: everything `fill` writes lands in a sibling
/// temporary directory first -- named `<DIR>.<ulid>.tmp`, so it sits beside
/// `vivac_dir` on the same filesystem and two writers never pick the same
/// name -- and only once `fill` returns `Ok` is that directory renamed
/// onto `vivac_dir`, in one filesystem call. A reader resolving `vivac_dir`
/// while this runs therefore sees either nothing at all, or a folder that
/// already holds everything `fill` put there -- never a directory that
/// exists but is still empty, or half of what `fill` meant to write
/// (`f735`). `lane::write` and `Store::create` are its two callers: the
/// mechanics used to be copied between them, which is exactly the mistake
/// `f724` warns about -- closing one instance of a class of bug and finding
/// it again, unfixed, the same day.
///
/// Returns `Ok(true)` once `vivac_dir` holds this write. Returns `Ok(false)`
/// without ever calling `fill` when `vivac_dir` already exists -- an
/// empty or hollow `.vivac/` included (`f566`, `d734`): there is no fresh
/// appearance left to make atomic at that point, so the caller falls back
/// to writing in place, exactly as every caller did before this existed.
/// Returns `Ok(false)` a second way too, after `fill` has already run:
/// the rename itself can still lose a race with another writer whose own
/// `vivac_dir` appeared in the gap between the check above and the rename
/// below. On Unix, renaming a directory onto one that is empty succeeds and
/// replaces it outright, so a loser that finds only an empty directory
/// there quietly wins anyway, landing its own complete write; but once the
/// other writer's content has landed the directory is no longer empty, and
/// the rename fails there the same way it always fails on Windows, empty or
/// not. Either branch ends with `vivac_dir` holding someone's whole write,
/// never a hollow one -- which is all this call ever promises about the
/// folder it does not itself finish.
///
/// Every path out of here that is not the successful rename removes the
/// temporary directory, best effort. The one thing it cannot clean up after
/// is a literal crash between two of its own steps, not an `Err` it can
/// catch -- the most that leaves behind is the `<DIR>.<ulid>.tmp` sibling
/// itself, never a hollow `vivac_dir`: nothing is ever renamed there until
/// `fill` has already finished it.
pub(crate) fn build_fresh(
    vivac_dir: &Path,
    fill: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<bool> {
    if vivac_dir.is_dir() {
        return Ok(false);
    }
    let Some(parent) = vivac_dir.parent() else {
        return Ok(false);
    };
    let tmp_dir = parent.join(format!("{DIR}.{}.tmp", id::ulid()));
    if let Err(e) = (|| -> std::io::Result<()> {
        fs::create_dir_all(&tmp_dir)?;
        fill(&tmp_dir)?;
        // Every file `fill` wrote is on disk before the directory that
        // holds them takes its final name (`d946`).
        for entry in fs::read_dir(&tmp_dir)? {
            let path = entry?.path();
            if path.is_file() {
                sync_file(&path)?;
            }
        }
        sync_dir(&tmp_dir)
    })() {
        fs::remove_dir_all(&tmp_dir).ok();
        return Err(e);
    }
    match fs::rename(&tmp_dir, vivac_dir) {
        Ok(()) => sync_dir(parent).map(|()| true),
        Err(_) => {
            fs::remove_dir_all(&tmp_dir).ok();
            Ok(false)
        }
    }
}

/// The log's length and modification time: the whole change detector.
/// The log only grows, so a different length is exact; the time rides
/// along for a rewrite that lands on the same byte count.
pub(crate) fn fingerprint(log: &Path) -> (u64, Option<std::time::SystemTime>) {
    match fs::metadata(log) {
        Ok(m) => (m.len(), m.modified().ok()),
        Err(_) => (0, None),
    }
}

/// The same pair as `fingerprint`, read off a handle already open, so the
/// file it is still reading can be compared against whatever the path
/// names now.
pub(crate) fn fingerprint_in(f: &File) -> (u64, Option<std::time::SystemTime>) {
    match f.metadata() {
        Ok(m) => (m.len(), m.modified().ok()),
        Err(_) => (0, None),
    }
}

fn opening_fingerprint(
    before: (u64, Option<std::time::SystemTime>),
    read_offset: u64,
) -> (u64, Option<std::time::SystemTime>) {
    if before == (0, None) {
        before
    } else {
        (read_offset, before.1)
    }
}

/// One tree's write lock, held for as long as this value lives (`d598`).
/// Dropping it releases the lock, and so does the process dying: the
/// operating system lets go of every lock a dead process held, so there
/// is never a stale lock to clean up by hand.
///
/// It locks `.vivac/lock` and never the log: on Windows a lock taken with
/// `LockFileEx` is mandatory, and a locked log would refuse its readers.
pub struct WriteLock {
    file: File,
    path: PathBuf,
}

impl WriteLock {
    /// Whether this lock is the one that covers `lock_path`. `Store::append`
    /// asks before it writes: a lock is only a lock over the tree whose file
    /// it holds, and taking one tree's lock to write another's would look
    /// exactly like holding no lock at all (`f602`).
    pub fn covers(&self, lock_path: &Path) -> bool {
        self.path == lock_path
    }
}

impl Drop for WriteLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// Takes the lock at `path`, retrying until `deadline`. A handoff is
/// microseconds, so it yields for `LOCK_SPIN` before it starts sleeping.
pub(crate) fn lock_with_deadline(
    path: &Path,
    deadline: std::time::Duration,
) -> Result<WriteLock, Failure> {
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    lock_opened_with_deadline(file, path, deadline)
}

/// Accepts an already authorized handle without reopening its path.
pub(crate) fn lock_opened_with_deadline(
    file: File,
    path: &Path,
    deadline: std::time::Duration,
) -> Result<WriteLock, Failure> {
    let start = std::time::Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => {
                return Ok(WriteLock {
                    file,
                    path: path.to_path_buf(),
                })
            }
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
        }
        let waited = start.elapsed();
        if waited >= deadline {
            return Err(Failure::busy(deadline));
        }
        if waited < LOCK_SPIN {
            std::thread::yield_now();
        } else {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

/// The `id` of line 1 of `<root>/.vivac/events`, without folding the rest of
/// the log. An empty log, an unreadable file or a first line that will not
/// parse all come back `None`; the caller decides what that means.
pub fn first_event_id(root: &Path) -> Option<String> {
    let f = File::open(root.join(DIR).join(LOG)).ok()?;
    let mut line = String::new();
    BufReader::new(f).read_line(&mut line).ok()?;
    if line.trim().is_empty() {
        return None;
    }
    let e: crate::event::Event = serde_json::from_str(line.trim_end()).ok()?;
    Some(e.id)
}

pub(crate) fn first_event_id_in(file: &File) -> Result<Option<String>, Failure> {
    let mut reader = file.try_clone()?;
    let position = reader.stream_position()?;
    reader.seek(SeekFrom::Start(0))?;
    let result = (|| {
        let mut line = String::new();
        BufReader::new((&mut reader).take((CAPTURE_LINE_LIMIT + 1) as u64)).read_line(&mut line)?;
        if line.is_empty() {
            return Ok(None);
        }
        if line.len() > CAPTURE_LINE_LIMIT {
            return Err(Failure::usage(
                "The event log's first record exceeds the supported limit.",
            ));
        }
        let event: crate::event::Event = serde_json::from_str(line.trim_end())
            .map_err(|_| Failure::usage("The event log's first record is unreadable."))?;
        Ok(Some(event.id))
    })();
    reader.seek(SeekFrom::Start(position))?;
    result
}

pub(crate) fn same_log(first: &File, second: &File) -> std::io::Result<bool> {
    Ok(log_identity(first)? == log_identity(second)?)
}

impl Store {
    pub(crate) fn load_for_opening(&mut self) -> Result<OpeningFold, Failure> {
        let file = File::open(self.log())?;
        self.fold_opening_in(file, true)
    }

    pub(crate) fn fold_opening_authoritative(&mut self) -> Result<OpeningFold, Failure> {
        let file = File::open(self.log())?;
        self.fold_opening_in(file, false)
    }

    fn fold_opening_in(
        &mut self,
        mut file: File,
        keep_cursor: bool,
    ) -> Result<OpeningFold, Failure> {
        let before = fingerprint_in(&file);
        file.seek(SeekFrom::Start(0))?;
        let mut tree = crate::model::Tree::default();
        let mut read_offset = 0;
        let mut last_line_start = 0;
        let mut reader = OpeningReader {
            reader: &file,
            prefix: OpeningPrefix::default(),
        };
        tree.broken_lines = visit_event_lines(
            &mut BufReader::with_capacity(OPENING_READ_BYTES, &mut reader),
            false,
            |line| match serde_json::from_str::<crate::event::Event<crate::event::BorrowedText<'_>>>(
                line,
            ) {
                Ok(event) => {
                    tree.apply(
                        event.seq,
                        event.ts.0.as_ref(),
                        event.lane.0.as_ref(),
                        &event.payload,
                    );
                    true
                }
                Err(_) => false,
            },
            |bytes| {
                last_line_start = read_offset;
                read_offset += bytes.len() as u64;
            },
        )?;
        let prefix = reader.prefix;
        tree.sort_nodes();
        let seen = opening_fingerprint(before, read_offset);
        let checkpoint = if keep_cursor && prefix.offset == read_offset {
            opening_checkpoint(&mut file, read_offset, last_line_start).ok()
        } else {
            None
        };
        validate_opening_file(&file, &self.log())?;
        if let Some(checkpoint) = checkpoint {
            self.capture_log = Some(CaptureLog {
                identity: log_identity(&file).ok(),
                reader: file,
                checkpoint,
                rejected: false,
                opening_prefix: Some(prefix),
            });
        } else {
            self.capture_log = None;
            #[cfg(windows)]
            self.retain_log_reader(&file);
        }
        Ok((tree, seen))
    }

    #[cfg(windows)]
    pub(crate) fn needs_log_refold(&self) -> bool {
        self.needs_refold
    }

    #[cfg(windows)]
    pub(crate) fn has_log_reader(&self) -> bool {
        self.log_reader.is_some()
    }

    #[cfg(windows)]
    pub(crate) fn reader_changed(&mut self, file: &File) -> std::io::Result<bool> {
        match self.reader_identity {
            Some(old) => match log_identity(file) {
                Ok(identity) => Ok(identity != old),
                Err(error) => {
                    self.needs_refold = true;
                    Err(error)
                }
            },
            None => Ok(false),
        }
    }

    /// Retains only a reader whose bytes have just supplied the authoritative fold.
    #[cfg(windows)]
    pub(crate) fn retain_log_reader(&mut self, file: &File) {
        match log_identity(file)
            .and_then(|identity| file.try_clone().map(|reader| (identity, reader)))
        {
            Ok((identity, reader)) => {
                self.log_reader = Some(reader);
                self.reader_identity = Some(identity);
            }
            Err(_) => {
                self.log_reader = None;
                self.reader_identity = None;
            }
        }
        self.needs_refold = false;
    }

    #[cfg(windows)]
    pub(crate) fn read_authoritative(
        &mut self,
    ) -> Result<(Vec<crate::event::Event>, usize), Failure> {
        let path = self.log();
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !self.log_present => {
                return Ok((Vec::new(), 0));
            }
            Err(error) => return Err(error.into()),
        };
        let read = crate::index::read_tracked_in(&file, &path, 0)?;
        self.retain_log_reader(&file);
        Ok((read.events, read.broken + usize::from(read.unterminated)))
    }

    pub(crate) fn fold_for_capture(&mut self) -> Result<crate::model::Tree, Failure> {
        let file = File::open(self.log())?;
        let mut tree = crate::model::Tree::default();
        let mut checkpoint = CaptureCheckpoint::default();
        let broken = visit_events_observed(
            &mut BufReader::new(&file),
            true,
            |event| {
                tree.apply(event.seq, &event.ts, &event.lane, &event.payload);
            },
            |bytes| checkpoint.observe(bytes),
        )?;
        tree.broken_lines = broken;
        tree.sort_nodes();
        let identity = log_identity(&file).ok();
        self.capture_log = Some(CaptureLog {
            reader: file,
            identity,
            checkpoint,
            rejected: false,
            opening_prefix: None,
        });
        #[cfg(windows)]
        {
            self.log_reader = None;
            self.reader_identity = None;
            self.needs_refold = false;
        }
        Ok(tree)
    }

    pub(crate) fn refresh_opening(
        &mut self,
        lock: &WriteLock,
        changed_date_without_growth: bool,
    ) -> Result<Vec<crate::event::Event>, Failure> {
        if !lock.covers(&self.lock_path()) {
            return Err(capture_reload_error().into());
        }
        let capture = self.capture_log.as_mut().ok_or_else(capture_reload_error)?;
        let retained = capture
            .opening_prefix
            .as_ref()
            .ok_or_else(capture_reload_error)?;
        if retained.offset != capture.checkpoint.offset {
            return Err(capture_reload_error().into());
        }
        let mut prefix = OpeningPrefix::default();
        prefix.extend_to(&mut capture.reader, retained.offset)?;
        if prefix.digest.clone().finalize() != retained.digest.clone().finalize() {
            capture.rejected = true;
            return Err(capture_reload_error().into());
        }
        let events = self.refresh_capture(lock, changed_date_without_growth)?;
        let capture = self.capture_log.as_mut().ok_or_else(capture_reload_error)?;
        prefix.extend_to(&mut capture.reader, capture.checkpoint.offset)?;
        capture.opening_prefix = Some(prefix);
        Ok(events)
    }

    pub(crate) fn refresh_capture(
        &mut self,
        lock: &WriteLock,
        changed_date_without_growth: bool,
    ) -> Result<Vec<crate::event::Event>, Failure> {
        if !lock.covers(&self.lock_path()) {
            return Err(capture_reload_error().into());
        }
        let path = self.log();
        let capture = self.capture_log.as_mut().ok_or_else(capture_reload_error)?;
        if changed_date_without_growth {
            capture.rejected = true;
            return Err(capture_reload_error().into());
        }
        match capture.refresh(&path) {
            Ok(events) => Ok(events),
            Err(error) => {
                capture.rejected = true;
                let kind = match error {
                    Failure::Io(error) => error.kind(),
                    _ => std::io::ErrorKind::Other,
                };
                Err(std::io::Error::new(kind, capture_reload_error().to_string()).into())
            }
        }
    }

    pub(crate) fn capture_seen(&self) -> Result<(u64, Option<std::time::SystemTime>), Failure> {
        let capture = self.capture_log.as_ref().ok_or_else(capture_reload_error)?;
        Ok((
            capture.checkpoint.offset,
            capture.reader.metadata()?.modified().ok(),
        ))
    }

    /// Opens existing authority without rebuilding configuration or derived files.
    pub(crate) fn open_strict(root: PathBuf) -> Result<Store, Failure> {
        let config = fs::read_to_string(root.join(DIR).join(CONFIG))
            .map_err(|error| unreadable_config(Failure::Io(error)))
            .and_then(|text| read_config(&text).map_err(unreadable_config))?;
        if !fs::metadata(root.join(DIR).join(LOG))?.is_file() {
            return Err(Failure::Io(std::io::Error::other(
                "Agent custody requires an existing event log.",
            )));
        }
        Ok(Store {
            root,
            config,
            log_present: true,
            capture_log: None,
            #[cfg(windows)]
            log_reader: None,
            #[cfg(windows)]
            reader_identity: None,
            #[cfg(windows)]
            needs_refold: false,
        })
    }

    pub fn open(root: PathBuf) -> Result<Store, Failure> {
        let p = root.join(DIR).join(CONFIG);
        let config = match fs::read_to_string(&p) {
            Ok(s) => read_config(&s).map_err(unreadable_config)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // A `.vivac/` with no config comes from an earlier version or a
                // half-finished delete. Fill it in rather than fail: the tree,
                // which is what matters, lives in `events`. `d444`: if the log
                // already carries a pillar, a rule or a lane, the regenerated
                // config is born locked to whichever of those sentences the
                // log backs up -- deleting one file must never hand an older
                // release a config that looks readable over a tree it is not.
                //
                // `d952`: and it is born closed to other projects. Whether
                // the tree shared lives only in the file that is gone, and
                // opening by mistake is a leak nobody can take back -- the
                // other project has already read it -- while closing by
                // mistake shows in `vivac share` and one `vivac share on`
                // undoes it. It says so, since it is a change nobody asked
                // for.
                let c = Config {
                    version: regenerated_version(&root),
                    share: Some(false),
                    ..Config::new_seeded()
                };
                write_config(&root, &c)?;
                eprintln!(
                    "  .vivac/config was missing, so vivac rebuilt it from the log, with a new
  project id. A rebuilt config keeps what this project knows to itself:
  other projects on this machine do not find it.
  To share it again, from a terminal:  vivac share on"
                );
                c
            }
            // Any other read error -- invalid UTF-8, permission denied, a
            // directory in its place -- is a config that exists and cannot be
            // read, not a missing one: regenerating it would hand the tree a
            // new project id, so it fails and writes nothing (`f941`).
            Err(e) => return Err(unreadable_config(Failure::Io(e))),
        };
        let log_present = root.join(DIR).join(LOG).is_file();
        Ok(Store {
            root,
            config,
            log_present,
            capture_log: None,
            #[cfg(windows)]
            log_reader: None,
            #[cfg(windows)]
            reader_identity: None,
            #[cfg(windows)]
            needs_refold: false,
        })
    }

    /// Opens a tree to read it from a project that is not it (`d952`).
    /// Unlike [`Store::open`] this never writes: a missing config is not
    /// rebuilt inside a project nobody here is working in. Until that
    /// project rebuilds its own, it reads as closed -- the same answer the
    /// config it will rebuild gives -- so the caller's `closed_to` leaves
    /// it alone. A folder with no `.vivac/` at all is not a tree that hides,
    /// it is one that is gone, and fails as `open` always did. Every other
    /// failure is `open`'s.
    pub fn open_from_elsewhere(root: PathBuf) -> Result<Store, Failure> {
        if !root.join(DIR).is_dir() {
            return Err(Failure::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "there is no .vivac/ in that folder any more",
            )));
        }
        let p = root.join(DIR).join(CONFIG);
        let config = match fs::read_to_string(&p) {
            Ok(s) => read_config(&s).map_err(unreadable_config)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config {
                share: Some(false),
                ..Config::new_seeded()
            },
            Err(e) => return Err(unreadable_config(Failure::Io(e))),
        };
        let log_present = root.join(DIR).join(LOG).is_file();
        Ok(Store {
            root,
            config,
            log_present,
            capture_log: None,
            #[cfg(windows)]
            log_reader: None,
            #[cfg(windows)]
            reader_identity: None,
            #[cfg(windows)]
            needs_refold: false,
        })
    }

    /// For a `.vivac/` that does not exist yet. `f566`: `init` on one that
    /// already does calls `open` instead, so this always writes a fresh
    /// config -- calling it over an existing tree would hand it a new
    /// `project_id` and drop `d444`'s lock back to `1`.
    ///
    /// Built whole through `build_fresh` (`f735`): `config`, `events` and
    /// `.gitignore` all land in a sibling temporary directory before it is
    /// ever renamed onto `root/.vivac`, so a reader resolving this folder
    /// mid-plant sees either nothing yet or the finished tree, never a
    /// directory that exists but holds none of the three. When `d` is
    /// already there -- an empty or hollow `.vivac/`, which `d734` lets
    /// `init` plant straight over -- `build_fresh` calls back `Ok(false)`
    /// without touching anything, and this falls back to the same three
    /// writes, in the same order, `create` has always done in place: there
    /// is no fresh appearance left to make atomic once the folder already
    /// exists.
    pub fn create(root: &Path) -> std::io::Result<Store> {
        let d = root.join(DIR);
        let config = Config::new_seeded();
        let built = build_fresh(&d, |tmp_dir| {
            write_config_into(tmp_dir, &config)?;
            File::create(tmp_dir.join(LOG))?;
            write_gitignore(tmp_dir)
        })?;
        if !built {
            fs::create_dir_all(&d)?;
            write_config(root, &config)?;
            if !d.join(LOG).exists() {
                File::create(d.join(LOG))?;
            }
            write_gitignore(&d)?;
        }
        Ok(Store {
            root: root.to_path_buf(),
            config,
            log_present: true,
            capture_log: None,
            #[cfg(windows)]
            log_reader: None,
            #[cfg(windows)]
            reader_identity: None,
            #[cfg(windows)]
            needs_refold: false,
        })
    }

    pub fn log(&self) -> PathBuf {
        self.root.join(DIR).join(LOG)
    }

    pub fn index_path(&self) -> PathBuf {
        self.root.join(DIR).join(INDEX)
    }

    pub fn lock_path(&self) -> PathBuf {
        self.root.join(DIR).join(LOCK)
    }

    /// Takes this tree's write lock (`d598`), waiting for another writer
    /// for up to five seconds. Hold it from the moment the tree is brought
    /// up to date until the append is done.
    pub fn lock_for_write(&self) -> Result<WriteLock, Failure> {
        lock_with_deadline(&self.lock_path(), LOCK_DEADLINE)
    }

    /// Opens (`true`) or closes (`false`) this tree to other projects
    /// (`d916`). Under the write lock, and from the config as it is on disk
    /// now rather than the one this store opened with, so a `version` another
    /// process just raised is not written back over. Closing writes
    /// `share: false`; opening removes the field. Neither touches the log or
    /// the index.
    pub fn set_sharing(&mut self, shares: bool) -> Result<(), Failure> {
        let _lock = self.lock_for_write()?;
        let raw = fs::read_to_string(self.root.join(DIR).join(CONFIG))?;
        let mut fresh = read_config(&raw)?;
        fresh.share = if shares { None } else { Some(false) };
        write_config_atomic(&self.root, &fresh)?;
        self.config = fresh;
        Ok(())
    }

    pub fn set_allow_insecure_artifacts(
        &mut self,
        lock: &WriteLock,
        enabled: bool,
    ) -> Result<(), Failure> {
        if !lock.covers(&self.lock_path()) {
            return Err(Failure::Io(std::io::Error::other(
                "write lock does not cover this tree",
            )));
        }
        let raw = fs::read_to_string(self.root.join(DIR).join(CONFIG))?;
        let mut fresh = read_config(&raw)?;
        fresh.allow_insecure_artifacts = Some(enabled);
        write_config_atomic(&self.root, &fresh)?;
        self.config = fresh;
        Ok(())
    }
}

fn write_config(root: &Path, c: &Config) -> std::io::Result<()> {
    write_config_into(&root.join(DIR), c)
}

/// `write_config`, given the `.vivac/` directory itself rather than its
/// parent: the shape `build_fresh`'s `fill` needs, since the directory it
/// hands back while planting a tree fresh is a temporary sibling, not
/// `root.join(DIR)` yet.
fn write_config_into(vivac_dir: &Path, c: &Config) -> std::io::Result<()> {
    replace_whole(
        &vivac_dir.join(CONFIG),
        &vivac_dir.join("config.tmp"),
        &config_bytes(c)?,
    )
}

/// The text `config` holds: pretty JSON and a newline.
fn config_bytes(c: &Config) -> std::io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_string_pretty(c)?.into_bytes();
    bytes.push(b'\n');
    Ok(bytes)
}

/// `d444`'s own protection: the config is written to a sibling temporary
/// file and renamed over the real one, never edited in place. A process
/// that dies between the two steps leaves the old config exactly as it
/// was -- there is no window where `config` itself is half-written.
fn write_config_atomic(root: &Path, c: &Config) -> std::io::Result<()> {
    let dir = root.join(DIR);
    replace_whole(
        &dir.join(CONFIG),
        &dir.join("config.tmp"),
        &config_bytes(c)?,
    )
}

/// What an unreadable `config` says it is (`f941`): the bare parser error
/// told nobody which file it came from, or that the log was untouched. The
/// newer-vivac refusal and every other kind of failure pass through as they
/// were.
fn unreadable_config(failure: Failure) -> Failure {
    match failure {
        Failure::Io(e) => Failure::Io(std::io::Error::other(format!(
            ".vivac/config cannot be read ({e}), so this tree cannot be opened. The log in \
             .vivac/events is untouched and nothing was written. Moving the file aside lets \
             vivac rebuild it from the log, with a new project id and closed to other \
             projects: vivac share on opens it again."
        ))),
        other => other,
    }
}

/// Reads discovery permission from an already opened store without repairing it.
pub(crate) fn discovery_config_in(directory: &cap_std::fs::Dir) -> Result<Option<Config>, Failure> {
    use crate::artifacts::files;
    const LIMIT: u64 = 64 * 1024;
    let refused = || Failure::Model("A local repository source could not be checked.".into());
    let read = || -> Result<Option<Config>, Failure> {
        let file = match files::regular(directory, CONFIG) {
            Ok(file) => file,
            Err(Failure::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        files::require_single_link(&file)?;
        if file.metadata()?.len() > LIMIT {
            return Err(refused());
        }
        let mut raw = String::new();
        file.take(LIMIT + 1).read_to_string(&mut raw)?;
        if raw.len() as u64 > LIMIT {
            return Err(refused());
        }
        read_config(&raw).map(Some)
    };
    read().map_err(|_| refused())
}

/// Parses `config`'s text into a `Config`, refusing the two shapes of
/// `version` `t411` §27 gives a name to before letting `serde_json` see the
/// rest: a non-negative integer that is not `1`, or a string that is not
/// `d444`'s own sentence. Every other shape -- absent, negative, a float, an
/// object, `null` -- is left to `Config`'s own `Deserialize`, which fails
/// exactly as it did before `d444`.
fn read_config(raw: &str) -> Result<Config, Failure> {
    let v: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| Failure::Io(std::io::Error::other(e)))?;
    check_config_version(v.get("version"))?;
    serde_json::from_value(v).map_err(|e| Failure::Io(std::io::Error::other(e)))
}

fn check_config_version(version: Option<&serde_json::Value>) -> Result<(), Failure> {
    match version {
        Some(serde_json::Value::Number(n)) => match n.as_u64() {
            Some(1) => Ok(()),
            Some(other) => Err(Failure::newer_vivac(format!(
                "This tree was written by a newer vivac: its config has version {other}, \
                 which this version does not know. Update vivac to read it. A session or \
                 vivac web opened before an update keeps the old vivac until it restarts. \
                 Nothing was written."
            ))),
            // Negative or non-integer: not one of the two known shapes, and
            // not a value worth a friendly message either. Falls through to
            // the generic config-read failure, same as before `d444`.
            None => Ok(()),
        },
        Some(serde_json::Value::String(s)) if s == LOCK_SENTENCE => Ok(()),
        Some(serde_json::Value::String(s)) if s == LANE_SENTENCE => Ok(()),
        Some(serde_json::Value::String(s)) if s == AGENT_SENTENCE => Ok(()),
        Some(serde_json::Value::String(s)) if s == AGENT_AUTOMATION_SENTENCE => Ok(()),
        Some(serde_json::Value::String(s)) if s == ARTIFACT_SENTENCE => Ok(()),
        Some(serde_json::Value::String(s)) if s == ARTIFACT_POLICY_SENTENCE => Ok(()),
        Some(serde_json::Value::String(s)) => Err(Failure::newer_vivac(format!(
            "This tree was written by a newer vivac: its config says {s:?}. Update vivac \
             to read it. A session or vivac web opened before an update keeps the old \
             vivac until it restarts. Nothing was written."
        ))),
        _ => Ok(()),
    }
}

/// The rare path `Store::open` takes when `config` itself is missing: which
/// sentence, if any, the log already backs up. Reads the whole log --
/// something no ordinary read ever pays for -- because a vanished config is
/// itself the unusual case, and regenerating one that looks readable by any
/// release over a tree that already governs something, or already holds a
/// lane, would undo the very lock `d444` and `t594` §2.6 exist to keep.
///
/// A lane wins over a pillar or a rule when a log somehow carries both: 0.12
/// reads both sentences, so a tree that holds pillars and lanes still says
/// this one and loses nothing, and there is no third sentence for "both" to
/// pick instead.
fn regenerated_version(root: &Path) -> ConfigVersion {
    let Ok(f) = File::open(root.join(DIR).join(LOG)) else {
        return ConfigVersion::One;
    };
    let mut governed = false;
    let mut lanes = false;
    let mut agents = false;
    let mut automatic_agents = false;
    let mut artifacts = false;
    let mut artifact_policy = false;
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        match v["payload"]["type"].as_str() {
            Some("artifact.captured_v3")
            | Some("artifact.bundle_captured_v3")
            | Some("artifact.sqlite_application_captured_v2") => artifact_policy = true,
            Some("lane.declared") | Some("lane.claimed") => lanes = true,
            Some("artifact.captured")
            | Some("artifact.bundle_captured")
            | Some("artifact.captured_v2")
            | Some("artifact.bundle_captured_v2")
            | Some("artifact.sqlite_application_captured") => artifacts = true,
            Some("agent.automation.configured") => automatic_agents = true,
            Some("agent.recorded") if v["payload"]["definition"]["prompt"].is_object() => {
                automatic_agents = true
            }
            Some(tag) if tag.starts_with("agent.") => agents = true,
            Some("node.created")
                if matches!(v["payload"]["kind"].as_str(), Some("pillar") | Some("rule")) =>
            {
                governed = true;
            }
            _ => {}
        }
    }
    if artifact_policy {
        ConfigVersion::ArtifactPolicy
    } else if artifacts {
        ConfigVersion::Artifacts
    } else if automatic_agents {
        ConfigVersion::AgentAutomation
    } else if agents {
        ConfigVersion::Agents
    } else if lanes {
        ConfigVersion::Lanes
    } else if governed {
        ConfigVersion::Locked
    } else {
        ConfigVersion::One
    }
}

/// `config`'s version, read directly and without writing anything: `None`
/// for a tree with no config at all, or one this release cannot make sense
/// of. `Store::open` would fill a missing one in, and that write is exactly
/// what a caller that must never write -- `setup`'s own `--dry-run` -- is
/// not allowed to trigger just by asking what version a tree is on
/// (`t594`).
pub(crate) fn peek_config_version(root: &Path) -> Option<ConfigVersion> {
    let raw = fs::read_to_string(root.join(DIR).join(CONFIG)).ok()?;
    read_config(&raw).ok().map(|c| c.version)
}

/// What an append left behind: the events as written, plus where the last
/// of them begins and where the file now ends. A caller that keeps a tree
/// in memory needs those two numbers to stay current without reading back
/// what it just wrote -- and reading it back is not free: opening the log
/// again right after writing it costs about six milliseconds a write on
/// this machine, more than the whole write budget (`f599`).
pub struct Appended {
    pub events: Vec<crate::event::Event>,
    /// The log's length right before this append, so a caller can tell
    /// whether these lines are a clean continuation of what it already
    /// folded, or landed behind bytes it never saw (`f599`).
    pub previous_len: u64,
    pub last_line_offset: u64,
    pub end_offset: u64,
}

#[cfg(test)]
std::thread_local! {
    static APPEND_PROFILE: std::cell::RefCell<Option<(std::time::Instant, [std::time::Duration; 6])>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn append_profile_start() {
    APPEND_PROFILE.with(|profile| {
        if let Some((last, _)) = profile.borrow_mut().as_mut() {
            *last = std::time::Instant::now();
        }
    });
}

#[cfg(test)]
fn append_profile_step(index: usize) {
    APPEND_PROFILE.with(|profile| {
        if let Some((last, phases)) = profile.borrow_mut().as_mut() {
            let now = std::time::Instant::now();
            phases[index] += now.duration_since(*last);
            *last = now;
        }
    });
}

#[cfg(test)]
pub(crate) fn profile_append<T>(f: impl FnOnce() -> T) -> (T, [std::time::Duration; 6]) {
    APPEND_PROFILE.with(|profile| {
        assert!(profile.borrow().is_none());
        *profile.borrow_mut() = Some((std::time::Instant::now(), [std::time::Duration::ZERO; 6]));
    });
    let result = f();
    let phases = APPEND_PROFILE.with(|profile| profile.borrow_mut().take().unwrap().1);
    (result, phases)
}

impl Store {
    /// Reads the whole log. An unreadable line **does not abort**: it is
    /// counted and skipped. A half-written log has to stay readable, or the
    /// tool that keeps the thread becomes the one that loses it.
    ///
    /// One case refuses instead of skipping: `t411` §13, a line that is
    /// well-formed JSON but names an event type or a node kind this version
    /// does not know. That line was written by a newer vivac, and reading
    /// past it in silence would mean acting on a tree this version cannot
    /// actually see all of.
    pub fn read_all(&self) -> Result<(Vec<crate::event::Event>, usize), Failure> {
        read_all_from(&self.log())
    }

    /// Appends events at the end. One line per event, rewriting nothing.
    ///
    /// This is the critical path of the agent's turn: a p99 < 5 ms budget.
    /// That is why there is no `fsync` (`d946`). Measured on the spinning
    /// disk where trees live, `sync_data` took each append from about 1 ms
    /// to 21 ms at the median, and on Linux it took the end-to-end p99 from
    /// 2 ms to between 15 and 62; on an NVMe drive it cost 0.6 ms, so the
    /// cost is the disk's, not the system's. What a power cut can take is
    /// the last seconds the system had not written yet -- the same seconds
    /// it takes from every other file in the working copy -- and a reader
    /// skips whatever it leaves torn, zeroed or unreadable (`f939`). It opens
    /// in `append` mode, which makes each single-line write atomic. Atomic
    /// lines do not make two writers agree on `seq` and `num`, though: the
    /// write lock is an argument here, not a convention a caller could
    /// forget or take twice. Without one this does not compile, and
    /// `lock.covers` refuses one taken on another tree's `.vivac/lock`
    /// (`f602`).
    ///
    /// `lane` is an argument for the same reason: which thread this write
    /// signs as is a fact about *this* write, not a property of the folder
    /// where it lands, and a `Store` that carried it as a field could be
    /// asked to sign with whatever it happened to be left holding
    /// (`f608`, third time -- the write lock in task 1, the tree's own
    /// lane in task 6, and this one). `Ctx` is the only place that ever
    /// knew which lane it was; now it is also the only place that can
    /// forget.
    ///
    /// `tree_already_governed` is `d444`'s own check, paid before any of
    /// `body` reaches disk: the config locks in place, first, so a process
    /// that dies between the two leaves an unlocked config over a tree with
    /// no pillar and no rule, which is harmless.
    ///
    /// Returns the events as written and where their bytes landed, so a
    /// caller that keeps the tree in memory applies exactly those and never
    /// stamps them a second time (`f590`), and a caller that keeps a
    /// resident tree never has to read the log back to learn where its own
    /// write landed (`f599`).
    pub fn append(
        &mut self,
        lock: &WriteLock,
        lane: &str,
        body: Vec<crate::event::Body>,
        from_seq: u64,
        tree_already_governed: bool,
    ) -> std::io::Result<Appended> {
        if !lock.covers(&self.lock_path()) {
            return Err(std::io::Error::other("write lock does not cover this tree"));
        }
        if self
            .capture_log
            .as_ref()
            .is_some_and(|capture| capture.rejected || capture.identity.is_none())
        {
            return Err(capture_reload_error());
        }
        #[cfg(windows)]
        if self.needs_refold {
            return Err(std::io::Error::other(
                "The event log requires a fresh authoritative fold before writing.",
            ));
        }
        #[cfg(test)]
        append_profile_start();
        let mut buf = String::with_capacity(256 * body.len());
        let mut written = Vec::with_capacity(body.len());
        let mut last_line_start = 0usize;
        for (i, c) in body.into_iter().enumerate() {
            let e = crate::event::Event {
                seq: from_seq + i as u64 + 1,
                id: id::ulid(),
                ts: clock::now_rfc3339(),
                actor: self.config.actor.clone(),
                lane: lane.to_string(),
                payload: c,
            };
            last_line_start = buf.len();
            buf.push_str(&serde_json::to_string(&e).map_err(std::io::Error::other)?);
            buf.push('\n');
            written.push(e);
        }
        // `f604`: a crash mid-write can leave the log's last line with no
        // closing `\n`. Opening in `append` mode writes straight behind
        // whatever is already there, so without this the next write glues
        // its own first line onto the torn one -- and the merged line
        // fails to parse, taking that first line down with the one
        // already lost. Checked with one seek and one byte read from the
        // log's own end, never a read of what came before it, so the cost
        // stays flat as the log grows: `append`'s budget is p99 < 5 ms.
        #[cfg(test)]
        append_profile_step(0);
        let opened = (|| -> std::io::Result<(File, u64, bool)> {
            let mut options = OpenOptions::new();
            options.read(true).create(!self.log_present).append(true);
            #[cfg(windows)]
            if self.log_reader.is_some() || self.capture_log.is_some() {
                use std::os::windows::fs::OpenOptionsExt;
                // Append rights plus read attributes, without read data.
                options.access_mode(0x0012_0194);
            }
            let mut f = options.open(self.log())?;
            #[cfg(test)]
            append_profile_step(1);
            let previous_len = f.metadata()?.len();
            #[cfg(test)]
            append_profile_step(2);
            if let Some(capture) = &self.capture_log {
                capture.verify_writer(&f, previous_len)?;
                if previous_len != capture.checkpoint.offset {
                    return Err(capture_reload_error());
                }
            }
            #[cfg(windows)]
            if let Some(reader) = self.log_reader.as_mut() {
                if Some(log_identity(&f)?) != self.reader_identity
                    || reader.metadata()?.len() != previous_len
                {
                    return Err(std::io::Error::other(
                        "The event log changed identity; a fresh authoritative fold is required.",
                    ));
                }
            }
            let needs_newline_first = if self.log_present && previous_len > 0 {
                let tail = if let Some(capture) = self.capture_log.as_mut() {
                    &mut capture.reader
                } else {
                    #[cfg(windows)]
                    let tail = self.log_reader.as_mut().unwrap_or(&mut f);
                    #[cfg(not(windows))]
                    let tail = &mut f;
                    tail
                };
                tail.seek(SeekFrom::End(-1))?;
                let mut last = [0u8; 1];
                tail.read_exact(&mut last)?;
                last[0] != b'\n'
            } else {
                false
            };
            #[cfg(test)]
            append_profile_step(3);
            Ok((f, previous_len, needs_newline_first))
        })();
        let (mut f, previous_len, needs_newline_first) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                if let Some(capture) = &mut self.capture_log {
                    capture.rejected = true;
                }
                #[cfg(windows)]
                if self.log_reader.is_some() {
                    self.needs_refold = true;
                }
                return Err(error);
            }
        };
        if needs_newline_first
            && self.capture_log.as_ref().is_some_and(|capture| {
                capture.checkpoint.offset - capture.checkpoint.line_start
                    >= CAPTURE_LINE_LIMIT as u64
            })
        {
            if let Some(capture) = &mut self.capture_log {
                capture.rejected = true;
            }
            return Err(capture_reload_error());
        }
        self.lock_if_needed(
            written.iter().map(|event| &event.payload),
            tree_already_governed,
        )?;
        let prefix_len: u64 = if needs_newline_first {
            if let Err(error) = f.write_all(b"\n") {
                if let Some(capture) = &mut self.capture_log {
                    capture.rejected = true;
                }
                return Err(error);
            }
            1
        } else {
            0
        };
        if let Err(error) = f.write_all(buf.as_bytes()) {
            if let Some(capture) = &mut self.capture_log {
                capture.rejected = true;
            }
            return Err(error);
        }
        #[cfg(test)]
        append_profile_step(4);
        self.log_present = true;
        if !written.is_empty() {
            mark_write();
        }
        let appended = Appended {
            previous_len,
            last_line_offset: previous_len + prefix_len + last_line_start as u64,
            end_offset: previous_len + prefix_len + buf.len() as u64,
            events: written,
        };
        if let Some(capture) = &mut self.capture_log {
            if !buf.is_empty() {
                capture.checkpoint.offset = previous_len + prefix_len + last_line_start as u64;
                capture
                    .checkpoint
                    .observe(&buf.as_bytes()[last_line_start..]);
            } else if prefix_len != 0 {
                let end = appended.end_offset;
                let digest =
                    hash_log_range(&mut capture.reader, capture.checkpoint.line_start, end)?;
                capture.checkpoint.offset = end;
                capture.checkpoint.digest = digest.finalize().into();
                capture.checkpoint.terminated = true;
            }
        }
        #[cfg(test)]
        {
            append_profile_start();
            drop(f);
            append_profile_step(5);
        }
        Ok(appended)
    }

    /// `d444`: locks the config in place the moment this tree gains its
    /// first pillar or rule -- before the event that creates one is
    /// appended. A no-op once the config is already locked, and a no-op for
    /// every write that neither creates a pillar or a rule nor lands on a
    /// tree that already has one.
    fn lock_if_needed<'a>(
        &mut self,
        body: impl Iterator<Item = &'a crate::event::Body> + Clone,
        tree_already_governed: bool,
    ) -> std::io::Result<()> {
        if self.config.version == ConfigVersion::ArtifactPolicy {
            return Ok(());
        }
        if body.clone().any(|b| {
            matches!(
                b,
                crate::event::Body::ArtifactCapturedV3 { .. }
                    | crate::event::Body::ArtifactBundleCapturedV3 { .. }
                    | crate::event::Body::ArtifactSqliteApplicationCapturedV2 { .. }
            )
        }) {
            self.upgrade_config(ConfigVersion::ArtifactPolicy)?;
            return Ok(());
        }
        if self.config.version != ConfigVersion::Artifacts
            && body.clone().any(|b| {
                matches!(
                    b,
                    crate::event::Body::ArtifactCaptured { .. }
                        | crate::event::Body::ArtifactBundleCaptured { .. }
                        | crate::event::Body::ArtifactCapturedV2 { .. }
                        | crate::event::Body::ArtifactBundleCapturedV2 { .. }
                        | crate::event::Body::ArtifactSqliteApplicationCaptured { .. }
                )
            })
        {
            self.upgrade_config(ConfigVersion::Artifacts)?;
        }
        if self.config.version == ConfigVersion::Artifacts {
            return Ok(());
        }
        if self.config.version != ConfigVersion::AgentAutomation
            && body.clone().any(|b| matches!(b, crate::event::Body::AgentAutomationConfigured { .. }) || matches!(b, crate::event::Body::AgentRecorded { definition, .. } if definition.prompt.is_some()))
        {
            self.upgrade_config(ConfigVersion::AgentAutomation)?;
        }
        if !matches!(
            self.config.version,
            ConfigVersion::Agents | ConfigVersion::AgentAutomation
        ) && body.clone().any(|b| {
            matches!(
                b,
                crate::event::Body::AgentRecorded { .. }
                    | crate::event::Body::AgentBound { .. }
                    | crate::event::Body::AgentDetached { .. }
                    | crate::event::Body::AgentMaterialized { .. }
                    | crate::event::Body::AgentObserved { .. }
            )
        }) {
            self.upgrade_config(ConfigVersion::Agents)?;
        }
        if self.config.version != ConfigVersion::One {
            return Ok(());
        }
        let creates_governance = body.clone().any(|b| {
            matches!(
                b,
                crate::event::Body::NodeCreated {
                    kind: crate::event::Kind::Pillar | crate::event::Kind::Rule,
                    ..
                }
            )
        });
        if !tree_already_governed && !creates_governance {
            return Ok(());
        }
        self.upgrade_config(ConfigVersion::Locked)
    }

    fn upgrade_config(&mut self, target: ConfigVersion) -> std::io::Result<()> {
        if self.config.version.rank() >= target.rank() {
            return Ok(());
        }
        let raw = fs::read_to_string(self.root.join(DIR).join(CONFIG))?;
        let mut fresh = read_config(&raw).map_err(|_| {
            std::io::Error::other("Project configuration cannot be read for a version upgrade.")
        })?;
        if fresh.version.rank() < target.rank() {
            fresh.version = target;
            write_config_atomic(&self.root, &fresh)?;
        }
        self.config = fresh;
        Ok(())
    }

    /// Locks the config in place the moment this tree gains a lane, the same
    /// mechanism `lock_if_needed` uses for a pillar or a rule and by the same
    /// `write_config_atomic`. A no-op once the config already says `Lanes`.
    ///
    /// Takes the write lock as an argument for the same reason `append`
    /// does: without one this does not compile, and `lock.covers` refuses
    /// one taken on another tree's `.vivac/lock` (`f602`) -- `config.tmp`'s
    /// own name is fixed, so it is only safe with nobody else writing at
    /// the same time.
    pub fn lock_lanes_in_config(&mut self, lock: &WriteLock) -> std::io::Result<()> {
        if !lock.covers(&self.lock_path()) {
            return Err(std::io::Error::other("write lock does not cover this tree"));
        }
        if matches!(
            self.config.version,
            ConfigVersion::Lanes
                | ConfigVersion::Agents
                | ConfigVersion::AgentAutomation
                | ConfigVersion::Artifacts
                | ConfigVersion::ArtifactPolicy
        ) {
            return Ok(());
        }
        self.upgrade_config(ConfigVersion::Lanes)
    }
}

/// The read `Store::read_all` runs, taken as a free function of a path
/// rather than a method: `index.rs`'s own tail read (`read_tracked`) keeps a
/// separate implementation for its own reasons (`LOADING.md` §4), but when
/// it hits a line `t411` §13 refuses over, it falls back to a full read from
/// byte zero rather than reconstructing this file's own line count -- and
/// that full read is this function, so the two paths report the very same
/// line number for the very same line.
pub(crate) fn read_all_from(path: &Path) -> Result<(Vec<crate::event::Event>, usize), Failure> {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((vec![], 0)),
        Err(e) => return Err(e.into()),
    };
    let mut reader = BufReader::new(f);
    read_all_in(&mut reader)
}

/// Reads through the caller's handle; it never opens or repairs a path.
pub(crate) fn read_all_in(
    reader: &mut impl BufRead,
) -> Result<(Vec<crate::event::Event>, usize), Failure> {
    let mut events = Vec::new();
    let broken = visit_events(reader, false, |event| events.push(event))?;
    Ok((events, broken))
}

/// Reads repository identity without retaining provenance text or opening files.
pub(crate) fn repository_identity_in(
    reader: &mut impl BufRead,
) -> Result<(String, Vec<String>), Failure> {
    use std::collections::{BTreeMap, BTreeSet};

    let refused = || Failure::Model("A local repository source could not be checked.".into());
    let mut identity = None;
    let mut lanes = BTreeMap::new();
    let broken = visit_events(reader, true, |event| {
        if identity.is_none() {
            identity = Some(event.id);
        }
        if let crate::event::Body::LaneDeclared { repos, .. } = event.payload {
            let roots: Vec<String> = repos.into_iter().filter_map(|repo| repo.root).collect();
            lanes.insert(event.lane, roots);
        }
    })
    .map_err(|_| refused())?;
    if broken != 0 {
        return Err(refused());
    }
    let identity = identity.ok_or_else(refused)?;
    let roots: BTreeSet<String> = lanes.into_values().flatten().collect();
    Ok((identity, roots.into_iter().collect()))
}

fn visit_events(
    reader: &mut impl BufRead,
    bounded: bool,
    accept: impl FnMut(crate::event::Event),
) -> Result<usize, Failure> {
    visit_events_observed(reader, bounded, accept, |_| {})
}

fn visit_events_observed(
    reader: &mut impl BufRead,
    bounded: bool,
    mut accept: impl FnMut(crate::event::Event),
    observe: impl FnMut(&[u8]),
) -> Result<usize, Failure> {
    visit_event_lines(
        reader,
        bounded,
        |line| match serde_json::from_str::<crate::event::Event>(line) {
            Ok(event) => {
                accept(event);
                true
            }
            Err(_) => false,
        },
        observe,
    )
}

fn visit_event_lines(
    reader: &mut impl BufRead,
    bounded: bool,
    mut decode: impl FnMut(&str) -> bool,
    mut observe: impl FnMut(&[u8]),
) -> Result<usize, Failure> {
    let mut broken = 0usize;
    let mut line_no = 0usize;
    let mut raw = if bounded {
        Vec::with_capacity(CAPTURE_LINE_LIMIT + 1)
    } else {
        Vec::new()
    };
    loop {
        raw.clear();
        let n = if bounded {
            (&mut *reader)
                .take((CAPTURE_LINE_LIMIT + 1) as u64)
                .read_until(b'\n', &mut raw)?
        } else {
            reader.read_until(b'\n', &mut raw)?
        };
        if bounded && raw.len() > CAPTURE_LINE_LIMIT {
            return Err(capture_loading_limit());
        }
        if n == 0 {
            break;
        }
        observe(&raw);
        line_no += 1;
        if raw.last() != Some(&b'\n') {
            // An append that stopped mid-write is not a line until it
            // ends -- the same rule `index::read_tracked` follows, so a
            // log the two of them read agrees on what it holds (`f599`).
            if !std::str::from_utf8(&raw).is_ok_and(|line| line.trim().is_empty()) {
                broken += 1;
            }
            break;
        }
        let mut bytes = raw.as_slice();
        if bytes.last() == Some(&b'\n') {
            bytes = &bytes[..bytes.len() - 1];
        }
        if bytes.last() == Some(&b'\r') {
            bytes = &bytes[..bytes.len() - 1];
        }
        // A complete line that is not UTF-8 is a broken line, counted like
        // one that is text and not JSON (`f939`). It is not converted
        // lossily to try to parse it: a corrupted byte could sit inside an
        // id.
        let Ok(line) = std::str::from_utf8(bytes) else {
            broken += 1;
            continue;
        };
        if line.trim().is_empty() {
            continue;
        }
        if bounded && !within_json_limits(line)? {
            broken += 1;
            continue;
        }
        if !decode(line) {
            match crate::event::unknown_reason_for(line) {
                Some(reason) => return Err(newer_vivac_failure(line_no, reason)),
                None => broken += 1,
            }
        }
    }
    Ok(broken)
}

const CAPTURE_LINE_LIMIT: usize = 512 * 1024;
const CAPTURE_JSON_ITEMS: usize = 1024;

fn capture_loading_limit() -> Failure {
    Failure::Model("Artifact capture requires event log lines within its loading limits.".into())
}

struct JsonItems<'a> {
    items: &'a mut usize,
    exceeded: &'a mut bool,
}

impl<'de> serde::de::DeserializeSeed<'de> for JsonItems<'_> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        *self.items += 1;
        if *self.items > CAPTURE_JSON_ITEMS {
            *self.exceeded = true;
            return Err(serde::de::Error::custom(
                "Event log loading limit exceeded.",
            ));
        }
        deserializer.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for JsonItems<'_> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value within the event log loading limits")
    }

    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: serde::de::Error>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while seq
            .next_element_seed(JsonItems {
                items: &mut *self.items,
                exceeded: &mut *self.exceeded,
            })?
            .is_some()
        {}
        Ok(())
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while map
            .next_key_seed(JsonItems {
                items: &mut *self.items,
                exceeded: &mut *self.exceeded,
            })?
            .is_some()
        {
            map.next_value_seed(JsonItems {
                items: &mut *self.items,
                exceeded: &mut *self.exceeded,
            })?;
        }
        Ok(())
    }
}

fn within_json_limits(line: &str) -> Result<bool, Failure> {
    use serde::de::DeserializeSeed;
    let mut items = 0;
    let mut exceeded = false;
    let mut deserializer = serde_json::Deserializer::from_str(line);
    let parsed = JsonItems {
        items: &mut items,
        exceeded: &mut exceeded,
    }
    .deserialize(&mut deserializer)
    .and_then(|()| deserializer.end());
    if exceeded {
        return Err(capture_loading_limit());
    }
    Ok(parsed.is_ok())
}

/// One `seq` two different writes both believed was theirs (`f610`): unlike
/// `num`, whose repeat the fold already tracks with one entry per second
/// claimant, nothing walks the raw log with a line number in hand, and
/// `check` is the only caller that needs one.
pub(crate) struct RepeatedSeq {
    pub(crate) seq: u64,
    pub(crate) first_line: usize,
    pub(crate) second_line: usize,
}

/// What `scan_log` finds: the two log corruptions `check`'s own fold never
/// named before `f604`/`f610`, each with the line number a text editor
/// would show.
pub(crate) struct LogScan {
    pub(crate) repeated_seqs: Vec<RepeatedSeq>,
    /// The log's own last line, when it never got its closing `\n`: a
    /// crash mid-write, or a write that landed behind one and is gone for
    /// good (`f604`). `None` on a log that ends cleanly, or has none.
    pub(crate) torn_tail: Option<usize>,
}

/// A full read of the log for `check` alone, in the shape `read_all_from`
/// already takes: `check` carries no budget of its own, so one pass that
/// finds both of `f604`/`f610`'s corruptions costs less than two separate
/// ones would. A line neither valid JSON nor a readable event is already
/// named by `broken_lines`, so this pass skips it rather than naming it
/// again.
pub(crate) fn scan_log(path: &Path) -> Result<LogScan, Failure> {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LogScan {
                repeated_seqs: Vec::new(),
                torn_tail: None,
            })
        }
        Err(e) => return Err(e.into()),
    };
    let mut reader = BufReader::new(f);
    let mut seen: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    let mut repeated_seqs = Vec::new();
    let mut torn_tail = None;
    let mut line_no = 0usize;
    let mut raw = Vec::new();
    loop {
        raw.clear();
        let n = reader.read_until(b'\n', &mut raw)?;
        if n == 0 {
            break;
        }
        line_no += 1;
        if raw.last() != Some(&b'\n') {
            if !String::from_utf8_lossy(&raw).trim().is_empty() {
                torn_tail = Some(line_no);
            }
            break;
        }
        let Ok(line) = std::str::from_utf8(&raw) else {
            continue;
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(e) = serde_json::from_str::<crate::event::Event>(line) else {
            continue;
        };
        if let Some(&first_line) = seen.get(&e.seq) {
            repeated_seqs.push(RepeatedSeq {
                seq: e.seq,
                first_line,
                second_line: line_no,
            });
        } else {
            seen.insert(e.seq, line_no);
        }
    }
    Ok(LogScan {
        repeated_seqs,
        torn_tail,
    })
}

/// The exact wording of `t411` §13's refusal, for the one line that earned
/// it. `line_no` is 1-based, matching what a text editor would show.
pub(crate) fn newer_vivac_failure(line_no: usize, reason: crate::event::UnknownReason) -> Failure {
    let path = format!("{DIR}/{LOG}");
    let detail = match reason {
        crate::event::UnknownReason::EventType(t) => {
            format!("is an event this version does not know ({t})")
        }
        crate::event::UnknownReason::NodeKind(k) => {
            format!("creates a node of a type this version does not know ({k})")
        }
        crate::event::UnknownReason::Shape(t) => {
            format!("is a {t} event whose fields this version cannot read")
        }
    };
    Failure::newer_vivac(format!(
        "This tree was written by a newer vivac: line {line_no} of {path} {detail}. \
         Update vivac to read it. A session or vivac web opened before an update keeps \
         the old vivac until it restarts. Nothing was written."
    ))
}

impl Store {
    /// Writes already-built events, keeping their original timestamp. Only
    /// `import` uses it: a tree from elsewhere keeps its dates, because
    /// otherwise the migration flattens the only timeline it had. Takes the
    /// write lock as an argument for the same reason `append` does: without
    /// one this does not compile, and `lock.covers` refuses one taken on
    /// another tree's `.vivac/lock` (`f602`).
    pub fn write_raw(
        &self,
        lock: &WriteLock,
        events: &[crate::event::Event],
    ) -> std::io::Result<()> {
        if !lock.covers(&self.lock_path()) {
            return Err(std::io::Error::other("write lock does not cover this tree"));
        }
        let mut buf = String::with_capacity(256 * events.len());
        for e in events {
            buf.push_str(&serde_json::to_string(e).map_err(std::io::Error::other)?);
            buf.push('\n');
        }
        let mut f = OpenOptions::new()
            .create(!self.log_present)
            .append(true)
            .open(self.log())?;
        f.write_all(buf.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insecure_artifact_config_preserves_explicit_consent() {
        let mut value = serde_json::to_value(Config::new_seeded()).unwrap();
        assert!(value.get("allow_insecure_artifacts").is_none());
        assert!(!read_config(&value.to_string())
            .unwrap()
            .allows_insecure_artifacts());
        value["allow_insecure_artifacts"] = serde_json::json!(true);
        let config = read_config(&value.to_string()).unwrap();
        assert!(config.allows_insecure_artifacts());
        assert_eq!(
            serde_json::to_value(config).unwrap()["allow_insecure_artifacts"],
            serde_json::json!(true)
        );
    }

    #[test]
    fn insecure_artifact_config_accepts_only_boolean_or_binary_consent() {
        let base = serde_json::to_value(Config::new_seeded()).unwrap();
        for (input, expected) in [
            (serde_json::Value::Null, serde_json::Value::Null),
            (serde_json::json!(false), serde_json::json!(false)),
            (serde_json::json!(true), serde_json::json!(true)),
            (serde_json::json!(0), serde_json::json!(false)),
            (serde_json::json!(1), serde_json::json!(true)),
        ] {
            let mut value = base.clone();
            value["allow_insecure_artifacts"] = input;
            let config = read_config(&value.to_string()).unwrap();
            assert_eq!(
                config.allows_insecure_artifacts(),
                expected.as_bool() == Some(true)
            );
            assert_eq!(
                serde_json::to_value(config).unwrap()["allow_insecure_artifacts"],
                expected
            );
        }
        for input in [
            serde_json::json!(2),
            serde_json::json!(-1),
            serde_json::json!(1.0),
            serde_json::json!("private-input-sentinel"),
            serde_json::json!([]),
            serde_json::json!({"private-input-sentinel": true}),
        ] {
            let mut value = base.clone();
            value["allow_insecure_artifacts"] = input;
            let error = read_config(&value.to_string()).unwrap_err().message();
            assert!(error.contains("allow_insecure_artifacts"));
            assert!(!error.contains("private-input-sentinel"));
        }
    }

    #[test]
    fn insecure_artifact_config_changes_preserve_fresh_authority_and_event_bytes() {
        let root = std::env::temp_dir().join(format!("vivac-consent-{}", id::ulid()));
        let mut store = Store::create(&root).unwrap();
        let path = root.join(DIR).join(CONFIG);
        let before = fs::read(store.log()).unwrap();
        let mut fresh = Config::new_seeded();
        fresh.version = ConfigVersion::Artifacts;
        fresh.share = Some(false);
        write_config_atomic(&root, &fresh).unwrap();
        let lock = store.lock_for_write().unwrap();
        store.set_allow_insecure_artifacts(&lock, true).unwrap();
        assert!(store.config.allows_insecure_artifacts());
        assert_eq!(store.config.version, fresh.version);
        assert_eq!(store.config.project_id, fresh.project_id);
        assert_eq!(store.config.actor, fresh.actor);
        assert_eq!(store.config.share, fresh.share);
        assert!(Store::open(root.clone())
            .unwrap()
            .config
            .allows_insecure_artifacts());
        store.set_allow_insecure_artifacts(&lock, false).unwrap();
        assert!(!store.config.allows_insecure_artifacts());
        assert_eq!(store.config.allow_insecure_artifacts, Some(false));
        assert_eq!(fs::read(store.log()).unwrap(), before);
        drop(lock);
        let on_disk = fs::read(&path).unwrap();
        Store::open(root.clone()).unwrap();
        assert_eq!(fs::read(path).unwrap(), on_disk);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn insecure_artifact_config_refuses_foreign_locks_and_invalid_fresh_config() {
        let root = std::env::temp_dir().join(format!("vivac-consent-{}", id::ulid()));
        let other = std::env::temp_dir().join(format!("vivac-consent-{}", id::ulid()));
        let mut store = Store::create(&root).unwrap();
        let foreign = Store::create(&other).unwrap();
        let path = root.join(DIR).join(CONFIG);
        let before = fs::read(&path).unwrap();
        let lock = foreign.lock_for_write().unwrap();
        assert!(store.set_allow_insecure_artifacts(&lock, true).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!store.config.allows_insecure_artifacts());
        drop(lock);
        fs::write(&path, b"invalid config").unwrap();
        let lock = store.lock_for_write().unwrap();
        assert!(store.set_allow_insecure_artifacts(&lock, true).is_err());
        assert_eq!(fs::read(path).unwrap(), b"invalid config");
        assert!(!store.config.allows_insecure_artifacts());
        drop(lock);
        drop(store);
        drop(foreign);
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(other).unwrap();
    }

    #[test]
    fn insecure_artifact_config_survives_sharing_and_version_changes_but_not_regeneration() {
        for target in [
            ConfigVersion::Locked,
            ConfigVersion::Lanes,
            ConfigVersion::Agents,
            ConfigVersion::AgentAutomation,
            ConfigVersion::Artifacts,
        ] {
            let root = std::env::temp_dir().join(format!("vivac-consent-{}", id::ulid()));
            let mut store = Store::create(&root).unwrap();
            let lock = store.lock_for_write().unwrap();
            store.set_allow_insecure_artifacts(&lock, true).unwrap();
            match target {
                ConfigVersion::Locked => store.lock_if_needed(std::iter::empty(), true).unwrap(),
                ConfigVersion::Lanes => store.lock_lanes_in_config(&lock).unwrap(),
                ConfigVersion::Agents => store
                    .lock_if_needed(
                        [crate::event::Body::AgentBound {
                            agent: id::ulid(),
                            harness: "codex".into(),
                            path: ".codex/agents/reviewer.toml".into(),
                            baseline: None,
                        }]
                        .iter(),
                        false,
                    )
                    .unwrap(),
                ConfigVersion::AgentAutomation => store
                    .lock_if_needed(
                        [crate::event::Body::AgentAutomationConfigured {
                            node: id::ulid(),
                            enabled: true,
                        }]
                        .iter(),
                        false,
                    )
                    .unwrap(),
                ConfigVersion::Artifacts => store
                    .lock_if_needed([captured_artifact()].iter(), false)
                    .unwrap(),
                ConfigVersion::One | ConfigVersion::ArtifactPolicy => unreachable!(),
            }
            assert_eq!(store.config.version, target);
            assert!(store.config.allows_insecure_artifacts());
            drop(lock);
            store.set_sharing(false).unwrap();
            store.set_sharing(true).unwrap();
            assert!(Store::open(root.clone())
                .unwrap()
                .config
                .allows_insecure_artifacts());
            fs::remove_file(root.join(DIR).join(CONFIG)).unwrap();
            assert!(!Store::open(root.clone())
                .unwrap()
                .config
                .allows_insecure_artifacts());
            drop(store);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn opening_file_validation_rejects_a_replacement_with_an_identical_fingerprint() {
        let root = crate::artifacts::standalone_root("opening-file-identity");
        let store = Store::create(&root).unwrap();
        let path = store.log();
        let bytes = b"Original log bytes\n";
        fs::write(&path, bytes).unwrap();
        let reader = File::open(&path).unwrap();
        let stamp = reader.metadata().unwrap().modified().unwrap();
        let before = fingerprint(&path);
        validate_opening_file(&reader, &path).unwrap();
        replace_whole(&path, &root.join("replacement"), bytes).unwrap();
        OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(stamp))
            .unwrap();
        assert_eq!(fingerprint(&path), before);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_ne!(
            log_identity(&reader).unwrap(),
            log_identity(&File::open(&path).unwrap()).unwrap()
        );
        assert!(validate_opening_file(&reader, &path).is_err());
        drop(reader);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opening_refresh_without_a_retained_prefix_requires_an_authoritative_fold() {
        let root = crate::artifacts::standalone_root("opening-prefix");
        let mut store = Store::create(&root).unwrap();
        store.load_for_opening().unwrap();
        store.capture_log.as_mut().unwrap().opening_prefix = None;
        let before = fs::read(store.log()).unwrap();
        let lock = store.lock_for_write().unwrap();
        assert!(store.refresh_opening(&lock, false).is_err());
        let (tree, _) = store.fold_opening_authoritative().unwrap();
        assert_eq!(tree.seq, 0);
        assert_eq!(fs::read(store.log()).unwrap(), before);
        drop(lock);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opening_fold_keeps_unavailable_metadata_unknown() {
        let stamp = Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(5));
        assert_eq!(opening_fingerprint((32, stamp), 96), (96, stamp));
        assert_eq!(opening_fingerprint((32, None), 96), (96, None));
        assert_eq!(opening_fingerprint((0, stamp), 64), (64, stamp));
        assert_eq!(opening_fingerprint((0, None), 0), (0, None));
        assert_eq!(opening_fingerprint((0, None), 64), (0, None));
    }

    #[test]
    fn capture_without_a_supported_physical_identity_refuses_before_writing() {
        let root = crate::artifacts::standalone_root("capture-identity");
        let mut store = Store::create(&root).unwrap();
        store.fold_for_capture().unwrap();
        store.capture_log.as_mut().unwrap().identity = None;
        let before = fs::read(store.log()).unwrap();
        let config_path = root.join(DIR).join(CONFIG);
        let config = fs::read(&config_path).unwrap();
        let lock = store.lock_for_write().unwrap();
        let refresh = store.refresh_capture(&lock, false);
        let append = store.append(
            &lock,
            crate::lane::MAIN,
            vec![captured_artifact()],
            0,
            false,
        );
        let unchanged =
            fs::read(store.log()).unwrap() == before && fs::read(config_path).unwrap() == config;
        drop(lock);
        drop(store);
        fs::remove_dir_all(root).unwrap();
        assert!(refresh.is_err());
        assert!(append.is_err());
        assert!(unchanged);
    }

    #[test]
    fn bounded_event_visiting_refuses_oversized_lines_before_collecting_them() {
        let input = vec![b' '; 2 * 1024 * 1024];
        let (result, peak) = crate::test_alloc::measure(|| {
            visit_events(&mut std::io::Cursor::new(&input), true, |_| {
                panic!("unexpected event")
            })
        });
        assert!(
            peak <= 2 * 1024 * 1024,
            "line reader allocated {peak} bytes"
        );
        assert!(result.is_err(), "an oversized line was accepted");
    }

    fn repository_identity_event(seq: u64, payload: crate::event::Body) -> crate::event::Event {
        crate::event::Event {
            seq,
            id: format!("{seq:026}"),
            ts: "2026-01-01T00:00:00Z".into(),
            actor: "opaque".into(),
            lane: crate::lane::MAIN.into(),
            payload,
        }
    }

    fn repository_identity_node(seq: u64, why: &str) -> crate::event::Event {
        repository_identity_event(
            seq,
            crate::event::Body::NodeCreated {
                node: format!("{seq:026}"),
                num: seq,
                kind: crate::event::Kind::Task,
                title: "Synthetic work".into(),
                why: why.into(),
                parent: None,
                blocks: false,
                refs: vec![],
                governs: vec![],
                arms: vec![],
                against: None,
                said: None,
                origin: None,
            },
        )
    }

    fn repository_identity_lane(seq: u64, lane: &str, roots: &[&str]) -> crate::event::Event {
        let mut event = repository_identity_event(
            seq,
            crate::event::Body::LaneDeclared {
                lane: lane.into(),
                name: "Synthetic lane".into(),
                repos: roots
                    .iter()
                    .enumerate()
                    .map(|(index, root)| crate::event::Repo {
                        path: format!("repo-{index}"),
                        root: Some((*root).into()),
                    })
                    .collect(),
            },
        );
        event.lane = lane.into();
        event
    }

    fn repository_identity_bytes(events: &[crate::event::Event]) -> Vec<u8> {
        let mut input = Vec::new();
        for event in events {
            serde_json::to_writer(&mut input, event).unwrap();
            input.push(b'\n');
        }
        input
    }

    #[test]
    fn repository_identity_uses_the_first_event_and_latest_lane_declarations() {
        let first = "1".repeat(40);
        let second = "2".repeat(40);
        let third = "3".repeat(40);
        let events = [
            repository_identity_node(1, "Retain only repository metadata"),
            repository_identity_lane(2, "main", &[&first, &second]),
            repository_identity_lane(3, "other", &[&third]),
            repository_identity_lane(4, "main", &[&second, &second]),
            repository_identity_lane(5, "other", &[]),
            repository_identity_lane(6, "another", &[&first]),
        ];
        let input = repository_identity_bytes(&events);
        let (identity, roots) = repository_identity_in(&mut std::io::Cursor::new(input)).unwrap();
        let folded = crate::model::fold(&events, 0);
        let expected: std::collections::BTreeSet<_> = folded
            .lanes
            .values()
            .flat_map(|lane| lane.repos.iter().filter_map(|repo| repo.root.clone()))
            .collect();
        assert_eq!(identity, events[0].id);
        assert_eq!(roots, vec![first, second]);
        assert_eq!(roots, expected.into_iter().collect::<Vec<_>>());
    }

    #[test]
    fn repository_identity_uses_signed_lanes_when_payload_lanes_disagree() {
        let first = "1".repeat(40);
        let second = "2".repeat(40);
        let mut replacement = repository_identity_lane(3, "other", &[&second]);
        replacement.lane = "main".into();
        let events = [
            repository_identity_node(1, "Retain only repository metadata"),
            repository_identity_lane(2, "main", &[&first]),
            replacement,
        ];
        let input = repository_identity_bytes(&events);
        let (_, roots) = repository_identity_in(&mut std::io::Cursor::new(input)).unwrap();
        let folded = crate::model::fold(&events, 0);
        let expected: std::collections::BTreeSet<_> = folded
            .lanes
            .values()
            .flat_map(|lane| lane.repos.iter().filter_map(|repo| repo.root.clone()))
            .collect();
        assert_eq!(roots, vec![second]);
        assert_eq!(roots, expected.into_iter().collect::<Vec<_>>());
    }

    #[test]
    fn repository_identity_streams_without_retaining_event_prose() {
        let prose = "x".repeat(4096);
        let mut input = Vec::new();
        for seq in 1..=1000 {
            serde_json::to_writer(&mut input, &repository_identity_node(seq, &prose)).unwrap();
            input.push(b'\n');
        }
        let root = "a".repeat(40);
        serde_json::to_writer(
            &mut input,
            &repository_identity_lane(1001, "main", &[&root]),
        )
        .unwrap();
        input.push(b'\n');
        let (result, peak) = crate::test_alloc::measure(|| {
            repository_identity_in(&mut std::io::Cursor::new(&input))
        });
        let (identity, roots) = result.unwrap();
        assert_eq!(identity, format!("{:026}", 1));
        assert_eq!(roots, vec![root]);
        assert!(
            peak <= 2 * 1024 * 1024,
            "metadata reader allocated {peak} bytes"
        );
    }

    #[test]
    fn repository_identity_refuses_incomplete_or_invalid_logs_without_echoing_input() {
        let secret = "private-input-sentinel";
        let valid = repository_identity_bytes(&[repository_identity_node(1, "Ordinary work")]);
        let mut broken = valid.clone();
        broken.extend_from_slice(format!("{secret}\n").as_bytes());
        let mut newer = valid.clone();
        newer.extend_from_slice(
            format!(
                "{{\"seq\":2,\"id\":\"next\",\"ts\":\"now\",\"actor\":\"opaque\",\"lane\":\"main\",\"payload\":{{\"type\":\"{secret}\"}}}}\n"
            )
            .as_bytes(),
        );
        for input in [
            Vec::new(),
            b" \n".to_vec(),
            valid[..valid.len() - 1].to_vec(),
            broken,
            newer,
        ] {
            let error = repository_identity_in(&mut std::io::Cursor::new(input)).unwrap_err();
            assert_eq!(error.code(), 1);
            assert_eq!(
                error.message(),
                "A local repository source could not be checked."
            );
            assert!(!error.message().contains(secret));
        }
    }

    #[test]
    fn repository_identity_preserves_line_and_json_work_limits() {
        let oversized = vec![b'x'; CAPTURE_LINE_LIMIT + 1];
        let many_values = format!("[{}]\n", vec!["0"; CAPTURE_JSON_ITEMS + 1].join(","));
        for input in [oversized, many_values.into_bytes()] {
            let error = repository_identity_in(&mut std::io::Cursor::new(input)).unwrap_err();
            assert_eq!(error.code(), 1);
            assert_eq!(
                error.message(),
                "A local repository source could not be checked."
            );
        }
    }

    #[test]
    fn repository_identity_hides_reader_errors() {
        struct Unreadable;
        impl std::io::Read for Unreadable {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("private-input-sentinel"))
            }
        }
        let error = repository_identity_in(&mut BufReader::new(Unreadable)).unwrap_err();
        assert_eq!(error.code(), 1);
        assert_eq!(
            error.message(),
            "A local repository source could not be checked."
        );
    }

    #[test]
    fn bounded_event_visiting_refuses_many_json_values_before_event_parsing() {
        let input = format!("[{}]\n", vec!["0"; 100_000].join(","));
        let (result, peak) = crate::test_alloc::measure(|| {
            visit_events(&mut std::io::Cursor::new(input.as_bytes()), true, |_| {
                panic!("unexpected event")
            })
        });
        assert!(
            peak <= 2 * 1024 * 1024,
            "JSON visitor allocated {peak} bytes"
        );
        assert!(
            result.is_err(),
            "a line containing too many JSON values was accepted"
        );
    }

    #[test]
    fn bounded_event_visiting_keeps_escaped_strings_within_the_parser_budget() {
        let input = format!("\"{}\"\n", "\\u0061".repeat(80_000));
        let (result, peak) = crate::test_alloc::measure(|| {
            visit_events(&mut std::io::Cursor::new(input.as_bytes()), true, |_| {
                panic!("unexpected event")
            })
        });
        assert_eq!(result.unwrap(), 1);
        assert!(
            peak <= 2 * 1024 * 1024,
            "escaped JSON allocated {peak} bytes"
        );
    }

    #[test]
    fn bounded_event_visiting_streams_ten_thousand_valid_receipts_without_collecting_events() {
        use crate::event::{Body, Event, Kind};
        let producer = format!("{:026x}", 1);
        let mut input = String::new();
        for index in 0..=10_000u64 {
            let payload = if index == 0 {
                Body::NodeCreated {
                    node: producer.clone(),
                    num: 1,
                    kind: Kind::Task,
                    title: "Produce deliveries".into(),
                    why: String::new(),
                    parent: None,
                    blocks: false,
                    refs: vec![],
                    governs: vec![],
                    arms: vec![],
                    against: None,
                    said: None,
                    origin: None,
                }
            } else {
                let revision = format!("{:026x}", 20_000 + index);
                Body::ArtifactCaptured {
                    artifact: format!("{:026x}", 10_000 + index),
                    revision: revision.clone(),
                    operation: format!("{:026x}", 30_000 + index),
                    producer: producer.clone(),
                    previous: None,
                    source: "mockup.html".into(),
                    site: format!("{:026x}", 2),
                    size: 17,
                    digest: "a".repeat(64),
                    object: format!("objects/{revision}.blob"),
                }
            };
            let event = Event {
                seq: index + 1,
                id: format!("{:026x}", 40_000 + index),
                ts: "2026-01-01T00:00:00Z".into(),
                actor: "opaque".into(),
                lane: crate::lane::MAIN.into(),
                payload,
            };
            input.push_str(&serde_json::to_string(&event).unwrap());
            input.push('\n');
        }
        let ((result, receipts), peak) = crate::test_alloc::measure(|| {
            let mut receipts = 0;
            let result = visit_events(&mut std::io::Cursor::new(input.as_bytes()), true, |event| {
                if matches!(event.payload, Body::ArtifactCaptured { .. }) {
                    receipts += 1;
                }
            });
            (result, receipts)
        });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(receipts, 10_000);
        eprintln!("Streaming receipt parser auxiliary peak: {peak} bytes.");
        assert!(
            peak <= 2 * 1024 * 1024,
            "receipt parser allocated {peak} bytes"
        );
        let root = crate::artifacts::standalone_root("stream-fold");
        let mut store = Store::create(&root).unwrap();
        fs::write(store.log(), input).unwrap();
        let (events, broken) = store.read_all().unwrap();
        let expected = crate::model::fold(&events, broken);
        let actual = store.fold_for_capture().unwrap();
        assert_eq!(actual.seq, expected.seq);
        assert_eq!(actual.broken_lines, expected.broken_lines);
        assert_eq!(
            serde_json::to_string(&actual.artifact_history).unwrap(),
            serde_json::to_string(&expected.artifact_history).unwrap()
        );
        assert!(actual
            .artifact_projection
            .is_valid(actual.artifact_history.len()));
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_retained_reader_does_not_bypass_a_fresh_writers_readonly_denial() {
        struct Fixture {
            root: PathBuf,
            log: PathBuf,
            permissions: fs::Permissions,
        }
        impl Drop for Fixture {
            fn drop(&mut self) {
                fs::set_permissions(&self.log, self.permissions.clone()).ok();
                fs::remove_dir_all(&self.root).ok();
            }
        }
        let root = crate::artifacts::standalone_root("readonly-log");
        let mut store = Store::create(&root).unwrap();
        let log = store.log();
        let fixture = Fixture {
            root,
            log: log.clone(),
            permissions: fs::metadata(&log).unwrap().permissions(),
        };
        store.read_authoritative().unwrap();
        let before = fs::read(&log).unwrap();
        let mut permissions = fixture.permissions.clone();
        permissions.set_readonly(true);
        fs::set_permissions(&log, permissions).unwrap();
        let lock = store.lock_for_write().unwrap();
        let denied = store
            .append(
                &lock,
                crate::lane::MAIN,
                vec![crate::event::Body::NodeNoted {
                    node: "n".into(),
                    note: "denied".into(),
                }],
                0,
                false,
            )
            .err()
            .expect("a fresh append handle bypassed readonly permissions");
        assert_eq!(denied.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&log).unwrap(), before);
        drop(lock);
        drop(store);
        drop(fixture);
    }

    #[test]
    fn automatic_custody_compatibility_survives_older_events_lanes_and_config_rebuild() {
        let tmp = std::env::temp_dir().join(format!("vivac-policy-config-{}", id::ulid()));
        let mut s = Store::create(&tmp).unwrap();
        let lock = s.lock_for_write().unwrap();
        let bound = crate::event::Body::AgentBound {
            agent: id::ulid(),
            harness: "codex".into(),
            path: ".codex/agents/reviewer.toml".into(),
            baseline: None,
        };
        s.append(&lock, crate::lane::MAIN, vec![bound.clone()], 0, false)
            .unwrap();
        assert_eq!(s.config.version, ConfigVersion::Agents);
        s.append(
            &lock,
            crate::lane::MAIN,
            vec![crate::event::Body::AgentAutomationConfigured {
                node: id::ulid(),
                enabled: true,
            }],
            1,
            false,
        )
        .unwrap();
        assert_eq!(s.config.version, ConfigVersion::AgentAutomation);
        s.lock_lanes_in_config(&lock).unwrap();
        s.append(&lock, crate::lane::MAIN, vec![bound], 2, false)
            .unwrap();
        assert_eq!(s.config.version, ConfigVersion::AgentAutomation);
        drop(lock);
        fs::remove_file(tmp.join(DIR).join(CONFIG)).unwrap();
        let reopened = Store::open(tmp.clone()).unwrap();
        assert_eq!(reopened.config.version, ConfigVersion::AgentAutomation);
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn search_upward() {
        let tmp = std::env::temp_dir().join(format!("vivac-t-{}", id::ulid()));
        let depth_of = tmp.join("a").join("b").join("c");
        fs::create_dir_all(&depth_of).unwrap();
        assert!(find_root(&depth_of).unwrap().is_none());
        Store::create(&tmp).unwrap();
        assert_eq!(find_root(&depth_of).unwrap().unwrap(), tmp);
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn the_global_store_does_not_answer_the_walk() {
        // The collision as it shipped: the global store is a `.vivac/` too, so
        // a directory with no project above it resolved to the home directory
        // and wrote there without saying so.
        let tmp = std::env::temp_dir().join(format!("vivac-t-{}", id::ulid()));
        let deep = tmp.join("a").join("b");
        fs::create_dir_all(&deep).unwrap();
        Store::create(&tmp).unwrap();
        assert_eq!(find_root(&deep).unwrap().unwrap(), tmp);
        crate::registry::note(
            &tmp.join(DIR),
            "01aaaaaaaaaaaaaaaaaaaaaaaa",
            crate::registry::Sighting {
                root: &deep,
                lane: None,
                repos: None,
            },
        );
        assert_ne!(find_root(&deep).unwrap(), Some(tmp.clone()));
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_project_under_the_global_store_still_wins() {
        // Skipping the global store must not cost a real project below it.
        let tmp = std::env::temp_dir().join(format!("vivac-t-{}", id::ulid()));
        let project = tmp.join("work");
        let deep = project.join("src").join("deep");
        fs::create_dir_all(&deep).unwrap();
        Store::create(&tmp).unwrap();
        crate::registry::note(
            &tmp.join(DIR),
            "01aaaaaaaaaaaaaaaaaaaaaaaa",
            crate::registry::Sighting {
                root: &project,
                lane: None,
                repos: None,
            },
        );
        Store::create(&project).unwrap();
        assert_eq!(find_root(&deep).unwrap().unwrap(), project);
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn the_actor_carries_no_personal_data() {
        let c = Config::new_seeded();
        assert!(c.actor.starts_with("a_"));
        assert!(!c.actor.contains('@'));
        assert_ne!(c.actor, whoami_ish());
    }

    fn whoami_ish() -> String {
        std::env::var("USERNAME")
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_default()
    }

    #[test]
    fn vivac_home_wins_and_is_used_as_is() {
        let got = resolve_store_dir(
            Some(OsStr::new("/somewhere/store")),
            Some(OsStr::new("/home/anyone")),
            Some(OsStr::new("C:\\Users\\anyone")),
        );
        assert_eq!(got, Some(PathBuf::from("/somewhere/store")));
    }

    #[test]
    fn blank_vivac_home_falls_through() {
        let got = resolve_store_dir(
            Some(OsStr::new("   ")),
            Some(OsStr::new("/home/anyone")),
            None,
        );
        assert_eq!(got, Some(PathBuf::from("/home/anyone").join(DIR)));
    }

    #[test]
    fn home_alone_appends_dir() {
        let got = resolve_store_dir(None, Some(OsStr::new("/home/anyone")), None);
        assert_eq!(got, Some(PathBuf::from("/home/anyone").join(DIR)));
    }

    #[test]
    fn userprofile_used_when_home_is_absent() {
        let got = resolve_store_dir(None, None, Some(OsStr::new("C:\\Users\\anyone")));
        assert_eq!(got, Some(PathBuf::from("C:\\Users\\anyone").join(DIR)));
    }

    #[test]
    fn home_wins_over_userprofile() {
        let got = resolve_store_dir(
            None,
            Some(OsStr::new("/home/anyone")),
            Some(OsStr::new("C:\\Users\\anyone")),
        );
        assert_eq!(got, Some(PathBuf::from("/home/anyone").join(DIR)));
    }

    #[test]
    fn nothing_set_means_no_global_store() {
        assert_eq!(resolve_store_dir(None, None, None), None);
    }

    #[test]
    fn harness_home_prefers_userprofile_on_windows() {
        let got = resolve_harness_home_dir(
            Some(OsStr::new("/old/home")),
            Some(OsStr::new("C:\\Users\\anyone")),
            true,
        );
        assert_eq!(got, Some(PathBuf::from("C:\\Users\\anyone")));
    }

    #[test]
    fn harness_home_falls_back_to_home_on_windows() {
        let got = resolve_harness_home_dir(Some(OsStr::new("/old/home")), None, true);
        assert_eq!(got, Some(PathBuf::from("/old/home")));
        let got =
            resolve_harness_home_dir(Some(OsStr::new("/old/home")), Some(OsStr::new("  ")), true);
        assert_eq!(got, Some(PathBuf::from("/old/home")));
    }

    #[test]
    fn harness_home_prefers_home_elsewhere() {
        let got = resolve_harness_home_dir(
            Some(OsStr::new("/home/anyone")),
            Some(OsStr::new("C:\\Users\\anyone")),
            false,
        );
        assert_eq!(got, Some(PathBuf::from("/home/anyone")));
    }

    #[test]
    fn harness_home_is_none_when_nothing_is_set() {
        assert_eq!(resolve_harness_home_dir(None, None, true), None);
        assert_eq!(resolve_harness_home_dir(None, None, false), None);
    }

    #[test]
    fn first_event_id_on_an_empty_log_is_none() {
        let tmp = std::env::temp_dir().join(format!("vivac-fe-{}", id::ulid()));
        Store::create(&tmp).unwrap();
        assert_eq!(first_event_id(&tmp), None);
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn first_event_id_reads_line_one_without_folding() {
        let tmp = std::env::temp_dir().join(format!("vivac-fe-{}", id::ulid()));
        let mut s = Store::create(&tmp).unwrap();
        let lock = s.lock_for_write().unwrap();
        // A log large enough that folding the whole thing would be visible
        // in the timing, if this ever regressed into calling `read_all`.
        for _ in 0..500 {
            s.append(
                &lock,
                crate::lane::MAIN,
                vec![crate::event::Body::NodeNoted {
                    node: "t1".into(),
                    note: "filler".into(),
                }],
                0,
                false,
            )
            .unwrap();
        }
        let first_line = fs::read_to_string(s.log())
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .to_string();
        let want: crate::event::Event = serde_json::from_str(&first_line).unwrap();
        assert_eq!(first_event_id(&tmp), Some(want.id));
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_second_writer_waits_for_the_lock_and_then_gives_up() {
        let tmp = std::env::temp_dir().join(format!("vivac-lock-{}", id::ulid()));
        fs::create_dir_all(&tmp).unwrap();
        Store::create(&tmp).unwrap();
        let s = Store::open(tmp.clone()).unwrap();
        let held = s.lock_for_write().unwrap();
        let second = lock_with_deadline(&s.lock_path(), std::time::Duration::from_millis(200));
        assert!(
            matches!(second, Err(Failure::Busy(_))),
            "the lock let a second writer in"
        );
        drop(held);
        assert!(
            lock_with_deadline(&s.lock_path(), std::time::Duration::from_millis(200)).is_ok(),
            "dropping the first lock did not release it"
        );
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn the_busy_failure_names_the_deadline_it_was_given() {
        let f = Failure::busy(std::time::Duration::from_secs(5));
        assert_eq!(f.code(), 5);
        assert!(
            f.message().contains("held this tree for 5 seconds"),
            "{}",
            f.message()
        );
    }

    #[test]
    fn append_preserves_exact_truncated_tail_bytes_and_offsets() {
        for empty_body in [false, true] {
            let root = std::env::temp_dir().join(format!("vivac-append-tail-{}", id::ulid()));
            let mut store = Store::create(&root).unwrap();
            let tail = b"{\"payload\":";
            fs::write(store.log(), tail).unwrap();
            #[cfg(windows)]
            store.read_authoritative().unwrap();
            let lock = store.lock_for_write().unwrap();
            let body = if empty_body {
                vec![]
            } else {
                vec![crate::event::Body::NodeNoted {
                    node: id::ulid(),
                    note: "Record selected work".into(),
                }]
            };
            let appended = store
                .append(&lock, crate::lane::MAIN, body, 7, false)
                .unwrap();
            let mut expected = tail.to_vec();
            expected.push(b'\n');
            for event in &appended.events {
                expected.extend(serde_json::to_vec(event).unwrap());
                expected.push(b'\n');
                assert_eq!(event.seq, 8);
            }
            assert_eq!(fs::read(store.log()).unwrap(), expected);
            assert_eq!(appended.previous_len, tail.len() as u64);
            assert_eq!(appended.last_line_offset, tail.len() as u64 + 1);
            assert_eq!(appended.end_offset, expected.len() as u64);
            let second = store
                .append(&lock, crate::lane::MAIN, vec![], 8, false)
                .unwrap();
            assert_eq!(fs::read(store.log()).unwrap(), expected);
            assert_eq!(second.previous_len, expected.len() as u64);
            assert_eq!(second.last_line_offset, expected.len() as u64);
            assert_eq!(second.end_offset, expected.len() as u64);
            drop(lock);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn append_to_an_empty_log_has_no_prefix_byte_and_exact_event_offsets() {
        let root = std::env::temp_dir().join(format!("vivac-append-empty-{}", id::ulid()));
        let mut store = Store::create(&root).unwrap();
        #[cfg(windows)]
        store.read_authoritative().unwrap();
        let lock = store.lock_for_write().unwrap();
        let empty = store
            .append(&lock, crate::lane::MAIN, vec![], 0, false)
            .unwrap();
        assert_eq!(fs::read(store.log()).unwrap(), b"");
        assert_eq!(
            (empty.previous_len, empty.last_line_offset, empty.end_offset),
            (0, 0, 0)
        );
        let appended = store
            .append(
                &lock,
                crate::lane::MAIN,
                vec![crate::event::Body::NodeNoted {
                    node: id::ulid(),
                    note: "Record selected work".into(),
                }],
                0,
                false,
            )
            .unwrap();
        let mut expected = serde_json::to_vec(&appended.events[0]).unwrap();
        expected.push(b'\n');
        assert_eq!(fs::read(store.log()).unwrap(), expected);
        assert_eq!(appended.previous_len, 0);
        assert_eq!(appended.last_line_offset, 0);
        assert_eq!(appended.end_offset, expected.len() as u64);
        drop(lock);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn append_never_recreates_a_log_that_vanished() {
        let tmp = std::env::temp_dir().join(format!("vivac-vanished-{}", id::ulid()));
        fs::create_dir_all(&tmp).unwrap();
        Store::create(&tmp).unwrap();
        let mut s = Store::open(tmp.clone()).unwrap();
        let lock = s.lock_for_write().unwrap();
        fs::remove_file(s.log()).unwrap();
        let body = vec![crate::event::Body::NodeNoted {
            node: "01VANISHEDAAAAAAAAAAAAAAAA".into(),
            note: "x".into(),
        }];
        assert!(
            s.append(&lock, crate::lane::MAIN, body, 0, false).is_err(),
            "append wrote into a log that is gone"
        );
        assert!(
            !s.log().exists(),
            "append created a new log where the old one was"
        );
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn appending_with_another_trees_lock_is_refused() {
        let a = std::env::temp_dir().join(format!("vivac-locka-{}", id::ulid()));
        let b = std::env::temp_dir().join(format!("vivac-lockb-{}", id::ulid()));
        Store::create(&a).unwrap();
        Store::create(&b).unwrap();
        let mut sa = Store::open(a.clone()).unwrap();
        let sb = Store::open(b.clone()).unwrap();
        let wrong = sb.lock_for_write().unwrap();
        let body = vec![crate::event::Body::NodeNoted {
            node: "t1".into(),
            note: "x".into(),
        }];
        assert!(
            sa.append(&wrong, crate::lane::MAIN, body, 0, false)
                .is_err(),
            "append accepted a lock taken on a different tree"
        );
        fs::remove_dir_all(&a).ok();
        fs::remove_dir_all(&b).ok();
    }

    fn locate_tmp(prefix: &str) -> PathBuf {
        std::env::temp_dir().join(format!("vivac-locate-{prefix}-{}", id::ulid()))
    }

    /// Writes the `.git` file a linked worktree and a submodule both carry:
    /// a file, at `working_dir`, naming a `gitdir` elsewhere.
    fn write_git_file(working_dir: &Path, gitdir: &Path) {
        fs::create_dir_all(working_dir).unwrap();
        fs::create_dir_all(gitdir).unwrap();
        fs::write(
            working_dir.join(".git"),
            format!("gitdir: {}\n", gitdir.display()),
        )
        .unwrap();
    }

    // `locate_from(_, None)`, not `locate`, in every test below that has
    // no real use for the registry: `locate` reads it from `VIVAC_HOME`,
    // and this whole module's own unit tests run under `cfg(test)`, where
    // `store_dir` now refuses to answer with this machine's real home at
    // all -- `t594`, the same reason it refuses for a unit test
    // anywhere in the crate. `None` says outright that these are testing
    // the walk itself, not the fallback.
    #[test]
    fn the_tree_in_this_very_folder() {
        let tmp = locate_tmp("here");
        Store::create(&tmp).unwrap();
        let located = locate_from(&tmp, None).unwrap().unwrap();
        assert_eq!(located.root, tmp);
        assert_eq!(located.lane_dir, tmp);
        assert!(located.lane.is_none());
        assert!(located.worktree.is_none());
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn an_empty_vivac_directory_with_nothing_above_answers_as_no_store() {
        // `f566` first drew this shape -- a `.vivac/` with no log and no
        // config, what a half-finished delete leaves behind -- and made it
        // resolve to itself, worried that walking past it would quietly
        // move somebody's work to another tree. `f719` measured the
        // mirror shape: the very same bytes are also what an undone join
        // leaves behind, and *that* folder belongs to the tree above, not
        // to itself. The two cannot be told apart by what is on disk, so
        // neither guess is made any more (`hollow_vivac_refusal` is where
        // the guess would live, and it only fires with a real tree above
        // to be confused with). With nothing above to confuse it with,
        // there is nothing to guess: this is the ordinary "no store"
        // answer, the same one an empty `.vivac/` already gets
        // everywhere else the walk finds no map at all. `f566`'s own
        // outcome is unaffected: `init` never calls this walk, checks
        // only `cwd` itself, and plants a tree over an empty `.vivac/`
        // exactly as it always has.
        let tmp = locate_tmp("empty-vivac");
        fs::create_dir_all(tmp.join(DIR)).unwrap();
        assert!(locate_from(&tmp, None).unwrap().is_none());
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn an_empty_vivac_directory_under_a_real_tree_refuses_rather_than_guessing() {
        // `f719`'s third case: which of `f566`'s worry and `f719`'s own
        // measurement this shape is cannot be read off the filesystem, so
        // resolving it either way -- to itself, or to the tree above --
        // would be a guess dressed as an answer.
        let tmp = locate_tmp("hollow-under-tree");
        let hollow = tmp.join("hollow");
        Store::create(&tmp).unwrap();
        fs::create_dir_all(hollow.join(DIR)).unwrap();
        let err = locate_from(&hollow, None).unwrap_err();
        assert_eq!(err.code(), 1);
        assert!(
            err.message()
                .contains("This folder has a .vivac/ that is neither a tree nor a lane"),
            "{}",
            err.message()
        );
        assert!(err.message().contains("vivac init"), "{}", err.message());
        fs::remove_dir_all(&tmp).ok();
    }

    /// `f720`, measured a second time (`hollow_vivac_refusal`'s doc comment
    /// says where): a folder name has no bound of its own, and the text
    /// this refusal used to splice it into was split by hand at columns
    /// that only ever fit the one name it was tried against -- anything
    /// past nine characters already ran past 76. This one runs well over a
    /// hundred, in the neighbourhood of `t640`'s own `NAME_MAX_LEN` --
    /// the longest a name in this product is ever let to run -- built out
    /// of repeated words rather than typed by hand, so nobody shortens it
    /// for the sake of a tidier diff: the point is that `wrap` needs no
    /// shortening to hold it, and a real name carries spaces to break on
    /// the same as this one does.
    #[test]
    fn hollow_vivac_refusal_never_prints_a_line_past_76_columns() {
        let long_name = "folder name ".repeat(9).trim().to_string();
        let tree_above = PathBuf::from("/tmp").join(&long_name);
        let message = hollow_vivac_refusal(&tree_above).message();
        // The name's own spaces are exactly where `wrap` may break a
        // line, the same as any other run of words, so this checks the
        // name arrived whole with the wrapping folded back out rather
        // than demanding it landed on one physical line.
        let unwrapped: String = message.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(unwrapped.contains(&long_name), "{message}");
        for line in message.lines() {
            let trimmed = line.trim_start();
            // The two ways out, one of them a command: whole on purpose,
            // the same exemption `sub_line` already has (`f720`).
            let is_a_way_out = trimmed.starts_with("Make it a tree of its own")
                || trimmed.starts_with("Or hand it back to the tree above");
            assert!(
                is_a_way_out || line.chars().count() <= 76,
                "a wrapped line ran past 76 columns ({} chars): {line:?}\nfull message:\n{message}",
                line.chars().count()
            );
        }
    }

    #[test]
    fn a_lane_below_the_tree_finds_it_walking_up() {
        let tmp = locate_tmp("below");
        let mut s = Store::create(&tmp).unwrap();
        let lock = s.lock_for_write().unwrap();
        s.append(
            &lock,
            crate::lane::MAIN,
            vec![crate::event::Body::NodeNoted {
                node: "t1".into(),
                note: "seed".into(),
            }],
            0,
            false,
        )
        .unwrap();
        drop(lock);
        let project = first_event_id(&tmp).unwrap();
        let lane_dir = tmp.join("lane");
        let lane = crate::lane::Lane {
            version: 1,
            id: crate::lane::new_id(),
            project: project.clone(),
            finished: None,
        };
        crate::lane::write(&lane_dir.join(DIR), &lane).unwrap();

        let located = locate_from(&lane_dir, None).unwrap().unwrap();
        assert_eq!(located.root, tmp);
        assert_eq!(located.lane_dir, lane_dir);
        assert_eq!(located.lane.unwrap().project, project);
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_lane_outside_the_tree_finds_it_through_the_registry() {
        let lane_dir = locate_tmp("outside");
        let lane = crate::lane::Lane {
            version: 1,
            id: crate::lane::new_id(),
            project: "01OUTSIDEPROJECTAAAAAAAAAA".into(),
            finished: None,
        };
        crate::lane::write(&lane_dir.join(DIR), &lane).unwrap();

        let registry_dir = locate_tmp("outside-registry");
        let noted_root = locate_tmp("outside-fake-root");
        crate::registry::note(
            &registry_dir,
            &lane.project,
            crate::registry::Sighting {
                root: &noted_root,
                lane: None,
                repos: None,
            },
        );

        let located = locate_from(&lane_dir, Some(&registry_dir))
            .unwrap()
            .unwrap();
        assert_eq!(located.root, noted_root);
        assert_eq!(located.lane_dir, lane_dir);

        fs::remove_dir_all(&lane_dir).ok();
        fs::remove_dir_all(&registry_dir).ok();
    }

    /// `t594`: a folder can carry both a lane file and a stray
    /// `config` of its own without the two agreeing. `Store::open` writes
    /// a fresh, empty config the moment `events` is missing where `config`
    /// is not -- no crash needed, a plain read does it -- and this is
    /// exactly the state `relocate` can leave a reader looking at between
    /// renaming the origin's own `config` away and its `events`. The
    /// orphaned config here carries no events at all, so its own first
    /// event id is `None`, and `None` never equals the lane's `project`.
    #[test]
    fn a_lane_folder_with_an_orphaned_config_is_not_read_as_its_own_tree() {
        let lane_dir = locate_tmp("orphan-config");
        let lane = crate::lane::Lane {
            version: 1,
            id: crate::lane::new_id(),
            project: "01ORPHANPROJECTAAAAAAAAAA".into(),
            finished: None,
        };
        crate::lane::write(&lane_dir.join(DIR), &lane).unwrap();
        // The orphaned config: `Store::open` regenerates one the moment it
        // finds this folder's own `.vivac/` with no `config` in it, and
        // the fresh one it mints carries a project id of its own, never
        // `lane.project`.
        Store::open(lane_dir.clone()).unwrap();
        assert!(
            lane_dir.join(DIR).join(CONFIG).is_file(),
            "the setup itself must have regenerated a config here"
        );
        assert!(!lane_dir.join(DIR).join(LOG).is_file());

        let registry_dir = locate_tmp("orphan-config-registry");
        let noted_root = locate_tmp("orphan-config-fake-root");
        crate::registry::note(
            &registry_dir,
            &lane.project,
            crate::registry::Sighting {
                root: &noted_root,
                lane: None,
                repos: None,
            },
        );

        let located = locate_from(&lane_dir, Some(&registry_dir))
            .unwrap()
            .unwrap();
        assert_eq!(
            located.root, noted_root,
            "an orphaned config must not make this folder answer as its own tree"
        );
        assert_eq!(located.lane_dir, lane_dir);

        fs::remove_dir_all(&lane_dir).ok();
        fs::remove_dir_all(&registry_dir).ok();
    }

    #[test]
    fn a_lane_whose_tree_the_registry_does_not_know_refuses_with_exit_4() {
        let lane_dir = locate_tmp("unknown");
        let lane = crate::lane::Lane {
            version: 1,
            id: crate::lane::new_id(),
            project: "01UNKNOWNPROJECTAAAAAAAAAA".into(),
            finished: None,
        };
        crate::lane::write(&lane_dir.join(DIR), &lane).unwrap();
        let registry_dir = locate_tmp("unknown-registry");

        let err = locate_from(&lane_dir, Some(&registry_dir)).unwrap_err();
        assert_eq!(err.code(), 4);
        assert!(
            err.message().contains("registry does not know"),
            "{}",
            err.message()
        );
        fs::remove_dir_all(&lane_dir).ok();
    }

    #[test]
    fn a_subfolder_belongs_to_the_nearest_lane_above() {
        let outer = locate_tmp("nearest-outer");
        Store::create(&outer).unwrap(); // a distractor tree, further up
        let lane_dir = outer.join("consumer");
        let lane = crate::lane::Lane {
            version: 1,
            id: crate::lane::new_id(),
            project: "01NEARESTPROJECTAAAAAAAAAA".into(),
            finished: None,
        };
        crate::lane::write(&lane_dir.join(DIR), &lane).unwrap();
        let deep = lane_dir.join("x").join("y");
        fs::create_dir_all(&deep).unwrap();

        let registry_dir = locate_tmp("nearest-registry");
        let noted_root = locate_tmp("nearest-fake-root");
        crate::registry::note(
            &registry_dir,
            &lane.project,
            crate::registry::Sighting {
                root: &noted_root,
                lane: None,
                repos: None,
            },
        );

        let located = locate_from(&deep, Some(&registry_dir)).unwrap().unwrap();
        assert_eq!(
            located.lane_dir, lane_dir,
            "picked a farther .vivac/ than the nearest one"
        );
        assert_eq!(located.root, noted_root);

        fs::remove_dir_all(&outer).ok();
        fs::remove_dir_all(&registry_dir).ok();
    }

    #[test]
    fn a_linked_worktree_inside_the_lane_is_reported_as_a_worktree() {
        let tmp = locate_tmp("wt-inside");
        let worktree_dir = tmp.join("feature");
        let gitdir = tmp
            .join("main")
            .join(".git")
            .join("worktrees")
            .join("feature");
        write_git_file(&worktree_dir, &gitdir);
        fs::write(gitdir.join("commondir"), "../..\n").unwrap();

        let lane = crate::lane::Lane {
            version: 1,
            id: crate::lane::new_id(),
            project: "01WTINSIDEPROJECTAAAAAAAAA".into(),
            finished: None,
        };
        crate::lane::write(&worktree_dir.join(DIR), &lane).unwrap();

        let registry_dir = locate_tmp("wt-inside-registry");
        let noted_root = locate_tmp("wt-inside-fake-root");
        crate::registry::note(
            &registry_dir,
            &lane.project,
            crate::registry::Sighting {
                root: &noted_root,
                lane: None,
                repos: None,
            },
        );

        let deep = worktree_dir.join("src").join("deep");
        fs::create_dir_all(&deep).unwrap();

        let located = locate_from(&deep, Some(&registry_dir)).unwrap().unwrap();
        assert_eq!(located.root, noted_root);
        assert_eq!(
            located.lane_dir, worktree_dir,
            "who the lane really is gets decided elsewhere, not here"
        );
        assert_eq!(located.worktree, Some(worktree_dir.clone()));

        fs::remove_dir_all(&tmp).ok();
        fs::remove_dir_all(&registry_dir).ok();
    }

    #[test]
    fn a_linked_worktree_outside_any_lane_finds_the_tree_through_its_main_copy() {
        let tmp = locate_tmp("wt-outside");
        let main_dir = tmp.join("main");
        Store::create(&main_dir).unwrap();
        let worktree_dir = tmp.join("feature");
        let gitdir = main_dir.join(".git").join("worktrees").join("feature");
        write_git_file(&worktree_dir, &gitdir);
        fs::write(gitdir.join("commondir"), "../..\n").unwrap();

        let located = locate_from(&worktree_dir, None).unwrap().unwrap();
        assert_eq!(located.root, main_dir);
        assert_eq!(located.lane_dir, main_dir);
        assert!(located.lane.is_none());
        assert_eq!(located.worktree, Some(worktree_dir));

        fs::remove_dir_all(&tmp).ok();
    }

    /// `t594`: once the folder inside a linked worktree
    /// carries its own `.vivac/lane`, resolution takes `resolve_lane`
    /// rather than the plain "no lane" fallback the test above exercises
    /// -- and until this fix, that path never tried the worktree's main
    /// copy at all, so a lane file with no registry entry to back it up
    /// used to leave the folder unable to find its own tree.
    #[test]
    fn a_lane_file_inside_a_linked_worktree_still_resolves_through_its_main_copy() {
        let tmp = locate_tmp("wt-lane-fallback");
        let main_dir = tmp.join("main");
        let mut s = Store::create(&main_dir).unwrap();
        let lock = s.lock_for_write().unwrap();
        s.append(
            &lock,
            crate::lane::MAIN,
            vec![crate::event::Body::NodeNoted {
                node: "t1".into(),
                note: "seed".into(),
            }],
            0,
            false,
        )
        .unwrap();
        drop(lock);
        let project = first_event_id(&main_dir).unwrap();

        let worktree_dir = tmp.join("feature");
        let gitdir = main_dir.join(".git").join("worktrees").join("feature");
        write_git_file(&worktree_dir, &gitdir);
        fs::write(gitdir.join("commondir"), "../..\n").unwrap();

        let lane = crate::lane::Lane {
            version: 1,
            id: crate::lane::new_id(),
            project: project.clone(),
            finished: None,
        };
        crate::lane::write(&worktree_dir.join(DIR), &lane).unwrap();

        // No registry at all: the only path left back to the tree is the
        // main-copy retry inside `resolve_lane` itself.
        let located = locate_from(&worktree_dir, None).unwrap().unwrap();
        assert_eq!(located.root, main_dir);
        assert_eq!(located.lane_dir, worktree_dir);
        assert_eq!(located.lane.unwrap().project, project);

        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_submodule_is_not_a_worktree() {
        let tmp = locate_tmp("submodule");
        Store::create(&tmp).unwrap();
        let sub_dir = tmp.join("vendor").join("lib");
        let gitdir = tmp.join(".git-modules").join("lib");
        write_git_file(&sub_dir, &gitdir);
        // No `commondir` written: a submodule owns its own repository.

        let located = locate_from(&sub_dir, None).unwrap().unwrap();
        assert_eq!(located.root, tmp);
        assert!(
            located.worktree.is_none(),
            "a submodule was reported as a linked worktree"
        );

        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn the_global_store_still_does_not_answer_the_walk() {
        let tmp = locate_tmp("global");
        let deep = tmp.join("a").join("b");
        fs::create_dir_all(&deep).unwrap();
        Store::create(&tmp).unwrap();
        crate::registry::note(
            &tmp.join(DIR),
            "01aaaaaaaaaaaaaaaaaaaaaaaa",
            crate::registry::Sighting {
                root: &deep,
                lane: None,
                repos: None,
            },
        );
        assert!(locate_from(&deep, None).unwrap().is_none());
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn an_event_is_signed_by_whatever_lane_append_is_given() {
        // `f608`, third time: the lane used to live on the `Store` itself
        // (`with_lane`), and a `Store` freshly opened by `refold` carried
        // `main` again no matter which lane the `Ctx` around it answered
        // as. It is an argument now, exactly like the write lock, so
        // there is nothing left on `Store` for a caller to leave stale.
        let tmp = std::env::temp_dir().join(format!("vivac-sign-{}", id::ulid()));
        Store::create(&tmp).unwrap();
        let mut s = Store::open(tmp.clone()).unwrap();
        let lock = s.lock_for_write().unwrap();
        let w = s
            .append(
                &lock,
                "01M2XYZ",
                vec![crate::event::Body::NodeNoted {
                    node: "t1".into(),
                    note: "x".into(),
                }],
                0,
                false,
            )
            .unwrap();
        assert_eq!(w.events[0].lane, "01M2XYZ");
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_caller_that_passes_main_signs_main() {
        // Every tree that exists today, and every tree where nobody has run
        // setup: the log has to stay byte for byte what 0.11 wrote, and
        // `Ctx::emit` is the caller that keeps that true by passing
        // `lane::MAIN` on its own once `self.lane` is `None`.
        let tmp = std::env::temp_dir().join(format!("vivac-signmain-{}", id::ulid()));
        Store::create(&tmp).unwrap();
        let mut s = Store::open(tmp.clone()).unwrap();
        let lock = s.lock_for_write().unwrap();
        let w = s
            .append(
                &lock,
                crate::lane::MAIN,
                vec![crate::event::Body::NodeNoted {
                    node: "t1".into(),
                    note: "x".into(),
                }],
                0,
                false,
            )
            .unwrap();
        assert_eq!(w.events[0].lane, crate::lane::MAIN);
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn locking_the_config_for_lanes_is_idempotent_and_atomic() {
        // Same mechanism as `d444`'s own sentence: the config is written to a
        // sibling and renamed, and saying it twice writes once.
        let tmp = std::env::temp_dir().join(format!("vivac-lanelock-{}", id::ulid()));
        let mut s = Store::create(&tmp).unwrap();
        let lock = s.lock_for_write().unwrap();
        s.lock_lanes_in_config(&lock).unwrap();
        assert_eq!(s.config.version, ConfigVersion::Lanes);
        let text = fs::read_to_string(tmp.join(DIR).join(CONFIG)).unwrap();
        assert!(text.contains(LANE_SENTENCE));

        s.lock_lanes_in_config(&lock).unwrap();
        assert_eq!(s.config.version, ConfigVersion::Lanes);
        assert!(
            fs::read_dir(tmp.join(DIR))
                .unwrap()
                .filter_map(|e| e.ok())
                .all(|e| !e.file_name().to_string_lossy().ends_with(".tmp")),
            "a temporary file was left behind"
        );
        fs::remove_dir_all(&tmp).ok();
    }

    /// `t594`: a config that vanishes over a log that
    /// already holds a `lane.declared` must come back locked to the lanes
    /// sentence, the same as `d444` already does for a pillar or a rule --
    /// `log_already_governed`'s blind spot before this test existed.
    #[test]
    fn a_missing_config_regenerates_the_lanes_sentence_when_the_log_has_a_lane_event() {
        let tmp = std::env::temp_dir().join(format!("vivac-relock-{}", id::ulid()));
        let mut s = Store::create(&tmp).unwrap();
        let lock = s.lock_for_write().unwrap();
        s.append(
            &lock,
            crate::lane::MAIN,
            vec![crate::event::Body::LaneDeclared {
                lane: crate::lane::MAIN.to_string(),
                name: crate::lane::MAIN.to_string(),
                repos: vec![],
            }],
            0,
            false,
        )
        .unwrap();
        drop(lock);
        fs::remove_file(tmp.join(DIR).join(CONFIG)).unwrap();

        let reopened = Store::open(tmp.clone()).unwrap();
        assert_eq!(reopened.config.version, ConfigVersion::Lanes);
        assert_eq!(reopened.config.share, Some(false));
        fs::remove_dir_all(&tmp).ok();
    }

    /// `d952`: a read from another project never writes the config it finds
    /// missing, and the stand-in it reads is closed.
    #[test]
    fn open_from_elsewhere_never_writes_a_missing_config() {
        let tmp = std::env::temp_dir().join(format!("vivac-elsewhere-{}", id::ulid()));
        Store::create(&tmp).unwrap();
        fs::remove_file(tmp.join(DIR).join(CONFIG)).unwrap();

        let s = Store::open_from_elsewhere(tmp.clone()).unwrap();
        assert!(s.config.closed_to(None));
        assert!(!tmp.join(DIR).join(CONFIG).exists());
        fs::remove_dir_all(&tmp).ok();
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// `d946`: the target holds the new bytes whole, over what was there,
    /// and no temporary is left next to it.
    #[test]
    fn replace_whole_writes_the_target_and_leaves_no_temporary() {
        let dir = std::env::temp_dir().join(format!("vivac-whole-{}", id::ulid()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("config");
        fs::write(&target, b"old and longer than the new one").unwrap();

        replace_whole(&target, &dir.join("config.tmp"), b"new").unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(names_in(&dir), vec!["config".to_string()]);
        fs::remove_dir_all(&dir).ok();
    }

    /// `d960`: a reader holding the target open -- an MCP server or a hook
    /// reading the config -- must not make the replacement fail. The rename
    /// stays `std::fs::rename` for this: `MoveFileExW` with write-through
    /// refuses a target another handle holds (`f959`).
    #[test]
    fn replace_whole_replaces_a_target_another_handle_holds_open() {
        let dir = std::env::temp_dir().join(format!("vivac-whole-{}", id::ulid()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("config");
        fs::write(&target, b"old").unwrap();
        let reader = File::open(&target).unwrap();

        replace_whole(&target, &dir.join("config.tmp"), b"new").unwrap();

        drop(reader);
        assert_eq!(fs::read(&target).unwrap(), b"new");
        fs::remove_dir_all(&dir).ok();
    }

    /// `d960`: the directory is forced on every platform, Windows included,
    /// so a folder that is not there is an error everywhere rather than a
    /// call that does nothing and says it worked.
    #[test]
    fn sync_dir_is_a_real_sync_on_a_folder_and_fails_on_a_missing_one() {
        let dir = std::env::temp_dir().join(format!("vivac-sync-{}", id::ulid()));
        fs::create_dir_all(&dir).unwrap();

        sync_dir(&dir).unwrap();
        assert!(sync_dir(&dir.join("missing")).is_err());
        fs::remove_dir_all(&dir).ok();
    }

    /// A directory where the file should go makes the rename fail on every
    /// platform; the temporary must not outlive it, and the error comes up.
    #[test]
    fn replace_whole_removes_its_temporary_when_the_rename_fails() {
        let dir = std::env::temp_dir().join(format!("vivac-whole-{}", id::ulid()));
        let target = dir.join("config");
        fs::create_dir_all(target.join("occupied")).unwrap();

        assert!(replace_whole(&target, &dir.join("config.tmp"), b"new").is_err());

        assert_eq!(names_in(&dir), vec!["config".to_string()]);
        assert!(target.join("occupied").is_dir());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn replace_whole_rejects_an_existing_temporary_without_touching_either_file() {
        let dir = std::env::temp_dir().join(format!("vivac-whole-{}", id::ulid()));
        fs::create_dir(&dir).unwrap();
        let target = dir.join("config");
        let temporary = dir.join("config.tmp");
        fs::write(&target, b"original target\r\n").unwrap();
        fs::write(&temporary, b"foreign temporary sentinel").unwrap();
        let result = replace_whole(&target, &temporary, b"new target");
        let actual_target = fs::read(&target).unwrap();
        let actual_temporary = fs::read(&temporary).ok();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(actual_target, b"original target\r\n");
        assert_eq!(
            actual_temporary,
            Some(b"foreign temporary sentinel".to_vec())
        );
        let error = result.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(error
            .to_string()
            .contains("Could not reserve temporary file"));
        assert!(error.to_string().contains(&temporary.display().to_string()));
    }

    #[test]
    fn replace_whole_rejects_a_temporary_symlink_without_touching_its_target() {
        let dir = std::env::temp_dir().join(format!("vivac-whole-{}", id::ulid()));
        fs::create_dir(&dir).unwrap();
        let target = dir.join("config");
        let temporary = dir.join("config.tmp");
        let outside = dir.join("outside");
        fs::write(&target, b"original target\r\n").unwrap();
        fs::write(&outside, b"outside sentinel").unwrap();
        #[cfg(unix)]
        let link = std::os::unix::fs::symlink(&outside, &temporary);
        #[cfg(windows)]
        let link = std::os::windows::fs::symlink_file(&outside, &temporary);
        if let Err(error) = link {
            #[cfg(windows)]
            if error.kind() == std::io::ErrorKind::PermissionDenied {
                eprintln!("File symlink creation unavailable: {error}");
                fs::remove_dir_all(&dir).unwrap();
                return;
            }
            panic!("symlink creation failed: {error}");
        }
        let result = replace_whole(&target, &temporary, b"new target");
        let actual_outside = fs::read(&outside).unwrap();
        let actual_target = fs::read(&target).unwrap();
        let actual_link = fs::read_link(&temporary).ok();
        let target_is_regular = fs::symlink_metadata(&target).unwrap().is_file();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(actual_outside, b"outside sentinel");
        assert_eq!(actual_target, b"original target\r\n");
        assert_eq!(actual_link, Some(outside));
        assert!(target_is_regular);
        let error = result.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(error
            .to_string()
            .contains("Could not reserve temporary file"));
        assert!(error.to_string().contains(&temporary.display().to_string()));
    }

    #[test]
    fn replace_whole_reports_a_retained_owned_temporary_with_the_original_error_kind() {
        let dir = std::env::temp_dir().join(format!("vivac-whole-{}", id::ulid()));
        let target = dir.join("config");
        let temporary = dir.join("config.tmp");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("occupied"), b"foreign sentinel").unwrap();
        let original_kind = replace_whole(&target, &temporary, b"new target")
            .unwrap_err()
            .kind();
        assert!(!temporary.exists());
        REPLACEMENT_CLEANUP_FAILURE.with(|failure| failure.set(true));
        let error = replace_whole(&target, &temporary, b"new target").unwrap_err();
        assert_eq!(error.kind(), original_kind);
        assert_eq!(fs::read(&temporary).unwrap(), b"new target");
        assert_eq!(
            fs::read(target.join("occupied")).unwrap(),
            b"foreign sentinel"
        );
        let message = error.to_string();
        fs::remove_dir_all(&dir).unwrap();
        assert!(
            message.contains(&temporary.display().to_string()),
            "{message}"
        );
        assert!(
            message.contains("injected replacement cleanup failure"),
            "{message}"
        );
    }

    #[test]
    fn build_fresh_writes_everything_fill_wrote_and_leaves_no_temp_sibling() {
        let root = std::env::temp_dir().join(format!("vivac-fresh-{}", id::ulid()));
        let dir = root.join(DIR);
        assert!(
            !dir.exists(),
            "the fixture must start with no .vivac/ at all"
        );
        let built = build_fresh(&dir, |tmp_dir| fs::write(tmp_dir.join("marker"), b"x")).unwrap();
        assert!(built);
        assert!(dir.join("marker").is_file());
        let siblings: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            siblings,
            vec![DIR.to_string()],
            "a temporary sibling directory was left behind: {siblings:?}"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn build_fresh_falls_back_without_running_fill_when_the_directory_is_already_there() {
        // `f566`, `d734`: an empty or hollow `.vivac/` that is already
        // there is planted in place, not through this helper -- there is
        // no fresh appearance left to make atomic. `fill` never runs at
        // all in that case, which this pins with a flag rather than
        // trusting the return value alone.
        let root = std::env::temp_dir().join(format!("vivac-exists-{}", id::ulid()));
        let dir = root.join(DIR);
        fs::create_dir_all(&dir).unwrap();
        let ran = std::cell::Cell::new(false);
        let built = build_fresh(&dir, |_tmp_dir| {
            ran.set(true);
            Ok(())
        })
        .unwrap();
        assert!(!built);
        assert!(!ran.get(), "fill ran even though vivac_dir already existed");
        fs::remove_dir_all(&root).ok();
    }

    /// The other half of `f735`: `Store::create` used to `create_dir_all(&d)`
    /// and only *afterwards* write `config`, `events` and `.gitignore`, so a
    /// reader resolving this same folder mid-plant could see the identical
    /// hollow shape `lane::write` could. Same proof, same shape: a reader
    /// spins in a tight loop against a writer planting a tree into a folder
    /// that does not exist yet, round after round. `already_planted` is
    /// enough to tell hollow apart here -- `Store::create` never writes a
    /// `lane` file, so `find_root`'s other way out of "hollow" never applies.
    #[test]
    fn a_reader_racing_a_fresh_plant_never_sees_vivac_dir_hollow() {
        const ROUNDS: usize = 500;
        for round in 0..ROUNDS {
            let root = std::env::temp_dir().join(format!("vivac-plant-race-{}", id::ulid()));
            let dir = root.join(DIR);
            let hollow_seen = std::sync::atomic::AtomicBool::new(false);
            let stop = std::sync::atomic::AtomicBool::new(false);
            std::thread::scope(|s| {
                s.spawn(|| {
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        if dir.is_dir() && !already_planted(&root) {
                            hollow_seen.store(true, std::sync::atomic::Ordering::Relaxed);
                            break;
                        }
                    }
                });
                Store::create(&root).unwrap();
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
            });
            fs::remove_dir_all(&root).ok();
            assert!(
                !hollow_seen.load(std::sync::atomic::Ordering::Relaxed),
                "a reader observed a hollow .vivac/ on round {round} of {ROUNDS}"
            );
        }
    }
    #[test]
    fn closing_and_reopening_leaves_the_config_byte_for_byte_as_it_was() {
        let tmp = std::env::temp_dir().join(format!("vivac-t-{}", id::ulid()));
        fs::create_dir_all(&tmp).unwrap();
        let mut s = Store::create(&tmp).unwrap();
        let path = tmp.join(DIR).join(CONFIG);
        let before = fs::read(&path).unwrap();
        assert!(s.config.shares());
        assert!(!String::from_utf8_lossy(&before).contains("share"));

        s.set_sharing(false).unwrap();
        assert!(!s.config.shares());
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("\"share\": false"));

        s.set_sharing(true).unwrap();
        assert!(s.config.shares());
        assert_eq!(before, fs::read(&path).unwrap());
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_closed_tree_stays_closed_when_the_config_is_locked() {
        let tmp = std::env::temp_dir().join(format!("vivac-t-{}", id::ulid()));
        fs::create_dir_all(&tmp).unwrap();
        let mut s = Store::create(&tmp).unwrap();
        s.set_sharing(false).unwrap();
        let lock = s.lock_for_write().unwrap();
        s.lock_lanes_in_config(&lock).unwrap();
        drop(lock);
        assert_eq!(s.config.version, ConfigVersion::Lanes);
        let on_disk = Store::open(tmp.clone()).unwrap();
        assert_eq!(on_disk.config.share, Some(false));
        fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_closed_tree_closes_to_every_project_but_its_own() {
        let mut c = Config::new_seeded();
        assert!(!c.closed_to(None));
        assert!(!c.closed_to(Some("another")));
        c.share = Some(true);
        assert!(!c.closed_to(Some("another")));
        c.share = Some(false);
        assert!(c.closed_to(None));
        assert!(c.closed_to(Some("another")));
        let own = c.project_id.clone();
        assert!(!c.closed_to(Some(&own)));
    }

    fn captured_artifact() -> crate::event::Body {
        crate::event::Body::ArtifactCaptured {
            artifact: id::ulid(),
            revision: id::ulid(),
            operation: id::ulid(),
            producer: id::ulid(),
            previous: None,
            source: "mockup.html".into(),
            site: "opaque-site".into(),
            size: 17,
            digest: "a".repeat(64),
            object: "objects/revision".into(),
        }
    }

    #[test]
    fn stale_config_upgrade_preserves_fresh_artifact_consent() {
        let root = std::env::temp_dir().join(format!("vivac-stale-consent-{}", id::ulid()));
        let mut writer = Store::create(&root).unwrap();
        let mut stale = Store::open(root.clone()).unwrap();
        let lock = writer.lock_for_write().unwrap();
        writer.set_allow_insecure_artifacts(&lock, true).unwrap();
        drop(lock);
        let mut value = serde_json::to_value(captured_artifact()).unwrap();
        value["type"] = "artifact.captured_v3".into();
        value["description"] = "Selected fixture".into();
        value["inspection"] =
            serde_json::to_value(crate::artifacts::policy::Inspection::permissive()).unwrap();
        let receipt: crate::event::Body = serde_json::from_value(value).unwrap();
        let lock = stale.lock_for_write().unwrap();
        stale.lock_if_needed([receipt].iter(), false).unwrap();
        assert!(stale.config.allows_insecure_artifacts());
        assert!(Store::open(root.clone())
            .unwrap()
            .config
            .allows_insecure_artifacts());
        assert_eq!(stale.config.version, ConfigVersion::ArtifactPolicy);
        drop(lock);
        drop(stale);
        drop(writer);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stale_config_upgrades_never_restore_revoked_consent_or_replace_fresh_authority() {
        for target in [
            ConfigVersion::Locked,
            ConfigVersion::Lanes,
            ConfigVersion::Agents,
            ConfigVersion::AgentAutomation,
            ConfigVersion::Artifacts,
        ] {
            let root = std::env::temp_dir().join(format!("vivac-stale-revocation-{}", id::ulid()));
            let mut stale = Store::create(&root).unwrap();
            let lock = stale.lock_for_write().unwrap();
            stale.set_allow_insecure_artifacts(&lock, true).unwrap();
            drop(lock);
            let mut writer = Store::open(root.clone()).unwrap();
            let lock = writer.lock_for_write().unwrap();
            writer.set_allow_insecure_artifacts(&lock, false).unwrap();
            writer.config.version = ConfigVersion::ArtifactPolicy;
            writer.config.project_id = id::ulid();
            writer.config.actor = format!("a_{}", &id::ulid()[..12]);
            writer.config.share = Some(false);
            write_config_atomic(&root, &writer.config).unwrap();
            drop(lock);
            let lock = stale.lock_for_write().unwrap();
            match target {
                ConfigVersion::Locked => stale.lock_if_needed(std::iter::empty(), true).unwrap(),
                ConfigVersion::Lanes => stale.lock_lanes_in_config(&lock).unwrap(),
                ConfigVersion::Agents => stale
                    .lock_if_needed(
                        [crate::event::Body::AgentBound {
                            agent: id::ulid(),
                            harness: "codex".into(),
                            path: ".codex/agents/reviewer.toml".into(),
                            baseline: None,
                        }]
                        .iter(),
                        false,
                    )
                    .unwrap(),
                ConfigVersion::AgentAutomation => stale
                    .lock_if_needed(
                        [crate::event::Body::AgentAutomationConfigured {
                            node: id::ulid(),
                            enabled: true,
                        }]
                        .iter(),
                        false,
                    )
                    .unwrap(),
                ConfigVersion::Artifacts => stale
                    .lock_if_needed([captured_artifact()].iter(), false)
                    .unwrap(),
                _ => unreachable!(),
            }
            assert!(!stale.config.allows_insecure_artifacts());
            assert_eq!(stale.config.version, ConfigVersion::ArtifactPolicy);
            assert_eq!(stale.config.project_id, writer.config.project_id);
            assert_eq!(stale.config.actor, writer.config.actor);
            assert_eq!(stale.config.share, writer.config.share);
            let disk = Store::open(root.clone()).unwrap();
            assert!(!disk.config.allows_insecure_artifacts());
            assert_eq!(disk.config.version, ConfigVersion::ArtifactPolicy);
            drop(lock);
            drop(disk);
            drop(stale);
            drop(writer);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn config_upgrade_refuses_invalid_fresh_authority_without_writes_or_value_echo() {
        let root = std::env::temp_dir().join(format!("vivac-invalid-upgrade-{}", id::ulid()));
        let mut store = Store::create(&root).unwrap();
        let config = root.join(DIR).join(CONFIG);
        let mut invalid = serde_json::to_value(&store.config).unwrap();
        invalid["version"] = "private-input-sentinel".into();
        let bytes = serde_json::to_vec(&invalid).unwrap();
        fs::write(&config, &bytes).unwrap();
        let before = fs::read(store.log()).unwrap();
        let lock = store.lock_for_write().unwrap();
        let error = match store.append(
            &lock,
            crate::lane::MAIN,
            vec![captured_artifact()],
            0,
            false,
        ) {
            Err(error) => error,
            Ok(_) => panic!("invalid fresh configuration allowed an append"),
        };
        assert!(!error.to_string().contains("private-input-sentinel"));
        assert_eq!(fs::read(&config).unwrap(), bytes);
        assert_eq!(fs::read(store.log()).unwrap(), before);
        assert_eq!(store.config.version, ConfigVersion::One);
        let error = store.lock_lanes_in_config(&lock).unwrap_err();
        assert!(!error.to_string().contains("private-input-sentinel"));
        assert_eq!(fs::read(config).unwrap(), bytes);
        assert_eq!(fs::read(store.log()).unwrap(), before);
        drop(lock);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ordinary_high_version_append_does_not_reread_missing_config() {
        let root = std::env::temp_dir().join(format!("vivac-ordinary-config-{}", id::ulid()));
        let mut store = Store::create(&root).unwrap();
        store.config.version = ConfigVersion::ArtifactPolicy;
        write_config_atomic(&root, &store.config).unwrap();
        let config = root.join(DIR).join(CONFIG);
        fs::rename(&config, root.join(DIR).join("config-held")).unwrap();
        let lock = store.lock_for_write().unwrap();
        store
            .append(
                &lock,
                crate::lane::MAIN,
                vec![crate::event::Body::NodeNoted {
                    node: id::ulid(),
                    note: "Ordinary fixture note".into(),
                }],
                0,
                false,
            )
            .unwrap();
        assert!(!config.exists());
        assert_eq!(store.read_all().unwrap().0.len(), 1);
        drop(lock);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn artifact_policy_config_precedes_receipts_and_survives_older_events() {
        let sentence = serde_json::to_value(ConfigVersion::ArtifactPolicy).unwrap();
        assert_ne!(
            sentence,
            serde_json::to_value(ConfigVersion::Artifacts).unwrap()
        );
        check_config_version(Some(&sentence)).unwrap();
        for tag in [
            "artifact.captured_v3",
            "artifact.bundle_captured_v3",
            "artifact.sqlite_application_captured_v2",
        ] {
            let root = std::env::temp_dir().join(format!("vivac-policy-{}", id::ulid()));
            let mut store = Store::create(&root).unwrap();
            let lock = store.lock_for_write().unwrap();
            store.set_allow_insecure_artifacts(&lock, true).unwrap();
            assert_eq!(store.config.version, ConfigVersion::One);
            let mut value = serde_json::to_value(captured_artifact()).unwrap();
            value["type"] = tag.into();
            value["description"] = "Selected application".into();
            value["selection"] = "selection.json".into();
            value["entrypoint"] = "index.html".into();
            value["member_count"] = 3.into();
            value["manifest_bytes"] = 500.into();
            value["database"] = "data.sqlite".into();
            value["profile"] = "sqlite-standalone-v1".into();
            value["runtime"] = "sqljs-asm-1.14.2".into();
            value["runtime_sha256"] = "a".repeat(64).into();
            value["inspection"] =
                serde_json::to_value(crate::artifacts::policy::Inspection::permissive()).unwrap();
            let body: crate::event::Body = serde_json::from_value(value).unwrap();
            store.lock_if_needed([body.clone()].iter(), false).unwrap();
            assert_eq!(store.read_all().unwrap().0.len(), 0);
            assert_eq!(
                peek_config_version(&root),
                Some(ConfigVersion::ArtifactPolicy)
            );
            store
                .append(&lock, crate::lane::MAIN, vec![body], 0, false)
                .unwrap();
            store
                .lock_if_needed([captured_artifact()].iter(), true)
                .unwrap();
            store.lock_lanes_in_config(&lock).unwrap();
            store
                .lock_if_needed(
                    [crate::event::Body::AgentAutomationConfigured {
                        node: id::ulid(),
                        enabled: true,
                    }]
                    .iter(),
                    true,
                )
                .unwrap();
            assert_eq!(store.config.version, ConfigVersion::ArtifactPolicy);
            drop(lock);
            store.set_sharing(false).unwrap();
            assert!(store.config.allows_insecure_artifacts());
            assert_eq!(store.config.version, ConfigVersion::ArtifactPolicy);
            assert_eq!(regenerated_version(&root), ConfigVersion::ArtifactPolicy);
            fs::remove_file(root.join(DIR).join(CONFIG)).unwrap();
            let reopened = Store::open(root.clone()).unwrap();
            assert_eq!(reopened.config.version, ConfigVersion::ArtifactPolicy);
            assert!(!reopened.config.allows_insecure_artifacts());
            drop(reopened);
            drop(store);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn artifact_config_sentence_round_trips_and_is_known() {
        let sentence =
            "this tree holds artifact custody, and this vivac is too old to read it: update vivac";
        let version = serde_json::to_value(ConfigVersion::Artifacts).unwrap();
        assert_eq!(version, sentence);
        check_config_version(Some(&version)).unwrap();
        assert_eq!(
            serde_json::from_value::<ConfigVersion>(version).unwrap(),
            ConfigVersion::Artifacts
        );
    }

    #[test]
    fn artifact_config_lock_survives_agent_events_lanes_and_regeneration_in_either_order() {
        for artifact_first in [false, true] {
            let tmp = std::env::temp_dir().join(format!("vivac-artifact-config-{}", id::ulid()));
            let mut store = Store::create(&tmp).unwrap();
            let lock = store.lock_for_write().unwrap();
            let automatic = crate::event::Body::AgentAutomationConfigured {
                node: id::ulid(),
                enabled: true,
            };
            let events = if artifact_first {
                vec![captured_artifact(), automatic.clone()]
            } else {
                vec![automatic.clone(), captured_artifact()]
            };
            for (seq, event) in events.into_iter().enumerate() {
                store
                    .append(&lock, crate::lane::MAIN, vec![event], seq as u64, false)
                    .unwrap();
            }
            assert_eq!(store.config.version, ConfigVersion::Artifacts);
            let bound = crate::event::Body::AgentBound {
                agent: id::ulid(),
                harness: "codex".into(),
                path: ".codex/agents/reviewer.toml".into(),
                baseline: None,
            };
            store
                .append(&lock, crate::lane::MAIN, vec![bound, automatic], 2, false)
                .unwrap();
            store.lock_lanes_in_config(&lock).unwrap();
            assert_eq!(store.config.version, ConfigVersion::Artifacts);
            let raw = fs::read_to_string(tmp.join(DIR).join(CONFIG)).unwrap();
            assert_eq!(read_config(&raw).unwrap().version, ConfigVersion::Artifacts);
            drop(lock);
            fs::remove_file(tmp.join(DIR).join(CONFIG)).unwrap();
            assert_eq!(
                Store::open(tmp.clone()).unwrap().config.version,
                ConfigVersion::Artifacts
            );
            fs::remove_dir_all(tmp).unwrap();
        }
    }

    #[test]
    fn artifact_config_regeneration_prioritizes_custody_over_recorded_prompts() {
        for artifact_first in [false, true] {
            let tmp =
                std::env::temp_dir().join(format!("vivac-artifact-prompt-config-{}", id::ulid()));
            let store = Store::create(&tmp).unwrap();
            let capture = serde_json::json!({"payload": captured_artifact()}).to_string();
            let prompt = serde_json::json!({"payload": {
                "type": "agent.recorded", "definition": {"prompt": {"source": "prompts/reviewer.md"}}
            }}).to_string();
            let lines = if artifact_first {
                [capture, prompt]
            } else {
                [prompt, capture]
            };
            fs::write(store.log(), lines.join("\n")).unwrap();
            assert_eq!(regenerated_version(&tmp), ConfigVersion::Artifacts);
            fs::remove_dir_all(tmp).unwrap();
        }
    }

    #[test]
    fn artifact_config_is_locked_before_its_first_event_is_appended() {
        let tmp = std::env::temp_dir().join(format!("vivac-artifact-first-config-{}", id::ulid()));
        let mut store = Store::create(&tmp).unwrap();
        let lock = store.lock_for_write().unwrap();
        store
            .lock_if_needed([captured_artifact()].iter(), false)
            .unwrap();
        assert_eq!(
            read_config(&fs::read_to_string(tmp.join(DIR).join(CONFIG)).unwrap())
                .unwrap()
                .version,
            ConfigVersion::Artifacts
        );
        assert_eq!(store.read_all().unwrap().0.len(), 0);
        drop(lock);
        fs::remove_dir_all(tmp).unwrap();
    }
}
