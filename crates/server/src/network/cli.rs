//! `vivac-server init` and `vivac-server run`.

use std::io::Write;
use std::net::{SocketAddr, TcpListener};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use super::identity::Identity;
use super::server::Server;
use super::{state, Limits};
use crate::failure::Failure;

const USAGE: &str = "usage:
  vivac-server init --state <dir>
  vivac-server run --state <dir> --listen <addr> [options]

options for run:
  --session-secs <n>             accept to Session, default 10
  --ping-secs <n>                silence before a Ping, default 300
  --pong-secs <n>                time to answer a Ping, default 30
  --write-secs <n>               time one write may block, default 30
  --max-pre-session <n>          connections before Session, default 64
  --max-pre-session-per-source <n>
                                 the same, per source address, default 8
  --max-sessions <n>             open sessions, default 256
";

enum Command {
    Init {
        state: PathBuf,
        fixture: Option<PathBuf>,
    },
    Run {
        state: PathBuf,
        listen: SocketAddr,
        limits: Limits,
    },
}

fn usage(why: &str) -> Failure {
    Failure(format!("{why}\n{USAGE}"))
}

fn number(value: Option<String>, flag: &str) -> Result<u64, Failure> {
    value
        .and_then(|text| text.parse::<u64>().ok())
        .filter(|count| *count > 0)
        .ok_or_else(|| usage(&format!("{flag} needs a positive whole number")))
}

fn parse(args: impl Iterator<Item = String>) -> Result<Command, Failure> {
    let mut args = args;
    let word = args.next().ok_or_else(|| usage("missing command"))?;
    let mut state = None;
    let mut listen = None;
    #[allow(unused_mut)]
    let mut fixture = None;
    let mut limits = Limits::default();
    while let Some(flag) = args.next() {
        let value = args.next();
        let seconds = |value: Option<String>| number(value, &flag).map(Duration::from_secs);
        match (word.as_str(), flag.as_str()) {
            (_, "--state") => state = value.map(PathBuf::from),
            ("run", "--listen") => {
                listen = Some(
                    value
                        .and_then(|text| text.parse::<SocketAddr>().ok())
                        .ok_or_else(|| usage("--listen needs an address such as 127.0.0.1:7443"))?,
                );
            }
            #[cfg(feature = "fixture-trust")]
            ("init", "--fixture-trust") => fixture = value.map(PathBuf::from),
            ("run", "--session-secs") => limits.session_within = seconds(value)?,
            ("run", "--ping-secs") => limits.ping_after = seconds(value)?,
            ("run", "--pong-secs") => limits.pong_within = seconds(value)?,
            ("run", "--write-secs") => limits.write_within = seconds(value)?,
            ("run", "--max-pre-session") => limits.pre_session = number(value, &flag)? as usize,
            ("run", "--max-pre-session-per-source") => {
                limits.per_source = number(value, &flag)? as usize;
            }
            ("run", "--max-sessions") => limits.sessions = number(value, &flag)? as usize,
            _ => return Err(usage(&format!("unknown option {flag}"))),
        }
    }
    let state = state.ok_or_else(|| usage("--state is required"))?;
    match word.as_str() {
        "init" => Ok(Command::Init { state, fixture }),
        "run" => Ok(Command::Run {
            state,
            listen: listen.ok_or_else(|| usage("--listen is required"))?,
            limits,
        }),
        _ => Err(usage(&format!("unknown command {word}"))),
    }
}

/// `SIGINT` and `SIGTERM`, blocked in every thread and read from one descriptor.
struct Signals(OwnedFd);

impl Signals {
    fn install() -> Result<Self, Failure> {
        // SAFETY: the set is initialised before use, and the descriptor the
        // kernel returns is owned by nothing else.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGINT);
            libc::sigaddset(&mut set, libc::SIGTERM);
            if libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
                return Err(Failure("cannot block the stop signals".to_owned()));
            }
            let descriptor = libc::signalfd(-1, &set, libc::SFD_CLOEXEC);
            if descriptor < 0 {
                return Err(Failure("cannot watch the stop signals".to_owned()));
            }
            Ok(Self(OwnedFd::from_raw_fd(descriptor)))
        }
    }

    fn wait(&self) {
        let mut info = [0_u8; 128];
        loop {
            // SAFETY: the buffer is at least the size of `signalfd_siginfo`.
            let count =
                unsafe { libc::read(self.0.as_raw_fd(), info.as_mut_ptr().cast(), info.len()) };
            if count > 0
                || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
            {
                return;
            }
        }
    }
}

fn run(state: &std::path::Path, listen: SocketAddr, limits: Limits) -> Result<(), Failure> {
    let identity = Identity::load(state)?;
    let (open, retain, expected) = state::open(state)?;
    let listener = TcpListener::bind(listen)
        .map_err(|error| Failure(format!("cannot listen on {listen}: {}", error.kind())))?;
    let signals = Signals::install()?;
    #[cfg(feature = "fork-lab")]
    super::forged_digest::from_environment();
    let mut server = Server::start(
        listener,
        &identity,
        open,
        retain,
        super::standard_error(),
        expected,
        limits,
    )?;
    let _ = writeln!(std::io::stdout(), "listening on {}", server.address());
    signals.wait();
    server.stop();
    Ok(())
}

pub(crate) fn main() -> ExitCode {
    let command = match parse(std::env::args().skip(1)) {
        Ok(command) => command,
        Err(failure) => {
            let _ = writeln!(std::io::stderr(), "{failure}");
            return ExitCode::from(2);
        }
    };
    let result = match command {
        Command::Init { state, fixture } => state::init(&state, fixture.as_deref()).map(|pin| {
            let _ = writeln!(std::io::stdout(), "{}", pin.display());
        }),
        Command::Run {
            state,
            listen,
            limits,
        } => run(&state, listen, limits),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            let _ = writeln!(std::io::stderr(), "{failure}");
            ExitCode::from(1)
        }
    }
}
