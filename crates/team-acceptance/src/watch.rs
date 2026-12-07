//! `watch`, `session` and `expect-refused`: the commands that send no change.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use vivac_team_client::{Connection, Error};
use vivac_team_core::transport::Pin;

use crate::fixture::hex;
use crate::link::{error_name, Target};
use crate::log::{Field, Log};
use crate::signal;

/// How long one wait takes, so a stop request is seen within it.
const SLICE: Duration = Duration::from_millis(500);

/// Authenticates and reports the revision the server announces.
pub fn session(target: &Target, log: &mut Log) -> bool {
    match target.open() {
        Ok(session) => {
            let opening = session.opening();
            log.write(
                "session",
                &[
                    ("device", Field::from(target.device)),
                    ("revision", Field::from(opening.revision)),
                    ("digest", Field::from(hex(&opening.digest))),
                ],
            );
            session.close();
            !log.failed()
        }
        Err(error) => {
            log.write(
                "connect-failed",
                &[("error", Field::from(error_name(&error)))],
            );
            false
        }
    }
}

/// Stays connected and records each `Advanced`, until a signal or `window`.
pub fn watch(target: &Target, window: Option<Duration>, log: &mut Log) -> bool {
    let mut session = match target.open() {
        Ok(session) => session,
        Err(error) => {
            log.write(
                "connect-failed",
                &[("error", Field::from(error_name(&error)))],
            );
            return false;
        }
    };
    let opening = session.opening();
    log.write(
        "session",
        &[
            ("device", Field::from(target.device)),
            ("revision", Field::from(opening.revision)),
        ],
    );
    let end = window.map(|window| Instant::now() + window);
    let mut advanced = 0_u64;
    let mut last = opening.revision;
    let (mut ok, mut reason) = (true, "elapsed");
    loop {
        if signal::stopped() {
            reason = "signal";
            break;
        }
        let left = match end {
            Some(end) => {
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                left.min(SLICE)
            }
            None => SLICE,
        };
        match session.poll(left) {
            Ok(Some(notice)) => {
                advanced += 1;
                last = notice.revision;
                log.write(
                    "advanced",
                    &[
                        ("revision", Field::from(notice.revision)),
                        ("digest", Field::from(hex(&notice.digest))),
                    ],
                );
            }
            Ok(None) => {}
            Err(error) => {
                log.write("lost", &[("error", Field::from(error_name(&error)))]);
                ok = false;
                reason = "lost";
                break;
            }
        }
    }
    if ok {
        session.close();
    }
    log.write(
        "summary",
        &[
            ("ok", Field::from(ok)),
            ("reason", Field::from(reason)),
            ("advanced", Field::from(advanced)),
            ("last_revision", Field::from(last)),
        ],
    );
    ok && !log.failed()
}

/// Connects with a pin that is not the server's and passes only if the
/// client refuses the server on the handshake, before it sends any frame.
pub fn expect_refused(address: SocketAddr, pin: Pin, within: Duration, log: &mut Log) -> bool {
    let result = Connection::connect(address, pin, within);
    let (ok, outcome) = match result {
        Err(Error::Untrusted) => (true, "refused".to_owned()),
        Err(error) => (false, format!("failed-{}", error_name(&error))),
        Ok(mut connection) => {
            connection.finish();
            (false, "connected".to_owned())
        }
    };
    log.write(
        "expect-refused",
        &[("ok", Field::from(ok)), ("outcome", Field::from(outcome))],
    );
    ok && !log.failed()
}
