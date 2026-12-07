use super::registered::BindingLookup;
use super::*;
use crate::team_authority::signed::v2::bound::{
    BoundAuthority, ChangeRequestV3, RevocationRequestV2, SignedChangeV3, SignedRevocationV2,
    MAX_CHANGE_BYTES, REVOCATION_V2_BYTES,
};
use crate::team_authority::{CredentialId, DeviceId, Rejection};

#[cfg(test)]
#[path = "bound/tests.rs"]
mod tests;

/// The shortest change request of version three.
const MIN_CHANGE_BYTES: usize = 218;

fn classify(
    authority: &mut BoundAuthority,
    request: &BoundRequest,
    digests: &[[u8; 32]],
) -> Result<Outcome, Rejected> {
    match request {
        BoundRequest::Change(signed) => authority.apply_change(signed, digests),
        BoundRequest::Revoke(signed) => authority.apply_revocation(signed, digests),
    }
    .map_err(|rejection| match rejection {
        Rejection::Stale => Rejected::Conflict,
        Rejection::Fork => Rejected::Fork,
        Rejection::Other => Rejected::Store(StoreError::Refused),
    })
}

impl Profile for BoundProfile {
    type Trust = FixtureRegisteredTrust;
    type Authority = BoundAuthority;
    type SignedRequest = BoundRequest;

    const VERSION: u64 = 6;
    const METADATA_SCHEMA: &'static str = "CREATE TABLE meta (singleton INTEGER PRIMARY KEY CHECK(singleton=1), version INTEGER NOT NULL CHECK(version=6), organization BLOB NOT NULL CHECK(length(organization)=26), initial_principal BLOB NOT NULL CHECK(length(initial_principal)=26), trust BLOB NOT NULL CHECK(length(trust)=32), revision INTEGER NOT NULL CHECK(revision BETWEEN 0 AND 1024), head BLOB NOT NULL CHECK(length(head)=32)) STRICT";
    const INSERT_METADATA: &'static str = "INSERT INTO meta VALUES(1,6,?1,?2,?3,0,?3)";
    const ENTRY_SCHEMA: &'static str = "CREATE TABLE entries (seq INTEGER PRIMARY KEY CHECK(seq BETWEEN 1 AND 1024), operation BLOB NOT NULL UNIQUE CHECK(length(operation)=26), request BLOB NOT NULL CHECK(length(request) BETWEEN 218 AND 245 OR length(request)=258), signature BLOB NOT NULL CHECK(length(signature)=64)) STRICT";
    const MAX_ENVELOPE_BYTES: usize = REVOCATION_V2_BYTES;

    fn base(trust: &FixtureRegisteredTrust) -> &FixtureTrust {
        &trust.base
    }

    fn bootstrap_checkpoint(trust: &FixtureRegisteredTrust) -> StoreResult<Checkpoint> {
        trust.bound_bootstrap_checkpoint()
    }

    fn bootstrap(trust: &FixtureRegisteredTrust) -> StoreResult<BoundAuthority> {
        BoundAuthority::bootstrap_fixture(
            trust.base.organization.clone(),
            trust.base.initial_principal.clone(),
            trust.policy_admin.clone(),
            trust.base.known.clone(),
        )
        .map_err(|_| StoreError::Refused)
    }

