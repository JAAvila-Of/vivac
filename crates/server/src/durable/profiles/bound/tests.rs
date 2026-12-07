use std::fs;

use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

use super::super::super::tests::{fd, fixture, root};
use super::*;
use crate::team_authority::signed::v2::bound::{
    ChangeRequestV3, RevocationRequestV2, SignedChangeV3, SignedRevocationV2,
};
use crate::team_authority::signed::v2::registry::RevocationRequest;
use crate::team_authority::signed::v2::{DeviceRequestV2, V2Action};
use crate::team_authority::{CredentialId, DeviceId, OperationId};

const BASE_DIGEST: &str = "369cf877934aba1b54d53ac11cc613d84838a20df616748a2cceea393f509bf8";
const BOUND_BOOTSTRAP: &str = "b26a1b10bb58db6b215de93a1c42a4d7cf2e56a6f742bde37eef327fbcfb2198";
const REGISTERED_BOOTSTRAP: &str =
    "03d237d2b2f9c1c836bbfa334778e115772c8ce09c2f1784ce7d136462a3b61f";

fn identifier(value: u64) -> String {
    format!("{value:026}")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn other_key() -> SigningKey {
    // RFC 8032 section 7.1, TEST 2: this is a published test seed.
    let seed = "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb";
    SigningKey::from_bytes(&std::array::from_fn(|index| {
        u8::from_str_radix(&seed[index * 2..index * 2 + 2], 16).unwrap()
    }))
}

/// The device `3` of the initial principal signs with the first key, and its
/// device `6` with the second.
fn fixture_bound() -> (FixtureRegisteredTrust, SigningKey, SigningKey) {
    let (mut base, key, _) = fixture();
    let other = other_key();
    base.known.push(
        KnownDevice::new(
            base.organization.clone(),
            base.initial_principal.clone(),
            DeviceId::parse(&identifier(6)).unwrap(),
            CredentialId::parse(&identifier(7)).unwrap(),
            other.verifying_key().to_bytes(),
        )
        .unwrap(),
    );
    let policy_admin = base.initial_principal.clone();
    (FixtureRegisteredTrust { base, policy_admin }, key, other)
}

fn change(
    trust: &FixtureRegisteredTrust,
    key: &SigningKey,
    operation: u64,
    revision: u64,
    digest: [u8; 32],
    enabled: bool,
) -> BoundRequest {
    let request = ChangeRequestV3 {
        request: DeviceRequestV2 {
            organization: trust.base.organization.clone(),
            actor: trust.base.initial_principal.clone(),
            device: DeviceId::parse(&identifier(3)).unwrap(),
            credential: CredentialId::parse(&identifier(4)).unwrap(),
            operation: OperationId::parse(&identifier(operation)).unwrap(),
            base_revision: revision,
            action: V2Action::SetOwnAdditionalDevice {
                principal: trust.base.initial_principal.clone(),
                enabled,
            },
        },
        expected_digest: digest,
    };
    BoundRequest::Change(SignedChangeV3 {
        signature: key.sign(&request.canonical_bytes()).to_bytes(),
        request,
    })
}

fn revoke(
    trust: &FixtureRegisteredTrust,
    key: &SigningKey,
    operation: u64,
    revision: u64,
    digest: [u8; 32],
    target: (u64, u64),
) -> BoundRequest {
    let request = RevocationRequestV2 {
        request: RevocationRequest {
            organization: trust.base.organization.clone(),
            actor: trust.base.initial_principal.clone(),
            device: DeviceId::parse(&identifier(3)).unwrap(),
            credential: CredentialId::parse(&identifier(4)).unwrap(),
            operation: OperationId::parse(&identifier(operation)).unwrap(),
            base_revision: revision,
            target_device: DeviceId::parse(&identifier(target.0)).unwrap(),
            target_credential: CredentialId::parse(&identifier(target.1)).unwrap(),
        },
        expected_digest: digest,
    };
    BoundRequest::Revoke(SignedRevocationV2 {
        signature: key.sign(&request.canonical_bytes()).to_bytes(),
        request,
    })
}

fn other_history(revision: u64) -> [u8; 32] {
    Sha256::digest([b"other".as_slice(), &revision.to_be_bytes()].concat()).into()
}

fn stored_entries(store: &AuthorityStoreBound) -> u64 {
    let mut count = store
        .database
        .prepare("SELECT count(*) FROM entries")
        .unwrap();
    assert!(count.row().unwrap());
    count.integer(0).unwrap()
}

#[test]
fn the_bound_bootstrap_digest_follows_the_profile_and_shares_nothing_with_format_4() {
    let (trust, _, _) = fixture_bound();
    let bound = trust.bound_bootstrap_checkpoint().unwrap();
    assert_eq!(
        hex(&trust.base.bootstrap_checkpoint().unwrap().digest),
        BASE_DIGEST
    );
    let mut independent = Sha256::new();
    independent.update(b"vivac.team.authority.registered-fixture.v2\0");
    independent.update(hex_bytes(BASE_DIGEST));
    independent.update(trust.policy_admin.as_str().as_bytes());
    assert_eq!(bound.digest, <[u8; 32]>::from(independent.finalize()));
    assert_eq!(hex(&bound.digest), BOUND_BOOTSTRAP);
    assert_eq!(bound.revision, 0);
    let registered = trust.bootstrap_checkpoint().unwrap();
    assert_eq!(hex(&registered.digest), REGISTERED_BOOTSTRAP);
    assert_ne!(bound.digest, registered.digest);
}

fn hex_bytes(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap())
        .collect()
}

