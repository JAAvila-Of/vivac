use crate::linux_spawn::{SpawnOwner, SpawnSpec};
use md5::{Digest as MdDigest, Md5};
use sha2::{Digest as ShaDigest, Sha256};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

const BINARY_LIMIT: u64 = 16 * 1024 * 1024;
const METADATA_LIMIT: usize = 1024 * 1024;
/// The package status file has one entry for every installed package, so its
/// size follows the system: some 150 KB on the minimal test systems and several
/// megabytes on a desktop or a build host. This bound is far above that and
/// still fixed, against a file made to use up memory. The file is never read
/// whole: the entry of the client package is taken as the data goes by.
const STATUS_LIMIT: u64 = 64 * 1024 * 1024;
/// The longest line kept while scanning the status file, and the biggest
/// entry taken from it.
const STATUS_LINE_LIMIT: usize = 64 * 1024;
const STATUS_ENTRY_LIMIT: usize = 256 * 1024;
const SYSTEM_PATHS: [&str; 5] = [
    "/usr/bin/ssh",
    "/usr/bin/ssh-keygen",
    "/usr/bin/ssh-agent",
    "/usr/bin/ssh-add",
    "/usr/bin/dpkg-query",
];
const REDIRECTS_PATH: &str = "/var/lib/dpkg/diversions";
const METADATA_PATHS: [&str; 4] = [
    "/etc/os-release",
    "/var/lib/dpkg/status",
    "/var/lib/dpkg/info/openssh-client.list",
    "/var/lib/dpkg/info/openssh-client.md5sums",
];
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

fn require(condition: bool) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Ubuntu provider was refused",
        ))
    }
}

fn ascii_metadata(data: &[u8], limit: usize) -> io::Result<&str> {
    require(data.len() <= limit && data.is_ascii())?;
    std::str::from_utf8(data).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

/// Splits on the newline alone, which is what the package tools and the release file use.
/// Any other separator stays inside its line and fails the checks of that
/// line, so a return or a form feed is never taken for a line break.
fn metadata_lines(data: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = data.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

/// One admitted release: its `VERSION_ID`, the upstream build of the client the
/// review covered, and the revision family of that release's package. A
/// revision of the same upstream version and family is accepted from the
/// reviewed one upward, so a security update needs no new review and a lower
/// revision than the reviewed fix is refused.
#[derive(Debug)]
struct Profile {
    version_id: &'static str,
    /// Epoch and upstream version of the reviewed package, with the dash.
    upstream: &'static str,
    /// Package revision up to the number that changes with each update.
    family: &'static str,
    /// The reviewed update number.
    reviewed: u32,
}

const PROFILES: [Profile; 2] = [
    Profile {
        version_id: "24.04",
        upstream: "1:9.6p1-",
        family: "3ubuntu13.",
        reviewed: 20,
    },
    Profile {
        version_id: "26.04",
        upstream: "1:10.2p1-",
        family: "2ubuntu3.",
        reviewed: 8,
    },
];

impl Profile {
    fn accepts(&self, version: &str) -> bool {
        let Some(update) = version
            .strip_prefix(self.upstream)
            .and_then(|rest| rest.strip_prefix(self.family))
        else {
            return false;
        };
        let canonical = !update.is_empty()
            && update.len() <= 6
            && update.bytes().all(|byte| byte.is_ascii_digit())
            && (update == "0" || !update.starts_with('0'));
        canonical && update.parse::<u32>().is_ok_and(|n| n >= self.reviewed)
    }

    fn describe(&self) -> String {
        format!(
            "Ubuntu {} with openssh-client {}{}N, N >= {}",
            self.version_id, self.upstream, self.family, self.reviewed
        )
    }
}

fn admitted_profiles() -> String {
    PROFILES
        .iter()
        .map(Profile::describe)
        .collect::<Vec<_>>()
        .join("; ")
}

fn refused_build(found: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "Ubuntu provider was refused: found {found}; accredited: {}",
            admitted_profiles()
        ),
    )
}

/// Gives a failure of one admission step a message that says what was being
/// checked and why it failed, with no path beyond the fixed system ones. A
/// refusal that already names the build or the file keeps its own message.
fn stage<T>(what: &str, result: io::Result<T>) -> io::Result<T> {
    result.map_err(|error| {
        if error
            .to_string()
            .starts_with("Ubuntu provider was refused:")
        {
            return error;
        }
        io::Error::new(
            error.kind(),
            format!(
                "Ubuntu provider was refused: {what} failed ({})",
                error.kind().to_string().to_lowercase()
            ),
        )
    })
}

/// Text that is safe to print: the bounded ASCII metadata without controls.
fn safe_text(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_ascii_graphic() { c } else { '?' })
        .take(64)
        .collect()
}

fn parse_os_release(data: &[u8]) -> io::Result<&'static Profile> {
    let mut values = BTreeMap::new();
    for line in metadata_lines(ascii_metadata(data, METADATA_LIMIT)?) {
        let (key, raw) = line.split_once('=').unwrap_or((line, ""));
        if !matches!(key, "ID" | "VERSION_ID") {
            continue;
        }
        let value = if raw.starts_with('"') {
            raw.strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .unwrap_or("")
        } else {
            raw
        };
        require(
            !value.is_empty()
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte)),
        )?;
        require(values.insert(key, value).is_none())?;
    }
    let found = |values: &BTreeMap<&str, &str>| {
        format!(
            "{} {}",
            safe_text(values.get("ID").unwrap_or(&"unknown")),
            safe_text(values.get("VERSION_ID").unwrap_or(&"unknown"))
        )
    };
    if values.get("ID") != Some(&"ubuntu") {
        return Err(refused_build(&found(&values)));
    }
    PROFILES
        .iter()
        .find(|profile| values.get("VERSION_ID") == Some(&profile.version_id))
        .ok_or_else(|| refused_build(&found(&values)))
}

fn parse_package(data: &[u8], profile: &Profile) -> io::Result<()> {
    let text = ascii_metadata(data, 512)?;
    let fields: Vec<_> = text.strip_suffix('\n').unwrap_or("").split('\t').collect();
    let accepted = cfg!(target_arch = "x86_64")
        && fields.len() == 4
        && fields[0] == "openssh-client"
        && profile.accepts(fields[1])
        && fields[2] == "amd64"
        && fields[3] == "installed";
    if accepted {
        Ok(())
    } else {
        Err(refused_build(&format!(
            "Ubuntu {} with {}",
            profile.version_id,
            fields
                .iter()
                .map(|field| safe_text(field))
                .collect::<Vec<_>>()
                .join(" ")
        )))
    }
}