    fn device<'a>(
        _trust: &'a FixtureRegisteredTrust,
        _request: &BoundRequest,
    ) -> StoreResult<&'a KnownDevice> {
        // Current validity cannot be resolved from the bootstrap catalogue alone.
        Err(StoreError::Refused)
    }

    fn apply(
        _trust: &FixtureRegisteredTrust,
        _authority: &mut BoundAuthority,
        _request: &BoundRequest,
    ) -> StoreResult<Outcome> {
        // A bound request is decided only against verified digests.
        Err(StoreError::Refused)
    }

    fn apply_replayed(
        _trust: &FixtureRegisteredTrust,
        authority: &mut BoundAuthority,
        request: &BoundRequest,
        _checkpoint: Checkpoint,
        digests: &[[u8; 32]],
    ) -> StoreResult<Outcome> {
        classify(authority, request, digests).map_err(|_| StoreError::Refused)
    }

    fn apply_classified(
        _trust: &FixtureRegisteredTrust,
        authority: &mut BoundAuthority,
        request: &BoundRequest,
        _checkpoint: Checkpoint,
        digests: &[[u8; 32]],
    ) -> Result<Outcome, Rejected> {
        classify(authority, request, digests)
    }

    fn parse_signed(bytes: &[u8], signature: [u8; 64]) -> StoreResult<BoundRequest> {
        match bytes.len() {
            REVOCATION_V2_BYTES => Ok(BoundRequest::Revoke(SignedRevocationV2 {
                request: RevocationRequestV2::parse_canonical(bytes)
                    .map_err(|_| StoreError::Refused)?,
                signature,
            })),
            MIN_CHANGE_BYTES..=MAX_CHANGE_BYTES => Ok(BoundRequest::Change(SignedChangeV3 {
                request: ChangeRequestV3::parse_canonical(bytes)
                    .map_err(|_| StoreError::Refused)?,
                signature,
            })),
            _ => Err(StoreError::Refused),
        }
    }

    fn canonical_bytes(request: &BoundRequest) -> Vec<u8> {
        match request {
            BoundRequest::Change(signed) => signed.request.canonical_bytes(),
            BoundRequest::Revoke(signed) => signed.request.canonical_bytes(),
        }
    }

    fn signature(request: &BoundRequest) -> &[u8; 64] {
        match request {
            BoundRequest::Change(signed) => &signed.signature,
            BoundRequest::Revoke(signed) => &signed.signature,
        }
    }

    fn operation(request: &BoundRequest) -> &[u8] {
        match request {
            BoundRequest::Change(signed) => signed.request.request.operation.as_str().as_bytes(),
            BoundRequest::Revoke(signed) => signed.request.request.operation.as_str().as_bytes(),
        }
    }

    fn revision(authority: &BoundAuthority) -> u64 {
        authority.revision()
    }

    fn allows(
        authority: &BoundAuthority,
        organization: &OrganizationId,
        principal: &PrincipalId,
        project: &ProjectId,
        permission: ProjectPermission,
    ) -> bool {
        authority.allows(organization, principal, project, permission)
    }

    fn schema() -> &'static [SchemaEntry] {
        const SCHEMA: &[SchemaEntry] = &[
            (
                b"table",
                b"entries",
                b"entries",
                Some(BoundProfile::ENTRY_SCHEMA.as_bytes()),
            ),
            (
                b"table",
                b"meta",
                b"meta",
                Some(BoundProfile::METADATA_SCHEMA.as_bytes()),
            ),
            (b"index", b"sqlite_autoindex_entries_1", b"entries", None),
        ];
        SCHEMA
    }

    fn create_auxiliary(_store: &AuthorityStoreBound) -> StoreResult<()> {
        Ok(())
    }

    fn validate_auxiliary(_store: &AuthorityStoreBound, _revision: u64) -> StoreResult<()> {
        Ok(())
    }
}

impl AuthorityStoreBound {
    /// The binding for exactly these four identifiers, from the owner's
    /// verified memory, with no read of the store. The owner holds the only
    /// handle: a second handle that admits changes is not seen by this one.
    pub(crate) fn binding(
        &self,
        organization: &OrganizationId,
        principal: &PrincipalId,
        device: &DeviceId,
        credential: &CredentialId,
    ) -> StoreResult<Option<BindingLookup>> {
        self.validate_files()?;
        let verified = self.verified.as_ref().ok_or(StoreError::Unavailable)?;
        Ok(verified
            .authority
            .registered()
            .binding_state(organization, principal, device, credential)
            .map(|(known, active)| BindingLookup {
                key: known.key(),
                active,
            }))
    }

    /// `admit_with_checkpoint`, deciding from the verified state and the
    /// retained digests this handle holds instead of replaying the stored
    /// history. The stored head has to be the one this handle last verified:
    /// otherwise nothing is admitted, `Unavailable` comes back and
    /// `needs_reopen` is true. Open the handle with `open_exclusive`.
    pub(crate) fn admit_verified(&mut self, request: &BoundRequest) -> Result<Admitted, Rejected> {
        self.admit_by(request, Some(BoundAuthority::clone))
    }
}