#[test]
fn an_admitted_step_stores_the_digest_it_was_bound_to_and_extends_the_chain() {
    let root = root();
    let (trust, key, _) = fixture_bound();
    let bootstrap = trust.bound_bootstrap_checkpoint().unwrap();
    let mut store = AuthorityStoreBound::create_new(fd(&root), trust.clone()).unwrap();
    assert_eq!(store.checkpoint().unwrap(), bootstrap);
    let first = change(&trust, &key, 5, 0, bootstrap.digest, true);
    let admitted = store.admit_with_checkpoint(&first).unwrap();
    assert_eq!(admitted.outcome.revision, 1);
    // The stored request carries the bootstrap digest, in the bytes that were signed.
    let mut row = store
        .database
        .prepare("SELECT request,signature FROM entries WHERE seq=1")
        .unwrap();
    assert!(row.row().unwrap());
    let stored = row.blob(0, 245).unwrap();
    let signature = row.blob(1, 64).unwrap();
    drop(row);
    assert_eq!(&stored[159..191], &bootstrap.digest);
    // The head is the profile's chain over what is stored, computed here.
    let mut chain = Sha256::new();
    chain.update(bootstrap.digest);
    chain.update(&stored);
    chain.update(&signature);
    let head: [u8; 32] = chain.finalize().into();
    assert_eq!(admitted.checkpoint.digest, head);
    assert_eq!(store.retained_checkpoint(0).unwrap().unwrap(), bootstrap);
    assert_eq!(store.retained_current().unwrap().digest, head);
    // The next step names that head; one that names the bootstrap is a conflict.
    let stale = change(&trust, &key, 6, 0, bootstrap.digest, false);
    assert_eq!(store.admit_with_checkpoint(&stale), Err(Rejected::Conflict));
    let second = change(&trust, &key, 6, 1, head, false);
    assert_eq!(
        store
            .admit_with_checkpoint(&second)
            .unwrap()
            .outcome
            .revision,
        2
    );
    let latest = store.checkpoint().unwrap();
    drop(store);
    // A reader that replays the history, digests included, reaches the same head.
    let mut reopened = AuthorityStoreBound::open_existing(fd(&root), trust, bootstrap).unwrap();
    assert_eq!(reopened.checkpoint().unwrap(), latest);
}

