//! The bytes of the team transport profile that need no network: frames,
//! the session message, the server pin and the code tables.

use sha2::{Digest, Sha256};

use super::{CredentialId, DeviceId, OrganizationId, PrincipalId, Refused, Result};

#[cfg(test)]
mod tests;

pub const HEADER_BYTES: usize = 4;
pub(crate) const MAX_PAYLOAD: usize = 16_384;
pub const SESSION_MESSAGE_BYTES: usize = 222;
pub(crate) const PIN_TEXT_BYTES: usize = 64;
/// `Submit` kinds of transport version 1. Version 2 answers both with code 3.
pub const REQUEST_POLICY: u8 = 2;
pub const REQUEST_REVOCATION: u8 = 3;
/// `Submit` kinds of transport version 2: a change of version three and a
/// credential revocation of version two, each bound to a checkpoint digest.
pub const REQUEST_BOUND_CHANGE: u8 = 4;
pub const REQUEST_BOUND_REVOCATION: u8 = 5;

const SUBMIT_OVERHEAD: usize = 67;
const NOTICE_BYTES: usize = 40;
const IDENTIFIERS_BYTES: usize = 104;
pub(crate) const SESSION_DOMAIN: &[u8; 22] = b"vivac.team.session.v1\0";
const CROCKFORD: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameKind {
    Challenge,
    Authenticate,
    Session,
    Submit,
    Outcome,
    Query,
    Advanced,
    Ping,
    Pong,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sender {
    Server,
    Client,
    Either,
}

impl FrameKind {
    pub fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            1 => Self::Challenge,
            2 => Self::Authenticate,
            3 => Self::Session,
            4 => Self::Submit,
            5 => Self::Outcome,
            6 => Self::Query,
            7 => Self::Advanced,
            8 => Self::Ping,
            9 => Self::Pong,
            10 => Self::Close,
            _ => return None,
        })
    }

    pub fn as_byte(self) -> u8 {
        match self {
            Self::Challenge => 1,
            Self::Authenticate => 2,
            Self::Session => 3,
            Self::Submit => 4,
            Self::Outcome => 5,
            Self::Query => 6,
            Self::Advanced => 7,
            Self::Ping => 8,
            Self::Pong => 9,
            Self::Close => 10,
        }
    }

    pub fn sender(self) -> Sender {
        match self {
            Self::Challenge | Self::Session | Self::Outcome | Self::Advanced | Self::Ping => {
                Sender::Server
            }
            Self::Authenticate | Self::Submit | Self::Query | Self::Pong => Sender::Client,
            Self::Close => Sender::Either,
        }
    }

    /// The payload size every frame of this kind has, or `None` for `Submit`,
    /// whose size follows its request.
    pub(crate) fn fixed_size(self) -> Option<usize> {
        match self {
            Self::Challenge => Some(32),
            Self::Authenticate => Some(IDENTIFIERS_BYTES + 64),
            Self::Session | Self::Advanced => Some(NOTICE_BYTES),
            Self::Submit => None,
            Self::Outcome => Some(1 + NOTICE_BYTES),
            Self::Query => Some(0),
            Self::Ping | Self::Pong => Some(8),
            Self::Close => Some(1),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResultCode {
    Admitted,
    ExactRetry,
    Conflict,
    Refused,
    Unavailable,
    CommitUnknown,
}

impl ResultCode {
    pub fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            0 => Self::Admitted,
            1 => Self::ExactRetry,
            2 => Self::Conflict,
            3 => Self::Refused,
            4 => Self::Unavailable,
            5 => Self::CommitUnknown,
            _ => return None,
        })
    }

    pub fn as_byte(self) -> u8 {
        match self {
            Self::Admitted => 0,
            Self::ExactRetry => 1,
            Self::Conflict => 2,
            Self::Refused => 3,
            Self::Unavailable => 4,
            Self::CommitUnknown => 5,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloseReason {
    Normal,
    ProtocolViolation,
    AuthenticationRefused,
    LimitExceeded,
    ServerUnavailable,
    LivenessTimeout,
}

impl CloseReason {
    /// An unknown reason reads as a protocol violation, as the profile says.
    pub fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::Normal,
            2 => Self::AuthenticationRefused,
            3 => Self::LimitExceeded,
            4 => Self::ServerUnavailable,
            5 => Self::LivenessTimeout,
            _ => Self::ProtocolViolation,
        }
    }

    pub fn as_byte(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::ProtocolViolation => 1,
            Self::AuthenticationRefused => 2,
            Self::LimitExceeded => 3,
            Self::ServerUnavailable => 4,
            Self::LivenessTimeout => 5,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Header {
    pub kind: FrameKind,
    pub length: u16,
}

impl Header {
    pub fn parse(bytes: [u8; HEADER_BYTES]) -> Result<Self> {
        let kind = FrameKind::from_byte(bytes[0]).ok_or(Refused)?;
        let length = u16::from_be_bytes([bytes[2], bytes[3]]);
        let size = usize::from(length);
        let fits = match kind.fixed_size() {
            Some(fixed) => size == fixed,
            None => size >= SUBMIT_OVERHEAD,
        };
        if bytes[1] != 0 || size > MAX_PAYLOAD || !fits {
            return Err(Refused);
        }
        Ok(Self { kind, length })
    }
}

/// A revision and checkpoint digest, which a client treats only as a hint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Notice {
    pub revision: u64,
    pub digest: [u8; 32],
}

impl Notice {
    fn append_to(&self, payload: &mut Vec<u8>) {
        payload.extend_from_slice(&self.revision.to_be_bytes());
        payload.extend_from_slice(&self.digest);
    }

    fn parse(payload: &[u8]) -> Result<Self> {
        if payload.len() != NOTICE_BYTES {
            return Err(Refused);
        }
        Ok(Self {
            revision: u64::from_be_bytes(payload[..8].try_into().map_err(|_| Refused)?),
            digest: payload[8..].try_into().map_err(|_| Refused)?,
        })
    }
}

/// What an Outcome frame says. Commit-unknown carries no hint, so a frame
/// that breaks the profile's zero rule cannot be built.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    Admitted(Notice),
    ExactRetry(Notice),
    Conflict(Notice),
    Refused(Notice),
    Unavailable(Notice),
    CommitUnknown,
}

