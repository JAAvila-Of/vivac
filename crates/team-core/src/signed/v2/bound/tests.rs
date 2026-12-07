use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

use super::*;
use crate::signed::v2::registry::SignedRevocation;
use crate::signed::v2::{SignedRequestV2, V2Action};
use crate::signed::DeviceRequest;
use crate::{Action, OrganizationCapability};

fn hex<const N: usize>(text: &str) -> [u8; N] {
    let text: String = text.split_whitespace().collect();
    assert_eq!(text.len(), N * 2);
    let mut result = [0; N];
    for (index, byte) in result.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap();
    }
    result
}

const ORGANIZATION: &str = "01jx00000000000000000000rg";
const PRINCIPAL: &str = "01jx000000000000000000prnc";
const DEVICE: &str = "01jx0000000000000000000dev";
const CREDENTIAL: &str = "01jx000000000000000000cred";
const OPERATION: &str = "01jx0000000000000000000p01";
const TARGET_DEVICE: &str = "01jx00000000000000000dev02";
const TARGET_CREDENTIAL: &str = "01jx0000000000000000cred02";
const VECTOR_DIGEST: &str = "a2ea73315640ad62f8ea937e7b369340f51aa7f27bddc36e0a7251cb743fe238";
const DEVICE_KEY: &str = "03a107bff3ce10be1d70dd18e74bc09967e4d6309ba50d5f1ddc8664125531b8";

const CHANGE: &str = "76697661632e7465616d2e6368616e67652e76330030316a7830303030303030
    30303030303030303030303030726730316a7830303030303030303030303030
    303030303070726e6330316a7830303030303030303030303030303030303030
    64657630316a783030303030303030303030303030303030306372656430316a
    78303030303030303030303030303030303030307030310000000000000029a2
    ea73315640ad62f8ea937e7b369340f51aa7f27bddc36e0a7251cb743fe23806
    30316a7830303030303030303030303030303030303070726e6301";
const CHANGE_SIGNATURE: &str = "b8034f776ddc575eeb2ea31240af983b244eeea3149c575c47e096fed0fcb24b
    25ca75c1ea4b63880bd2ab9ee5e80b20030c91ab724e10dea54e99ae71867704";
const REVOCATION: &str = "76697661632e7465616d2e63726564656e7469616c2d7265766f636174696f6e
    2e76320030316a78303030303030303030303030303030303030303072673031
    6a7830303030303030303030303030303030303070726e6330316a7830303030
    30303030303030303030303030303064657630316a7830303030303030303030
    30303030303030306372656430316a7830303030303030303030303030303030
    3030307030310000000000000029a2ea73315640ad62f8ea937e7b369340f51a
    a7f27bddc36e0a7251cb743fe23830316a783030303030303030303030303030
    303030646576303230316a783030303030303030303030303030303063726564
    3032";
const REVOCATION_SIGNATURE: &str =
    "6912a177eda68342ac16dffeeb104f44e7ead09aed238fc2b8da9f0f9a0debec
    e834bfca437ace83df5c2bc2d72275a67e2afeadbff536d67af04d6ac3c8f302";

fn device_signing_key() -> SigningKey {
    SigningKey::from_bytes(&std::array::from_fn(|index| index as u8))
}

fn vector_change() -> ChangeRequestV3 {
    ChangeRequestV3 {
        request: DeviceRequestV2 {
            organization: OrganizationId::parse(ORGANIZATION).unwrap(),
            actor: PrincipalId::parse(PRINCIPAL).unwrap(),
            device: DeviceId::parse(DEVICE).unwrap(),
            credential: CredentialId::parse(CREDENTIAL).unwrap(),
            operation: OperationId::parse(OPERATION).unwrap(),
            base_revision: 41,
            action: V2Action::SetOwnAdditionalDevice {
                principal: PrincipalId::parse(PRINCIPAL).unwrap(),
                enabled: true,
            },
        },
        expected_digest: hex(VECTOR_DIGEST),
    }
}

fn vector_revocation() -> RevocationRequestV2 {
    RevocationRequestV2 {
        request: RevocationRequest {
            organization: OrganizationId::parse(ORGANIZATION).unwrap(),
            actor: PrincipalId::parse(PRINCIPAL).unwrap(),
            device: DeviceId::parse(DEVICE).unwrap(),
            credential: CredentialId::parse(CREDENTIAL).unwrap(),
            operation: OperationId::parse(OPERATION).unwrap(),
            base_revision: 41,
            target_device: DeviceId::parse(TARGET_DEVICE).unwrap(),
            target_credential: CredentialId::parse(TARGET_CREDENTIAL).unwrap(),
        },
        expected_digest: hex(VECTOR_DIGEST),
    }
}

