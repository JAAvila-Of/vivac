//! The team signing vectors of `docs/TEAM-SIGNING.md`, as the custody tests need
//! them: the messages of the bootstrap, transport and checkpoint-binding
//! vectors with their signatures, under the vector device and root seeds.

use vivac_team_core::signing::{DeviceTeamMessage, OrganizationAcceptance};

pub(super) const ORGANIZATION: &str = "01jx00000000000000000000rg";
pub(super) const PRINCIPAL: &str = "01jx000000000000000000prnc";
pub(super) const DEVICE: &str = "01jx0000000000000000000dev";
pub(super) const CREDENTIAL: &str = "01jx000000000000000000cred";
pub(super) const OPERATION: &str = "01jx000000000000000000b0t1";
pub(super) const OTHER_DEVICE: &str = "01jx00000000000000000dev02";
pub(super) const OTHER_CREDENTIAL: &str = "01jx0000000000000000cred02";

/// The bootstrap vectors' root key, with its public key and root fingerprint.
pub(super) const ROOT_SEED: [u8; 32] = [
    0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x4b, 0x4c, 0x4d, 0x4e, 0x4f,
    0x50, 0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x5b, 0x5c, 0x5d, 0x5e, 0x5f,
];
pub(super) const ROOT_PUBLIC_KEY: &str =
    "2543b92ff1095511476adc8369db6ddc933665a11978dda1404ee1066ca9559d";
pub(super) const ROOT_FINGERPRINT: &str =
    "pgb1-c5qs-374e-v7jh-96gv-a7gb-1caz-k0bq-t4xh-sfmz-a6t9-q943-vb30";

pub(super) const DEVICE_SEED: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31,
];

pub(super) const SESSION_HEX: &str = concat!(
    "76697661632e7465616d2e73657373696f6e2e76310030316a78303030303030",
    "3030303030303030303030303030726730316a78303030303030303030303030",
    "30303030303070726e6330316a78303030303030303030303030303030303030",
    "3064657630316a7830303030303030303030303030303030303063726564824c",
    "89aa8efb95ef93629b4519599129cace4adac9a6180daba31ceed41ecee6e0e1",
    "e2e3e4e5e6e7e8e9eaebecedeeefe0e1e2e3e4e5e6e7e8e9eaebecedeeefc0c1",
    "c2c3c4c5c6c7c8c9cacbcccdcecfc0c1c2c3c4c5c6c7c8c9cacbcccdcecf",
);

pub(super) const CHANGE_HEX: &str = concat!(
    "76697661632e7465616d2e6368616e67652e76330030316a7830303030303030",
    "30303030303030303030303030726730316a7830303030303030303030303030",
    "303030303070726e6330316a7830303030303030303030303030303030303030",
    "64657630316a783030303030303030303030303030303030306372656430316a",
    "78303030303030303030303030303030303030307030310000000000000029a2",
    "ea73315640ad62f8ea937e7b369340f51aa7f27bddc36e0a7251cb743fe23806",
    "30316a7830303030303030303030303030303030303070726e6301",
);

