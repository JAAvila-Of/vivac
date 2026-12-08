//! Requests bound to the checkpoint digest of the revision they extend.
//! The bytes and the admission order are fixed by
//! `docs/TEAM-CHECKPOINT-BINDING.md`.

use std::collections::BTreeMap;

use ed25519_dalek::{Signature, VerifyingKey};

use super::registry::{self, RegisteredAuthority, RevocationRequest, REVOCATION_BYTES};
use super::{DeviceRequestV2, MAX_ENVELOPE_BYTES as CHANGE_V2_BYTES};
use crate::signed::KnownDevice;
use crate::{
    Admission, CredentialId, DeviceId, OperationId, OrganizationId, Outcome, PrincipalId,
    ProjectId, ProjectPermission, Refused, Rejection, Result, MAX_OPERATIONS,
};

#[cfg(test)]
mod tests;

const DIGEST_BYTES: usize = 32;
pub(crate) const CHANGE_DOMAIN: &[u8] = b"vivac.team.change.v3\0";
pub(crate) const REVOCATION_DOMAIN: &[u8] = b"vivac.team.credential-revocation.v2\0";

/// The longest change request of version three.
pub const MAX_CHANGE_BYTES: usize = CHANGE_V2_BYTES + DIGEST_BYTES;
/// A credential revocation request of version two is exactly this long.
pub const REVOCATION_V2_BYTES: usize = REVOCATION_BYTES + DIGEST_BYTES;

/// Where the digest sits: after the domain, five identifiers and the revision.
const CHANGE_DIGEST_AT: usize = CHANGE_DOMAIN.len() + 5 * 26 + 8;
const REVOCATION_DIGEST_AT: usize = REVOCATION_DOMAIN.len() + 5 * 26 + 8;

fn digest_at(bytes: &[u8], offset: usize) -> Result<[u8; DIGEST_BYTES]> {
    bytes
        .get(offset..offset + DIGEST_BYTES)
        .ok_or(Refused)?
        .try_into()
        .map_err(|_| Refused)
}

/// A change request of version three: version two's bytes and the checkpoint
/// digest of the revision the request expects to extend.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChangeRequestV3 {
    pub request: DeviceRequestV2,
    pub expected_digest: [u8; DIGEST_BYTES],
}

impl ChangeRequestV3 {
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let earlier = self.request.canonical_bytes();
        let mut bytes = Vec::with_capacity(earlier.len() + DIGEST_BYTES);
        bytes.extend_from_slice(CHANGE_DOMAIN);
        bytes.extend_from_slice(&earlier[CHANGE_DOMAIN.len()..CHANGE_DIGEST_AT]);
        bytes.extend_from_slice(&self.expected_digest);
        bytes.extend_from_slice(&earlier[CHANGE_DIGEST_AT..]);
        bytes
    }

    pub fn parse_canonical(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_CHANGE_BYTES
            || bytes.len() <= CHANGE_DIGEST_AT + DIGEST_BYTES
            || !bytes.starts_with(CHANGE_DOMAIN)
        {
            return Err(Refused);
        }
        let mut earlier = super::DOMAIN.to_vec();
        earlier.extend_from_slice(&bytes[CHANGE_DOMAIN.len()..CHANGE_DIGEST_AT]);
        earlier.extend_from_slice(&bytes[CHANGE_DIGEST_AT + DIGEST_BYTES..]);
        let request = Self {
            request: DeviceRequestV2::parse_canonical(&earlier)?,
            expected_digest: digest_at(bytes, CHANGE_DIGEST_AT)?,
        };
        if request.canonical_bytes() != bytes {
            return Err(Refused);
        }
        Ok(request)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SignedChangeV3 {
    pub request: ChangeRequestV3,
    pub signature: [u8; 64],
}

fn verify_signature(key: &VerifyingKey, bytes: &[u8], signature: &[u8; 64]) -> Result<()> {
    key.verify_strict(bytes, &Signature::from_bytes(signature))
        .map_err(|_| Refused)
}

impl SignedChangeV3 {
    pub fn verify(&self, device: &KnownDevice) -> Result<()> {
        let request = &self.request.request;
        if request.organization != device.organization
            || request.actor != device.principal
            || request.device != device.device
            || request.credential != device.credential
        {
            return Err(Refused);
        }
        verify_signature(
            &device.key,
            &self.request.canonical_bytes(),
            &self.signature,
        )
    }
}

/// A credential revocation request of version two: version one's bytes and the
/// checkpoint digest of the revision the request expects to extend.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RevocationRequestV2 {
    pub request: RevocationRequest,
    pub expected_digest: [u8; DIGEST_BYTES],
}

