//! A published trust fixture read from a file, for builds that run before
//! first trust exists. One line each: `organization`, `principal`,
//! `policy-admin`, and one `device <principal> <device> <credential> <key>`
//! per bound device, with the key as 64 hexadecimal digits.

use crate::durable::{FixtureRegisteredTrust, FixtureTrust};
use crate::failure::Failure;
use crate::team_authority::signed::KnownDevice;
use crate::team_authority::{CredentialId, DeviceId, OrganizationId, PrincipalId};

fn bad(line: usize, why: &str) -> Failure {
    Failure(format!("fixture trust line {line}: {why}"))
}

fn key(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0_u8; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

pub(super) fn parse(text: &str) -> Result<FixtureRegisteredTrust, Failure> {
    let mut organization = None;
    let mut principal = None;
    let mut admin = None;
    let mut devices = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            [] => {}
            ["organization", value] if organization.is_none() => {
                organization =
                    Some(OrganizationId::parse(value).map_err(|_| bad(number, "organization"))?);
            }
            ["principal", value] if principal.is_none() => {
                principal = Some(PrincipalId::parse(value).map_err(|_| bad(number, "principal"))?);
            }
            ["policy-admin", value] if admin.is_none() => {
                admin = Some(PrincipalId::parse(value).map_err(|_| bad(number, "policy-admin"))?);
            }
            ["device", holder, device, credential, public] => devices.push((
                PrincipalId::parse(holder).map_err(|_| bad(number, "device principal"))?,
                DeviceId::parse(device).map_err(|_| bad(number, "device"))?,
                CredentialId::parse(credential).map_err(|_| bad(number, "credential"))?,
                key(public).ok_or_else(|| bad(number, "key"))?,
            )),
            _ => return Err(bad(number, "not understood")),
        }
    }
    let missing =
        || Failure("fixture trust needs organization, principal and policy-admin".to_owned());
    let organization = organization.ok_or_else(missing)?;
    let initial_principal = principal.ok_or_else(missing)?;
    let policy_admin = admin.ok_or_else(missing)?;
    let mut known = Vec::with_capacity(devices.len());
    for (holder, device, credential, public) in devices {
        known.push(
            KnownDevice::new(organization.clone(), holder, device, credential, public)
                .map_err(|_| Failure("fixture trust holds an unusable device key".to_owned()))?,
        );
    }
    Ok(FixtureRegisteredTrust {
        base: FixtureTrust {
            organization,
            initial_principal,
            known,
        },
        policy_admin,
    })
}