pub(super) const REVOCATION_HEX: &str = concat!(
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

pub(super) const CANDIDATE_SIG: &str = "7b27f8674d18aaebb27a6e62c5ae86b54a45b8d32515cb9cdb6a250fb2f94378fefb0d93f1c409ca7abb8fc3f4e1d611cae061be80904e3c184bbf3551e21902";

pub(super) const ORGANIZATION_SIG: &str = "1faf63601eeb4c2c9f17213f6dab7886ab0aedb0118628b824af3a6918383e1429387af919e5c2baca340211bfabb599e09ea521fa668aaec0d41b7435268a02";

pub(super) const PRINCIPAL_SIG: &str = "ff7acdaf42b445a659ce5d777a796c5d3b10775ca6ec223280ac20aecf93893a8689ac038b188974efb2d1c7764701f8137db92fdb83a4420321fefbdb83a50b";

pub(super) const POSSESSION_SIG: &str = "614d3981927f4f8197edee78b9f07c561ec2275824534a139686d561331dcd16fe8a0fd068db173d19399f7473c25d52b28e02a70f811ea8f8724b283dbed202";

pub(super) const SESSION_SIG: &str = "d2a226c812771efe0e4c85ee86dfb83a642144738da35312d280e5d0660a200310292ae94904e2157a83d5961f99af8ef476cfe5a5e8a51898f43708604b1d01";

pub(super) const CHANGE_SIG: &str = "b8034f776ddc575eeb2ea31240af983b244eeea3149c575c47e096fed0fcb24b25ca75c1ea4b63880bd2ab9ee5e80b20030c91ab724e10dea54e99ae71867704";

pub(super) const REVOCATION_SIG: &str = "6912a177eda68342ac16dffeeb104f44e7ead09aed238fc2b8da9f0f9a0debece834bfca437ace83df5c2bc2d72275a67e2afeadbff536d67af04d6ac3c8f302";

pub(super) const DRAFT_COMMITMENT: &str =
    "51a6f4c8a3647c2238c2e1ec7b4044c698b1c8c720818e04a3d1cb69460a0820";

pub(super) const PROPOSAL_COMMITMENT: &str =
    "6d90c5237432fb985b78848e1ce08d043bbded0ad16f0fb38e0fa52b1f217cab";

pub(super) fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn join(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// Every device-table message of the vectors with its signature, in the order
/// of the contract's table, and the offsets of the device and credential it
/// names (`None` where it names neither).
pub(super) type Vector = (u8, Vec<u8>, &'static str, Option<(usize, usize)>);

pub(super) fn device_messages() -> Vec<Vector> {
    let proposal = hex(PROPOSAL_COMMITMENT);
    vec![
        (
            1,
            join(&[
                b"vivac.team.bootstrap.candidate.v1\0",
                &hex(DRAFT_COMMITMENT),
            ]),
            CANDIDATE_SIG,
            None,
        ),
        (
            2,
            join(&[
                b"vivac.team.bootstrap.principal-acceptance.v1\0",
                ORGANIZATION.as_bytes(),
                OPERATION.as_bytes(),
                PRINCIPAL.as_bytes(),
                DEVICE.as_bytes(),
                CREDENTIAL.as_bytes(),
                &proposal,
            ]),
            PRINCIPAL_SIG,
            Some((123, 149)),
        ),
        (
            3,
            join(&[
                b"vivac.team.bootstrap.final-possession.v1\0",
                ORGANIZATION.as_bytes(),
                OPERATION.as_bytes(),
                DEVICE.as_bytes(),
                CREDENTIAL.as_bytes(),
                &proposal,
            ]),
            POSSESSION_SIG,
            Some((93, 119)),
        ),
        (4, hex(SESSION_HEX), SESSION_SIG, Some((74, 100))),
        (5, hex(CHANGE_HEX), CHANGE_SIG, Some((73, 99))),
        (6, hex(REVOCATION_HEX), REVOCATION_SIG, Some((88, 114))),
    ]
}

pub(super) fn organization_acceptance() -> Vec<u8> {
    join(&[
        b"vivac.team.bootstrap.organization-acceptance.v1\0",
        ORGANIZATION.as_bytes(),
        OPERATION.as_bytes(),
        &hex(PROPOSAL_COMMITMENT),
    ])
}

pub(super) fn organization_signature() -> Vec<u8> {
    hex(ORGANIZATION_SIG)
}

/// The message with the identifier at `at` replaced, to name another device or
/// credential.
pub(super) fn with_identifier(bytes: &[u8], at: usize, text: &str) -> Vec<u8> {
    let mut changed = bytes.to_vec();
    changed[at..at + text.len()].copy_from_slice(text.as_bytes());
    changed
}

pub(super) fn decode_device(bytes: &[u8]) -> DeviceTeamMessage {
    DeviceTeamMessage::decode(bytes).unwrap()
}

pub(super) fn decode_root(bytes: &[u8]) -> OrganizationAcceptance {
    OrganizationAcceptance::decode(bytes).unwrap()
}

/// The Crockford text of an identifier, back to its 128-bit value.
pub(super) fn identifier_number(text: &str) -> u128 {
    text.bytes().fold(0u128, |value, byte| {
        let digit = b"0123456789abcdefghjkmnpqrstvwxyz"
            .iter()
            .position(|candidate| *candidate == byte)
            .unwrap();
        (value << 5) | digit as u128
    })
}

/// The 84-byte device payload of the vectors: its device and credential and the
/// vector device seed.
pub(super) fn device_payload() -> Vec<u8> {
    let mut bytes = b"vivac.device-key.v1\0".to_vec();
    bytes.extend_from_slice(&identifier_number(DEVICE).to_be_bytes());
    bytes.extend_from_slice(&identifier_number(CREDENTIAL).to_be_bytes());
    bytes.extend_from_slice(&DEVICE_SEED);
    bytes
}

/// The 79-byte root payload of the vectors: its credential and the vector root
/// seed.
pub(super) fn root_payload() -> Vec<u8> {
    let mut bytes = b"vivac.organization-root-key.v1\0".to_vec();
    bytes.extend_from_slice(&identifier_number(CREDENTIAL).to_be_bytes());
    bytes.extend_from_slice(&ROOT_SEED);
    bytes
}
