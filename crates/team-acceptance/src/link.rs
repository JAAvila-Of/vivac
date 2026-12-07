//! What every command needs to reach the server as one device.

use std::net::{SocketAddr, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use ed25519_dalek::SigningKey;
use vivac_team_client::{Connection, Error, Identity, MemorySigner, Session};
use vivac_team_core::transport::Pin;

use crate::args::Flags;
use crate::fixture;

/// Flags every command that connects takes.
pub const COMMON: &[&str] = &[
    "addr",
    "pin",
    "device",
    "fixtures",
    "connect-secs",
    "request-secs",
    "log",
];

pub struct Target {
    pub address: SocketAddr,
    pub pin: Pin,
    pub device: u64,
    pub identity: Identity,
    pub key: SigningKey,
    pub connect: Duration,
    pub request: Duration,
}

pub fn address(flags: &Flags) -> Result<SocketAddr, String> {
    let text = flags.require("addr")?;
    text.to_socket_addrs()
        .ok()
        .and_then(|mut found| found.next())
        .ok_or_else(|| format!("--addr {text} is not an address and port"))
}

pub fn pin(flags: &Flags) -> Result<Pin, String> {
    Pin::parse(flags.require("pin")?)
        .map_err(|_| "--pin is not a pin in its display form".to_owned())
}

impl Target {
    pub fn from_flags(flags: &Flags) -> Result<Self, String> {
        let device = flags.number("device", 1)?;
        let identity = fixture::identity(device)
            .ok_or_else(|| format!("--device needs a number from 1 to {}", fixture::DEVICES))?;
        let seed = fixture::read_seed(Path::new(flags.require("fixtures")?), device)?;
        Ok(Self {
            address: address(flags)?,
            pin: pin(flags)?,
            device,
            identity,
            key: SigningKey::from_bytes(&seed),
            connect: Duration::from_secs(flags.number("connect-secs", 5)?),
            request: Duration::from_secs(flags.number("request-secs", 15)?),
        })
    }

    /// One connection and one authentication, no retry.
    pub fn open(&self) -> Result<Session, Error> {
        let connection = Connection::connect(self.address, self.pin, self.connect)?;
        let signer = MemorySigner::from_seed(self.key.to_bytes());
        Session::open(connection, &self.identity, &signer, self.connect)
    }
}

/// The name a log line gives an error.
pub fn error_name(error: &Error) -> String {
    match error {
        Error::Untrusted => "untrusted".to_owned(),
        Error::Tls => "tls".to_owned(),
        Error::Alpn => "alpn".to_owned(),
        Error::TimedOut => "timed-out".to_owned(),
        Error::Lost => "lost".to_owned(),
        Error::Closed(reason) => format!("closed-{}", reason.as_byte()),
        Error::Violation(_) => "violation".to_owned(),
        Error::Liveness => "liveness".to_owned(),
        Error::Signer => "signer".to_owned(),
        Error::Request => "request".to_owned(),
        Error::Fork => "fork".to_owned(),
    }
}

/// Whether trying again on a new connection can help. A wrong pin, a refused
/// authentication, a broken profile, a refusal to sign and a fork cannot get better.
pub fn retryable(error: &Error) -> bool {
    match error {
        Error::Tls | Error::TimedOut | Error::Lost | Error::Liveness => true,
        // Normal, limit or timeout, and shutdown or store unavailable.
        Error::Closed(reason) => matches!(reason.as_byte(), 0 | 3 | 4),
        Error::Untrusted
        | Error::Alpn
        | Error::Violation(_)
        | Error::Signer
        | Error::Request
        | Error::Fork => false,
    }
}