#[test]
fn format_6_and_the_other_formats_refuse_each_other_without_conversion() {
    for version in [2, 3, 4, 6] {
        let root = root();
        let (trust, _, _) = fixture_bound();
        let legacy = FixtureTrustV2 {
            base: trust.base.clone(),
            policy_admin: trust.policy_admin.clone(),
        };
        match version {
            2 => drop(AuthorityStore::create_new(fd(&root), trust.base.clone()).unwrap()),
            3 => drop(AuthorityStoreV2::create_new(fd(&root), legacy.clone()).unwrap()),
            4 => drop(AuthorityStoreRegistered::create_new(fd(&root), trust.clone()).unwrap()),
            6 => drop(AuthorityStoreBound::create_new(fd(&root), trust.clone()).unwrap()),
            _ => unreachable!(),
        }
        let database = root.path().join("authority.sqlite3");
        let before = fs::read(&database).unwrap();
        assert!(matches!(
            AuthorityStoreBound::create_new(fd(&root), trust.clone()),
            Err(StoreError::Refused)
        ));
        if version != 6 {
            assert!(matches!(
                AuthorityStoreBound::open_existing(
                    fd(&root),
                    trust.clone(),
                    trust.bound_bootstrap_checkpoint().unwrap()
                ),
                Err(StoreError::Refused)
            ));
        }
        if version != 2 {
            assert!(matches!(
                AuthorityStore::open_existing(
                    fd(&root),
                    trust.base.clone(),
                    trust.base.bootstrap_checkpoint().unwrap()
                ),
                Err(StoreError::Refused)
            ));
        }
        if version != 3 {
            assert!(matches!(
                AuthorityStoreV2::open_existing(
                    fd(&root),
                    legacy.clone(),
                    legacy.bootstrap_checkpoint().unwrap()
                ),
                Err(StoreError::Refused)
            ));
        }
        if version != 4 {
            assert!(matches!(
                AuthorityStoreRegistered::open_existing(
                    fd(&root),
                    trust.clone(),
                    trust.bootstrap_checkpoint().unwrap()
                ),
                Err(StoreError::Refused)
            ));
        }
        if version == 6 {
            assert!(AuthorityStoreBound::open_existing(
                fd(&root),
                trust.clone(),
                trust.bound_bootstrap_checkpoint().unwrap()
            )
            .is_ok());
        }
        assert_eq!(fs::read(database).unwrap(), before);
    }
}

#[test]
fn the_decoder_dispatches_both_bounds_of_each_range_without_a_second_codec() {
    let (trust, key, _) = fixture_bound();
    let digest = trust.bound_bootstrap_checkpoint().unwrap().digest;
    let signed = revoke(&trust, &key, 5, 0, digest, (6, 7));
    let bytes = BoundProfile::canonical_bytes(&signed);
    let signature = *BoundProfile::signature(&signed);
    assert_eq!(bytes.len(), 258);
    assert_eq!(BoundProfile::parse_signed(&bytes, signature), Ok(signed));
    let change = change(&trust, &key, 5, 0, digest, true);
    let change_bytes = BoundProfile::canonical_bytes(&change);
    assert_eq!(change_bytes.len(), 219);
    assert_eq!(
        BoundProfile::parse_signed(&change_bytes, *BoundProfile::signature(&change)),
        Ok(change)
    );
    // Every length outside the two ranges refuses, and so does any other
    // content inside them.
    for length in (0..=300).filter(|length| !(218..=245).contains(length) && *length != 258) {
        assert_eq!(
            BoundProfile::parse_signed(&vec![0; length], signature),
            Err(StoreError::Refused)
        );
    }
    for length in [218, 219, 245, 258] {
        assert_eq!(
            BoundProfile::parse_signed(&vec![0; length], signature),
            Err(StoreError::Refused)
        );
    }
    // A revocation of format 4 is 226 bytes: inside the change range, and
    // refused there by its domain.
    let registered_bytes = {
        let mut earlier = bytes.clone();
        earlier.drain(174..206);
        earlier.splice(
            ..36,
            b"vivac.team.credential-revocation.v1\0".iter().copied(),
        );
        earlier
    };
    assert_eq!(registered_bytes.len(), 226);
    assert_eq!(
        BoundProfile::parse_signed(&registered_bytes, signature),
        Err(StoreError::Refused)
    );
    assert_eq!(
        BoundProfile::device(
            &trust,
            &BoundProfile::parse_signed(&bytes, signature).unwrap()
        )
        .err(),
        Some(StoreError::Refused)
    );
}

