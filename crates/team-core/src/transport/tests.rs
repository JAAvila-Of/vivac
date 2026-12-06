use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

use super::*;

fn hex<const N: usize>(text: &str) -> [u8; N] {
    let text: String = text.split_whitespace().collect();
    assert_eq!(text.len(), N * 2);
    let mut result = [0; N];
    for (index, byte) in result.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap();
    }
    result
}

const SERVER_SEED: &str = "202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f";
const SERVER_KEY: &str = "29acbae141bccaf0b22e1a94d34d0bc7361e526d0bfe12c89794bc9322966dd7";
const SPKI: &str =
    "302a300506032b657003210029acbae141bccaf0b22e1a94d34d0bc7361e526d0bfe12c89794bc9322966dd7";
const PIN: &str = "824c89aa8efb95ef93629b4519599129cace4adac9a6180daba31ceed41ecee6";
const PIN_TEXT: &str = "g968-kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk0";
const DEVICE_SEED: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const DEVICE_KEY: &str = "03a107bff3ce10be1d70dd18e74bc09967e4d6309ba50d5f1ddc8664125531b8";
const CHANNEL_BINDING: &str = "e0e1e2e3e4e5e6e7e8e9eaebecedeeefe0e1e2e3e4e5e6e7e8e9eaebecedeeef";
const CHALLENGE: &str = "c0c1c2c3c4c5c6c7c8c9cacbcccdcecfc0c1c2c3c4c5c6c7c8c9cacbcccdcecf";
const MESSAGE: &str = "76697661632e7465616d2e73657373696f6e2e76310030316a78303030303030
    3030303030303030303030303030726730316a78303030303030303030303030
    30303030303070726e6330316a78303030303030303030303030303030303030
    3064657630316a7830303030303030303030303030303030303063726564824c
    89aa8efb95ef93629b4519599129cace4adac9a6180daba31ceed41ecee6e0e1
    e2e3e4e5e6e7e8e9eaebecedeeefe0e1e2e3e4e5e6e7e8e9eaebecedeeefc0c1
    c2c3c4c5c6c7c8c9cacbcccdcecfc0c1c2c3c4c5c6c7c8c9cacbcccdcecf";
const SIGNATURE: &str = "d2a226c812771efe0e4c85ee86dfb83a642144738da35312d280e5d0660a2003
    10292ae94904e2157a83d5961f99af8ef476cfe5a5e8a51898f43708604b1d01";

const ORGANIZATION: &str = "01jx00000000000000000000rg";
const PRINCIPAL: &str = "01jx000000000000000000prnc";
const DEVICE: &str = "01jx0000000000000000000dev";
const CREDENTIAL: &str = "01jx000000000000000000cred";

fn identifiers() -> (OrganizationId, PrincipalId, DeviceId, CredentialId) {
    (
        OrganizationId::parse(ORGANIZATION).unwrap(),
        PrincipalId::parse(PRINCIPAL).unwrap(),
        DeviceId::parse(DEVICE).unwrap(),
        CredentialId::parse(CREDENTIAL).unwrap(),
    )
}

fn vector_message() -> [u8; SESSION_MESSAGE_BYTES] {
    let (organization, principal, device, credential) = identifiers();
    let pin = Pin::from_digest(hex(PIN));
    let binding: [u8; 32] = hex(CHANNEL_BINDING);
    let challenge: [u8; 32] = hex(CHALLENGE);
    SessionTranscript {
        organization: &organization,
        principal: &principal,
        device: &device,
        credential: &credential,
        pin: &pin,
        channel_binding: &binding,
        challenge: &challenge,
    }
    .message()
}

