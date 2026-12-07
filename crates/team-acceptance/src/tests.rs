use std::collections::BTreeSet;
use std::path::PathBuf;

use ed25519_dalek::SigningKey;
use vivac_team_core::signed::v2::bound::{BoundAuthority, ChangeRequestV3, SignedChangeV3};
use vivac_team_core::signed::v2::V2Action;
use vivac_team_core::signed::KnownDevice;
use vivac_team_core::transport::Notice;
use vivac_team_core::{
    Admission, CredentialId, DeviceId, OperationId, OrganizationId, PrincipalId, MAX_OPERATIONS,
};

use crate::args;
use crate::fixture;
use crate::ledger::{Fault, Ledger};
use crate::log::{render, Field};
use crate::plan;

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn known(device: u64) -> KnownDevice {
    let identity = fixture::identity(device).unwrap();
    let key = SigningKey::from_bytes(&fixture::seed(device).unwrap());
    KnownDevice::new(
        identity.organization,
        identity.principal,
        identity.device,
        identity.credential,
        key.verifying_key().to_bytes(),
    )
    .unwrap()
}

#[test]
fn flags_refuse_what_they_do_not_know() {
    let known = ["addr", "pin"];
    assert!(args::parse(&strings(&["--addr", "a", "--pin", "b"]), &known).is_ok());
    assert!(args::parse(&strings(&["--padre", "a"]), &known).is_err());
    assert!(args::parse(&strings(&["--addr"]), &known).is_err());
    assert!(args::parse(&strings(&["--addr", "a", "--addr", "b"]), &known).is_err());
    assert!(args::parse(&strings(&["addr", "a"]), &known).is_err());
    let flags = args::parse(&strings(&["--addr", "12"]), &known).unwrap();
    assert_eq!(flags.number("addr", 0), Ok(12));
    assert_eq!(flags.number("pin", 7), Ok(7));
    assert!(flags.require("pin").is_err());
    let text = args::parse(&strings(&["--addr", "x"]), &known).unwrap();
    assert!(text.number("addr", 0).is_err());
}

#[test]
fn a_line_is_one_object_with_its_keys_in_order() {
    let line = render(
        5,
        "admitted",
        &[
            ("index", Field::from(3_u64)),
            ("ok", Field::from(true)),
            ("note", Field::from("a \"quoted\" \\ line\nbreak\u{1}")),
        ],
    );
    assert_eq!(
        line,
        "{\"t\":5,\"event\":\"admitted\",\"index\":3,\"ok\":true,\
         \"note\":\"a \\\"quoted\\\" \\\\ line\\nbreak\\u0001\"}"
    );
    assert!(!line.contains('\n'));
}

#[test]
fn the_ledger_passes_a_clean_run() {
    let mut ledger = Ledger::new(3);
    ledger.observe(4).unwrap();
    ledger.admit(0, 5, false).unwrap();
    ledger.admit(1, 6, false).unwrap();
    // A lost answer, then an exact retry that reports the checkpoint of the admission.
    ledger.observe(8).unwrap();
    ledger.admit(2, 7, true).unwrap();
    assert!(ledger.finish(8).is_empty());
}

#[test]
fn the_ledger_refuses_a_lower_revision() {
    let mut ledger = Ledger::new(1);
    ledger.observe(9).unwrap();
    assert_eq!(
        ledger.observe(8),
        Err(Fault::Lowered {
            seen: 8,
            highest: 9
        })
    );
    // Equal is not lower: a notice repeats while nothing moved.
    assert!(ledger.observe(9).is_ok());
}

#[test]
fn the_ledger_refuses_an_operation_admitted_twice() {
    let mut ledger = Ledger::new(2);
    ledger.admit(0, 1, false).unwrap();
    assert_eq!(
        ledger.admit(0, 2, false),
        Err(Fault::Duplicate { position: 0 })
    );
    let mut retried = Ledger::new(1);
    retried.observe(3).unwrap();
    retried.admit(0, 2, true).unwrap();
    assert_eq!(
        retried.admit(0, 3, true),
        Err(Fault::Duplicate { position: 0 })
    );
}

#[test]
fn the_ledger_finds_a_lost_operation_and_a_final_revision_behind() {
    let mut ledger = Ledger::new(3);
    ledger.admit(0, 1, false).unwrap();
    ledger.admit(2, 3, false).unwrap();
    assert_eq!(
        ledger.finish(2),
        vec![
            Fault::Missing { position: 1 },
            Fault::Behind {
                revision: 2,
                highest: 3
            }
        ]
    );
}