#[test]
fn the_entry_table_admits_exactly_the_two_ranges() {
    let root = root();
    let (trust, _, _) = fixture_bound();
    let store = AuthorityStoreBound::create_new(fd(&root), trust).unwrap();
    for (length, accepted) in [
        (217, false),
        (218, true),
        (245, true),
        (246, false),
        (257, false),
        (258, true),
        (259, false),
    ] {
        let statement =
            format!("INSERT INTO entries VALUES(1,zeroblob(26),zeroblob({length}),zeroblob(64))");
        assert_eq!(
            store.database.execute(&statement).is_ok(),
            accepted,
            "{length}"
        );
        let _ = store.database.execute("DELETE FROM entries");
    }
}

/// One scenario for every fork case, with the verdict each path must give.
fn scenario(
    trust: &FixtureRegisteredTrust,
    key: &SigningKey,
    digests: &[[u8; 32]],
) -> Vec<(&'static str, BoundRequest, Rejected)> {
    let fork = Rejected::Fork;
    let refused = Rejected::Store(StoreError::Refused);
    vec![
        (
            "stale, another digest",
            change(trust, key, 20, 0, other_history(0), true),
            fork,
        ),
        (
            "stale, another digest at the last revision before current",
            change(trust, key, 21, 1, other_history(1), true),
            fork,
        ),
        (
            "stale, the digest of another revision",
            change(trust, key, 22, 0, digests[1], true),
            fork,
        ),
        (
            "stale, the stored digest",
            change(trust, key, 23, 1, digests[1], true),
            Rejected::Conflict,
        ),
        (
            "ahead, any digest",
            change(trust, key, 24, 3, other_history(3), true),
            fork,
        ),
        (
            "ahead, the current digest",
            change(trust, key, 25, 3, digests[2], true),
            fork,
        ),
        (
            "ahead, the largest revision",
            change(trust, key, 26, u64::MAX, digests[2], true),
            fork,
        ),
        (
            "current, another digest",
            change(trust, key, 27, 2, other_history(2), true),
            fork,
        ),
        (
            "current, the previous digest",
            change(trust, key, 28, 2, digests[1], true),
            fork,
        ),
        (
            "revocation, stale, another digest",
            revoke(trust, key, 29, 1, other_history(1), (6, 7)),
            fork,
        ),
        (
            "revocation, ahead",
            revoke(trust, key, 30, 3, digests[2], (6, 7)),
            fork,
        ),
        (
            "revocation, current, another digest",
            revoke(trust, key, 31, 2, other_history(2), (6, 7)),
            fork,
        ),
        (
            "revocation, stale, the stored digest",
            revoke(trust, key, 32, 1, digests[1], (6, 7)),
            Rejected::Conflict,
        ),
        (
            "policy refusal at the right digest",
            revoke(trust, key, 33, 2, digests[2], (60, 70)),
            refused,
        ),
        (
            "an admitted operation under another digest",
            change(trust, key, 5, 0, digests[1], true),
            refused,
        ),
    ]
}