fn parse_md5(data: &[u8]) -> io::Result<BTreeMap<String, String>> {
    let mut values = BTreeMap::new();
    for line in metadata_lines(ascii_metadata(data, METADATA_LIMIT)?) {
        let (checksum, path) = line.split_once("  ").unwrap_or(("", ""));
        require(
            checksum.len() == 32
                && checksum
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        )?;
        require(
            !path.is_empty()
                && !path.starts_with('/')
                && path
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_+./:@-".contains(&byte)),
        )?;
        require(path.split('/').all(|part| !matches!(part, "" | "." | "..")))?;
        require(
            values
                .insert(path.to_owned(), checksum.to_owned())
                .is_none(),
        )?;
    }
    require(!values.is_empty())?;
    Ok(values)
}

/// Reads what the package database says about the client executables without
/// searching it: the file list of the client package must name each of them
/// once, and the list of replaced paths, when there is one, must not mention any.
/// The list is the package's own record of what it installed, so this asks the
/// question a search of every package would, from the one file that answers it.
fn check_package_files(list: &[u8], redirects: Option<&[u8]>) -> io::Result<()> {
    let refused_file = |what: String| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Ubuntu provider was refused: {what}"),
        )
    };
    let listed = metadata_lines(ascii_metadata(list, METADATA_LIMIT)?);
    for path in &SYSTEM_PATHS[..4] {
        if listed.iter().filter(|line| *line == path).count() != 1 {
            return Err(refused_file(format!(
                "the openssh-client file list does not name {path} exactly once"
            )));
        }
    }
    if let Some(data) = redirects {
        let lines = metadata_lines(ascii_metadata(data, METADATA_LIMIT)?);
        require(lines.len().is_multiple_of(3))?;
        // Each entry is three lines: the path that is replaced, where it goes and
        // the package that replaces it.
        for (index, line) in lines.iter().enumerate() {
            if index % 3 < 2 && SYSTEM_PATHS[..4].contains(line) {
                return Err(refused_file(format!("a package diversion covers {line}")));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Identity {
    device: u64,
    inode: u64,
    mode: u32,
    uid: u32,
    gid: u32,
    links: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Identity {
    fn from_metadata(value: &Metadata) -> Self {
        Self {
            device: value.dev(),
            inode: value.ino(),
            mode: value.mode(),
            uid: value.uid(),
            gid: value.gid(),
            links: value.nlink(),
            size: value.size(),
            modified: (value.mtime(), value.mtime_nsec()),
            changed: (value.ctime(), value.ctime_nsec()),
        }
    }

    fn validate(
        &self,
        executable: bool,
        allow_setgid: bool,
        limit: u64,
        allow_empty: bool,
    ) -> io::Result<()> {
        require(
            self.mode & libc::S_IFMT == libc::S_IFREG && self.uid == 0 && self.mode & 0o022 == 0,
        )?;
        require(
            self.mode & libc::S_ISUID == 0 && (allow_setgid || self.mode & libc::S_ISGID == 0),
        )?;
        require((allow_empty || self.size > 0) && self.size <= limit)?;
        require(!executable || self.mode & 0o111 != 0)
    }
}

fn check_directory_chain(path: &Path) -> io::Result<()> {
    require(path.is_absolute())?;
    let mut parents: Vec<_> = path.ancestors().skip(1).collect();
    parents.reverse();
    for parent in parents {
        let metadata = fs::symlink_metadata(parent)?;
        require(metadata.uid() == 0)?;
        if !metadata.file_type().is_symlink() {
            require(metadata.is_dir() && metadata.mode() & 0o022 == 0)?;
        }
    }
    Ok(())
}

struct RetainedFile {
    original: PathBuf,
    resolved: PathBuf,
    file: File,
    identity: Identity,
    sha256: [u8; 32],
    executable: bool,
    allow_setgid: bool,
    limit: u64,
    allow_empty: bool,
}

impl RetainedFile {
    fn open(original: &Path, executable: bool, allow_setgid: bool) -> io::Result<Self> {
        let limit = if executable {
            BINARY_LIMIT
        } else {
            METADATA_LIMIT as u64
        };
        Self::open_limited(original, executable, allow_setgid, limit, false)
    }

    /// A file that may be present and empty, such as the list of replaced paths
    /// that the package tools leave behind once the last one is removed. It is retained and
    /// checked like any other; only its size may be zero.
    fn open_with_empty(original: &Path) -> io::Result<Self> {
        Self::open_limited(original, false, false, METADATA_LIMIT as u64, true)
    }

    fn open_limited(
        original: &Path,
        executable: bool,
        allow_setgid: bool,
        limit: u64,
        allow_empty: bool,
    ) -> io::Result<Self> {
        check_directory_chain(original)?;
        require(fs::symlink_metadata(original)?.uid() == 0)?;
        let resolved = fs::canonicalize(original)?;
        check_directory_chain(&resolved)?;
        let identity = Identity::from_metadata(&fs::symlink_metadata(&resolved)?);
        if identity.size > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Ubuntu provider was refused: {} is larger than its bound of {limit} bytes",
                    original.display()
                ),
            ));
        }
        identity.validate(executable, allow_setgid, limit, allow_empty)?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(&resolved)?;
        require(
            Identity::from_metadata(&file.metadata()?) == identity
                && Identity::from_metadata(&fs::symlink_metadata(&resolved)?) == identity,
        )?;
        let mut retained = Self {
            original: original.to_owned(),
            resolved,
            file,
            identity,
            sha256: [0; 32],
            executable,
            allow_setgid,
            limit,
            allow_empty,
        };
        if executable {
            let mut magic = [0; 4];
            retained.file.read_exact_at(&mut magic, 0)?;
            require(magic == *b"\x7fELF")?;
        }
        retained.sha256 = retained.sha256_digest()?;
        retained.revalidate()?;
        Ok(retained)
    }

    fn check_identity(&self) -> io::Result<()> {
        check_directory_chain(&self.original)?;
        require(
            fs::symlink_metadata(&self.original)?.uid() == 0
                && fs::canonicalize(&self.original)? == self.resolved,
        )?;
        check_directory_chain(&self.resolved)?;
        let current = Identity::from_metadata(&self.file.metadata()?);
        require(
            Identity::from_metadata(&fs::symlink_metadata(&self.resolved)?) == self.identity
                && current == self.identity,
        )?;
        current.validate(
            self.executable,
            self.allow_setgid,
            self.limit,
            self.allow_empty,
        )
    }

    fn stream(&self, mut consume: impl FnMut(&[u8])) -> io::Result<()> {
        let mut buffer = [0; 65536];
        let mut position = 0;
        while position < self.identity.size {
            let length = (self.identity.size - position).min(buffer.len() as u64) as usize;
            self.file.read_exact_at(&mut buffer[..length], position)?;
            consume(&buffer[..length]);
            position += length as u64;
        }
        let mut extra = [0];
        require(self.file.read_at(&mut extra, position)? == 0)
    }

    fn sha256_digest(&self) -> io::Result<[u8; 32]> {
        let mut digest = Sha256::new();
        self.stream(|chunk| ShaDigest::update(&mut digest, chunk))?;
        Ok(ShaDigest::finalize(digest).into())
    }

    fn md5_digest(&self) -> io::Result<String> {
        self.revalidate()?;
        let mut digest = Md5::new();
        self.stream(|chunk| MdDigest::update(&mut digest, chunk))?;
        self.revalidate()?;
        let bytes = MdDigest::finalize(digest);
        let alphabet = b"0123456789abcdef";
        let mut encoded = String::with_capacity(32);
        for byte in bytes {
            encoded.push(char::from(alphabet[(byte >> 4) as usize]));
            encoded.push(char::from(alphabet[(byte & 15) as usize]));
        }
        Ok(encoded)
    }

    fn revalidate(&self) -> io::Result<()> {
        self.check_identity()?;
        require(self.sha256_digest()? == self.sha256)?;
        self.check_identity()
    }

    fn read_metadata(&self) -> io::Result<Vec<u8>> {
        require(!self.executable)?;
        self.revalidate()?;
        let mut data = vec![0; self.identity.size as usize];
        self.file.read_exact_at(&mut data, 0)?;
        self.revalidate()?;
        Ok(data)
    }

    fn duplicate(&self) -> io::Result<OwnedFd> {
        self.revalidate()?;
        let descriptor = duplicate(self.file.as_raw_fd())?;
        self.revalidate()?;
        Ok(descriptor)
    }
}