impl RevocationRequestV2 {
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let earlier = self.request.canonical_bytes();
        let mut bytes = Vec::with_capacity(REVOCATION_V2_BYTES);
        bytes.extend_from_slice(REVOCATION_DOMAIN);
        bytes.extend_from_slice(&earlier[REVOCATION_DOMAIN.len()..REVOCATION_DIGEST_AT]);
        bytes.extend_from_slice(&self.expected_digest);
        bytes.extend_from_slice(&earlier[REVOCATION_DIGEST_AT..]);
        bytes
    }

    pub fn parse_canonical(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != REVOCATION_V2_BYTES || !bytes.starts_with(REVOCATION_DOMAIN) {
            return Err(Refused);
        }
        let mut earlier = registry::DOMAIN.to_vec();
        earlier.extend_from_slice(&bytes[REVOCATION_DOMAIN.len()..REVOCATION_DIGEST_AT]);
        earlier.extend_from_slice(&bytes[REVOCATION_DIGEST_AT + DIGEST_BYTES..]);
        let request = Self {
            request: RevocationRequest::parse_canonical(&earlier)?,
            expected_digest: digest_at(bytes, REVOCATION_DIGEST_AT)?,
        };
        if request.canonical_bytes() != bytes {
            return Err(Refused);
        }
        Ok(request)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SignedRevocationV2 {
    pub request: RevocationRequestV2,
    pub signature: [u8; 64],
}

/// A registered authority that admits only requests bound to its own history.
///
/// The caller supplies the verified checkpoint digest of every revision, from
/// bootstrap to the current one, so the decision never reads a digest from
/// anywhere this type cannot vouch for.
#[derive(Clone, Debug)]
pub struct BoundAuthority {
    registered: RegisteredAuthority,
    /// The digest each admitted operation was bound to.
    bound: BTreeMap<OperationId, [u8; DIGEST_BYTES]>,
}

/// What the expected revision and digest of a request say about the history.
enum Standing {
    Current,
    Stale,
    Fork,
}

impl BoundAuthority {
    pub fn bootstrap_fixture(
        organization: OrganizationId,
        initial: PrincipalId,
        policy_admin: PrincipalId,
        known: Vec<KnownDevice>,
    ) -> Result<Self> {
        Ok(Self {
            registered: RegisteredAuthority::bootstrap_fixture(
                organization,
                initial,
                policy_admin,
                known,
            )?,
            bound: BTreeMap::new(),
        })
    }

    /// The authority as a read-only view: queries, never admission.
    pub fn registered(&self) -> &RegisteredAuthority {
        &self.registered
    }

    pub fn revision(&self) -> u64 {
        self.registered.revision()
    }

    pub fn allows(
        &self,
        organization: &OrganizationId,
        principal: &PrincipalId,
        project: &ProjectId,
        permission: ProjectPermission,
    ) -> bool {
        self.registered
            .allows(organization, principal, project, permission)
    }

    pub fn known_device(
        &self,
        organization: &OrganizationId,
        principal: &PrincipalId,
        device: &DeviceId,
        credential: &CredentialId,
    ) -> Result<&KnownDevice> {
        self.registered
            .known_device(organization, principal, device, credential)
    }

    /// Compares what a request expects with the history the caller verified.
    /// `digests` holds one digest for each revision from zero to the current
    /// one; any other length is a caller mistake and refuses.
    fn standing(
        &self,
        revision: u64,
        digest: &[u8; DIGEST_BYTES],
        digests: &[[u8; DIGEST_BYTES]],
    ) -> Result<Standing> {
        let current = self.registered.revision();
        if u64::try_from(digests.len()).ok() != current.checked_add(1) {
            return Err(Refused);
        }
        if revision > current {
            return Ok(Standing::Fork);
        }
        let stored = usize::try_from(revision)
            .ok()
            .and_then(|index| digests.get(index))
            .ok_or(Refused)?;
        Ok(match (digest == stored, revision == current) {
            (false, _) => Standing::Fork,
            (true, true) => Standing::Current,
            (true, false) => Standing::Stale,
        })
    }

    fn operations(&self) -> usize {
        self.registered.authority.receipts.len() + self.registered.revocations.len()
    }

    /// Admits one change request, in the order of the profile: signer, exact
    /// retry, reuse and limit, then revision and digest, then policy.
    pub fn apply_change(
        &mut self,
        signed: &SignedChangeV3,
        digests: &[[u8; DIGEST_BYTES]],
    ) -> std::result::Result<Outcome, Rejection> {
        let request = &signed.request.request;
        let device = self
            .registered
            .known_device(
                &request.organization,
                &request.actor,
                &request.device,
                &request.credential,
            )?
            .clone();
        signed.verify(&device)?;
        let key = device.key.to_bytes();
        let digest = signed.request.expected_digest;
        if self.registered.revocations.contains_key(&request.operation) {
            return Err(Refused.into());
        }
        if let Some(receipt) = self.registered.authority.receipts.get(&request.operation) {
            return if receipt.request == *request
                && receipt.key == key
                && self.bound.get(&request.operation) == Some(&digest)
            {
                Ok(Outcome {
                    admission: Admission::Historical,
                    revision: receipt.revision,
                })
            } else {
                Err(Refused.into())
            };
        }
        if self.operations() >= MAX_OPERATIONS {
            return Err(Refused.into());
        }
        match self.standing(request.base_revision, &digest, digests)? {
            Standing::Current => {}
            Standing::Stale => return Err(Rejection::Stale),
            Standing::Fork => return Err(Rejection::Fork),
        }
        let outcome = self.registered.authority.apply_verified(request, key)?;
        self.bound.insert(request.operation.clone(), digest);
        Ok(outcome)
    }

    /// Admits one credential revocation request, in the same order.
    pub fn apply_revocation(
        &mut self,
        signed: &SignedRevocationV2,
        digests: &[[u8; DIGEST_BYTES]],
    ) -> std::result::Result<Outcome, Rejection> {
        let request = &signed.request.request;
        let signer = self.registered.known_device(
            &request.organization,
            &request.actor,
            &request.device,
            &request.credential,
        )?;
        verify_signature(
            &signer.key,
            &signed.request.canonical_bytes(),
            &signed.signature,
        )?;
        let key = signer.key.to_bytes();
        let digest = signed.request.expected_digest;
        if self
            .registered
            .authority
            .receipts
            .contains_key(&request.operation)
        {
            return Err(Refused.into());
        }
        if let Some(receipt) = self.registered.revocations.get(&request.operation) {
            return if receipt.request == *request
                && receipt.key == key
                && self.bound.get(&request.operation) == Some(&digest)
            {
                Ok(Outcome {
                    admission: Admission::Historical,
                    revision: receipt.revision,
                })
            } else {
                Err(Refused.into())
            };
        }
        if self.operations() >= MAX_OPERATIONS {
            return Err(Refused.into());
        }
        match self.standing(request.base_revision, &digest, digests)? {
            Standing::Current => {}
            Standing::Stale => return Err(Rejection::Stale),
            Standing::Fork => return Err(Rejection::Fork),
        }
        let outcome = self.registered.apply_verified_revocation(request, key)?;
        self.bound.insert(request.operation.clone(), digest);
        Ok(outcome)
    }
}
