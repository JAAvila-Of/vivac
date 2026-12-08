//! The pure codec of the team signing contract in `docs/TEAM-SIGNING.md`.
//!
//! A signer reads a message's domain first, in full and with its zero byte,
//! against the table of the key it holds. Only then does the domain's decoder
//! run, which demands the exact length and canonical contents. Nothing here
//! touches a key: the decoded types are what a custody later signs, and only
//! the decoder builds them, so the bytes signed are always the decoder's own
//! canonical bytes.

use crate::signed::v2::bound::{
    ChangeRequestV3, RevocationRequestV2, CHANGE_DOMAIN, REVOCATION_DOMAIN,
};
use crate::transport::{Pin, SessionTranscript, SESSION_DOMAIN};
use crate::{CredentialId, DeviceId, OperationId, OrganizationId, PrincipalId, Refused, Result};

#[cfg(test)]
mod tests;

const IDENTIFIER_BYTES: usize = 26;
const DIGEST_BYTES: usize = 32;

const CANDIDATE_DOMAIN: &[u8] = b"vivac.team.bootstrap.candidate.v1\0";
const PRINCIPAL_ACCEPTANCE_DOMAIN: &[u8] = b"vivac.team.bootstrap.principal-acceptance.v1\0";
const FINAL_POSSESSION_DOMAIN: &[u8] = b"vivac.team.bootstrap.final-possession.v1\0";
const ORGANIZATION_ACCEPTANCE_DOMAIN: &[u8] = b"vivac.team.bootstrap.organization-acceptance.v1\0";

const CANDIDATE_CODE: u8 = 1;
const PRINCIPAL_ACCEPTANCE_CODE: u8 = 2;
const FINAL_POSSESSION_CODE: u8 = 3;
const SESSION_CODE: u8 = 4;
const CHANGE_CODE: u8 = 5;
const REVOCATION_CODE: u8 = 6;
const ORGANIZATION_ACCEPTANCE_CODE: u8 = 16;

const DEVICE_TABLE: [(u8, &[u8]); 6] = [
    (CANDIDATE_CODE, CANDIDATE_DOMAIN),
    (PRINCIPAL_ACCEPTANCE_CODE, PRINCIPAL_ACCEPTANCE_DOMAIN),
    (FINAL_POSSESSION_CODE, FINAL_POSSESSION_DOMAIN),
    (SESSION_CODE, SESSION_DOMAIN),
    (CHANGE_CODE, CHANGE_DOMAIN),
    (REVOCATION_CODE, REVOCATION_DOMAIN),
];

const ROOT_TABLE: [(u8, &[u8]); 1] =
    [(ORGANIZATION_ACCEPTANCE_CODE, ORGANIZATION_ACCEPTANCE_DOMAIN)];

/// The messages the device key signs through the team path, as
/// `(code, domain with its zero byte)`, in the contract's order.
#[doc(hidden)]
pub fn device_table() -> &'static [(u8, &'static [u8])] {
    &DEVICE_TABLE
}

/// The messages the root key signs, in the same form.
#[doc(hidden)]
pub fn root_table() -> &'static [(u8, &'static [u8])] {
    &ROOT_TABLE
}

/// The one entry whose full domain, zero byte included, starts `bytes`.
fn dispatch(table: &[(u8, &[u8])], bytes: &[u8]) -> Result<u8> {
    let mut matched = None;
    for &(code, domain) in table {
        if bytes.starts_with(domain) {
            if matched.is_some() {
                return Err(Refused);
            }
            matched = Some(code);
        }
    }
    matched.ok_or(Refused)
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    /// Starts after the domain and demands the whole message be `length` long.
    fn new(bytes: &'a [u8], domain: &[u8], length: usize) -> Result<Self> {
        if bytes.len() != length {
            return Err(Refused);
        }
        Ok(Self {
            rest: bytes.strip_prefix(domain).ok_or(Refused)?,
        })
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let head = self.rest.get(..count).ok_or(Refused)?;
        self.rest = &self.rest[count..];
        Ok(head)
    }

    fn identifier<T>(&mut self, parse: fn(&str) -> Result<T>) -> Result<T> {
        parse(std::str::from_utf8(self.take(IDENTIFIER_BYTES)?).map_err(|_| Refused)?)
    }

    fn digest(&mut self) -> Result<[u8; DIGEST_BYTES]> {
        self.take(DIGEST_BYTES)?.try_into().map_err(|_| Refused)
    }

    fn finish(self) -> Result<()> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(Refused)
        }
    }
}