/// Picks the entry of the client package out of a status file one chunk at a
/// time, keeping one line and one entry at most. The file is untrusted text of
/// unbounded shape within its size cap, so nothing else is kept.
#[derive(Default)]
struct StatusScan {
    line: Vec<u8>,
    overflow: bool,
    in_target: bool,
    entry: Vec<u8>,
    found: u32,
    failed: bool,
}

impl StatusScan {
    fn push_chunk(&mut self, chunk: &[u8]) {
        for &byte in chunk {
            if byte == b'\n' {
                self.end_line();
            } else if self.line.len() < STATUS_LINE_LIMIT {
                self.line.push(byte);
            } else {
                self.overflow = true;
            }
        }
    }

    fn end_line(&mut self) {
        let line = std::mem::take(&mut self.line);
        let overflow = std::mem::take(&mut self.overflow);
        if line.is_empty() && !overflow {
            self.in_target = false;
            return;
        }
        if !overflow && line.starts_with(b"Package: ") {
            self.in_target = &line[9..] == b"openssh-client";
            if self.in_target {
                self.found += 1;
                self.entry.clear();
            }
        }
        if self.in_target {
            if overflow || self.entry.len() + line.len() + 1 > STATUS_ENTRY_LIMIT {
                self.failed = true;
                return;
            }
            self.entry.extend_from_slice(&line);
            self.entry.push(b'\n');
        }
    }

    /// The entry, when there is exactly one and it stayed within its bounds.
    fn finish(mut self) -> io::Result<Vec<u8>> {
        if !self.line.is_empty() {
            self.end_line();
        }
        require(!self.failed && self.found == 1)?;
        Ok(self.entry)
    }
}

/// The value of a field that appears exactly once in an entry.
fn entry_field<'a>(entry: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let prefix = format!("{name}: ");
    let mut values = entry
        .split(|byte| *byte == b'\n')
        .filter_map(|line| line.strip_prefix(prefix.as_bytes()));
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

/// What the retained status file says about the client package must be what the
/// package query reported: same version, arch and installed state.
fn status_matches_query(entry: &[u8], query: &[u8]) -> io::Result<()> {
    let text = ascii_metadata(query, 512)?;
    let fields: Vec<_> = text.strip_suffix('\n').unwrap_or("").split('\t').collect();
    require(fields.len() == 4)?;
    require(
        entry_field(entry, "Version") == Some(fields[1].as_bytes())
            && entry_field(entry, "Architecture") == Some(fields[2].as_bytes())
            && fields[3] == "installed"
            && entry_field(entry, "Status") == Some(b"install ok installed"),
    )
}

pub struct UbuntuProvider {
    executables: [RetainedFile; 5],
    metadata: [RetainedFile; 4],
    /// The list of replaced paths, when the system has any; none is a system
    /// without any.
    redirects: Option<RetainedFile>,
}

impl UbuntuProvider {
    /// Runs the whole admission and discards its result, so a command can
    /// refuse a build that was not reviewed, and say which one, before it asks for
    /// anything from the person.
    pub fn preflight() -> io::Result<()> {
        Self::select().map(drop)
    }

    /// The entry of the client package in the retained status file, read through
    /// the retained descriptor and checked before and after for any change.
    fn status_entry(&self) -> io::Result<Vec<u8>> {
        let file = &self.metadata[1];
        file.revalidate()?;
        let mut scan = StatusScan::default();
        file.stream(|chunk| scan.push_chunk(chunk))?;
        file.revalidate()?;
        scan.finish()
    }