#[test]
fn the_ledger_refuses_admissions_out_of_order_or_from_the_future() {
    let mut ledger = Ledger::new(3);
    ledger.admit(0, 5, false).unwrap();
    assert_eq!(
        ledger.admit(1, 5, false),
        Err(Fault::OutOfOrder {
            position: 1,
            revision: 5
        })
    );
    let mut retried = Ledger::new(1);
    retried.observe(4).unwrap();
    assert_eq!(
        retried.admit(0, 6, true),
        Err(Fault::Beyond {
            position: 0,
            revision: 6
        })
    );
}

#[test]
fn operation_numbers_are_distinct_across_devices_and_indexes() {
    let mut seen = BTreeSet::new();
    for device in 1..=fixture::DEVICES {
        for index in 0..MAX_OPERATIONS as u64 {
            let number = plan::operation_number(device, index);
            assert!(seen.insert(number));
            assert!(OperationId::parse(&fixture::number(number)).is_ok());
        }
    }
    // None of them is an identifier the fixture itself uses.
    for device in 1..=fixture::DEVICES {
        let identity = fixture::identity(device).unwrap();
        assert!(seen.iter().all(
            |number| fixture::number(*number) != identity.device.as_str()
                && fixture::number(*number) != identity.credential.as_str()
        ));
    }
}

#[test]
fn a_run_stays_inside_the_operation_budget() {
    assert!(plan::within_budget(0, 900));
    assert!(plan::within_budget(124, 900));
    assert!(plan::within_budget(0, MAX_OPERATIONS as u64));
    assert!(!plan::within_budget(1, MAX_OPERATIONS as u64));
    assert!(!plan::within_budget(plan::PER_DEVICE, 1));
}

#[test]
fn a_built_request_decodes_and_verifies_as_the_device_that_signed_it() {
    let identity = fixture::identity(2).unwrap();
    let key = SigningKey::from_bytes(&fixture::seed(2).unwrap());
    let at = Notice {
        revision: 41,
        digest: [7; 32],
    };
    let request = plan::build(&identity, &key, 2, 7, at).unwrap();
    assert_eq!(request.at, at);
    let parsed = ChangeRequestV3::parse_canonical(&request.bytes).unwrap();
    assert_eq!(parsed.request.base_revision, 41);
    assert_eq!(parsed.expected_digest, [7; 32]);
    assert_eq!(parsed.request.device, identity.device);
    assert_eq!(parsed.request.credential, identity.credential);
    assert_eq!(
        parsed.request.operation.as_str(),
        fixture::number(plan::operation_number(2, 7))
    );
    let signed = SignedChangeV3 {
        request: parsed,
        signature: request.signature,
    };
    assert!(signed.verify(&known(2)).is_ok());
    assert!(signed.verify(&known(1)).is_err());
}

#[test]
fn the_same_inputs_make_the_same_bytes() {
    let identity = fixture::identity(1).unwrap();
    let key = SigningKey::from_bytes(&fixture::seed(1).unwrap());
    let at = |revision, byte| Notice {
        revision,
        digest: [byte; 32],
    };
    let first = plan::build(&identity, &key, 1, 3, at(9, 1)).unwrap();
    let again = plan::build(&identity, &key, 1, 3, at(9, 1)).unwrap();
    let rebased = plan::build(&identity, &key, 1, 3, at(10, 1)).unwrap();
    let other_digest = plan::build(&identity, &key, 1, 3, at(9, 2)).unwrap();
    assert_eq!(first.bytes, again.bytes);
    assert_eq!(first.signature, again.signature);
    assert_ne!(first.bytes, rebased.bytes);
    assert_ne!(first.bytes, other_digest.bytes);
    assert_ne!(first.signature, other_digest.signature);
}

#[test]
fn the_authority_admits_the_whole_planned_run_and_then_refuses() {
    let identity = fixture::identity(1).unwrap();
    let key = SigningKey::from_bytes(&fixture::seed(1).unwrap());
    let mut authority = BoundAuthority::bootstrap_fixture(
        identity.organization.clone(),
        identity.principal.clone(),
        identity.principal.clone(),
        vec![known(1)],
    )
    .unwrap();
    // A history of arbitrary distinct digests: the authority only compares them.
    let digest = |revision: u64| {
        let mut digest = [0_u8; 32];
        digest[..8].copy_from_slice(&revision.to_be_bytes());
        digest
    };
    let mut digests = vec![digest(0)];
    let mut kinds = BTreeSet::new();
    for index in 0..MAX_OPERATIONS as u64 {
        let base = authority.revision();
        let at = Notice {
            revision: base,
            digest: digests[base as usize],
        };
        let request = plan::build(&identity, &key, 1, index, at).unwrap();
        let parsed = ChangeRequestV3::parse_canonical(&request.bytes).unwrap();
        if let V2Action::SetOwnAdditionalDevice { enabled, .. } = &parsed.request.action {
            kinds.insert(*enabled);
        }
        let signed = SignedChangeV3 {
            request: parsed,
            signature: request.signature,
        };
        let outcome = authority.apply_change(&signed, &digests).unwrap();
        assert_eq!(outcome.admission, Admission::NewlyAdmitted);
        assert_eq!(outcome.revision, base + 1);
        digests.push(digest(base + 1));
    }
    assert_eq!(kinds.len(), 2);
    let base = authority.revision();
    let at = Notice {
        revision: base,
        digest: digests[base as usize],
    };
    let extra = plan::build(&identity, &key, 1, MAX_OPERATIONS as u64, at).unwrap();
    let signed = SignedChangeV3 {
        request: ChangeRequestV3::parse_canonical(&extra.bytes).unwrap(),
        signature: extra.signature,
    };
    assert!(authority.apply_change(&signed, &digests).is_err());
}

