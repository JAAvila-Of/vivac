//! A laboratory client for the team transport. It is a tool for the
//! acceptance runs of the server, not part of the product: it uses only the
//! published fixtures, and every line it writes is one JSON object.

mod args;
#[cfg(test)]
mod domains;
mod fixture;
mod ledger;
mod link;
mod log;
mod plan;
mod signal;
mod submit;
mod watch;

#[cfg(test)]
mod tests;

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use args::Flags;
use link::{Target, COMMON};
use log::{Field, Log};

const USAGE: &str = "usage:
  vivac-team-acceptance fixture --out <dir>
  vivac-team-acceptance session --addr <addr> --pin <pin> --device <n> --fixtures <dir>
  vivac-team-acceptance submit --addr <addr> --pin <pin> --device <n> --fixtures <dir> --count <k>
  vivac-team-acceptance watch --addr <addr> --pin <pin> --device <n> --fixtures <dir>
  vivac-team-acceptance expect-refused --addr <addr> --pin <other pin>

options for submit:
  --start <n>          first position of the sequence, default 0
  --pause-ms <n>       wait after each admission, default 0
  --retry-secs <n>     longest outage to ride out, default 60
options for watch:
  --for <secs>         stop after this long, default until a signal
options for every command that connects:
  --connect-secs <n>   handshake and authentication deadline, default 5
  --request-secs <n>   wait for an Outcome, default 15
  --log <file>         append the lines to a file instead of standard output

Exit status: 0 passed, 1 failed, 2 wrong usage.
";

enum Problem {
    Usage(String),
    Failed(String),
}

impl From<String> for Problem {
    fn from(message: String) -> Self {
        Self::Usage(message)
    }
}

fn with(extra: &[&'static str]) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = COMMON.to_vec();
    names.extend_from_slice(extra);
    names
}

fn open_log(flags: &Flags) -> Result<Log, Problem> {
    match flags.get("log") {
        Some(path) => Log::file(Path::new(path))
            .map_err(|error| Problem::Failed(format!("cannot open {path}: {}", error.kind()))),
        None => Ok(Log::stdout()),
    }
}

fn run(args: &[String]) -> Result<bool, Problem> {
    let (word, rest) = args
        .split_first()
        .ok_or_else(|| Problem::Usage("missing command".to_owned()))?;
    match word.as_str() {
        "fixture" => {
            let flags = args::parse(rest, &["out"])?;
            let out = flags.require("out")?;
            fixture::write(Path::new(out)).map_err(Problem::Failed)?;
            let mut log = Log::stdout();
            log.write(
                "fixture",
                &[
                    ("dir", Field::from(out)),
                    ("trust", Field::from(fixture::TRUST_FILE)),
                    ("devices", Field::from(fixture::DEVICES)),
                ],
            );
            Ok(!log.failed())
        }
        "session" => {
            let flags = args::parse(rest, COMMON)?;
            let target = Target::from_flags(&flags)?;
            Ok(watch::session(&target, &mut open_log(&flags)?))
        }
        "submit" => {
            let flags = args::parse(rest, &with(&["count", "start", "pause-ms", "retry-secs"]))?;
            let target = Target::from_flags(&flags)?;
            let count = flags.number("count", 0)?;
            let start = flags.number("start", 0)?;
            if count == 0 || !plan::within_budget(start, count) {
                return Err(Problem::Usage(format!(
                    "--start plus --count must be from 1 to {} operations",
                    vivac_team_core::MAX_OPERATIONS
                )));
            }
            let settings = submit::Settings {
                start,
                count,
                pause: Duration::from_millis(flags.number("pause-ms", 0)?),
                retry: Duration::from_secs(flags.number("retry-secs", 60)?),
            };
            signal::install();
            Ok(submit::run(&target, &settings, &mut open_log(&flags)?))
        }
        "watch" => {
            let flags = args::parse(rest, &with(&["for"]))?;
            let target = Target::from_flags(&flags)?;
            let window = match flags.get("for") {
                Some(_) => Some(Duration::from_secs(flags.number("for", 0)?)),
                None => None,
            };
            signal::install();
            Ok(watch::watch(&target, window, &mut open_log(&flags)?))
        }
        "expect-refused" => {
            let flags = args::parse(rest, &["addr", "pin", "connect-secs", "log"])?;
            let within = Duration::from_secs(flags.number("connect-secs", 5)?);
            Ok(watch::expect_refused(
                link::address(&flags)?,
                link::pin(&flags)?,
                within,
                &mut open_log(&flags)?,
            ))
        }
        "--help" | "help" => {
            let _ = write!(std::io::stdout(), "{USAGE}");
            Ok(true)
        }
        other => Err(Problem::Usage(format!("unknown command {other}"))),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(Problem::Usage(message)) => {
            let _ = write!(std::io::stderr(), "{message}\n{USAGE}");
            ExitCode::from(2)
        }
        Err(Problem::Failed(message)) => {
            let _ = writeln!(std::io::stderr(), "{message}");
            ExitCode::from(1)
        }
    }
}