/// A store with two admitted steps, and the digests of its revisions.
fn two_steps(
    trust: &FixtureRegisteredTrust,
    key: &SigningKey,
    root: &super::super::super::tests::TestRoot,
    owner: bool,
) -> (AuthorityStoreBound, Vec<[u8; 32]>) {
    let mut store = AuthorityStoreBound::create_new(fd(root), trust.clone()).unwrap();
    let mut digests = vec![trust.bound_bootstrap_checkpoint().unwrap().digest];
    for (operation, enabled) in [(5, true), (6, false)] {
        let request = change(
            trust,
            key,
            operation,
            digests.len() as u64 - 1,
            *digests.last().unwrap(),
            enabled,
        );
        let admitted = if owner {
            store.admit_verified(&request)
        } else {
            store.admit_with_checkpoint(&request)
        }
        .unwrap();
        digests.push(admitted.checkpoint.digest);
    }
    (store, digests)
}

#[test]
fn every_fork_case_is_refused_and_counted_apart_by_both_paths() {
    let (trust, key, _) = fixture_bound();
    let (reference_root, owner_root) = (root(), root());
    let (mut reference, digests) = two_steps(&trust, &key, &reference_root, false);
    let (mut owner, owner_digests) = two_steps(&trust, &key, &owner_root, true);
    assert_eq!(digests, owner_digests);
    let head = reference.retained_current().unwrap();
    let mut forks = 0;
    for (case, request, expected) in scenario(&trust, &key, &digests) {
        let expected = Err(expected);
        let by_replay = reference.admit_with_checkpoint(&request);
        let by_owner = owner.admit_verified(&request);
        assert_eq!(by_replay, expected, "{case}");
        assert_eq!(by_owner, expected, "{case}");
        forks += u64::from(expected == Err(Rejected::Fork));
        assert_eq!(reference.fork_refusals(), forks, "{case}");
        assert_eq!(owner.fork_refusals(), forks, "{case}");
        // Nothing was written, and nothing the handles hold moved.
        assert_eq!(stored_entries(&reference), 2, "{case}");
        assert_eq!(stored_entries(&owner), 2, "{case}");
        assert_eq!(reference.checkpoint().unwrap(), head, "{case}");
        assert_eq!(owner.retained_current().unwrap(), head, "{case}");
        assert!(!owner.needs_reopen(), "{case}");
    }
    assert!(forks > 0);
    // A request bound to the right digest is still admitted by both paths.
    let next = change(&trust, &key, 40, 2, digests[2], true);
    assert_eq!(reference.admit(&next).unwrap().revision, 3);
    assert_eq!(owner.admit_verified(&next).unwrap().outcome.revision, 3);
}

#[test]
fn an_exact_retry_with_the_digest_still_answers_after_the_history_moved_on() {
    let (trust, key, _) = fixture_bound();
    for owner in [false, true] {
        let root = root();
        let (mut store, digests) = two_steps(&trust, &key, &root, owner);
        let first = change(&trust, &key, 5, 0, digests[0], true);
        let retried = if owner {
            store.admit_verified(&first)
        } else {
            store.admit_with_checkpoint(&first)
        }
        .unwrap();
        assert_eq!(retried.outcome.admission, Admission::Historical);
        assert_eq!(retried.outcome.revision, 1);
        assert_eq!(retried.checkpoint.digest, digests[1]);
        assert_eq!(store.fork_refusals(), 0);
    }
}

fn insert_entry(store: &AuthorityStoreBound, previous: Checkpoint, request: &BoundRequest) {
    let bytes = BoundProfile::canonical_bytes(request);
    let signature = BoundProfile::signature(request);
    let head = advance(previous, &bytes, signature);
    store
        .database
        .execute(&format!(
            "INSERT INTO entries VALUES({},x'{}',x'{}',x'{}')",
            head.revision,
            hex(BoundProfile::operation(request)),
            hex(&bytes),
            hex(signature)
        ))
        .unwrap();
    store
        .database
        .execute(&format!(
            "UPDATE meta SET revision={}, head=x'{}' WHERE singleton=1",
            head.revision,
            hex(&head.digest)
        ))
        .unwrap();
}