#[test]
fn the_trust_file_lists_the_policy_admin_and_every_device() {
    let text = fixture::trust_text();
    let lines: Vec<Vec<&str>> = text
        .lines()
        .map(|line| line.split_whitespace().collect())
        .collect();
    let identity = fixture::identity(1).unwrap();
    assert_eq!(lines[0], ["organization", identity.organization.as_str()]);
    assert_eq!(lines[1], ["principal", identity.principal.as_str()]);
    assert_eq!(lines[2], ["policy-admin", identity.principal.as_str()]);
    assert_eq!(lines.len(), 3 + fixture::DEVICES as usize);
    let mut keys = BTreeSet::new();
    for device in 1..=fixture::DEVICES {
        let identity = fixture::identity(device).unwrap();
        let words = &lines[2 + device as usize];
        assert_eq!(words[0], "device");
        assert_eq!(words[1], identity.principal.as_str());
        assert_eq!(words[2], identity.device.as_str());
        assert_eq!(words[3], identity.credential.as_str());
        let key = SigningKey::from_bytes(&fixture::seed(device).unwrap());
        assert_eq!(words[4], fixture::hex(&key.verifying_key().to_bytes()));
        assert!(keys.insert(words[4].to_owned()));
        assert!(OrganizationId::parse(identity.organization.as_str()).is_ok());
        assert!(PrincipalId::parse(words[1]).is_ok());
        assert!(DeviceId::parse(words[2]).is_ok());
        assert!(CredentialId::parse(words[3]).is_ok());
    }
}

#[test]
fn the_written_fixture_reads_back() {
    let directory: PathBuf = std::env::temp_dir().join(format!(
        "vivac-acceptance-fixture-{}-{}",
        std::process::id(),
        crate::log::now_millis()
    ));
    fixture::write(&directory).unwrap();
    assert_eq!(
        std::fs::read_to_string(directory.join("fixture-trust")).unwrap(),
        fixture::trust_text()
    );
    for device in 1..=fixture::DEVICES {
        assert_eq!(
            fixture::read_seed(&directory, device).unwrap(),
            fixture::seed(device).unwrap()
        );
    }
    assert!(fixture::read_seed(&directory, fixture::DEVICES + 1).is_err());
    // A second run does not overwrite what the first one left.
    assert!(fixture::write(&directory).is_err());
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn a_seed_is_read_only_as_hexadecimal_of_its_exact_length() {
    let text = fixture::hex(&[0xab; 32]);
    assert_eq!(fixture::parse_seed(&text), Some([0xab; 32]));
    assert_eq!(fixture::parse_seed(&format!("{text}\n")), Some([0xab; 32]));
    assert_eq!(fixture::parse_seed(&text[..62]), None);
    assert_eq!(fixture::parse_seed(&text.replace('a', "g")), None);
}

#[test]
fn only_a_connection_that_can_recover_is_retried() {
    use vivac_team_client::{Error, Violation};
    use vivac_team_core::transport::CloseReason;

    use crate::link::{error_name, retryable};

    assert!(!retryable(&Error::Fork));
    assert_eq!(error_name(&Error::Fork), "fork");
    assert!(retryable(&Error::Lost));
    assert!(retryable(&Error::TimedOut));
    assert!(retryable(&Error::Closed(CloseReason::from_byte(4))));
    assert!(retryable(&Error::Closed(CloseReason::from_byte(3))));
    // A refused authentication and a wrong pin do not get better by waiting.
    assert!(!retryable(&Error::Closed(CloseReason::from_byte(2))));
    assert!(!retryable(&Error::Untrusted));
    assert!(!retryable(&Error::Violation(Violation::Lowered)));
    assert_eq!(
        error_name(&Error::Closed(CloseReason::from_byte(4))),
        "closed-4"
    );
    assert_eq!(error_name(&Error::Untrusted), "untrusted");
}
