use ed25519_dalek::{Signer, SigningKey};

use super::*;
use crate::transport::{Pin, SessionTranscript};

const ORGANIZATION: &str = "01jx00000000000000000000rg";
const PRINCIPAL: &str = "01jx000000000000000000prnc";
const DEVICE: &str = "01jx0000000000000000000dev";
const CREDENTIAL: &str = "01jx000000000000000000cred";
const OPERATION: &str = "01jx000000000000000000b0t1";
const OTHER_DEVICE: &str = "01jx00000000000000000dev02";
const OTHER_CREDENTIAL: &str = "01jx0000000000000000cred02";

const DEVICE_SEED: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const ROOT_SEED: &str = "404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f";
const DRAFT_COMMITMENT: &str = "51a6f4c8a3647c2238c2e1ec7b4044c698b1c8c720818e04a3d1cb69460a0820";
const PROPOSAL_COMMITMENT: &str =
    "6d90c5237432fb985b78848e1ce08d043bbded0ad16f0fb38e0fa52b1f217cab";
const CANDIDATE_SIG: &str = "7b27f8674d18aaebb27a6e62c5ae86b54a45b8d32515cb9cdb6a250fb2f94378fefb0d93f1c409ca7abb8fc3f4e1d611cae061be80904e3c184bbf3551e21902";
const ORGANIZATION_SIG: &str = "1faf63601eeb4c2c9f17213f6dab7886ab0aedb0118628b824af3a6918383e1429387af919e5c2baca340211bfabb599e09ea521fa668aaec0d41b7435268a02";
const PRINCIPAL_SIG: &str = "ff7acdaf42b445a659ce5d777a796c5d3b10775ca6ec223280ac20aecf93893a8689ac038b188974efb2d1c7764701f8137db92fdb83a4420321fefbdb83a50b";
const POSSESSION_SIG: &str = "614d3981927f4f8197edee78b9f07c561ec2275824534a139686d561331dcd16fe8a0fd068db173d19399f7473c25d52b28e02a70f811ea8f8724b283dbed202";

const SESSION_HEX: &str = concat!(
    "76697661632e7465616d2e73657373696f6e2e76310030316a78303030303030",
    "3030303030303030303030303030726730316a78303030303030303030303030",
    "30303030303070726e6330316a78303030303030303030303030303030303030",
    "3064657630316a7830303030303030303030303030303030303063726564824c",
    "89aa8efb95ef93629b4519599129cace4adac9a6180daba31ceed41ecee6e0e1",
    "e2e3e4e5e6e7e8e9eaebecedeeefe0e1e2e3e4e5e6e7e8e9eaebecedeeefc0c1",
    "c2c3c4c5c6c7c8c9cacbcccdcecfc0c1c2c3c4c5c6c7c8c9cacbcccdcecf",
);

const CHANGE_HEX: &str = concat!(
    "76697661632e7465616d2e6368616e67652e76330030316a7830303030303030",
    "30303030303030303030303030726730316a7830303030303030303030303030",
    "303030303070726e6330316a7830303030303030303030303030303030303030",
    "64657630316a783030303030303030303030303030303030306372656430316a",
    "78303030303030303030303030303030303030307030310000000000000029a2",
    "ea73315640ad62f8ea937e7b369340f51aa7f27bddc36e0a7251cb743fe23806",
    "30316a7830303030303030303030303030303030303070726e6301",
);

const REVOCATION_HEX: &str = concat!(
    "76697661632e7465616d2e63726564656e7469616c2d7265766f636174696f6e",
    "2e76320030316a78303030303030303030303030303030303030303072673031",
    "6a7830303030303030303030303030303030303070726e6330316a7830303030",
    "30303030303030303030303030303064657630316a7830303030303030303030",
    "30303030303030306372656430316a7830303030303030303030303030303030",
    "3030307030310000000000000029a2ea73315640ad62f8ea937e7b369340f51a",
    "a7f27bddc36e0a7251cb743fe23830316a783030303030303030303030303030",
    "303030646576303230316a783030303030303030303030303030303063726564",
    "3032",
);

const SESSION_SIG: &str = "d2a226c812771efe0e4c85ee86dfb83a642144738da35312d280e5d0660a200310292ae94904e2157a83d5961f99af8ef476cfe5a5e8a51898f43708604b1d01";