type Tamper<'a> = Box<dyn Fn(&[[u8; 32]]) -> BoundRequest + 'a>;

#[test]
fn replay_refuses_a_signed_entry_whose_bound_digest_is_not_the_previous_checkpoint() {
    let (trust, key, _) = fixture_bound();
    let bootstrap = trust.bound_bootstrap_checkpoint().unwrap();
    // Each entry below is signed and in order, so that only the bound
    // digest tells the right history from the changed one.
    let cases: [(&str, Tamper); 5] = [
        (
            "another history's digest",
            Box::new(|_| change(&trust, &key, 6, 1, other_history(1), false)),
        ),
        (
            "the digest of the revision before",
            Box::new(|digests| change(&trust, &key, 6, 1, digests[0], false)),
        ),
        (
            "a revocation bound elsewhere",
            Box::new(|_| revoke(&trust, &key, 6, 1, other_history(1), (6, 7))),
        ),
        (
            "a revision that is not the next one",
            Box::new(|digests| change(&trust, &key, 6, 0, digests[0], false)),
        ),
        (
            "a revision ahead",
            Box::new(|digests| change(&trust, &key, 6, 2, digests[1], false)),
        ),
    ];
    for (case, tampered) in cases {
        let root = root();
        let mut store = AuthorityStoreBound::create_new(fd(&root), trust.clone()).unwrap();
        let first = change(&trust, &key, 5, 0, bootstrap.digest, true);
        let one = store.admit_with_checkpoint(&first).unwrap().checkpoint;
        let digests = [bootstrap.digest, one.digest];
        insert_entry(&store, one, &tampered(&digests));
        assert_eq!(store.checkpoint(), Err(StoreError::Refused), "{case}");
        drop(store);
        let head = {
            let mut head = Checkpoint {
                revision: 0,
                digest: bootstrap.digest,
            };
            head = advance(
                head,
                &BoundProfile::canonical_bytes(&first),
                BoundProfile::signature(&first),
            );
            head
        };
        assert!(
            matches!(
                AuthorityStoreBound::open_existing(fd(&root), trust.clone(), head),
                Err(StoreError::Refused)
            ),
            "{case}"
        );
    }
    // The control: the same insertion, bound to the previous checkpoint, replays.
    let root = root();
    let mut store = AuthorityStoreBound::create_new(fd(&root), trust.clone()).unwrap();
    let first = change(&trust, &key, 5, 0, bootstrap.digest, true);
    let one = store.admit_with_checkpoint(&first).unwrap().checkpoint;
    let matching = change(&trust, &key, 6, 1, one.digest, false);
    insert_entry(&store, one, &matching);
    assert_eq!(store.checkpoint().unwrap().revision, 2);
    assert_eq!(stored_entries(&store), 2);
}

#[test]
fn the_owner_path_never_takes_a_digest_from_the_metadata_row() {
    let (trust, key, _) = fixture_bound();
    let root = root();
    let (mut store, digests) = two_steps(&trust, &key, &root, true);
    // A second connection rewrites the head while the owner's handle is idle.
    let forged = other_history(2);
    let behind_root = fd(&root);
    let behind = Connection::open(&behind_root).unwrap();
    behind
        .execute(&format!(
            "UPDATE meta SET head=x'{}' WHERE singleton=1",
            hex(&forged)
        ))
        .unwrap();
    // A request bound to the forged head is not admitted, and neither is one
    // bound to the head the owner verified: the handle stops and asks to reopen.
    for digest in [forged, digests[2]] {
        let request = change(&trust, &key, 40, 2, digest, true);
        let result = store.admit_verified(&request);
        assert!(
            matches!(
                result,
                Err(Rejected::Store(
                    StoreError::Unavailable | StoreError::CommitUnknown
                ))
            ),
            "{result:?}"
        );
    }
    assert!(store.needs_reopen());
    assert_eq!(store.fork_refusals(), 0);
    drop(behind);
    assert_eq!(stored_entries(&store), 2);
}