impl Verdict {
    pub fn code(&self) -> ResultCode {
        match self {
            Self::Admitted(_) => ResultCode::Admitted,
            Self::ExactRetry(_) => ResultCode::ExactRetry,
            Self::Conflict(_) => ResultCode::Conflict,
            Self::Refused(_) => ResultCode::Refused,
            Self::Unavailable(_) => ResultCode::Unavailable,
            Self::CommitUnknown => ResultCode::CommitUnknown,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Authenticate {
    pub organization: OrganizationId,
    pub principal: PrincipalId,
    pub device: DeviceId,
    pub credential: CredentialId,
    pub signature: [u8; 64],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Frame {
    Challenge([u8; 32]),
    Authenticate(Authenticate),
    Session(Notice),
    Submit {
        kind: u8,
        request: Vec<u8>,
        signature: [u8; 64],
    },
    Outcome(Verdict),
    Query,
    Advanced(Notice),
    Ping([u8; 8]),
    Pong([u8; 8]),
    Close(CloseReason),
}

impl Frame {
    pub fn kind(&self) -> FrameKind {
        match self {
            Self::Challenge(_) => FrameKind::Challenge,
            Self::Authenticate(_) => FrameKind::Authenticate,
            Self::Session(_) => FrameKind::Session,
            Self::Submit { .. } => FrameKind::Submit,
            Self::Outcome { .. } => FrameKind::Outcome,
            Self::Query => FrameKind::Query,
            Self::Advanced(_) => FrameKind::Advanced,
            Self::Ping(_) => FrameKind::Ping,
            Self::Pong(_) => FrameKind::Pong,
            Self::Close(_) => FrameKind::Close,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut payload = Vec::new();
        match self {
            Self::Challenge(challenge) => payload.extend_from_slice(challenge),
            Self::Authenticate(value) => {
                for identifier in [
                    value.organization.as_str(),
                    value.principal.as_str(),
                    value.device.as_str(),
                    value.credential.as_str(),
                ] {
                    payload.extend_from_slice(identifier.as_bytes());
                }
                payload.extend_from_slice(&value.signature);
            }
            Self::Session(notice) | Self::Advanced(notice) => notice.append_to(&mut payload),
            Self::Submit {
                kind,
                request,
                signature,
            } => {
                let length = u16::try_from(request.len()).map_err(|_| Refused)?;
                payload.push(*kind);
                payload.extend_from_slice(&length.to_be_bytes());
                payload.extend_from_slice(request);
                payload.extend_from_slice(signature);
            }
            Self::Outcome(verdict) => {
                payload.push(verdict.code().as_byte());
                match verdict {
                    Verdict::Admitted(notice)
                    | Verdict::ExactRetry(notice)
                    | Verdict::Conflict(notice)
                    | Verdict::Refused(notice)
                    | Verdict::Unavailable(notice) => notice.append_to(&mut payload),
                    Verdict::CommitUnknown => payload.extend_from_slice(&[0; NOTICE_BYTES]),
                }
            }
            Self::Query => {}
            Self::Ping(bytes) | Self::Pong(bytes) => payload.extend_from_slice(bytes),
            Self::Close(reason) => payload.push(reason.as_byte()),
        }
        let length = u16::try_from(payload.len()).map_err(|_| Refused)?;
        let mut bytes = Vec::with_capacity(HEADER_BYTES + payload.len());
        bytes.push(self.kind().as_byte());
        bytes.push(0);
        bytes.extend_from_slice(&length.to_be_bytes());
        bytes.extend_from_slice(&payload);
        // The header check is the single place that states the size rules.
        Header::parse([bytes[0], bytes[1], bytes[2], bytes[3]])?;
        Ok(bytes)
    }

    /// Decodes the payload that a parsed header announced.
    pub fn from_payload(header: Header, payload: &[u8]) -> Result<Self> {
        let [high, low] = header.length.to_be_bytes();
        Header::parse([header.kind.as_byte(), 0, high, low])?;
        if payload.len() != usize::from(header.length) {
            return Err(Refused);
        }
        Ok(match header.kind {
            FrameKind::Challenge => Self::Challenge(payload.try_into().map_err(|_| Refused)?),
            FrameKind::Authenticate => {
                let identifier = |index: usize| {
                    std::str::from_utf8(&payload[index * 26..(index + 1) * 26]).map_err(|_| Refused)
                };
                Self::Authenticate(Authenticate {
                    organization: OrganizationId::parse(identifier(0)?)?,
                    principal: PrincipalId::parse(identifier(1)?)?,
                    device: DeviceId::parse(identifier(2)?)?,
                    credential: CredentialId::parse(identifier(3)?)?,
                    signature: payload[IDENTIFIERS_BYTES..]
                        .try_into()
                        .map_err(|_| Refused)?,
                })
            }
            FrameKind::Session => Self::Session(Notice::parse(payload)?),
            FrameKind::Advanced => Self::Advanced(Notice::parse(payload)?),
            FrameKind::Submit => {
                let declared = usize::from(u16::from_be_bytes([payload[1], payload[2]]));
                if payload.len() - SUBMIT_OVERHEAD != declared {
                    return Err(Refused);
                }
                Self::Submit {
                    kind: payload[0],
                    request: payload[3..3 + declared].to_vec(),
                    signature: payload[3 + declared..].try_into().map_err(|_| Refused)?,
                }
            }
            FrameKind::Outcome => {
                let code = ResultCode::from_byte(payload[0]).ok_or(Refused)?;
                if code == ResultCode::CommitUnknown && payload[1..].iter().any(|&byte| byte != 0) {
                    return Err(Refused);
                }
                let notice = Notice::parse(&payload[1..])?;
                Self::Outcome(match code {
                    ResultCode::Admitted => Verdict::Admitted(notice),
                    ResultCode::ExactRetry => Verdict::ExactRetry(notice),
                    ResultCode::Conflict => Verdict::Conflict(notice),
                    ResultCode::Refused => Verdict::Refused(notice),
                    ResultCode::Unavailable => Verdict::Unavailable(notice),
                    ResultCode::CommitUnknown => Verdict::CommitUnknown,
                })
            }
            FrameKind::Query => Self::Query,
            FrameKind::Ping => Self::Ping(payload.try_into().map_err(|_| Refused)?),
            FrameKind::Pong => Self::Pong(payload.try_into().map_err(|_| Refused)?),
            FrameKind::Close => Self::Close(CloseReason::from_byte(payload[0])),
        })
    }

    /// Decodes exactly one frame: no byte missing and none left over.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let head = bytes.get(..HEADER_BYTES).ok_or(Refused)?;
        let header = Header::parse([head[0], head[1], head[2], head[3]])?;
        Self::from_payload(header, &bytes[HEADER_BYTES..])
    }
}

/// The SHA-256 digest of a server's `SubjectPublicKeyInfo`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pin([u8; 32]);

impl Pin {
    pub fn from_spki(spki: &[u8]) -> Self {
        Self(Sha256::digest(spki).into())
    }

    pub fn from_digest(digest: [u8; 32]) -> Self {
        Self(digest)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Lowercase Crockford base32 of the 256 bits and four zero bits, in
    /// thirteen groups of four.
    pub fn display(&self) -> String {
        let mut text = String::with_capacity(PIN_TEXT_BYTES);
        for index in 0..52 {
            if index > 0 && index % 4 == 0 {
                text.push('-');
            }
            let bit = index * 5;
            let byte = |at: usize| u16::from(self.0.get(at).copied().unwrap_or(0));
            let window = (byte(bit / 8) << 8) | byte(bit / 8 + 1);
            let symbol = (window >> (11 - bit % 8)) & 31;
            text.push(char::from(CROCKFORD[usize::from(symbol)]));
        }
        text
    }

    /// Accepts only what `display` writes.
    pub fn parse(text: &str) -> Result<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != PIN_TEXT_BYTES {
            return Err(Refused);
        }
        let mut digest = [0_u8; 32];
        let mut filled = 0;
        let mut pending: u32 = 0;
        let mut width = 0;
        for (index, &byte) in bytes.iter().enumerate() {
            if index % 5 == 4 {
                if byte != b'-' {
                    return Err(Refused);
                }
                continue;
            }
            let symbol = CROCKFORD.iter().position(|&c| c == byte).ok_or(Refused)?;
            pending = (pending << 5) | symbol as u32;
            width += 5;
            if width >= 8 {
                width -= 8;
                digest[filled] = (pending >> width) as u8;
                filled += 1;
                pending &= (1 << width) - 1;
            }
        }
        if filled != 32 || pending != 0 {
            return Err(Refused);
        }
        Ok(Self(digest))
    }
}

pub struct SessionTranscript<'a> {
    pub organization: &'a OrganizationId,
    pub principal: &'a PrincipalId,
    pub device: &'a DeviceId,
    pub credential: &'a CredentialId,
    pub pin: &'a Pin,
    pub channel_binding: &'a [u8; 32],
    pub challenge: &'a [u8; 32],
}

impl SessionTranscript<'_> {
    pub fn message(&self) -> [u8; SESSION_MESSAGE_BYTES] {
        let mut message = [0_u8; SESSION_MESSAGE_BYTES];
        let mut offset = 0;
        for part in [
            SESSION_DOMAIN.as_slice(),
            self.organization.as_str().as_bytes(),
            self.principal.as_str().as_bytes(),
            self.device.as_str().as_bytes(),
            self.credential.as_str().as_bytes(),
            self.pin.as_bytes().as_slice(),
            self.channel_binding.as_slice(),
            self.challenge.as_slice(),
        ] {
            message[offset..offset + part.len()].copy_from_slice(part);
            offset += part.len();
        }
        message
    }
}
