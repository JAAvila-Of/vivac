//! The client side of the vivac team transport profile
//! ([`docs/TEAM-TRANSPORT.md`](https://github.com/JAAvila-Of/vivac/blob/main/docs/TEAM-TRANSPORT.md)).
//!
//! This crate exists so that vivac and its team server agree on one client.
//! It has no stability guarantee while its version is 0.x, and it is not meant
//! for use outside vivac.
//!
//! [`Connection`] is the frame layer: TLS 1.3 pinned to the server's key,
//! with nothing said on the wire that the caller did not ask for. [`Session`]
//! is the profile's state machine on top of it. Signing goes through
//! [`DeviceSigner`], so the caller decides where the device key lives.
//!
//! Nothing here depends on the server or on the store, and nothing is
//! specific to one operating system.

mod backoff;
mod connection;
mod error;
pub mod profile;
mod session;
mod signer;
mod tls;

#[cfg(test)]
mod tests;

pub use backoff::Backoff;
pub use connection::{Connection, Received};
pub use error::{Error, Violation};
pub use session::Session;
pub use signer::{DeviceSigner, Identity, MemorySigner, SignerRefused};

#[cfg(feature = "test-hooks")]
pub use connection::Hooks;