const CHANGE_SIG: &str = "b8034f776ddc575eeb2ea31240af983b244eeea3149c575c47e096fed0fcb24b25ca75c1ea4b63880bd2ab9ee5e80b20030c91ab724e10dea54e99ae71867704";

const REVOCATION_SIG: &str = "6912a177eda68342ac16dffeeb104f44e7ead09aed238fc2b8da9f0f9a0debece834bfca437ace83df5c2bc2d72275a67e2afeadbff536d67af04d6ac3c8f302";

fn hex(text: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0);
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn join(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn key(seed: &str) -> SigningKey {
    SigningKey::from_bytes(&hex(seed).try_into().unwrap())
}

fn candidate() -> Vec<u8> {
    join(&[CANDIDATE_DOMAIN, &hex(DRAFT_COMMITMENT)])
}

fn principal_acceptance() -> Vec<u8> {
    join(&[
        PRINCIPAL_ACCEPTANCE_DOMAIN,
        ORGANIZATION.as_bytes(),
        OPERATION.as_bytes(),
        PRINCIPAL.as_bytes(),
        DEVICE.as_bytes(),
        CREDENTIAL.as_bytes(),
        &hex(PROPOSAL_COMMITMENT),
    ])
}

fn final_possession() -> Vec<u8> {
    join(&[
        FINAL_POSSESSION_DOMAIN,
        ORGANIZATION.as_bytes(),
        OPERATION.as_bytes(),
        DEVICE.as_bytes(),
        CREDENTIAL.as_bytes(),
        &hex(PROPOSAL_COMMITMENT),
    ])
}

fn organization_acceptance() -> Vec<u8> {
    join(&[
        ORGANIZATION_ACCEPTANCE_DOMAIN,
        ORGANIZATION.as_bytes(),
        OPERATION.as_bytes(),
        &hex(PROPOSAL_COMMITMENT),
    ])
}

fn session() -> Vec<u8> {
    hex(SESSION_HEX)
}

fn change() -> Vec<u8> {
    hex(CHANGE_HEX)
}

fn revocation() -> Vec<u8> {
    hex(REVOCATION_HEX)
}

/// Every device-table message with its code, its vector signature and its
/// self-binding offsets (device, credential), `None` where it names neither.
type Vector = (u8, Vec<u8>, &'static str, Option<(usize, usize)>);

fn device_messages() -> Vec<Vector> {
    vec![
        (1, candidate(), CANDIDATE_SIG, None),
        (2, principal_acceptance(), PRINCIPAL_SIG, Some((123, 149))),
        (3, final_possession(), POSSESSION_SIG, Some((93, 119))),
        (4, session(), SESSION_SIG, Some((74, 100))),
        (5, change(), CHANGE_SIG, Some((73, 99))),
        (6, revocation(), REVOCATION_SIG, Some((88, 114))),
    ]
}

fn replaced(bytes: &[u8], at: usize, with: &str) -> Vec<u8> {
    let mut changed = bytes.to_vec();
    changed[at..at + with.len()].copy_from_slice(with.as_bytes());
    changed
}

fn device_id(text: &str) -> DeviceId {
    DeviceId::parse(text).unwrap()
}

fn credential_id(text: &str) -> CredentialId {
    CredentialId::parse(text).unwrap()
}

#[test]
fn domain_and_message_lengths_match_the_contract_tables() {
    let device_lengths = [34, 45, 41, 22, 21, 36];
    for (&(code, domain), length) in device_table().iter().zip(device_lengths) {
        assert_eq!(domain.len(), length, "code {code}");
        assert_eq!(domain.last(), Some(&0));
    }
    assert_eq!(
        device_table()
            .iter()
            .map(|entry| entry.0)
            .collect::<Vec<_>>(),
        [1, 2, 3, 4, 5, 6]
    );
    assert_eq!(root_table().len(), 1);
    assert_eq!(root_table()[0].0, 16);
    assert_eq!(root_table()[0].1.len(), 48);
    let lengths = [66, 207, 177, 222, 219, 258];
    for ((code, bytes, _, _), length) in device_messages().iter().zip(lengths) {
        assert_eq!(bytes.len(), length, "code {code}");
    }
    assert_eq!(organization_acceptance().len(), 132);
}

#[test]
fn no_domain_of_either_table_starts_another() {
    let all: Vec<&[u8]> = device_table()
        .iter()
        .chain(root_table())
        .map(|entry| entry.1)
        .collect();
    for (left, one) in all.iter().enumerate() {
        for (right, other) in all.iter().enumerate() {
            assert!(
                left == right || !other.starts_with(one),
                "{left} and {right}"
            );
        }
    }
}

#[test]
fn every_device_vector_decodes_to_its_own_bytes_and_signs_as_the_vector() {
    let device = key(DEVICE_SEED);
    for (code, bytes, signature, _) in device_messages() {
        let decoded = DeviceTeamMessage::decode(&bytes).unwrap();
        assert_eq!(decoded.code(), code);
        assert_eq!(decoded.signed_bytes(), bytes.as_slice());
        let message = decoded
            .check_self_binding(&device_id(DEVICE), &credential_id(CREDENTIAL))
            .unwrap();
        assert_eq!(message.code(), code);
        assert_eq!(message.signed_bytes(), bytes.as_slice());
        assert_eq!(
            device.sign(message.signed_bytes()).to_bytes().to_vec(),
            hex(signature),
            "code {code}"
        );
    }
}

#[test]
fn the_organization_acceptance_vector_signs_as_the_vector() {
    let root = key(ROOT_SEED);
    assert_eq!(
        root.verifying_key().to_bytes().to_vec(),
        hex("2543b92ff1095511476adc8369db6ddc933665a11978dda1404ee1066ca9559d")
    );
    let message = OrganizationAcceptance::decode(&organization_acceptance()).unwrap();
    assert_eq!(message.code(), 16);
    assert_eq!(message.signed_bytes(), organization_acceptance().as_slice());
    assert_eq!(message.organization().as_str(), ORGANIZATION);
    assert_eq!(message.operation().as_str(), OPERATION);
    assert_eq!(
        message.proposal_commitment().to_vec(),
        hex(PROPOSAL_COMMITMENT)
    );
    assert_eq!(
        root.sign(message.signed_bytes()).to_bytes().to_vec(),
        hex(ORGANIZATION_SIG)
    );
}

#[test]
fn a_change_request_is_refused_without_the_zero_byte_of_its_domain() {
    let mut bytes = change();
    bytes.remove(CHANGE_DOMAIN.len() - 1);
    assert!(DeviceTeamMessage::decode(&bytes).is_err());
    // The same bytes with the zero byte replaced by another one.
    let mut bytes = change();
    bytes[CHANGE_DOMAIN.len() - 1] = b'x';
    assert!(DeviceTeamMessage::decode(&bytes).is_err());
}

#[test]
fn a_session_message_carrying_the_change_domain_is_refused() {
    let tail = &session()[SESSION_DOMAIN.len()..];
    let replaced_domain = join(&[CHANGE_DOMAIN, tail]);
    assert!(DeviceTeamMessage::decode(&replaced_domain).is_err());
    // Same length as the session message: the domain replaces its head.
    let mut overwritten = session();
    overwritten[..CHANGE_DOMAIN.len()].copy_from_slice(CHANGE_DOMAIN);
    assert_eq!(overwritten.len(), 222);
    assert!(DeviceTeamMessage::decode(&overwritten).is_err());
}

#[test]
fn every_message_one_byte_short_or_long_is_refused() {
    for (code, bytes, _, _) in device_messages() {
        assert!(
            DeviceTeamMessage::decode(&bytes[..bytes.len() - 1]).is_err(),
            "short {code}"
        );
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(DeviceTeamMessage::decode(&longer).is_err(), "long {code}");
    }
    let bytes = organization_acceptance();
    assert!(OrganizationAcceptance::decode(&bytes[..bytes.len() - 1]).is_err());
    assert!(OrganizationAcceptance::decode(&join(&[&bytes, &[0]])).is_err());
}

#[test]
fn a_domain_with_nothing_after_it_is_refused() {
    for &(_, domain) in device_table() {
        assert!(DeviceTeamMessage::decode(domain).is_err());
        assert!(DeviceTeamMessage::decode(&domain[..domain.len() - 1]).is_err());
    }
    assert!(DeviceTeamMessage::decode(&[]).is_err());
    assert!(OrganizationAcceptance::decode(ORGANIZATION_ACCEPTANCE_DOMAIN).is_err());
    assert!(OrganizationAcceptance::decode(&[]).is_err());
}

#[test]
fn the_organization_acceptance_is_refused_by_the_device_table() {
    assert!(DeviceTeamMessage::decode(&organization_acceptance()).is_err());
}

#[test]
fn every_device_message_is_refused_by_the_root_table() {
    for (code, bytes, _, _) in device_messages() {
        assert!(OrganizationAcceptance::decode(&bytes).is_err(), "{code}");
    }
}

#[test]
fn another_domain_in_front_of_a_valid_body_is_refused_by_both_tables() {
    let body = principal_acceptance()[PRINCIPAL_ACCEPTANCE_DOMAIN.len()..].to_vec();
    let others: [&[u8]; 6] = [
        b"vivac.device.enrollment-proof.v1\0",
        b"vivac.team.change.v1\0",
        b"vivac.team.change.v2\0",
        b"vivac.team.credential-revocation.v1\0",
        b"vivac.linux.endpoint-proof.v1\0",
        b"vivac.local.creation-binding.v1\0",
    ];
    for domain in others {
        for extra in [0_usize, 1, 31, 32, 160, 300] {
            let message = join(&[domain, &body, &vec![7; extra]]);
            assert!(DeviceTeamMessage::decode(&message).is_err());
            assert!(OrganizationAcceptance::decode(&message).is_err());
        }
    }
}

#[test]
fn a_domain_without_its_zero_byte_or_with_a_suffix_is_refused() {
    for (code, bytes, _, _) in device_messages() {
        let domain_length = device_table()
            .iter()
            .find(|entry| entry.0 == code)
            .unwrap()
            .1
            .len();
        let mut no_zero = bytes.clone();
        no_zero.remove(domain_length - 1);
        assert!(
            DeviceTeamMessage::decode(&no_zero).is_err(),
            "no zero {code}"
        );
        let mut longer_domain = bytes[..domain_length - 1].to_vec();
        longer_domain.extend_from_slice(b"x\0");
        longer_domain.extend_from_slice(&bytes[domain_length..]);
        assert!(
            DeviceTeamMessage::decode(&longer_domain).is_err(),
            "extended {code}"
        );
    }
}

#[test]
fn self_binding_accepts_the_own_identifiers_and_nothing_else() {
    let device = device_id(DEVICE);
    let credential = credential_id(CREDENTIAL);
    for (code, bytes, _, offsets) in device_messages() {
        let message = DeviceTeamMessage::decode(&bytes).unwrap();
        let bound = message
            .clone()
            .check_self_binding(&device, &credential)
            .unwrap();
        assert_eq!(bound.code(), code);
        assert_eq!(bound.signed_bytes(), bytes.as_slice());
        let Some((device_at, credential_at)) = offsets else {
            // The bootstrap candidate names no device: only its domain bounds it.
            message
                .clone()
                .check_self_binding(&device_id(OTHER_DEVICE), &credential_id(OTHER_CREDENTIAL))
                .unwrap();
            continue;
        };
        assert_eq!(
            &bytes[device_at..device_at + 26],
            DEVICE.as_bytes(),
            "{code}"
        );
        assert_eq!(
            &bytes[credential_at..credential_at + 26],
            CREDENTIAL.as_bytes(),
            "{code}"
        );
        let other_device =
            DeviceTeamMessage::decode(&replaced(&bytes, device_at, OTHER_DEVICE)).unwrap();
        assert!(
            other_device
                .check_self_binding(&device, &credential)
                .is_err(),
            "device {code}"
        );
        let other_credential =
            DeviceTeamMessage::decode(&replaced(&bytes, credential_at, OTHER_CREDENTIAL)).unwrap();
        assert!(
            other_credential
                .check_self_binding(&device, &credential)
                .is_err(),
            "credential {code}"
        );
        // Either identifier alone being foreign refuses.
        assert!(message
            .clone()
            .check_self_binding(&device_id(OTHER_DEVICE), &credential)
            .is_err());
        assert!(message
            .check_self_binding(&device, &credential_id(OTHER_CREDENTIAL))
            .is_err());
    }
}

#[test]
fn a_revocations_target_may_be_any_device_and_credential() {
    let target_device = 206;
    let target_credential = 232;
    let bytes = revocation();
    assert_eq!(
        &bytes[target_device..target_device + 26],
        OTHER_DEVICE.as_bytes()
    );
    assert_eq!(
        &bytes[target_credential..target_credential + 26],
        OTHER_CREDENTIAL.as_bytes()
    );
    let changed = replaced(
        &replaced(&bytes, target_device, DEVICE),
        target_credential,
        CREDENTIAL,
    );
    DeviceTeamMessage::decode(&changed)
        .unwrap()
        .check_self_binding(&device_id(DEVICE), &credential_id(CREDENTIAL))
        .unwrap();
}

/// Where every identifier of each device-table message starts, in layout
/// order, so that no identifier of any message escapes the canonical check.
fn identifier_offsets(code: u8) -> Vec<usize> {
    let after = |domain: usize, count: usize| (0..count).map(|index| domain + 26 * index).collect();
    match code {
        1 => Vec::new(),
        2 => after(45, 5),
        3 => after(41, 4),
        4 => after(22, 4),
        // Five identifiers, then (after the revision, digest and tag) the
        // principal of the action.
        5 => [after(21, 5), vec![21 + 5 * 26 + 8 + 32 + 1]].concat(),
        // Five identifiers, then (after the revision and digest) the target
        // device and credential.
        6 => [after(36, 5), vec![206, 232]].concat(),
        _ => panic!("code {code}"),
    }
}

#[test]
fn a_noncanonical_identifier_is_refused_wherever_it_sits() {
    for (code, bytes, _, _) in device_messages() {
        for at in identifier_offsets(code) {
            assert!(
                bytes[at..at + 26].iter().all(u8::is_ascii_alphanumeric),
                "{code} at {at} is not an identifier"
            );
            for (bad, offset, why) in [
                ("A", 5, "uppercase"),
                ("u", 5, "excluded letter"),
                ("8", 0, "first symbol above 7"),
            ] {
                let changed = replaced(&bytes, at + offset, bad);
                assert!(
                    DeviceTeamMessage::decode(&changed).is_err(),
                    "{code} at {at}: {why}"
                );
            }
        }
    }
    let bytes = organization_acceptance();
    for at in [
        ORGANIZATION_ACCEPTANCE_DOMAIN.len(),
        ORGANIZATION_ACCEPTANCE_DOMAIN.len() + 26,
    ] {
        assert!(OrganizationAcceptance::decode(&replaced(&bytes, at, "8")).is_err());
        assert!(OrganizationAcceptance::decode(&replaced(&bytes, at + 3, "U")).is_err());
    }
}

#[test]
fn a_change_request_with_an_unknown_tag_or_a_bad_flag_is_refused() {
    let bytes = change();
    let tag_at = 21 + 5 * 26 + 8 + 32;
    assert_eq!(bytes[tag_at], 6);
    let mut unknown = bytes.clone();
    unknown[tag_at] = 8;
    assert!(DeviceTeamMessage::decode(&unknown).is_err());
    let mut flag = bytes.clone();
    *flag.last_mut().unwrap() = 2;
    assert!(DeviceTeamMessage::decode(&flag).is_err());
    let mut cleared = bytes;
    *cleared.last_mut().unwrap() = 0;
    DeviceTeamMessage::decode(&cleared).unwrap();
}

#[test]
fn the_enrollment_bytes_never_reach_a_decoder() {
    // The enrollment proof signs 251 bytes that start with its own domain.
    let enrollment = join(&[b"vivac.device.enrollment-proof.v1\0", &[1; 251 - 33]]);
    assert_eq!(enrollment.len(), 251);
    assert!(DeviceTeamMessage::decode(&enrollment).is_err());
    assert!(OrganizationAcceptance::decode(&enrollment).is_err());
}

#[test]
fn the_session_decoder_agrees_with_the_transport_encoder() {
    let pin = Pin::from_digest([3; 32]);
    for seed in 0_u8..6 {
        let identifier =
            |letter: char| format!("01jx{}{letter}{}", "0".repeat(20), char::from(b'a' + seed));
        let organization = OrganizationId::parse(&identifier('g')).unwrap();
        let principal = PrincipalId::parse(&identifier('p')).unwrap();
        let device = device_id(&identifier('d'));
        let credential = credential_id(&identifier('c'));
        let channel_binding = [seed; 32];
        let challenge = [seed.wrapping_mul(37); 32];
        let message = SessionTranscript {
            organization: &organization,
            principal: &principal,
            device: &device,
            credential: &credential,
            pin: &pin,
            channel_binding: &channel_binding,
            challenge: &challenge,
        }
        .message();
        let decoded = DeviceTeamMessage::decode(&message).unwrap();
        assert_eq!(decoded.signed_bytes(), message.as_slice());
        decoded.check_self_binding(&device, &credential).unwrap();
    }
}