fn vector_device() -> KnownDevice {
    KnownDevice::new(
        OrganizationId::parse(ORGANIZATION).unwrap(),
        PrincipalId::parse(PRINCIPAL).unwrap(),
        DeviceId::parse(DEVICE).unwrap(),
        CredentialId::parse(CREDENTIAL).unwrap(),
        hex(DEVICE_KEY),
    )
    .unwrap()
}

#[test]
fn the_change_request_matches_the_profile_vector_byte_for_byte() {
    let expected: [u8; 219] = hex(CHANGE);
    let request = vector_change();
    assert_eq!(request.canonical_bytes(), expected);
    assert_eq!(ChangeRequestV3::parse_canonical(&expected), Ok(request));
    let request = vector_change();
    let signature = device_signing_key().sign(&expected).to_bytes();
    assert_eq!(signature, hex::<64>(CHANGE_SIGNATURE));
    let signed = SignedChangeV3 { request, signature };
    assert_eq!(signed.verify(&vector_device()), Ok(()));
}

#[test]
fn the_revocation_request_matches_the_profile_vector_byte_for_byte() {
    let expected: [u8; 258] = hex(REVOCATION);
    let request = vector_revocation();
    assert_eq!(request.canonical_bytes(), expected);
    assert_eq!(RevocationRequestV2::parse_canonical(&expected), Ok(request));
    let signature = device_signing_key().sign(&expected).to_bytes();
    assert_eq!(signature, hex::<64>(REVOCATION_SIGNATURE));
}

#[test]
fn a_signature_over_the_other_version_or_digest_does_not_verify() {
    let device = vector_device();
    let request = vector_change();
    let earlier = request.request.canonical_bytes();
    let signed = SignedChangeV3 {
        signature: device_signing_key().sign(&earlier).to_bytes(),
        request: request.clone(),
    };
    assert_eq!(signed.verify(&device), Err(Refused));
    let mut moved = request;
    moved.expected_digest[0] ^= 1;
    let signed = SignedChangeV3 {
        signature: hex(CHANGE_SIGNATURE),
        request: moved,
    };
    assert_eq!(signed.verify(&device), Err(Refused));
}

fn every_action() -> Vec<(u8, V2Action, usize)> {
    let principal = || PrincipalId::parse(PRINCIPAL).unwrap();
    vec![
        (
            1,
            V2Action::Classic(Action::AddPrincipal {
                principal: principal(),
            }),
            218,
        ),
        (
            2,
            V2Action::Classic(Action::SetOrganizationCapabilities {
                principal: principal(),
                capabilities: [
                    OrganizationCapability::ManageMembers,
                    OrganizationCapability::ManageOrganizationCapabilities,
                ]
                .into_iter()
                .collect(),
            }),
            219,
        ),
        (
            3,
            V2Action::Classic(Action::CreateProject {
                project: crate::ProjectId::parse("01jx0000000000000000000prj").unwrap(),
            }),
            218,
        ),
        (
            4,
            V2Action::Classic(Action::SetProjectPermissions {
                principal: principal(),
                project: crate::ProjectId::parse("01jx0000000000000000000prj").unwrap(),
                permissions: [crate::ProjectPermission::ReadContent]
                    .into_iter()
                    .collect(),
            }),
            245,
        ),
        (
            5,
            V2Action::Classic(Action::RevokePrincipal {
                principal: principal(),
            }),
            218,
        ),
        (
            6,
            V2Action::SetOwnAdditionalDevice {
                principal: principal(),
                enabled: false,
            },
            219,
        ),
        (
            7,
            V2Action::SetEnrollmentPolicyAdministrator {
                principal: principal(),
                enabled: true,
            },
            219,
        ),
    ]
}

#[test]
fn every_tag_round_trips_at_the_length_the_profile_gives() {
    for (tag, action, length) in every_action() {
        let mut request = vector_change();
        request.request.action = action;
        let bytes = request.canonical_bytes();
        assert_eq!(bytes.len(), length, "tag {tag}");
        assert_eq!(bytes[CHANGE_DIGEST_AT + DIGEST_BYTES], tag);
        assert_eq!(
            &bytes[CHANGE_DIGEST_AT..][..DIGEST_BYTES],
            &request.expected_digest
        );
        assert_eq!(ChangeRequestV3::parse_canonical(&bytes), Ok(request));
        assert!((218..=MAX_CHANGE_BYTES).contains(&bytes.len()));
    }
}