    pub fn select() -> io::Result<Self> {
        let open = |path: &str, executable: bool, setgid: bool| {
            stage(
                &format!("retaining {path}"),
                RetainedFile::open(Path::new(path), executable, setgid),
            )
        };
        let provider = Self {
            executables: [
                open(SYSTEM_PATHS[0], true, false)?,
                open(SYSTEM_PATHS[1], true, false)?,
                open(SYSTEM_PATHS[2], true, true)?,
                open(SYSTEM_PATHS[3], true, false)?,
                open(SYSTEM_PATHS[4], true, false)?,
            ],
            redirects: match fs::symlink_metadata(REDIRECTS_PATH) {
                Ok(_) => Some(stage(
                    &format!("retaining {REDIRECTS_PATH}"),
                    RetainedFile::open_with_empty(Path::new(REDIRECTS_PATH)),
                )?),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => {
                    return stage("looking for the package diversions", Err(error));
                }
            },
            metadata: [
                open(METADATA_PATHS[0], false, false)?,
                stage(
                    &format!("retaining {}", METADATA_PATHS[1]),
                    RetainedFile::open_limited(
                        Path::new(METADATA_PATHS[1]),
                        false,
                        false,
                        STATUS_LIMIT,
                        false,
                    ),
                )?,
                open(METADATA_PATHS[2], false, false)?,
                open(METADATA_PATHS[3], false, false)?,
            ],
        };
        let release = stage(
            "reading the operating system release",
            provider.metadata[0].read_metadata(),
        )?;
        let profile = stage(
            "reading the operating system identity",
            parse_os_release(&release),
        )?;
        let package = stage(
            "querying the installed openssh-client package",
            provider.query(
                &[
                    "--admindir=/var/lib/dpkg",
                    "-W",
                    "-f=${Package}\t${Version}\t${Architecture}\t${db:Status-Status}\n",
                    "openssh-client",
                ],
                512,
            ),
        )?;
        stage(
            "checking the installed openssh-client package",
            parse_package(&package, profile),
        )?;
        let status = stage(
            "reading the openssh-client entry of the package status file",
            provider.status_entry(),
        )?;
        stage(
            "comparing the package status file with the package query",
            status_matches_query(&status, &package),
        )?;
        let list = stage(
            "reading the openssh-client file list",
            provider.metadata[2].read_metadata(),
        )?;
        let redirects = match &provider.redirects {
            Some(file) => Some(stage(
                "reading the package diversions",
                file.read_metadata(),
            )?),
            None => None,
        };
        stage(
            "checking that openssh-client lists the OpenSSH executables and that none is diverted",
            check_package_files(&list, redirects.as_deref()),
        )?;
        let sums = stage(
            "reading the package checksums",
            provider.metadata[3].read_metadata(),
        )?;
        let checksums = stage("parsing the package checksums", parse_md5(&sums))?;
        for (path, file) in SYSTEM_PATHS[..4].iter().zip(&provider.executables[..4]) {
            let checksum = stage(&format!("hashing {path}"), file.md5_digest())?;
            if checksums.get(path.trim_start_matches('/')) != Some(&checksum) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "Ubuntu provider was refused: {path} differs from the checksum in the openssh-client package"
                    ),
                ));
            }
        }
        stage(
            "revalidating the retained executables and metadata",
            provider.revalidate_admission(),
        )?;
        Ok(provider)
    }

    /// Checks everything the admission rests on, the package metadata files as
    /// well as the executables. Only admission does this.
    fn revalidate_admission(&self) -> io::Result<()> {
        for file in self
            .executables
            .iter()
            .chain(&self.metadata)
            .chain(&self.redirects)
        {
            file.revalidate()?;
        }
        Ok(())
    }

    /// What every later step checks: the retained executables, by identity and
    /// digest. The package metadata files were read and checked at admission and
    /// say what the executables were then; the executables themselves are what
    /// runs, so a package upgrade, which replaces them, still ends a session,
    /// while an unrelated change to the package database does not.
    pub fn revalidate(&self) -> io::Result<()> {
        for file in &self.executables {
            file.revalidate()?;
        }
        Ok(())
    }

    pub fn launch_executables(&self) -> io::Result<[OwnedFd; 2]> {
        self.revalidate()?;
        let agent = self.executables[2].duplicate()?;
        let loader = self.executables[3].duplicate()?;
        self.revalidate()?;
        Ok([agent, loader])
    }

    fn query(&self, arguments: &[&str], limit: usize) -> io::Result<Vec<u8>> {
        self.revalidate_admission()?;
        let mut retained = Vec::with_capacity(8);
        for file in self.executables[..4].iter().chain(&self.metadata) {
            retained.push(file.duplicate()?);
        }
        let result = bounded_query(self.executables[4].duplicate()?, retained, arguments, limit);
        self.revalidate_admission()?;
        result
    }
}

pub fn agent_spec(executable: &OwnedFd, socket: &Path, home: &Path) -> io::Result<SpawnSpec> {
    require(socket.is_absolute() && home.is_absolute())?;
    let null = || {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/null")
            .map(OwnedFd::from)
    };
    Ok(SpawnSpec {
        executable: duplicate(executable.as_raw_fd())?,
        arg0: SYSTEM_PATHS[2].into(),
        arguments: vec!["-D".into(), "-a".into(), socket.as_os_str().to_owned()],
        environment: vec![
            ("HOME".into(), home.as_os_str().to_owned()),
            ("LANG".into(), "C".into()),
            ("LC_ALL".into(), "C".into()),
            ("PATH".into(), "/usr/bin:/bin".into()),
        ],
        stdio: [null()?, null()?, null()?],
        inherited: Vec::new(),
        retained: Vec::new(),
        new_session: true,
        controlling_tty: None,
        probe: None,
    })
}

fn duplicate(descriptor: RawFd) -> io::Result<OwnedFd> {
    // SAFETY: fcntl creates a distinct descriptor with close-on-exec set.
    let result = unsafe { libc::fcntl(descriptor, libc::F_DUPFD_CLOEXEC, 3) };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful call transferred a new descriptor to this scope.
    Ok(unsafe { OwnedFd::from_raw_fd(result) })
}