fn encode(domain: &[u8], identifiers: &[&str], digests: &[&[u8; DIGEST_BYTES]]) -> Vec<u8> {
    let mut bytes = domain.to_vec();
    for identifier in identifiers {
        bytes.extend_from_slice(identifier.as_bytes());
    }
    for digest in digests {
        bytes.extend_from_slice(*digest);
    }
    bytes
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum DeviceBody {
    Candidate,
    PrincipalAcceptance {
        device: DeviceId,
        credential: CredentialId,
    },
    FinalPossession {
        device: DeviceId,
        credential: CredentialId,
    },
    Session {
        device: DeviceId,
        credential: CredentialId,
    },
    Change(ChangeRequestV3),
    Revocation(RevocationRequestV2),
}

/// A message of the device key's table, decoded and re-encoded. Only
/// [`DeviceTeamMessage::decode`] builds one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceTeamMessage {
    code: u8,
    body: DeviceBody,
    bytes: Vec<u8>,
}

const CANDIDATE_BYTES: usize = CANDIDATE_DOMAIN.len() + DIGEST_BYTES;
const PRINCIPAL_ACCEPTANCE_BYTES: usize =
    PRINCIPAL_ACCEPTANCE_DOMAIN.len() + 5 * IDENTIFIER_BYTES + DIGEST_BYTES;
const FINAL_POSSESSION_BYTES: usize =
    FINAL_POSSESSION_DOMAIN.len() + 4 * IDENTIFIER_BYTES + DIGEST_BYTES;
const SESSION_BYTES: usize = SESSION_DOMAIN.len() + 4 * IDENTIFIER_BYTES + 3 * DIGEST_BYTES;

impl DeviceTeamMessage {
    /// Dispatches by the full domain, applies that domain's decoder and keeps
    /// the decoder's canonical bytes. Any other domain, and any malformed
    /// message, is refused before a key is involved.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let code = dispatch(&DEVICE_TABLE, bytes)?;
        let (body, canonical) = match code {
            CANDIDATE_CODE => {
                let mut reader = Reader::new(bytes, CANDIDATE_DOMAIN, CANDIDATE_BYTES)?;
                let commitment = reader.digest()?;
                reader.finish()?;
                (
                    DeviceBody::Candidate,
                    encode(CANDIDATE_DOMAIN, &[], &[&commitment]),
                )
            }
            PRINCIPAL_ACCEPTANCE_CODE => {
                let mut reader = Reader::new(
                    bytes,
                    PRINCIPAL_ACCEPTANCE_DOMAIN,
                    PRINCIPAL_ACCEPTANCE_BYTES,
                )?;
                let organization = reader.identifier(OrganizationId::parse)?;
                let operation = reader.identifier(OperationId::parse)?;
                let principal = reader.identifier(PrincipalId::parse)?;
                let device = reader.identifier(DeviceId::parse)?;
                let credential = reader.identifier(CredentialId::parse)?;
                let commitment = reader.digest()?;
                reader.finish()?;
                let canonical = encode(
                    PRINCIPAL_ACCEPTANCE_DOMAIN,
                    &[
                        organization.as_str(),
                        operation.as_str(),
                        principal.as_str(),
                        device.as_str(),
                        credential.as_str(),
                    ],
                    &[&commitment],
                );
                (
                    DeviceBody::PrincipalAcceptance { device, credential },
                    canonical,
                )
            }
            FINAL_POSSESSION_CODE => {
                let mut reader =
                    Reader::new(bytes, FINAL_POSSESSION_DOMAIN, FINAL_POSSESSION_BYTES)?;
                let organization = reader.identifier(OrganizationId::parse)?;
                let operation = reader.identifier(OperationId::parse)?;
                let device = reader.identifier(DeviceId::parse)?;
                let credential = reader.identifier(CredentialId::parse)?;
                let commitment = reader.digest()?;
                reader.finish()?;
                let canonical = encode(
                    FINAL_POSSESSION_DOMAIN,
                    &[
                        organization.as_str(),
                        operation.as_str(),
                        device.as_str(),
                        credential.as_str(),
                    ],
                    &[&commitment],
                );
                (
                    DeviceBody::FinalPossession { device, credential },
                    canonical,
                )
            }
            SESSION_CODE => {
                let mut reader = Reader::new(bytes, SESSION_DOMAIN, SESSION_BYTES)?;
                let organization = reader.identifier(OrganizationId::parse)?;
                let principal = reader.identifier(PrincipalId::parse)?;
                let device = reader.identifier(DeviceId::parse)?;
                let credential = reader.identifier(CredentialId::parse)?;
                let pin = reader.digest()?;
                let channel_binding = reader.digest()?;
                let challenge = reader.digest()?;
                reader.finish()?;
                // The transport's own code builds the canonical bytes, so the
                // session layout has one source of truth.
                let canonical = SessionTranscript {
                    organization: &organization,
                    principal: &principal,
                    device: &device,
                    credential: &credential,
                    pin: &Pin::from_digest(pin),
                    channel_binding: &channel_binding,
                    challenge: &challenge,
                }
                .message()
                .to_vec();
                (DeviceBody::Session { device, credential }, canonical)
            }
            CHANGE_CODE => {
                let request = ChangeRequestV3::parse_canonical(bytes)?;
                let canonical = request.canonical_bytes();
                (DeviceBody::Change(request), canonical)
            }
            REVOCATION_CODE => {
                let request = RevocationRequestV2::parse_canonical(bytes)?;
                let canonical = request.canonical_bytes();
                (DeviceBody::Revocation(request), canonical)
            }
            _ => return Err(Refused),
        };
        if canonical != bytes {
            return Err(Refused);
        }
        Ok(Self {
            code,
            body,
            bytes: canonical,
        })
    }

    /// The message's code in the contract's table.
    pub fn code(&self) -> u8 {
        self.code
    }

    #[cfg(test)]
    fn signed_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Where the message names the signing device and credential, they must be
    /// the custody's own. The two identifiers come from the custody's
    /// authenticated payload, never from a public file. The bootstrap
    /// candidate names neither, and a revocation's target may be any.
    ///
    /// Consuming the message is the point: the only way to its signed bytes
    /// is the [`BoundTeamMessage`] this returns.
    pub fn check_self_binding(
        self,
        device: &DeviceId,
        credential: &CredentialId,
    ) -> Result<BoundTeamMessage> {
        let (named_device, named_credential) = match &self.body {
            DeviceBody::Candidate => return Ok(self.bound()),
            DeviceBody::PrincipalAcceptance { device, credential }
            | DeviceBody::FinalPossession { device, credential }
            | DeviceBody::Session { device, credential } => (device, credential),
            DeviceBody::Change(change) => (&change.request.device, &change.request.credential),
            DeviceBody::Revocation(revocation) => {
                (&revocation.request.device, &revocation.request.credential)
            }
        };
        if named_device == device && named_credential == credential {
            Ok(self.bound())
        } else {
            Err(Refused)
        }
    }

    fn bound(self) -> BoundTeamMessage {
        BoundTeamMessage {
            code: self.code,
            bytes: self.bytes,
        }
    }
}

