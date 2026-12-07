//! The team transport service: TLS, the store owner and the connections.
//! The bytes are fixed by `docs/TEAM-TRANSPORT.md`.

use std::time::Duration;

mod cli;
mod connection;
#[cfg(any(test, feature = "fixture-trust"))]
mod fixture;
#[cfg(feature = "fork-lab")]
mod forged_digest;
mod identity;
mod link;
mod owner;
mod server;
mod state;
mod tls;

#[cfg(test)]
mod tests;

pub(crate) use cli::main;

/// Where the server writes the lines it chooses to say about itself, one
/// call for each line, without its line end.
pub(crate) type Log = Box<dyn FnMut(&str) + Send>;

/// The server's own log: one line each, on standard error.
pub(crate) fn standard_error() -> Log {
    Box::new(|line| {
        let _ = std::io::Write::write_all(
            &mut std::io::stderr(),
            format!(
                "{line}
"
            )
            .as_bytes(),
        );
    })
}

/// How long the profile lets things take, and how many connections it allows.
#[derive(Clone, Debug)]
pub(crate) struct Limits {
    /// From accept to Session.
    pub(crate) session_within: Duration,
    /// Silence on an open session before the server sends `Ping`.
    pub(crate) ping_after: Duration,
    /// How long a `Ping` may wait for its `Pong`.
    pub(crate) pong_within: Duration,
    /// How long one write may block before the connection is dropped.
    pub(crate) write_within: Duration,
    /// Connections that have not reached Session.
    pub(crate) pre_session: usize,
    /// The same, from one source address.
    pub(crate) per_source: usize,
    /// Open sessions.
    pub(crate) sessions: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            session_within: Duration::from_secs(10),
            ping_after: Duration::from_secs(300),
            pong_within: Duration::from_secs(30),
            write_within: Duration::from_secs(30),
            pre_session: 64,
            per_source: 8,
            sessions: 256,
        }
    }
}