#[test]
fn the_change_decoder_refuses_every_truncation_and_trailing_byte() {
    for (_, action, _) in every_action() {
        let mut request = vector_change();
        request.request.action = action;
        let bytes = request.canonical_bytes();
        for length in 0..bytes.len() {
            assert_eq!(
                ChangeRequestV3::parse_canonical(&bytes[..length]),
                Err(Refused),
                "length {length}"
            );
        }
        let mut longer = bytes;
        longer.push(0);
        assert_eq!(ChangeRequestV3::parse_canonical(&longer), Err(Refused));
    }
}

#[test]
fn the_change_decoder_refuses_what_version_two_refuses() {
    let tag_at = CHANGE_DIGEST_AT + DIGEST_BYTES;
    let mut bytes = vector_change().canonical_bytes();
    for tag in [0, 8, 9, 255] {
        bytes[tag_at] = tag;
        assert_eq!(ChangeRequestV3::parse_canonical(&bytes), Err(Refused));
    }
    // The switch value is one byte and only zero or one.
    let mut bytes = vector_change().canonical_bytes();
    *bytes.last_mut().unwrap() = 2;
    assert_eq!(ChangeRequestV3::parse_canonical(&bytes), Err(Refused));
    // Tag 6 and 7 carry one payload shape; a classic payload does not fit them.
    let mut bytes = vector_change().canonical_bytes();
    bytes.pop();
    assert_eq!(ChangeRequestV3::parse_canonical(&bytes), Err(Refused));
    // Masks refuse bits outside the defined ones.
    for (tag, bad) in [(2_u8, 0x10_u8), (4, 0x20)] {
        let (_, action, _) = every_action()
            .into_iter()
            .find(|(candidate, _, _)| *candidate == tag)
            .unwrap();
        let mut request = vector_change();
        request.request.action = action;
        let mut bytes = request.canonical_bytes();
        *bytes.last_mut().unwrap() |= bad;
        assert_eq!(ChangeRequestV3::parse_canonical(&bytes), Err(Refused));
    }
}

#[test]
fn the_change_decoder_refuses_noncanonical_identifiers_and_other_domains() {
    let bytes = vector_change().canonical_bytes();
    for index in CHANGE_DOMAIN.len()..CHANGE_DOMAIN.len() + 5 * 26 {
        let mut changed = bytes.clone();
        changed[index] = b'U';
        assert_eq!(
            ChangeRequestV3::parse_canonical(&changed),
            Err(Refused),
            "byte {index}"
        );
    }
    for index in 0..CHANGE_DOMAIN.len() {
        let mut changed = bytes.clone();
        changed[index] ^= 0x20;
        assert_eq!(ChangeRequestV3::parse_canonical(&changed), Err(Refused));
    }
    // Neither older version reads the new one, and the new one refuses them.
    let earlier = vector_change().request.canonical_bytes();
    assert_eq!(ChangeRequestV3::parse_canonical(&earlier), Err(Refused));
    assert_eq!(DeviceRequestV2::parse_canonical(&bytes), Err(Refused));
    assert_eq!(DeviceRequest::parse_canonical(&bytes), Err(Refused));
    let mut classic = bytes.clone();
    classic.splice(CHANGE_DIGEST_AT..CHANGE_DIGEST_AT + DIGEST_BYTES, []);
    classic.splice(..CHANGE_DOMAIN.len(), crate::signed::DOMAIN.iter().copied());
    assert_eq!(ChangeRequestV3::parse_canonical(&classic), Err(Refused));
}

