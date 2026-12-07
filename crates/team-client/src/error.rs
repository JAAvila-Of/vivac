use std::fmt;

use vivac_team_core::transport::CloseReason;

/// How the server broke the profile, as the client saw it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Violation {
    /// Bytes that do not parse: an unknown type, a wrong size, an unknown
    /// result code, a frame from the wrong side.
    Malformed,
    /// A well-formed frame that the state does not allow.
    Unexpected,
    /// A revision lower than one already received on the connection.
    Lowered,
    /// The same revision with another digest than the one already received.
    Conflicting,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The server key is not the pinned one, or the chain is not a single entry.
    Untrusted,
    /// The handshake failed for another reason.
    Tls,
    /// The handshake did not settle on the profile's protocol name.
    Alpn,
    /// A deadline passed before the step finished.
    TimedOut,
    /// The connection is gone, or it ended without the profile's closing.
    Lost,
    /// The server closed the connection and said why.
    Closed(CloseReason),
    /// The client closed with reason 1.
    Violation(Violation),
    /// The server did not answer in time and the client closed with reason 5.
    Liveness,
    /// The signer refused.
    Signer,
    /// The request does not fit in a frame, or is not one of the kinds that
    /// transport version 2 carries.
    Request,
    /// An Outcome or a notice reported, at the revision a request was signed
    /// for, a digest other than the one it signed. The caller must not rebuild
    /// or sign again: the cause cannot be settled from this side.
    Fork,
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Untrusted => out.write_str("the server key is not the pinned one"),
            Self::Tls => out.write_str("the TLS handshake failed"),
            Self::Alpn => out.write_str("the server did not negotiate the profile"),
            Self::TimedOut => out.write_str("the step timed out"),
            Self::Lost => out.write_str("the connection was lost"),
            Self::Closed(reason) => {
                write!(out, "the server closed with reason {}", reason.as_byte())
            }
            Self::Violation(_) => out.write_str("the server broke the profile"),
            Self::Liveness => out.write_str("the server did not answer in time"),
            Self::Signer => out.write_str("the signer declined"),
            Self::Request => out.write_str("the request cannot be sent in this transport version"),
            Self::Fork => out.write_str(
                "the server reported a different history for the point this request was signed for; the cause cannot be settled from this side",
            ),
        }
    }
}

impl std::error::Error for Error {}