/// A device-table message whose self-binding was checked against the
/// custody's own identifiers. Only [`DeviceTeamMessage::check_self_binding`]
/// builds one, and every signing entry point of the device key will accept this
/// type and nothing else. The one exception is the laboratory signer of the
/// team client, which still signs a raw 222-byte session message until the
/// product signer replaces it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BoundTeamMessage {
    code: u8,
    bytes: Vec<u8>,
}

impl BoundTeamMessage {
    /// The message's code in the contract's table.
    pub fn code(&self) -> u8 {
        self.code
    }

    /// The bytes a custody signs: the decoder's own canonical bytes.
    pub fn signed_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

const ORGANIZATION_ACCEPTANCE_BYTES: usize =
    ORGANIZATION_ACCEPTANCE_DOMAIN.len() + 2 * IDENTIFIER_BYTES + DIGEST_BYTES;

/// The one message of the root key's table. Only
/// [`OrganizationAcceptance::decode`] builds one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrganizationAcceptance {
    organization: OrganizationId,
    operation: OperationId,
    proposal_commitment: [u8; DIGEST_BYTES],
    bytes: Vec<u8>,
}

impl OrganizationAcceptance {
    /// Dispatches against the root key's table, which holds this message only.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        dispatch(&ROOT_TABLE, bytes)?;
        let mut reader = Reader::new(
            bytes,
            ORGANIZATION_ACCEPTANCE_DOMAIN,
            ORGANIZATION_ACCEPTANCE_BYTES,
        )?;
        let organization = reader.identifier(OrganizationId::parse)?;
        let operation = reader.identifier(OperationId::parse)?;
        let proposal_commitment = reader.digest()?;
        reader.finish()?;
        let canonical = encode(
            ORGANIZATION_ACCEPTANCE_DOMAIN,
            &[organization.as_str(), operation.as_str()],
            &[&proposal_commitment],
        );
        if canonical != bytes {
            return Err(Refused);
        }
        Ok(Self {
            organization,
            operation,
            proposal_commitment,
            bytes: canonical,
        })
    }

    /// The message's code in the contract's table, 16.
    pub fn code(&self) -> u8 {
        ORGANIZATION_ACCEPTANCE_CODE
    }

    /// The bytes the root key signs: the decoder's own canonical bytes.
    pub fn signed_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Who the root key accepts, by identifier.
    pub fn organization(&self) -> &OrganizationId {
        &self.organization
    }

    /// The bootstrap operation being accepted.
    pub fn operation(&self) -> &OperationId {
        &self.operation
    }

    /// The SHA-256 digest of the proposal the root key accepts.
    pub fn proposal_commitment(&self) -> &[u8; DIGEST_BYTES] {
        &self.proposal_commitment
    }
}
