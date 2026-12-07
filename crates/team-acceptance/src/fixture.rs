//! The published fixtures: identifiers, device seeds and the trust file the
//! server reads with `init --fixture-trust`.
//!
//! The seeds are RFC 8032 section 7.1 test keys. They are public, so they
//! protect nothing and belong to no real credential.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use ed25519_dalek::SigningKey;
use vivac_team_client::Identity;
use vivac_team_core::{CredentialId, DeviceId, OrganizationId, PrincipalId};

/// How many device keys the fixture binds, all of one principal.
pub const DEVICES: u64 = 3;
/// The number of the `policy-admin` principal.
pub const PRINCIPAL: u64 = 2;
const ORGANIZATION: u64 = 1;

pub const TRUST_FILE: &str = "fixture-trust";

const PUBLISHED: [&str; DEVICES as usize] = [
    "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
    "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
    "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
];

/// An identifier made of decimal digits, which the alphabet admits.
pub fn number(value: u64) -> String {
    format!("{value:026}")
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Exactly 64 hexadecimal digits, with or without a trailing line end.
pub fn parse_seed(text: &str) -> Option<[u8; 32]> {
    let text = text.trim_end_matches(['\n', '\r']);
    if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut seed = [0_u8; 32];
    for (index, byte) in seed.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(seed)
}

/// The published seed of device `device`, counted from one.
pub fn seed(device: u64) -> Option<[u8; 32]> {
    let index = usize::try_from(device.checked_sub(1)?).ok()?;
    parse_seed(PUBLISHED.get(index)?)
}

pub fn identity(device: u64) -> Option<Identity> {
    if !(1..=DEVICES).contains(&device) {
        return None;
    }
    Some(Identity {
        organization: OrganizationId::parse(&number(ORGANIZATION)).ok()?,
        principal: PrincipalId::parse(&number(PRINCIPAL)).ok()?,
        device: DeviceId::parse(&number(100 + device)).ok()?,
        credential: CredentialId::parse(&number(200 + device)).ok()?,
    })
}

/// The file `vivac-server init --fixture-trust` reads.
pub fn trust_text() -> String {
    let mut text = format!(
        "organization {}\nprincipal {}\npolicy-admin {}\n",
        number(ORGANIZATION),
        number(PRINCIPAL),
        number(PRINCIPAL)
    );
    for device in 1..=DEVICES {
        let key = SigningKey::from_bytes(&seed(device).expect("every device has a seed"));
        text.push_str(&format!(
            "device {} {} {} {}\n",
            number(PRINCIPAL),
            number(100 + device),
            number(200 + device),
            hex(&key.verifying_key().to_bytes())
        ));
    }
    text
}

fn create(path: &Path, text: &str) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("cannot create {}: {}", path.display(), error.kind()))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("cannot write {}: {}", path.display(), error.kind()))
}

fn seed_path(directory: &Path, device: u64) -> std::path::PathBuf {
    directory.join(format!("device-{device}.seed"))
}

/// Writes the trust file and one seed file per device, never over a file
/// that is already there.
pub fn write(out: &Path) -> Result<(), String> {
    fs::create_dir_all(out)
        .map_err(|error| format!("cannot create {}: {}", out.display(), error.kind()))?;
    create(&out.join(TRUST_FILE), &trust_text())?;
    for device in 1..=DEVICES {
        let seed = seed(device).expect("every device has a seed");
        create(&seed_path(out, device), &format!("{}\n", hex(&seed)))?;
    }
    Ok(())
}

pub fn read_seed(directory: &Path, device: u64) -> Result<[u8; 32], String> {
    let path = seed_path(directory, device);
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {}", path.display(), error.kind()))?;
    parse_seed(&text).ok_or_else(|| format!("{} is not a seed", path.display()))
}