fn frame_bytes(kind: u8, reserved: u8, length: u16, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![kind, reserved];
    bytes.extend_from_slice(&length.to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

fn authenticate() -> Authenticate {
    let (organization, principal, device, credential) = identifiers();
    Authenticate {
        organization,
        principal,
        device,
        credential,
        signature: hex(SIGNATURE),
    }
}

fn notice() -> Notice {
    Notice {
        revision: 0x0102_0304_0506_0708,
        digest: [0xab; 32],
    }
}

fn every_frame() -> Vec<Frame> {
    vec![
        Frame::Challenge(hex(CHALLENGE)),
        Frame::Authenticate(authenticate()),
        Frame::Session(notice()),
        Frame::Submit {
            kind: REQUEST_POLICY,
            request: vec![7; 200],
            signature: [9; 64],
        },
        Frame::Outcome(Verdict::Conflict(notice())),
        Frame::Outcome(Verdict::CommitUnknown),
        Frame::Query,
        Frame::Advanced(notice()),
        Frame::Ping([1, 2, 3, 4, 5, 6, 7, 8]),
        Frame::Pong([8, 7, 6, 5, 4, 3, 2, 1]),
        Frame::Close(CloseReason::LivenessTimeout),
    ]
}

#[test]
fn server_key_spki_and_pin_match_the_profile_vectors() {
    let key = SigningKey::from_bytes(&hex(SERVER_SEED));
    assert_eq!(key.verifying_key().to_bytes(), hex::<32>(SERVER_KEY));
    let mut spki = hex::<12>("302a300506032b6570032100").to_vec();
    spki.extend_from_slice(&key.verifying_key().to_bytes());
    assert_eq!(spki, hex::<44>(SPKI));
    assert_eq!(Pin::from_spki(&spki).as_bytes(), &hex::<32>(PIN));
}

#[test]
fn pin_text_matches_the_profile_vector_and_back() {
    let pin = Pin::from_digest(hex(PIN));
    assert_eq!(pin.display(), PIN_TEXT);
    assert_eq!(pin.display().len(), PIN_TEXT_BYTES);
    assert_eq!(Pin::parse(PIN_TEXT).unwrap(), pin);
}

#[test]
fn every_pin_round_trips_through_its_text() {
    for seed in 0..=255_u8 {
        let digest: [u8; 32] = std::array::from_fn(|index| seed.wrapping_mul(31) ^ index as u8);
        let pin = Pin::from_digest(digest);
        assert_eq!(Pin::parse(&pin.display()).unwrap(), pin);
    }
    for digest in [[0; 32], [0xff; 32]] {
        let pin = Pin::from_digest(digest);
        assert_eq!(Pin::parse(&pin.display()).unwrap(), pin);
    }
}

#[test]
fn the_decoder_refuses_the_pin_strings_the_profile_lists() {
    for text in [
        "G968-kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk0",
        "g968-kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk1",
        "g968kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk0",
        "g968-kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk",
    ] {
        assert_eq!(Pin::parse(text), Err(Refused), "{text}");
    }
}

#[test]
fn the_decoder_refuses_every_other_non_canonical_pin_form() {
    let wrong_separator = PIN_TEXT.replace('-', "_");
    let space_separator = PIN_TEXT.replace('-', " ");
    let no_separator = PIN_TEXT.replace('-', "");
    let trailing_separator = format!("{PIN_TEXT}-");
    let extra_group = format!("{PIN_TEXT}-0000");
    let moved_separator = format!("g96-8{}", &PIN_TEXT[5..]);
    let leading_space = format!(" {PIN_TEXT}");
    let outside = PIN_TEXT.replace("g968", "g9i8");
    let multibyte = PIN_TEXT.replace("g968", "g96\u{e9}");
    for text in [
        "",
        "-",
        wrong_separator.as_str(),
        space_separator.as_str(),
        no_separator.as_str(),
        trailing_separator.as_str(),
        extra_group.as_str(),
        moved_separator.as_str(),
        leading_space.as_str(),
        outside.as_str(),
        multibyte.as_str(),
    ] {
        assert_eq!(Pin::parse(text), Err(Refused), "{text:?}");
    }
    for padding in 1..16 {
        let last = CROCKFORD.iter().position(|&c| c == b'0').unwrap() + padding;
        let text = format!("{}{}", &PIN_TEXT[..63], CROCKFORD[last] as char);
        assert_eq!(Pin::parse(&text), Err(Refused), "{text}");
    }
}

#[test]
fn session_message_matches_the_profile_vector() {
    assert_eq!(vector_message(), hex::<SESSION_MESSAGE_BYTES>(MESSAGE));
}

#[test]
fn every_field_of_the_session_message_is_bound() {
    let base = vector_message();
    let (organization, principal, device, credential) = identifiers();
    let pin = Pin::from_digest(hex(PIN));
    let binding: [u8; 32] = hex(CHANNEL_BINDING);
    let challenge: [u8; 32] = hex(CHALLENGE);
    let other_pin = Pin::from_digest([1; 32]);
    let other_32 = [2; 32];
    let other_device = DeviceId::parse("01jx0000000000000000000dex").unwrap();
    let other_credential = CredentialId::parse("01jx000000000000000000cree").unwrap();
    let other_principal = PrincipalId::parse("01jx000000000000000000prnd").unwrap();
    let other_organization = OrganizationId::parse("01jx00000000000000000000rh").unwrap();
    let with = |organization: &OrganizationId,
                principal: &PrincipalId,
                device: &DeviceId,
                credential: &CredentialId,
                pin: &Pin,
                binding: &[u8; 32],
                challenge: &[u8; 32]| {
        SessionTranscript {
            organization,
            principal,
            device,
            credential,
            pin,
            channel_binding: binding,
            challenge,
        }
        .message()
    };
    let variants = [
        with(
            &other_organization,
            &principal,
            &device,
            &credential,
            &pin,
            &binding,
            &challenge,
        ),
        with(
            &organization,
            &other_principal,
            &device,
            &credential,
            &pin,
            &binding,
            &challenge,
        ),
        with(
            &organization,
            &principal,
            &other_device,
            &credential,
            &pin,
            &binding,
            &challenge,
        ),
        with(
            &organization,
            &principal,
            &device,
            &other_credential,
            &pin,
            &binding,
            &challenge,
        ),
        with(
            &organization,
            &principal,
            &device,
            &credential,
            &other_pin,
            &binding,
            &challenge,
        ),
        with(
            &organization,
            &principal,
            &device,
            &credential,
            &pin,
            &other_32,
            &challenge,
        ),
        with(
            &organization,
            &principal,
            &device,
            &credential,
            &pin,
            &binding,
            &other_32,
        ),
    ];
    for variant in variants {
        assert_ne!(variant, base);
    }
}

#[test]
fn the_device_signature_over_the_session_message_matches_the_profile_vector() {
    let key = SigningKey::from_bytes(&hex(DEVICE_SEED));
    assert_eq!(key.verifying_key().to_bytes(), hex::<32>(DEVICE_KEY));
    let message = vector_message();
    let signature = key.sign(&message);
    assert_eq!(signature.to_bytes(), hex::<64>(SIGNATURE));
    let verifying = VerifyingKey::from_bytes(&hex(DEVICE_KEY)).unwrap();
    verifying
        .verify_strict(&message, &Signature::from_bytes(&hex(SIGNATURE)))
        .unwrap();
    let mut changed = message;
    changed[221] ^= 1;
    assert!(verifying
        .verify_strict(&changed, &Signature::from_bytes(&hex(SIGNATURE)))
        .is_err());
}

#[test]
fn profile_frames_have_the_profile_bytes() {
    let challenge: [u8; 32] = hex(CHALLENGE);
    let mut expected = vec![1, 0, 0, 32];
    expected.extend_from_slice(&challenge);
    assert_eq!(Frame::Challenge(challenge).encode().unwrap(), expected);
    assert_eq!(
        Frame::decode(&expected).unwrap(),
        Frame::Challenge(challenge)
    );
    assert_eq!(Frame::Query.encode().unwrap(), [6, 0, 0, 0]);
    assert_eq!(Frame::decode(&[6, 0, 0, 0]).unwrap(), Frame::Query);
    let close = Frame::Close(CloseReason::ProtocolViolation);
    assert_eq!(close.encode().unwrap(), [10, 0, 0, 1, 1]);
    assert_eq!(Frame::decode(&[10, 0, 0, 1, 1]).unwrap(), close);
}

#[test]
fn every_frame_kind_has_the_profile_type_size_and_sender() {
    let table = [
        (1, FrameKind::Challenge, Some(32), Sender::Server),
        (2, FrameKind::Authenticate, Some(168), Sender::Client),
        (3, FrameKind::Session, Some(40), Sender::Server),
        (4, FrameKind::Submit, None, Sender::Client),
        (5, FrameKind::Outcome, Some(41), Sender::Server),
        (6, FrameKind::Query, Some(0), Sender::Client),
        (7, FrameKind::Advanced, Some(40), Sender::Server),
        (8, FrameKind::Ping, Some(8), Sender::Server),
        (9, FrameKind::Pong, Some(8), Sender::Client),
        (10, FrameKind::Close, Some(1), Sender::Either),
    ];
    for (byte, kind, size, sender) in table {
        assert_eq!(FrameKind::from_byte(byte), Some(kind));
        assert_eq!(kind.as_byte(), byte);
        assert_eq!(kind.fixed_size(), size);
        assert_eq!(kind.sender(), sender);
    }
    assert_eq!(FrameKind::from_byte(0), None);
    assert_eq!(FrameKind::from_byte(11), None);
}

#[test]
fn every_frame_round_trips_to_the_same_bytes() {
    for frame in every_frame() {
        let bytes = frame.encode().unwrap();
        assert_eq!(bytes[0], frame.kind().as_byte());
        assert_eq!(bytes[1], 0);
        assert_eq!(
            usize::from(u16::from_be_bytes([bytes[2], bytes[3]])),
            bytes.len() - HEADER_BYTES
        );
        let decoded = Frame::decode(&bytes).unwrap();
        assert_eq!(decoded, frame);
        assert_eq!(decoded.encode().unwrap(), bytes);
    }
}

#[test]
fn fixed_frames_carry_their_exact_payload_size() {
    for frame in every_frame() {
        if let Some(size) = frame.kind().fixed_size() {
            assert_eq!(frame.encode().unwrap().len(), HEADER_BYTES + size);
        }
    }
    let submit = Frame::Submit {
        kind: REQUEST_REVOCATION,
        request: vec![1; 226],
        signature: [2; 64],
    };
    assert_eq!(submit.encode().unwrap().len(), HEADER_BYTES + 67 + 226);
}

#[test]
fn the_header_refuses_unknown_types_reserved_bytes_and_wrong_sizes() {
    assert_eq!(
        Header::parse([6, 0, 0, 0]).unwrap(),
        Header {
            kind: FrameKind::Query,
            length: 0
        }
    );
    for kind in [0, 11, 12, 255] {
        assert_eq!(Header::parse([kind, 0, 0, 0]), Err(Refused), "type {kind}");
    }
    for reserved in [1, 2, 0x80, 255] {
        assert_eq!(Header::parse([6, reserved, 0, 0]), Err(Refused));
    }
    for (kind, size) in [
        (1_u8, 32_usize),
        (2, 168),
        (3, 40),
        (5, 41),
        (6, 0),
        (7, 40),
        (8, 8),
        (9, 8),
        (10, 1),
    ] {
        for length in [size.wrapping_sub(1), size + 1] {
            if length > MAX_PAYLOAD {
                continue;
            }
            let [high, low] = (length as u16).to_be_bytes();
            assert_eq!(
                Header::parse([kind, 0, high, low]),
                Err(Refused),
                "type {kind} length {length}"
            );
        }
        let [high, low] = (size as u16).to_be_bytes();
        assert!(Header::parse([kind, 0, high, low]).is_ok());
    }
}

#[test]
fn the_header_refuses_lengths_above_the_cap_and_below_a_submit() {
    let [high, low] = (MAX_PAYLOAD as u16).to_be_bytes();
    assert!(Header::parse([4, 0, high, low]).is_ok());
    let [high, low] = (MAX_PAYLOAD as u16 + 1).to_be_bytes();
    assert_eq!(Header::parse([4, 0, high, low]), Err(Refused));
    assert_eq!(Header::parse([4, 0, 0xff, 0xff]), Err(Refused));
    assert_eq!(Header::parse([1, 0, 0xff, 0xff]), Err(Refused));
    for length in [0_u8, 1, 66] {
        assert_eq!(Header::parse([4, 0, 0, length]), Err(Refused), "{length}");
    }
    assert!(Header::parse([4, 0, 0, 67]).is_ok());
}

#[test]
fn a_submit_must_agree_with_its_own_request_length() {
    let build = |declared: u16, request: usize| {
        let mut payload = vec![REQUEST_POLICY];
        payload.extend_from_slice(&declared.to_be_bytes());
        payload.extend_from_slice(&vec![5; request]);
        payload.extend_from_slice(&[6; 64]);
        frame_bytes(4, 0, payload.len() as u16, &payload)
    };
    assert!(Frame::decode(&build(200, 200)).is_ok());
    assert_eq!(Frame::decode(&build(199, 200)), Err(Refused));
    assert_eq!(Frame::decode(&build(201, 200)), Err(Refused));
    assert_eq!(Frame::decode(&build(0, 200)), Err(Refused));
    assert_eq!(Frame::decode(&build(0xffff, 200)), Err(Refused));
}

#[test]
fn a_submit_of_an_unknown_kind_is_still_one_well_formed_frame() {
    let submit = Frame::Submit {
        kind: 77,
        request: vec![3; 10],
        signature: [4; 64],
    };
    assert_eq!(Frame::decode(&submit.encode().unwrap()).unwrap(), submit);
}

#[test]
fn the_largest_submit_fits_and_one_byte_more_does_not() {
    let fits = Frame::Submit {
        kind: REQUEST_POLICY,
        request: vec![0; MAX_PAYLOAD - 67],
        signature: [0; 64],
    };
    let bytes = fits.encode().unwrap();
    assert_eq!(bytes.len(), HEADER_BYTES + MAX_PAYLOAD);
    assert_eq!(Frame::decode(&bytes).unwrap(), fits);
    let over = Frame::Submit {
        kind: REQUEST_POLICY,
        request: vec![0; MAX_PAYLOAD - 66],
        signature: [0; 64],
    };
    assert_eq!(over.encode(), Err(Refused));
}

#[test]
fn decode_refuses_truncated_and_trailing_bytes() {
    let bytes = Frame::Challenge(hex(CHALLENGE)).encode().unwrap();
    for cut in 0..bytes.len() {
        assert_eq!(Frame::decode(&bytes[..cut]), Err(Refused), "cut {cut}");
    }
    let mut longer = bytes;
    longer.push(0);
    assert_eq!(Frame::decode(&longer), Err(Refused));
    let query = [6, 0, 0, 0, 0];
    assert_eq!(Frame::decode(&query), Err(Refused));
}

#[test]
fn from_payload_refuses_a_payload_that_is_not_the_announced_length() {
    let header = Header::parse([8, 0, 0, 8]).unwrap();
    assert_eq!(
        Frame::from_payload(header, &[0; 8]).unwrap(),
        Frame::Ping([0; 8])
    );
    assert_eq!(Frame::from_payload(header, &[0; 7]), Err(Refused));
    assert_eq!(Frame::from_payload(header, &[0; 9]), Err(Refused));
}

#[test]
fn an_authenticate_payload_refuses_anything_but_canonical_identifiers() {
    let good = Frame::Authenticate(authenticate()).encode().unwrap();
    assert!(Frame::decode(&good).is_ok());
    for (offset, byte) in [
        (HEADER_BYTES, b'8'),
        (HEADER_BYTES + 1, b'A'),
        (HEADER_BYTES + 26 + 3, b'u'),
        (HEADER_BYTES + 52 + 5, b'-'),
        (HEADER_BYTES + 78 + 25, 0xc3),
        (HEADER_BYTES + 100, 0),
    ] {
        let mut bad = good.clone();
        bad[offset] = byte;
        assert_eq!(Frame::decode(&bad), Err(Refused), "offset {offset}");
    }
    let mut signature_only = good.clone();
    signature_only[HEADER_BYTES + 104] ^= 0xff;
    assert!(Frame::decode(&signature_only).is_ok());
}

#[test]
fn an_outcome_names_one_of_the_six_result_codes() {
    let table = [
        (0, ResultCode::Admitted),
        (1, ResultCode::ExactRetry),
        (2, ResultCode::Conflict),
        (3, ResultCode::Refused),
        (4, ResultCode::Unavailable),
        (5, ResultCode::CommitUnknown),
    ];
    for (byte, code) in table {
        assert_eq!(ResultCode::from_byte(byte), Some(code));
        assert_eq!(code.as_byte(), byte);
        let mut payload = vec![byte];
        payload.extend_from_slice(&[0; 40]);
        let bytes = frame_bytes(5, 0, 41, &payload);
        let zero = Notice {
            revision: 0,
            digest: [0; 32],
        };
        let verdict = match code {
            ResultCode::Admitted => Verdict::Admitted(zero),
            ResultCode::ExactRetry => Verdict::ExactRetry(zero),
            ResultCode::Conflict => Verdict::Conflict(zero),
            ResultCode::Refused => Verdict::Refused(zero),
            ResultCode::Unavailable => Verdict::Unavailable(zero),
            ResultCode::CommitUnknown => Verdict::CommitUnknown,
        };
        assert_eq!(verdict.code(), code);
        assert_eq!(Frame::decode(&bytes).unwrap(), Frame::Outcome(verdict));
        assert_eq!(Frame::Outcome(verdict).encode().unwrap(), bytes);
    }
    for byte in [6, 7, 255] {
        assert_eq!(ResultCode::from_byte(byte), None);
        let mut payload = vec![byte];
        payload.extend_from_slice(&[0; 40]);
        assert_eq!(
            Frame::decode(&frame_bytes(5, 0, 41, &payload)),
            Err(Refused)
        );
    }
}

#[test]
fn close_codes_follow_the_profile_table_and_unknown_reads_as_a_violation() {
    let table = [
        (0, CloseReason::Normal),
        (1, CloseReason::ProtocolViolation),
        (2, CloseReason::AuthenticationRefused),
        (3, CloseReason::LimitExceeded),
        (4, CloseReason::ServerUnavailable),
        (5, CloseReason::LivenessTimeout),
    ];
    for (byte, reason) in table {
        assert_eq!(CloseReason::from_byte(byte), reason);
        assert_eq!(reason.as_byte(), byte);
    }
    for byte in [6, 7, 128, 255] {
        assert_eq!(CloseReason::from_byte(byte), CloseReason::ProtocolViolation);
        assert_eq!(
            Frame::decode(&frame_bytes(10, 0, 1, &[byte])).unwrap(),
            Frame::Close(CloseReason::ProtocolViolation)
        );
    }
}

#[test]
fn the_notice_fields_are_written_high_byte_first() {
    let session = Frame::Session(notice()).encode().unwrap();
    assert_eq!(
        &session[HEADER_BYTES..HEADER_BYTES + 8],
        &[1, 2, 3, 4, 5, 6, 7, 8]
    );
    assert_eq!(&session[HEADER_BYTES + 8..], &[0xab; 32]);
}

#[test]
fn an_outcome_with_unknown_commit_carries_a_zero_revision() {
    for offset in 0..8 {
        let mut payload = vec![5];
        payload.extend_from_slice(&[0; 40]);
        payload[1 + offset] = 1;
        assert_eq!(
            Frame::decode(&frame_bytes(5, 0, 41, &payload)),
            Err(Refused),
            "revision byte {offset}"
        );
    }
}

#[test]
fn an_outcome_with_unknown_commit_carries_a_zero_digest() {
    for offset in 0..32 {
        let mut payload = vec![5];
        payload.extend_from_slice(&[0; 40]);
        payload[9 + offset] = 0x80;
        assert_eq!(
            Frame::decode(&frame_bytes(5, 0, 41, &payload)),
            Err(Refused),
            "digest byte {offset}"
        );
    }
}

#[test]
fn other_result_codes_may_carry_any_revision_and_digest() {
    for code in 0..5 {
        let mut payload = vec![code];
        payload.extend_from_slice(&[0xff; 40]);
        assert!(Frame::decode(&frame_bytes(5, 0, 41, &payload)).is_ok());
    }
}

#[test]
fn a_commit_unknown_outcome_carries_zeros_and_decodes_back() {
    let bytes = Frame::Outcome(Verdict::CommitUnknown).encode().unwrap();
    assert_eq!(bytes[..HEADER_BYTES], [5, 0, 0, 41]);
    assert_eq!(bytes[HEADER_BYTES], 5);
    assert!(bytes[HEADER_BYTES + 1..].iter().all(|&byte| byte == 0));
    assert_eq!(
        Frame::decode(&bytes).unwrap(),
        Frame::Outcome(Verdict::CommitUnknown)
    );
}