fn pipe() -> io::Result<(File, OwnedFd)> {
    let mut descriptors = [-1; 2];
    // SAFETY: descriptors points to two writable integers.
    if unsafe { libc::pipe2(descriptors.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: pipe2 created both descriptors, each owned once here.
    let read = unsafe { OwnedFd::from_raw_fd(descriptors[0]) };
    // SAFETY: this is the independent write descriptor returned by pipe2.
    let write = unsafe { OwnedFd::from_raw_fd(descriptors[1]) };
    let read = duplicate(read.as_raw_fd())?;
    let write = duplicate(write.as_raw_fd())?;
    // SAFETY: F_GETFL queries the live descriptor; F_SETFL changes only its flags.
    let flags = unsafe { libc::fcntl(read.as_raw_fd(), libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(read.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((File::from(read), write))
}

fn drain(file: &mut File, output: &mut Vec<u8>, limit: usize) -> io::Result<bool> {
    let mut buffer = [0; 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok(true),
            Ok(count) => {
                require(
                    output
                        .len()
                        .checked_add(count)
                        .is_some_and(|length| length <= limit),
                )?;
                output.extend_from_slice(&buffer[..count]);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

fn bounded_query(
    executable: OwnedFd,
    retained: Vec<OwnedFd>,
    arguments: &[&str],
    limit: usize,
) -> io::Result<Vec<u8>> {
    let (mut stdout, stdout_write) = pipe()?;
    let (mut stderr, stderr_write) = pipe()?;
    let null = File::open("/dev/null")?;
    let mut owner = SpawnOwner::new()?;
    let result = (|| {
        let deadline = Instant::now() + QUERY_TIMEOUT;
        let receipt = owner.spawn(SpawnSpec {
            executable,
            arg0: OsString::from("/usr/bin/dpkg-query"),
            arguments: arguments
                .iter()
                .map(|argument| OsString::from(*argument))
                .collect(),
            environment: [
                ("LC_ALL", "C"),
                ("LANG", "C"),
                ("PATH", "/usr/bin:/bin"),
                ("HOME", "/nonexistent"),
            ]
            .into_iter()
            .map(|(key, value)| (OsString::from(key), OsString::from(value)))
            .collect(),
            stdio: [duplicate(null.as_raw_fd())?, stdout_write, stderr_write],
            inherited: Vec::new(),
            retained,
            new_session: false,
            controlling_tty: None,
            probe: None,
        })?;
        let mut output = Vec::new();
        let mut errors = Vec::new();
        let exit = loop {
            if Instant::now() >= deadline {
                return Err(io::Error::from_raw_os_error(libc::ETIMEDOUT));
            }
            drain(&mut stdout, &mut output, limit)?;
            drain(&mut stderr, &mut errors, 512)?;
            require(errors.is_empty())?;
            if let Some(exit) = owner.try_wait(receipt.token)? {
                require(
                    exit.token == receipt.token
                        && exit.pid == receipt.pid
                        && exit.code == Some(0)
                        && exit.signal.is_none(),
                )?;
                break exit;
            }
            thread::sleep(Duration::from_millis(2));
        };
        require(owner.shutdown(SHUTDOWN_TIMEOUT)? == [exit])?;
        loop {
            let stdout_eof = drain(&mut stdout, &mut output, limit)?;
            let stderr_eof = drain(&mut stderr, &mut errors, 512)?;
            require(errors.is_empty())?;
            if stdout_eof && stderr_eof {
                break;
            }
            if Instant::now() >= deadline {
                return Err(io::Error::from_raw_os_error(libc::ETIMEDOUT));
            }
            thread::sleep(Duration::from_millis(2));
        }
        Ok(output)
    })();
    if result.is_err() {
        let _ = owner.shutdown(SHUTDOWN_TIMEOUT);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "ubuntu-provider-{}-{}",
                std::process::id(),
                NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            check_directory_chain(&path.join("fixture")).unwrap();
            Self(path)
        }

        fn file(&self, name: &str, data: &[u8], mode: u32) -> PathBuf {
            let path = self.0.join(name);
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .unwrap();
            std::io::Write::write_all(&mut file, data).unwrap();
            file.set_permissions(fs::Permissions::from_mode(mode))
                .unwrap();
            path
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn ubuntu_profile_accepts_the_observed_build_and_complete_metadata() {
        let profile =
            parse_os_release(b"NAME=\"Ubuntu\"\nID=ubuntu\nVERSION_ID=\"24.04\"\n").unwrap();
        parse_package(
            b"openssh-client\t1:9.6p1-3ubuntu13.20\tamd64\tinstalled\n",
            profile,
        )
        .unwrap();
        let sums = parse_md5(b"900150983cd24fb0d6963f7d28e17f72  usr/bin/ssh\nd41d8cd98f00b204e9800998ecf8427e  usr/share/example\n").unwrap();
        assert_eq!(sums.len(), 2);
        assert_eq!(
            sums.get("usr/bin/ssh").unwrap(),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        check_package_files(
            b"/usr/bin/ssh-add\n/usr/bin/ssh\n/usr/bin/ssh-agent\n/usr/bin/ssh-keygen\n/usr/share/doc\n",
            None,
        )
        .unwrap();
    }

    #[test]
    fn ubuntu_profile_bounds_every_metadata_receipt() {
        assert!(parse_os_release(&vec![b'a'; METADATA_LIMIT + 1]).is_err());
        assert!(parse_md5(&vec![b'a'; METADATA_LIMIT + 1]).is_err());
        assert!(parse_package(&vec![b'a'; 513], &PROFILES[0]).is_err());
        assert!(check_package_files(&vec![b'a'; METADATA_LIMIT + 1], None).is_err());
    }

    #[test]
    #[ignore = "needs root: the fixture must sit under a root-owned chain; CI runs it with sudo"]
    fn retained_metadata_reads_and_hashes_the_owned_object() {
        let fixture = Fixture::new();
        let path = fixture.file("metadata", b"abc", 0o644);
        let retained = RetainedFile::open(&path, false, false).unwrap();
        assert_eq!(retained.read_metadata().unwrap(), b"abc");
        assert_eq!(
            retained.md5_digest().unwrap(),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        let duplicate = retained.duplicate().unwrap();
        assert!(duplicate.as_raw_fd() >= 3);
        // SAFETY: F_GETFD only queries this live, owned descriptor.
        assert_ne!(
            unsafe { libc::fcntl(duplicate.as_raw_fd(), libc::F_GETFD) } & libc::FD_CLOEXEC,
            0
        );
    }

    #[test]
    #[ignore = "needs root: the fixture must sit under a root-owned chain; CI runs it with sudo"]
    fn retained_executable_streams_beyond_one_buffer_and_checks_elf() {
        let fixture = Fixture::new();
        let mut bytes = vec![b'x'; 2 * 65536 + 17];
        bytes[..4].copy_from_slice(b"\x7fELF");
        let path = fixture.file("elf", &bytes, 0o755);
        let retained = RetainedFile::open(&path, true, false).unwrap();
        let expected: [u8; 32] = Sha256::digest(&bytes).into();
        assert_eq!(retained.sha256, expected);
        assert!(retained.read_metadata().is_err());
        let not_elf = fixture.file("not-elf", b"plain executable", 0o755);
        assert!(RetainedFile::open(&not_elf, true, false).is_err());
    }

    #[test]
    #[ignore = "needs root: the fixture must sit under a root-owned chain; CI runs it with sudo"]
    fn retained_file_refuses_unsafe_permissions_and_privilege_bits() {
        let fixture = Fixture::new();
        for (index, mode) in [0o777, 0o775, 0o4755, 0o2755, 0o644]
            .into_iter()
            .enumerate()
        {
            let path = fixture.file(&format!("unsafe-{index}"), b"\x7fELFfixture", mode);
            assert!(RetainedFile::open(&path, true, false).is_err());
        }
        let agent = fixture.file("agent", b"\x7fELFfixture", 0o2755);
        RetainedFile::open(&agent, true, true).unwrap();
        let retained = RetainedFile::open(&agent, true, true).unwrap();
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o2777)).unwrap();
        assert!(retained.revalidate().is_err());
    }

    #[test]
    #[ignore = "needs root: the fixture must sit under a root-owned chain; CI runs it with sudo"]
    fn retained_file_refuses_wrong_owner_and_size_profiles() {
        let mut identity = Identity {
            device: 1,
            inode: 1,
            mode: libc::S_IFREG | 0o755,
            uid: 0,
            gid: 0,
            links: 1,
            size: 4,
            modified: (0, 0),
            changed: (0, 0),
        };
        identity.validate(true, false, BINARY_LIMIT, false).unwrap();
        identity.uid = 1;
        assert!(identity.validate(true, false, BINARY_LIMIT, false).is_err());
        identity.uid = 0;
        for size in [0, BINARY_LIMIT + 1] {
            identity.size = size;
            assert!(identity.validate(true, false, BINARY_LIMIT, false).is_err());
        }
        identity.size = METADATA_LIMIT as u64 + 1;
        assert!(identity
            .validate(false, false, METADATA_LIMIT as u64, false)
            .is_err());
        let fixture = Fixture::new();
        assert!(RetainedFile::open(&fixture.0, false, false).is_err());
        let empty = fixture.file("empty", b"", 0o644);
        assert!(RetainedFile::open(&empty, false, false).is_err());
    }

    #[test]
    #[ignore = "needs root: the fixture must sit under a root-owned chain; CI runs it with sudo"]
    fn retained_file_detects_content_and_object_replacement() {
        let fixture = Fixture::new();
        let path = fixture.file("metadata", b"abc", 0o644);
        let retained = RetainedFile::open(&path, false, false).unwrap();
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all_at(b"xyz", 0).unwrap();
        assert!(retained.revalidate().is_err());
        let path = fixture.file("original", b"abc", 0o644);
        let retained = RetainedFile::open(&path, false, false).unwrap();
        let replacement = fixture.file("replacement", b"abc", 0o644);
        fs::rename(replacement, path).unwrap();
        assert!(retained.revalidate().is_err());
    }

    #[test]
    #[ignore = "needs root: the fixture must sit under a root-owned chain; CI runs it with sudo"]
    fn retained_file_accepts_root_alias_and_refuses_retarget_and_unsafe_chain() {
        let fixture = Fixture::new();
        let first = fixture.file("first", b"abc", 0o644);
        let second = fixture.file("second", b"abc", 0o644);
        let alias = fixture.0.join("alias");
        symlink(&first, &alias).unwrap();
        let retained = RetainedFile::open(&alias, false, false).unwrap();
        retained.revalidate().unwrap();
        fs::remove_file(&alias).unwrap();
        symlink(&second, &alias).unwrap();
        assert!(retained.revalidate().is_err());
        let retained = RetainedFile::open(&first, false, false).unwrap();
        fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(retained.revalidate().is_err());
        fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn ubuntu_profile_refuses_duplicate_and_wrong_os_identity() {
        for data in [
            &b"ID=ubuntu\nID=ubuntu\nVERSION_ID=24.04\n"[..],
            &b"ID=ubuntu\nVERSION_ID=22.04\n"[..],
            &b"ID=debian\nVERSION_ID=24.04\n"[..],
            &b"ID='ubuntu'\nVERSION_ID=24.04\n"[..],
            &b"ID=ubuntu\nVERSION_ID=24.04\nOTHER=\xff\n"[..],
        ] {
            assert!(parse_os_release(data).is_err());
        }
    }

    fn package_line(version: &str, arch: &str, status: &str) -> Vec<u8> {
        format!("openssh-client\t{version}\t{arch}\t{status}\n").into_bytes()
    }

    fn profile_for(version_id: &str) -> &'static Profile {
        parse_os_release(format!("ID=ubuntu\nVERSION_ID=\"{version_id}\"\n").as_bytes()).unwrap()
    }

    #[test]
    fn ubuntu_profile_accepts_each_release_with_its_own_openssh_build() {
        for (release, version) in [
            ("24.04", "1:9.6p1-3ubuntu13.20"),
            ("24.04", "1:9.6p1-3ubuntu13.21"),
            ("24.04", "1:9.6p1-3ubuntu13.100"),
            ("26.04", "1:10.2p1-2ubuntu3.8"),
            ("26.04", "1:10.2p1-2ubuntu3.9"),
            ("26.04", "1:10.2p1-2ubuntu3.12"),
        ] {
            parse_package(
                &package_line(version, "amd64", "installed"),
                profile_for(release),
            )
            .unwrap_or_else(|_| panic!("{release} {version}"));
        }
    }

    #[test]
    fn ubuntu_profile_refuses_lower_revisions_other_build_and_release() {
        for (release, version) in [
            ("24.04", "1:9.6p1-3ubuntu13.19"),
            ("24.04", "1:9.6p1-3ubuntu13.0"),
            ("24.04", "1:9.6p1-3ubuntu13.020"),
            ("24.04", "1:9.6p1-3ubuntu13."),
            ("24.04", "1:9.6p1-3ubuntu13.20+esm1"),
            ("24.04", "1:9.6p1-3ubuntu14.20"),
            ("24.04", "1:9.6p1-3ubuntu13.20~rc1"),
            ("24.04", "1:9.7p1-3ubuntu13.20"),
            ("24.04", "2:9.6p1-3ubuntu13.20"),
            ("24.04", "9.6p1-3ubuntu13.20"),
            ("24.04", "1:10.2p1-2ubuntu3.8"),
            ("26.04", "1:10.2p1-2ubuntu3.7"),
            ("26.04", "1:10.2p1-2ubuntu3"),
            ("26.04", "1:10.2p1-2ubuntu4.9"),
            ("26.04", "1:10.3p1-2ubuntu3.9"),
            ("26.04", "1:10.2p2-2ubuntu3.9"),
            ("26.04", "1:9.6p1-3ubuntu13.20"),
            ("26.04", "1:10.2p1-1ubuntu3.9"),
        ] {
            assert!(
                parse_package(
                    &package_line(version, "amd64", "installed"),
                    profile_for(release)
                )
                .is_err(),
                "{release} {version}"
            );
        }
    }

    #[test]
    fn ubuntu_profile_refuses_other_arch_status_and_malformed_receipts() {
        let profile = profile_for("26.04");
        for data in [
            package_line("1:10.2p1-2ubuntu3.8", "arm64", "installed"),
            package_line("1:10.2p1-2ubuntu3.8", "amd64", "unpacked"),
            [
                package_line("1:10.2p1-2ubuntu3.8", "amd64", "installed"),
                b"extra\n".to_vec(),
            ]
            .concat(),
            b"other\t1:10.2p1-2ubuntu3.8\tamd64\tinstalled\n".to_vec(),
            b"openssh-client\t1:10.2p1-2ubuntu3.8\tamd64\n".to_vec(),
        ] {
            assert!(parse_package(&data, profile).is_err());
        }
    }

    #[test]
    fn ubuntu_profile_refuses_unknown_release_and_system() {
        for data in [
            &b"ID=ubuntu\nVERSION_ID=25.10\n"[..],
            &b"ID=ubuntu\nVERSION_ID=24.10\n"[..],
            &b"ID=ubuntu\nVERSION_ID=\"26.04.1\"\n"[..],
            &b"ID=debian\nVERSION_ID=13\n"[..],
            &b"ID=debian\nVERSION_ID=26.04\n"[..],
            &b"VERSION_ID=26.04\n"[..],
            &b"ID=ubuntu\n"[..],
        ] {
            assert!(parse_os_release(data).is_err());
        }
    }

    #[test]
    #[ignore = "runs the real admission against the installed openssh-client; needs VIVAC_REAL_PROVIDER_ADMISSION=1"]
    fn system_package_admission_accepts_the_installed_build() {
        assert_eq!(
            std::env::var("VIVAC_REAL_PROVIDER_ADMISSION").as_deref(),
            Ok("1"),
            "set VIVAC_REAL_PROVIDER_ADMISSION=1 on a disposable Ubuntu host to run this"
        );
        UbuntuProvider::preflight().unwrap_or_else(|error| panic!("{error}"));
    }

    #[test]
    fn a_failed_admission_step_says_what_was_checked_and_keeps_specific_refusals() {
        let missing = stage::<()>(
            "retaining /usr/bin/ssh",
            Err(io::Error::from(io::ErrorKind::NotFound)),
        )
        .unwrap_err();
        let text = missing.to_string();
        assert!(text.starts_with("Ubuntu provider was refused: retaining /usr/bin/ssh failed"));
        assert!(text.contains("entity not found"), "{text}");
        let generic = stage::<()>("hashing /usr/bin/ssh", require(false)).unwrap_err();
        assert!(generic.to_string().contains("hashing /usr/bin/ssh failed"));
        let specific = refused_build("ubuntu 25.10");
        let kept = stage::<()>("anything", Err(specific))
            .unwrap_err()
            .to_string();
        assert!(kept.contains("found ubuntu 25.10") && !kept.contains("anything"));
    }

    fn entry_text(name: &str, version: &str) -> String {
        format!(
            "Package: {name}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {version}\nDescription: text\n continued\n\n"
        )
    }

    fn scan_in_chunks(data: &[u8], size: usize) -> io::Result<Vec<u8>> {
        let mut scan = StatusScan::default();
        for chunk in data.chunks(size) {
            scan.push_chunk(chunk);
        }
        scan.finish()
    }

    #[test]
    fn status_scan_takes_only_the_openssh_client_entry_whatever_the_chunks() {
        let mut file = String::new();
        for index in 0..50 {
            file.push_str(&entry_text(&format!("filler-{index}"), "1"));
        }
        file.push_str(&entry_text("openssh-client", "1:10.2p1-2ubuntu3.8"));
        file.push_str(&entry_text("openssh-client-extra", "9"));
        let expected = scan_in_chunks(file.as_bytes(), file.len()).unwrap();
        assert!(expected.starts_with(b"Package: openssh-client\n"));
        assert_eq!(
            entry_field(&expected, "Version"),
            Some(&b"1:10.2p1-2ubuntu3.8"[..])
        );
        for size in [1, 2, 7, 64, 4096] {
            assert_eq!(scan_in_chunks(file.as_bytes(), size).unwrap(), expected);
        }
    }

    #[test]
    fn status_scan_accepts_a_status_file_of_a_large_status_file() {
        let mut file = String::new();
        while file.len() < 5 * 1024 * 1024 {
            file.push_str(&entry_text(&format!("filler-{}", file.len()), "1"));
        }
        file.push_str(&entry_text("openssh-client", "1:9.6p1-3ubuntu13.20"));
        assert!(file.len() > METADATA_LIMIT * 4 && (file.len() as u64) < STATUS_LIMIT);
        let found = scan_in_chunks(file.as_bytes(), 65536).unwrap();
        assert_eq!(entry_field(&found, "Architecture"), Some(&b"amd64"[..]));
    }

    #[test]
    fn status_scan_refuses_a_missing_duplicate_or_oversized_entry() {
        let other = entry_text("another", "1");
        assert!(scan_in_chunks(other.as_bytes(), 64).is_err());
        let twice = entry_text("openssh-client", "1") + &entry_text("openssh-client", "2");
        assert!(scan_in_chunks(twice.as_bytes(), 64).is_err());
        let long = format!(
            "Package: openssh-client\nDescription: {}\n\n",
            "x".repeat(STATUS_LINE_LIMIT)
        );
        assert!(scan_in_chunks(long.as_bytes(), 4096).is_err());
        let mut huge = String::from("Package: openssh-client\n");
        while huge.len() <= STATUS_ENTRY_LIMIT {
            huge.push_str(&format!("Field: {}\n", "y".repeat(1000)));
        }
        assert!(scan_in_chunks(huge.as_bytes(), 4096).is_err());
        // A long line in another package's entry costs nothing.
        let elsewhere = format!(
            "Package: other\nDescription: {}\n\n{}",
            "z".repeat(STATUS_LINE_LIMIT * 3),
            entry_text("openssh-client", "1")
        );
        scan_in_chunks(elsewhere.as_bytes(), 4096).unwrap();
        // An entry without the final blank line still counts.
        let unterminated = "Package: openssh-client\nVersion: 1";
        assert!(scan_in_chunks(unterminated.as_bytes(), 8).is_ok());
    }

    #[test]
    fn the_status_entry_must_agree_with_the_package_query() {
        let found = entry_text("openssh-client", "1:10.2p1-2ubuntu3.8");
        let query = b"openssh-client\t1:10.2p1-2ubuntu3.8\tamd64\tinstalled\n";
        status_matches_query(found.as_bytes(), query).unwrap();
        for changed in [
            b"openssh-client\t1:10.2p1-2ubuntu3.9\tamd64\tinstalled\n".as_slice(),
            b"openssh-client\t1:10.2p1-2ubuntu3.8\tarm64\tinstalled\n",
            b"openssh-client\t1:10.2p1-2ubuntu3.8\tamd64\tunpacked\n",
            b"openssh-client\t1:10.2p1-2ubuntu3.8\tamd64\n",
        ] {
            assert!(status_matches_query(found.as_bytes(), changed).is_err());
        }
        let partial = found.replace("install ok installed", "install ok unpacked");
        assert!(status_matches_query(partial.as_bytes(), query).is_err());
        let twice = found.clone() + "Version: 2\n";
        assert!(status_matches_query(twice.as_bytes(), query).is_err());
    }

    #[test]
    fn the_status_file_has_its_own_bound_above_the_other_metadata() {
        let mut identity = Identity {
            device: 1,
            inode: 1,
            mode: libc::S_IFREG | 0o644,
            uid: 0,
            gid: 0,
            links: 1,
            size: 5 * 1024 * 1024,
            modified: (0, 0),
            changed: (0, 0),
        };
        assert!(identity
            .validate(false, false, METADATA_LIMIT as u64, false)
            .is_err());
        identity
            .validate(false, false, STATUS_LIMIT, false)
            .unwrap();
        identity.size = STATUS_LIMIT + 1;
        assert!(identity
            .validate(false, false, STATUS_LIMIT, false)
            .is_err());
    }

    #[test]
    fn an_empty_redirect_file_is_admitted_but_an_empty_file_is_otherwise_refused() {
        let empty = Identity {
            device: 1,
            inode: 1,
            mode: libc::S_IFREG | 0o644,
            uid: 0,
            gid: 0,
            links: 1,
            size: 0,
            modified: (0, 0),
            changed: (0, 0),
        };
        // The package tools leave the file in place, empty, once the last replaced path is removed.
        empty
            .validate(false, false, METADATA_LIMIT as u64, true)
            .unwrap();
        assert!(empty
            .validate(false, false, METADATA_LIMIT as u64, false)
            .is_err());
        // Still checked for the rest: another owner or a writable file is refused.
        let others = Identity { uid: 1000, ..empty };
        assert!(others
            .validate(false, false, METADATA_LIMIT as u64, true)
            .is_err());
        let writable = Identity {
            mode: libc::S_IFREG | 0o666,
            ..empty
        };
        assert!(writable
            .validate(false, false, METADATA_LIMIT as u64, true)
            .is_err());
        // Nothing replaced means nothing covers an executable.
        let list = b"/usr/bin/ssh\n/usr/bin/ssh-keygen\n/usr/bin/ssh-agent\n/usr/bin/ssh-add\n";
        check_package_files(list, Some(b"")).unwrap();
    }

    #[test]
    fn only_a_newline_ends_a_line_and_any_other_separator_fails_closed() {
        assert_eq!(metadata_lines("a\nb\n"), ["a", "b"]);
        assert_eq!(metadata_lines("a\n\nb"), ["a", "", "b"]);
        assert!(metadata_lines("").is_empty());
        // A return, a vertical tab, a form feed or a separator control
        // stays inside its line.
        for separator in ["\r", "\x0b", "\x0c", "\x1c", "\x1d", "\x1e"] {
            let text = format!("a{separator}b\n");
            assert_eq!(metadata_lines(&text), [format!("a{separator}b")]);
        }
        // Such a line is refused by the check of what it should say.
        assert!(parse_os_release(b"ID=ubuntu\rVERSION_ID=24.04\n").is_err());
        assert!(parse_os_release(b"ID=ubuntu\r\nVERSION_ID=\"24.04\"\r\n").is_err());
        assert!(parse_os_release(b"ID=ubuntu\x0cVERSION_ID=24.04\n").is_err());
        assert!(parse_md5(b"900150983cd24fb0d6963f7d28e17f72  usr/bin/ssh\r\n").is_err());
        let list = b"/usr/bin/ssh\r\n/usr/bin/ssh-keygen\n/usr/bin/ssh-agent\n/usr/bin/ssh-add\n";
        assert!(check_package_files(list, None).is_err());
        let list = b"/usr/bin/ssh\n/usr/bin/ssh-keygen\n/usr/bin/ssh-agent\n/usr/bin/ssh-add\n";
        assert!(check_package_files(list, Some(b"/usr/bin/other\r/usr/bin/ssh\rpkg\n")).is_err());
    }

    #[test]
    fn ubuntu_refusal_names_the_found_build_and_the_admitted_ones() {
        let error = parse_os_release(b"ID=ubuntu\nVERSION_ID=25.10\n").unwrap_err();
        let message = error.to_string();
        assert!(message.contains("found ubuntu 25.10"), "{message}");
        assert!(message.contains("Ubuntu 24.04 with openssh-client 1:9.6p1-3ubuntu13.N"));
        assert!(message.contains("Ubuntu 26.04 with openssh-client 1:10.2p1-2ubuntu3.N"));
        let error = parse_package(
            &package_line("1:10.2p1-2ubuntu3.7", "amd64", "installed"),
            profile_for("26.04"),
        )
        .unwrap_err();
        let message = error.to_string();
        assert!(message.contains("1:10.2p1-2ubuntu3.7"), "{message}");
        assert!(
            message.contains("N >= 8") && message.contains("N >= 20"),
            "{message}"
        );
        let error = parse_package(
            &package_line("1:10.2p1-2ubuntu3.7\u{7f}", "amd64", "installed"),
            profile_for("26.04"),
        )
        .unwrap_err();
        assert!(error.to_string().is_ascii() && !error.to_string().contains('\u{7f}'));
    }

    #[test]
    fn ubuntu_profile_refuses_checksum_duplicates_traversal_and_encoding() {
        for data in [
            &b"00000000000000000000000000000000  usr/bin/ssh\n00000000000000000000000000000000  usr/bin/ssh\n"[..],
            &b"00000000000000000000000000000000  usr/../bin/ssh\n"[..],
            &b"00000000000000000000000000000000  /usr/bin/ssh\n"[..],
            &b"00000000000000000000000000000000  usr//bin/ssh\n"[..],
            &b"00000000000000000000000000000000  usr/bin/\xff\n"[..],
            &b"00000000000000000000000000000000 usr/bin/ssh\n"[..],
            &b""[..],
        ] {
            assert!(parse_md5(data).is_err());
        }
    }

    #[test]
    fn ubuntu_profile_checks_the_package_file_list_and_the_redirects() {
        let list = b"/usr/bin/ssh\n/usr/bin/ssh-keygen\n/usr/bin/ssh-agent\n/usr/bin/ssh-add\n";
        check_package_files(list, None).unwrap();
        // Other files that are replaced are fine, and so is having none.
        check_package_files(
            list,
            Some(b"/usr/bin/other\n/usr/bin/other.real\nsome-package\n"),
        )
        .unwrap();
        // An executable the package does not list, or lists twice.
        for data in [
            &b"/usr/bin/ssh\n/usr/bin/ssh-keygen\n/usr/bin/ssh-agent\n"[..],
            &b"/usr/bin/ssh\n/usr/bin/ssh\n/usr/bin/ssh-keygen\n/usr/bin/ssh-agent\n/usr/bin/ssh-add\n"[..],
            &b"/usr/bin/ssh-keygen\n/usr/bin/ssh-agent\n/usr/bin/ssh-add\n/usr/bin/ssh-extra\n"[..],
            &b"\xff"[..],
        ] {
            assert!(check_package_files(data, None).is_err());
        }
        // A replacement that covers one of them, as the path or as where it goes.
        for redirect in [
            &b"/usr/bin/ssh\n/usr/bin/ssh.real\nsome-package\n"[..],
            &b"/usr/bin/other\n/usr/bin/ssh-agent\nsome-package\n"[..],
        ] {
            let error = check_package_files(list, Some(redirect)).unwrap_err();
            assert!(error.to_string().contains("diversion covers"), "{error}");
        }
        // A name that is not a path is not replaced by being named, but a
        // malformed list that is not made of three-line entries is refused.
        assert!(check_package_files(list, Some(b"/usr/bin/other\n/usr/bin/other.real\n")).is_err());
        let error = check_package_files(b"/usr/bin/ssh\n", None).unwrap_err();
        assert!(error
            .to_string()
            .contains("does not name /usr/bin/ssh-keygen exactly once"));
    }
}
