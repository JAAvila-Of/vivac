//! The identity of the process that runs a harness's hooks (`d4204`).
//!
//! Antigravity has no event for resuming a conversation, but a resumed
//! conversation runs in another `agy` process. The hook hangs from a shell
//! (`cmd.exe` on Windows, `sh -c` elsewhere) and the shell hangs from `agy`,
//! so the identity that tells two runs apart is the nearest ancestor that is
//! not a shell: its pid and the time it was created. The pid alone is not
//! enough, the system hands it out again.
//!
//! Walking the ancestors is kept apart from reading the process table, so the
//! walk can be exercised with a list of ancestors that a test writes down.

/// How many ancestors are looked at before giving up.
const MAX_LEVELS: usize = 8;

/// The executables that only carry a hook command to the harness. Compared
/// without extension and without case.
const SHELL_NAMES: [&str; 7] = ["cmd", "sh", "bash", "zsh", "dash", "pwsh", "powershell"];

/// A process, told apart from every other one that ever had its pid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    pub pid: u32,
    pub started: u64,
}

/// What the process table says about one process.
#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub parent: u32,
    pub exe: String,
    pub started: Option<u64>,
}

pub(super) fn is_shell(exe: &str) -> bool {
    let lower = exe.to_ascii_lowercase();
    let stem = std::path::Path::new(&lower)
        .file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("");
    SHELL_NAMES.contains(&stem)
}

/// The nearest process at or above `first` that is not a shell, looking at
/// eight at most. `None` when the chain ends first, when a process cannot be
/// read, or when the one found has no creation time.
pub(super) fn first_beyond_shell(
    first: u32,
    mut lookup: impl FnMut(u32) -> Option<Entry>,
) -> Option<Identity> {
    let mut pid = first;
    for _ in 0..MAX_LEVELS {
        let entry = lookup(pid)?;
        if !is_shell(&entry.exe) {
            return entry.started.map(|started| Identity { pid, started });
        }
        pid = entry.parent;
    }
    None
}

/// The identity of the process that runs this one's hook, `None` when the
/// process table cannot say.
pub(super) fn harness_identity() -> Option<Identity> {
    let mut reader = Reader::new()?;
    let parent = reader.read(std::process::id())?.parent;
    first_beyond_shell(parent, |pid| reader.read(pid))
}

/// The fields of `/proc/<pid>/stat` the walk needs. `comm` sits between
/// parentheses and may hold spaces and parentheses of its own, so the fields
/// after it are counted from the last closing one.
#[cfg(any(target_os = "linux", test))]
fn parse_stat(stat: &str) -> Option<Entry> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    if close < open {
        return None;
    }
    let exe = stat[open + 1..close].to_string();
    // The first field after `comm` is the third of the line, the state.
    let mut fields = stat[close + 1..].split_whitespace().skip(1);
    let parent = fields.next()?.parse().ok()?;
    // The start time is the twenty-second field of the line.
    let started = fields.nth(17)?.parse().ok()?;
    Some(Entry {
        parent,
        exe,
        started: Some(started),
    })
}

#[cfg(target_os = "linux")]
struct Reader;

#[cfg(target_os = "linux")]
impl Reader {
    fn new() -> Option<Reader> {
        Some(Reader)
    }

    fn read(&mut self, pid: u32) -> Option<Entry> {
        let bytes = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
        parse_stat(&String::from_utf8_lossy(&bytes))
    }
}

#[cfg(target_os = "macos")]
struct Reader;

#[cfg(target_os = "macos")]
impl Reader {
    fn new() -> Option<Reader> {
        Some(Reader)
    }

    fn read(&mut self, pid: u32) -> Option<Entry> {
        let pid = libc::c_int::try_from(pid).ok()?;
        // SAFETY: `info` is zeroed plain data of the size passed, and the call
        // writes at most that many bytes into it.
        let (info, complete) = unsafe {
            let mut info: libc::proc_bsdinfo = std::mem::zeroed();
            let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
            let written = libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut info as *mut libc::proc_bsdinfo).cast(),
                size,
            );
            (info, written == size)
        };
        if !complete {
            return None;
        }
        let name: Vec<u8> = info
            .pbi_comm
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        Some(Entry {
            parent: info.pbi_ppid,
            exe: String::from_utf8_lossy(&name).into_owned(),
            started: Some(
                info.pbi_start_tvsec
                    .saturating_mul(1_000_000)
                    .saturating_add(info.pbi_start_tvusec),
            ),
        })
    }
}

#[cfg(windows)]
struct Reader {
    table: std::collections::HashMap<u32, (u32, String)>,
}

#[cfg(windows)]
impl Reader {
    /// One snapshot of every process, taken once for the whole walk.
    fn new() -> Option<Reader> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };
        let mut table = std::collections::HashMap::new();
        // SAFETY: the snapshot handle is checked before use and closed once;
        // `entry` has its size set as the API requires.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snapshot, &mut entry) != 0;
            while more {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(entry.szExeFile.len());
                table.insert(
                    entry.th32ProcessID,
                    (
                        entry.th32ParentProcessID,
                        String::from_utf16_lossy(&entry.szExeFile[..len]),
                    ),
                );
                more = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
        Some(Reader { table })
    }

    fn read(&mut self, pid: u32) -> Option<Entry> {
        let (parent, exe) = self.table.get(&pid)?.clone();
        Some(Entry {
            parent,
            exe,
            started: creation_time(pid),
        })
    }
}