#[test]
fn the_revocation_decoder_refuses_every_length_but_one_and_the_older_domain() {
    let bytes = vector_revocation().canonical_bytes();
    for length in 0..bytes.len() {
        assert_eq!(
            RevocationRequestV2::parse_canonical(&bytes[..length]),
            Err(Refused),
            "length {length}"
        );
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert_eq!(RevocationRequestV2::parse_canonical(&longer), Err(Refused));
    for index in REVOCATION_DOMAIN.len()..REVOCATION_DOMAIN.len() + 5 * 26 {
        let mut changed = bytes.clone();
        changed[index] = b'U';
        assert_eq!(RevocationRequestV2::parse_canonical(&changed), Err(Refused));
    }
    let tail = REVOCATION_DIGEST_AT + DIGEST_BYTES;
    for index in tail..bytes.len() {
        let mut changed = bytes.clone();
        changed[index] = b'U';
        assert_eq!(RevocationRequestV2::parse_canonical(&changed), Err(Refused));
    }
    for index in 0..REVOCATION_DOMAIN.len() {
        let mut changed = bytes.clone();
        changed[index] ^= 0x20;
        assert_eq!(RevocationRequestV2::parse_canonical(&changed), Err(Refused));
    }
    let earlier = vector_revocation().request.canonical_bytes();
    assert_eq!(earlier.len(), REVOCATION_BYTES);
    assert_eq!(RevocationRequestV2::parse_canonical(&earlier), Err(Refused));
    assert_eq!(RevocationRequest::parse_canonical(&bytes), Err(Refused));
    let mut renamed = bytes;
    renamed.splice(..REVOCATION_DOMAIN.len(), registry::DOMAIN.iter().copied());
    assert_eq!(RevocationRequestV2::parse_canonical(&renamed), Err(Refused));
}

// Admission.

fn organization() -> OrganizationId {
    OrganizationId::parse("00000000000000000000000001").unwrap()
}

fn principal(value: u64) -> PrincipalId {
    PrincipalId::parse(&format!("{value:026}")).unwrap()
}

fn device(value: u64) -> DeviceId {
    DeviceId::parse(&format!("{value:026}")).unwrap()
}

fn credential(value: u64) -> CredentialId {
    CredentialId::parse(&format!("{value:026}")).unwrap()
}

fn operation(value: u64) -> OperationId {
    OperationId::parse(&format!("{value:026}")).unwrap()
}

/// Principal 2 has device 3 and device 6, principal 8 has device 9.
fn keys() -> [SigningKey; 3] {
    [1_u8, 2, 3].map(|seed| SigningKey::from_bytes(&[seed; 32]))
}

fn known(owner: u64, device_id: u64, credential_id: u64, key: &SigningKey) -> KnownDevice {
    KnownDevice::new(
        organization(),
        principal(owner),
        device(device_id),
        credential(credential_id),
        key.verifying_key().to_bytes(),
    )
    .unwrap()
}

fn bindings() -> Vec<KnownDevice> {
    let [first, second, third] = keys();
    vec![
        known(2, 3, 4, &first),
        known(2, 6, 7, &second),
        known(8, 9, 10, &third),
    ]
}

/// The digest the model gives a revision of its single, honest history.
fn digest_of(revision: u64) -> [u8; 32] {
    Sha256::digest(revision.to_be_bytes()).into()
}

/// A history from the point of view of the store: version two and version
/// three side by side, with the digests the caller would have verified.
struct Model {
    earlier: RegisteredAuthority,
    bound: BoundAuthority,
    digests: Vec<[u8; 32]>,
}

impl Model {
    fn new() -> Self {
        Self {
            earlier: RegisteredAuthority::bootstrap_fixture(
                organization(),
                principal(2),
                principal(2),
                bindings(),
            )
            .unwrap(),
            bound: BoundAuthority::bootstrap_fixture(
                organization(),
                principal(2),
                principal(2),
                bindings(),
            )
            .unwrap(),
            digests: vec![digest_of(0)],
        }
    }

    fn revision(&self) -> u64 {
        self.digests.len() as u64 - 1
    }

    fn record(&mut self, outcome: &std::result::Result<Outcome, Rejection>) {
        if let Ok(outcome) = outcome {
            if outcome.admission == Admission::NewlyAdmitted {
                assert_eq!(outcome.revision, self.digests.len() as u64);
                self.digests.push(digest_of(outcome.revision));
            }
        }
    }
}

#[derive(Clone)]
struct Change {
    actor: u64,
    device: u64,
    credential: u64,
    signer: usize,
    operation: u64,
    revision: u64,
    action: V2Action,
}

impl Change {
    fn by_administrator(operation: u64, revision: u64, action: V2Action) -> Self {
        Self {
            actor: 2,
            device: 3,
            credential: 4,
            signer: 0,
            operation,
            revision,
            action,
        }
    }

    fn request(&self) -> DeviceRequestV2 {
        DeviceRequestV2 {
            organization: organization(),
            actor: principal(self.actor),
            device: device(self.device),
            credential: credential(self.credential),
            operation: operation(self.operation),
            base_revision: self.revision,
            action: self.action.clone(),
        }
    }

    fn signed_earlier(&self) -> SignedRequestV2 {
        let request = self.request();
        SignedRequestV2 {
            signature: keys()[self.signer]
                .sign(&request.canonical_bytes())
                .to_bytes(),
            request,
        }
    }

    fn signed_bound(&self, digest: [u8; 32]) -> SignedChangeV3 {
        let request = ChangeRequestV3 {
            request: self.request(),
            expected_digest: digest,
        };
        SignedChangeV3 {
            signature: keys()[self.signer]
                .sign(&request.canonical_bytes())
                .to_bytes(),
            request,
        }
    }
}

fn add(who: u64) -> V2Action {
    V2Action::Classic(Action::AddPrincipal {
        principal: principal(who),
    })
}

fn own_device(enabled: bool) -> V2Action {
    V2Action::SetOwnAdditionalDevice {
        principal: principal(2),
        enabled,
    }
}

#[derive(Clone)]
struct Revoke {
    device: u64,
    credential: u64,
    signer: usize,
    operation: u64,
    revision: u64,
    target: (u64, u64),
}

impl Revoke {
    fn own(operation: u64, revision: u64, target: (u64, u64)) -> Self {
        Self {
            device: 3,
            credential: 4,
            signer: 0,
            operation,
            revision,
            target,
        }
    }

    fn request(&self) -> RevocationRequest {
        RevocationRequest {
            organization: organization(),
            actor: principal(2),
            device: device(self.device),
            credential: credential(self.credential),
            operation: operation(self.operation),
            base_revision: self.revision,
            target_device: device(self.target.0),
            target_credential: credential(self.target.1),
        }
    }

    fn signed_earlier(&self) -> SignedRevocation {
        let request = self.request();
        SignedRevocation {
            signature: keys()[self.signer]
                .sign(&request.canonical_bytes())
                .to_bytes(),
            request,
        }
    }

    fn signed_bound(&self, digest: [u8; 32]) -> SignedRevocationV2 {
        let request = RevocationRequestV2 {
            request: self.request(),
            expected_digest: digest,
        };
        SignedRevocationV2 {
            signature: keys()[self.signer]
                .sign(&request.canonical_bytes())
                .to_bytes(),
            request,
        }
    }
}

enum Step {
    Change(Change),
    Revoke(Revoke),
}

/// Runs one step on both versions, the bound request carrying the digest
/// the honest history has at the revision the request names.
fn both(model: &mut Model, step: &Step) -> std::result::Result<Outcome, Rejection> {
    let (earlier, bound) = match step {
        Step::Change(change) => {
            let digest = model.digests[change.revision as usize];
            (
                model
                    .earlier
                    .apply_signed_classified(&change.signed_earlier()),
                model
                    .bound
                    .apply_change(&change.signed_bound(digest), &model.digests),
            )
        }
        Step::Revoke(revoke) => {
            let digest = model.digests[revoke.revision as usize];
            (
                model
                    .earlier
                    .apply_revocation_classified(&revoke.signed_earlier()),
                model
                    .bound
                    .apply_revocation(&revoke.signed_bound(digest), &model.digests),
            )
        }
    };
    assert_eq!(earlier, bound);
    model.record(&bound);
    bound
}

fn admitted(revision: u64) -> std::result::Result<Outcome, Rejection> {
    Ok(Outcome {
        admission: Admission::NewlyAdmitted,
        revision,
    })
}

fn historical(revision: u64) -> std::result::Result<Outcome, Rejection> {
    Ok(Outcome {
        admission: Admission::Historical,
        revision,
    })
}

#[test]
fn everything_that_is_not_a_fork_is_decided_as_version_two_decides_it() {
    let mut model = Model::new();
    let change = |operation, revision, action| {
        Step::Change(Change::by_administrator(operation, revision, action))
    };
    let first = Change::by_administrator(10, 0, add(8));
    assert_eq!(both(&mut model, &Step::Change(first.clone())), admitted(1));
    // An exact retry, then the same operation with other bytes.
    assert_eq!(both(&mut model, &Step::Change(first)), historical(1));
    assert_eq!(
        both(&mut model, &change(10, 1, add(9))),
        Err(Rejection::Other)
    );
    // Stale, with the digest the history holds for that revision.
    assert_eq!(
        both(&mut model, &change(11, 0, add(9))),
        Err(Rejection::Stale)
    );
    assert_eq!(both(&mut model, &change(12, 1, add(9))), admitted(2));
    // Policy refusals: not the policy owner, unknown principal, repeat.
    let mut by_other = Change::by_administrator(13, 2, own_device(true));
    by_other.actor = 8;
    by_other.device = 9;
    by_other.credential = 10;
    by_other.signer = 2;
    assert_eq!(
        both(&mut model, &Step::Change(by_other)),
        Err(Rejection::Other)
    );
    assert_eq!(
        both(&mut model, &change(14, 2, add(9))),
        Err(Rejection::Other)
    );
    // Signer checks: another key, an unknown device, an unknown credential.
    let mut forged = Change::by_administrator(15, 2, add(5));
    forged.signer = 1;
    assert_eq!(
        both(&mut model, &Step::Change(forged)),
        Err(Rejection::Other)
    );
    let mut unknown = Change::by_administrator(16, 2, add(5));
    unknown.device = 77;
    assert_eq!(
        both(&mut model, &Step::Change(unknown)),
        Err(Rejection::Other)
    );
    // A policy change that is allowed.
    assert_eq!(
        both(&mut model, &change(17, 2, own_device(true))),
        admitted(3)
    );
    // Revocation requests: stale, unknown target, then a real one.
    let revoke =
        |operation, revision, target| Step::Revoke(Revoke::own(operation, revision, target));
    assert_eq!(
        both(&mut model, &revoke(20, 1, (6, 7))),
        Err(Rejection::Stale)
    );
    assert_eq!(
        both(&mut model, &revoke(21, 3, (60, 70))),
        Err(Rejection::Other)
    );
    assert_eq!(both(&mut model, &revoke(22, 3, (6, 7))), admitted(4));
    assert_eq!(both(&mut model, &revoke(22, 3, (6, 7))), historical(4));
    assert_eq!(
        both(&mut model, &revoke(22, 3, (3, 4))),
        Err(Rejection::Other)
    );
    // Operations are shared between the two kinds.
    assert_eq!(
        both(&mut model, &revoke(17, 4, (3, 4))),
        Err(Rejection::Other)
    );
    assert_eq!(
        both(&mut model, &change(22, 4, add(5))),
        Err(Rejection::Other)
    );
    // A credential whose revocation was admitted no longer signs, for either kind.
    let mut revoked = Revoke::own(23, 4, (3, 4));
    revoked.device = 6;
    revoked.credential = 7;
    revoked.signer = 1;
    assert_eq!(
        both(&mut model, &Step::Revoke(revoked)),
        Err(Rejection::Other)
    );
    let mut revoked = Change::by_administrator(24, 4, add(5));
    revoked.device = 6;
    revoked.credential = 7;
    revoked.signer = 1;
    assert_eq!(
        both(&mut model, &Step::Change(revoked)),
        Err(Rejection::Other)
    );
    // A principal whose revocation was admitted can sign nothing.
    assert_eq!(
        both(
            &mut model,
            &change(
                25,
                4,
                V2Action::Classic(Action::RevokePrincipal {
                    principal: principal(8)
                })
            )
        ),
        admitted(5)
    );
    let mut gone = Change::by_administrator(26, 5, own_device(true));
    gone.actor = 8;
    gone.device = 9;
    gone.credential = 10;
    gone.signer = 2;
    assert_eq!(both(&mut model, &Step::Change(gone)), Err(Rejection::Other));
    assert_eq!(model.revision(), 5);
}

#[test]
fn the_operation_limit_comes_before_the_revision_check_as_before() {
    let mut model = Model::new();
    for index in 0..MAX_OPERATIONS as u64 {
        let step = Step::Change(Change::by_administrator(
            100 + index,
            index,
            own_device(index % 2 == 0),
        ));
        assert_eq!(both(&mut model, &step), admitted(index + 1));
    }
    let new = |operation, revision| {
        Step::Change(Change::by_administrator(
            operation,
            revision,
            own_device(true),
        ))
    };
    let at = MAX_OPERATIONS as u64;
    assert_eq!(both(&mut model, &new(5000, at)), Err(Rejection::Other));
    assert_eq!(both(&mut model, &new(5001, 3)), Err(Rejection::Other));
    assert_eq!(
        both(&mut model, &Step::Revoke(Revoke::own(5002, at, (6, 7)))),
        Err(Rejection::Other)
    );
    assert_eq!(both(&mut model, &new(100, 0)), historical(1));
    // A fork at the limit is still the limit: no new operation fits.
    let fork = Change::by_administrator(5003, at, own_device(true)).signed_bound([9; 32]);
    assert_eq!(
        model.bound.apply_change(&fork, &model.digests),
        Err(Rejection::Other)
    );
}

fn snapshot(bound: &BoundAuthority) -> String {
    format!("{bound:?}")
}

/// An honest history of two admitted steps, and the digest each one has.
fn two_steps() -> Model {
    let mut model = Model::new();
    let first = Step::Change(Change::by_administrator(10, 0, add(8)));
    assert_eq!(both(&mut model, &first), admitted(1));
    let second = Step::Change(Change::by_administrator(11, 1, add(9)));
    assert_eq!(both(&mut model, &second), admitted(2));
    model
}

fn other_history(revision: u64) -> [u8; 32] {
    Sha256::digest([b"other".as_slice(), &revision.to_be_bytes()].concat()).into()
}

#[test]
fn a_stale_revision_with_another_digest_is_a_fork_and_with_the_stored_one_a_conflict() {
    let mut model = two_steps();
    let before = snapshot(&model.bound);
    let request = Change::by_administrator(12, 1, add(5));
    for revision in [0, 1] {
        let mut request = request.clone();
        request.revision = revision;
        let forked = request.signed_bound(other_history(revision));
        assert_eq!(
            model.bound.apply_change(&forked, &model.digests),
            Err(Rejection::Fork)
        );
        // Another revision's digest is not this revision's digest.
        let crossed = request.signed_bound(digest_of(revision + 1));
        assert_eq!(
            model.bound.apply_change(&crossed, &model.digests),
            Err(Rejection::Fork)
        );
        let stale = request.signed_bound(digest_of(revision));
        assert_eq!(
            model.bound.apply_change(&stale, &model.digests),
            Err(Rejection::Stale)
        );
    }
    assert_eq!(snapshot(&model.bound), before);
}

#[test]
fn a_revision_beyond_the_store_is_a_fork_whatever_its_digest() {
    let mut model = two_steps();
    let before = snapshot(&model.bound);
    for revision in [3, 4, 1024, u64::MAX] {
        let request = Change::by_administrator(12, revision, add(5));
        for digest in [other_history(revision), digest_of(2), [0; 32]] {
            assert_eq!(
                model
                    .bound
                    .apply_change(&request.signed_bound(digest), &model.digests),
                Err(Rejection::Fork)
            );
        }
    }
    assert_eq!(snapshot(&model.bound), before);
}

#[test]
fn the_current_revision_with_another_digest_is_a_fork_and_with_its_own_is_admitted() {
    let mut model = two_steps();
    let before = snapshot(&model.bound);
    let request = Change::by_administrator(12, 2, add(5));
    for digest in [other_history(2), digest_of(1), digest_of(3)] {
        assert_eq!(
            model
                .bound
                .apply_change(&request.signed_bound(digest), &model.digests),
            Err(Rejection::Fork)
        );
    }
    assert_eq!(snapshot(&model.bound), before);
    assert_eq!(
        model
            .bound
            .apply_change(&request.signed_bound(digest_of(2)), &model.digests),
        admitted(3)
    );
}

#[test]
fn a_revocation_forks_in_the_same_three_cases() {
    let mut model = two_steps();
    let before = snapshot(&model.bound);
    let digests = model.digests.clone();
    let mut try_at = |revision, digest| {
        model.bound.apply_revocation(
            &Revoke::own(30, revision, (6, 7)).signed_bound(digest),
            &digests,
        )
    };
    assert_eq!(try_at(0, other_history(0)), Err(Rejection::Fork));
    assert_eq!(try_at(1, other_history(1)), Err(Rejection::Fork));
    assert_eq!(try_at(3, digest_of(3)), Err(Rejection::Fork));
    assert_eq!(try_at(u64::MAX, digest_of(2)), Err(Rejection::Fork));
    assert_eq!(try_at(2, other_history(2)), Err(Rejection::Fork));
    assert_eq!(try_at(0, digest_of(0)), Err(Rejection::Stale));
    assert_eq!(snapshot(&model.bound), before);
    assert_eq!(
        model.bound.apply_revocation(
            &Revoke::own(30, 2, (6, 7)).signed_bound(digest_of(2)),
            &digests
        ),
        admitted(3)
    );
}

#[test]
fn the_signer_checks_come_before_any_fork_check() {
    let mut model = two_steps();
    let mut forged = Change::by_administrator(12, 7, add(5));
    forged.signer = 1;
    assert_eq!(
        model
            .bound
            .apply_change(&forged.signed_bound(other_history(7)), &model.digests),
        Err(Rejection::Other)
    );
    let mut unknown = Revoke::own(12, 7, (6, 7));
    unknown.device = 77;
    assert_eq!(
        model
            .bound
            .apply_revocation(&unknown.signed_bound(other_history(7)), &model.digests),
        Err(Rejection::Other)
    );
    // A credential whose revocation was admitted is a signer failure even at the right digest.
    let revoke = Revoke::own(13, 2, (6, 7));
    assert_eq!(
        model
            .bound
            .apply_revocation(&revoke.signed_bound(digest_of(2)), &model.digests),
        admitted(3)
    );
    model.digests.push(digest_of(3));
    let mut revoked = Change::by_administrator(14, 9, add(5));
    revoked.device = 6;
    revoked.credential = 7;
    revoked.signer = 1;
    assert_eq!(
        model
            .bound
            .apply_change(&revoked.signed_bound(other_history(9)), &model.digests),
        Err(Rejection::Other)
    );
}

#[test]
fn an_exact_retry_includes_the_digest_and_comes_before_the_fork_check() {
    let mut model = two_steps();
    let request = Change::by_administrator(10, 0, add(8));
    // The same bytes, long after the history moved on.
    assert_eq!(
        model
            .bound
            .apply_change(&request.signed_bound(digest_of(0)), &model.digests),
        historical(1)
    );
    // The same operation under another digest is other bytes, not a fork.
    assert_eq!(
        model
            .bound
            .apply_change(&request.signed_bound(other_history(0)), &model.digests),
        Err(Rejection::Other)
    );
    assert_eq!(
        model
            .bound
            .apply_change(&request.signed_bound(digest_of(1)), &model.digests),
        Err(Rejection::Other)
    );
    // The same for a revocation.
    let revoke = Revoke::own(40, 2, (6, 7));
    assert_eq!(
        model
            .bound
            .apply_revocation(&revoke.signed_bound(digest_of(2)), &model.digests),
        admitted(3)
    );
    model.digests.push(digest_of(3));
    assert_eq!(
        model
            .bound
            .apply_revocation(&revoke.signed_bound(digest_of(2)), &model.digests),
        historical(3)
    );
    assert_eq!(
        model
            .bound
            .apply_revocation(&revoke.signed_bound(other_history(2)), &model.digests),
        Err(Rejection::Other)
    );
    // The other kind under the same operation, wrong digest or not.
    let as_change = Change::by_administrator(40, 3, add(5));
    for digest in [digest_of(3), other_history(3)] {
        assert_eq!(
            model
                .bound
                .apply_change(&as_change.signed_bound(digest), &model.digests),
            Err(Rejection::Other)
        );
    }
}

#[test]
fn a_fork_leaves_no_trace_and_the_same_operation_can_follow_with_the_right_digest() {
    let mut model = two_steps();
    let request = Change::by_administrator(12, 2, add(5));
    assert_eq!(
        model
            .bound
            .apply_change(&request.signed_bound(other_history(2)), &model.digests),
        Err(Rejection::Fork)
    );
    assert_eq!(
        model
            .bound
            .apply_change(&request.signed_bound(digest_of(2)), &model.digests),
        admitted(3)
    );
}

#[test]
fn digests_that_do_not_cover_the_history_refuse_without_a_decision() {
    let mut model = two_steps();
    let before = snapshot(&model.bound);
    let request = Change::by_administrator(12, 2, add(5)).signed_bound(digest_of(2));
    for digests in [&model.digests[..2], &[][..]] {
        assert_eq!(
            model.bound.apply_change(&request, digests),
            Err(Rejection::Other)
        );
    }
    let mut longer = model.digests.clone();
    longer.push(digest_of(3));
    assert_eq!(
        model.bound.apply_change(&request, &longer),
        Err(Rejection::Other)
    );
    assert_eq!(snapshot(&model.bound), before);
}

#[test]
fn queries_read_through_to_the_authority() {
    let model = two_steps();
    assert_eq!(model.bound.revision(), 2);
    assert!(model
        .bound
        .known_device(&organization(), &principal(2), &device(3), &credential(4))
        .is_ok());
    assert!(model
        .bound
        .registered()
        .can_manage_enrollment_policy(&organization(), &principal(2)));
    assert!(!model.bound.allows(
        &organization(),
        &principal(2),
        &crate::ProjectId::parse("00000000000000000000000009").unwrap(),
        crate::ProjectPermission::ReadContent
    ));
}