#[cfg(windows)]
fn creation_time(pid: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: the handle is checked before use and closed once; the four
    // times are plain data the call fills in.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        let ok = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user);
        CloseHandle(handle);
        (ok != 0)
            .then(|| (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chain of `(exe, started)`, the first being process 1 and each one
    /// the child of the next.
    fn chain(names: &[&str]) -> impl FnMut(u32) -> Option<Entry> {
        let names: Vec<String> = names.iter().map(|e| e.to_string()).collect();
        move |pid| {
            let index = pid as usize - 1;
            names.get(index).map(|name| Entry {
                parent: pid + 1,
                exe: name.clone(),
                started: Some(1_000 + u64::from(pid)),
            })
        }
    }

    #[test]
    fn it_skips_every_shell_by_name() {
        for shell in [
            "cmd.exe",
            "CMD.EXE",
            "sh",
            "bash",
            "zsh",
            "dash",
            "pwsh.exe",
            "PowerShell.exe",
        ] {
            let found = first_beyond_shell(1, chain(&[shell, "agy.exe"]));
            assert_eq!(
                found,
                Some(Identity {
                    pid: 2,
                    started: 1_002
                }),
                "{shell}"
            );
        }
        let found = first_beyond_shell(1, chain(&["cmd.exe", "bash", "sh", "agy"]));
        assert_eq!(
            found,
            Some(Identity {
                pid: 4,
                started: 1_004
            })
        );
    }

    #[test]
    fn it_returns_the_first_process_that_is_not_a_shell() {
        let found = first_beyond_shell(1, chain(&["cmd.exe", "agy.exe", "explorer.exe"]));
        assert_eq!(
            found,
            Some(Identity {
                pid: 2,
                started: 1_002
            })
        );
        let found = first_beyond_shell(1, chain(&["agy.exe", "cmd.exe"]));
        assert_eq!(
            found,
            Some(Identity {
                pid: 1,
                started: 1_001
            })
        );
    }

    #[test]
    fn it_gives_up_after_eight_levels() {
        let mut too_long = ["sh"; 8].to_vec();
        too_long.push("agy");
        assert_eq!(first_beyond_shell(1, chain(&too_long)), None);
        let mut eight = ["sh"; 7].to_vec();
        eight.push("agy");
        assert_eq!(
            first_beyond_shell(1, chain(&eight)),
            Some(Identity {
                pid: 8,
                started: 1_008
            })
        );
    }

    #[test]
    fn it_returns_nothing_when_the_chain_is_cut_or_empty() {
        assert_eq!(first_beyond_shell(1, chain(&[])), None);
        assert_eq!(first_beyond_shell(1, chain(&["sh", "sh"])), None);
    }

    #[test]
    fn it_returns_nothing_when_the_creation_time_is_unreadable() {
        let lookup = |_| {
            Some(Entry {
                parent: 0,
                exe: "agy".into(),
                started: None,
            })
        };
        assert_eq!(first_beyond_shell(1, lookup), None);
    }

    #[test]
    fn the_stat_name_may_hold_spaces_and_a_closing_mark() {
        let tail = "S 4242 1 1 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 100";
        for name in ["agy", "my agent (v2)", "a) b ("] {
            let entry = parse_stat(&format!("77 ({name}) {tail}")).expect(name);
            assert_eq!(entry.exe, name);
            assert_eq!(entry.parent, 4242);
            assert_eq!(entry.started, Some(987_654));
        }
        assert!(parse_stat("77 agy S 1").is_none());
        assert!(parse_stat("77 (agy) S 1 2").is_none());
    }

    /// Run again as a child of the test that asks, this prints who the
    /// harness above it is. Run on its own it does nothing.
    #[test]
    fn child_probe() {
        if let Some(out) = std::env::var_os("VIVAC_PROBE_OUT") {
            let identity = harness_identity().expect("an identity");
            std::fs::write(out, format!("{} {}", identity.pid, identity.started)).unwrap();
        }
    }

    fn ask_a_child() -> (u32, u64) {
        let out = std::env::temp_dir().join(format!(
            "vivac-probe-{}-{}",
            std::process::id(),
            crate::id::ulid()
        ));
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "session::process::tests::child_probe",
                "--test-threads=1",
            ])
            .env("VIVAC_PROBE_OUT", &out)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let text = std::fs::read_to_string(&out).unwrap();
        std::fs::remove_file(&out).ok();
        let mut words = text.split_whitespace();
        (
            words.next().unwrap().parse().unwrap(),
            words.next().unwrap().parse().unwrap(),
        )
    }

    #[test]
    fn the_identity_of_the_process_above_is_stable_between_calls() {
        let first = ask_a_child();
        let second = ask_a_child();
        assert_eq!(first, second);
        assert_eq!(first.0, std::process::id());
    }
}
