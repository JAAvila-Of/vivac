use super::refused_root as refused;
use crate::failure::Failure;
use ed25519_dalek::{Signer, SigningKey};
use serde::Serialize;
use sha2::{Digest, Sha256};
use vivac_team_core::signing::OrganizationAcceptance;
use vivac_team_core::transport::Pin;

pub(super) const PAYLOAD: &[u8] = b"vivac.organization-root-key.v1\0";
pub(super) const PAYLOAD_SIZE: usize = 79;
const FINGERPRINT_DOMAIN: &[u8] = b"vivac.team.organization-root.v1\0";

/// What a root package shows about itself. It is not a device receipt: a root
/// key belongs to no device, so there is no `device_id`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct PublicRootKey {
    pub credential_id: String,
    pub public_key: String,
    pub root_fingerprint: String,
    pub protection: &'static str,
    pub status: &'static str,
}

/// The authenticated 79-byte payload of a root key.
struct RootCredential<'a> {
    payload: &'a [u8],
}

impl<'a> RootCredential<'a> {
    fn parse(payload: &'a [u8]) -> Result<Self, Failure> {
        if payload.len() != PAYLOAD_SIZE || !payload.starts_with(PAYLOAD) {
            return Err(refused(
                "the protected root key payload has an unsupported size or version.",
            ));
        }
        Ok(Self { payload })
    }

    fn receipt(&self, protection: &'static str) -> PublicRootKey {
        let public = self.signing().verifying_key().to_bytes();
        PublicRootKey {
            credential_id: self.credential_id(),
            public_key: public.iter().map(|byte| format!("{byte:02x}")).collect(),
            root_fingerprint: fingerprint(&public),
            protection,
            status: "local_key_only",
        }
    }

    fn credential_id(&self) -> String {
        let offset = PAYLOAD.len();
        crate::id::encode(u128::from_be_bytes(
            self.payload[offset..offset + 16].try_into().unwrap(),
        ))
    }

    /// Signs the one message of the root key's table.
    fn sign_acceptance(&self, message: &OrganizationAcceptance) -> [u8; 64] {
        self.signing().sign(message.signed_bytes()).to_bytes()
    }

    fn signing(&self) -> SigningKey {
        SigningKey::from_bytes(self.payload[PAYLOAD_SIZE - 32..].try_into().unwrap())
    }
}

/// The public receipt of an authenticated root payload.
#[cfg(any(windows, target_os = "macos"))]
pub(super) fn receipt(payload: &[u8], protection: &'static str) -> Result<PublicRootKey, Failure> {
    Ok(RootCredential::parse(payload)?.receipt(protection))
}

/// Signs the acceptance message with the key of an authenticated payload.
#[cfg(any(windows, target_os = "macos"))]
pub(super) fn sign_acceptance(
    payload: &[u8],
    message: &OrganizationAcceptance,
) -> Result<[u8; 64], Failure> {
    Ok(RootCredential::parse(payload)?.sign_acceptance(message))
}

/// The root fingerprint of the bootstrap profile, written like the server pin.
pub(super) fn fingerprint(public_key: &[u8; 32]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(FINGERPRINT_DOMAIN);
    hasher.update(public_key);
    Pin::from_digest(hasher.finalize().into()).display()
}

#[cfg(test)]
mod tests {
    use super::super::credential;
    use super::super::team_vectors::*;
    use super::*;

    #[test]
    fn payload_requires_exact_size_and_every_marker_byte() {
        let bytes = root_payload();
        for cut in 0..bytes.len() {
            assert!(RootCredential::parse(&bytes[..cut]).is_err(), "cut {cut}");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(RootCredential::parse(&longer).is_err());
        for index in 0..PAYLOAD.len() {
            let mut changed = bytes.clone();
            changed[index] ^= 1;
            assert!(RootCredential::parse(&changed).is_err(), "marker {index}");
        }
    }

    #[test]
    fn a_device_payload_is_not_a_root_payload_and_the_reverse() {
        assert!(RootCredential::parse(&device_payload()).is_err());
        assert!(credential::receipt(&root_payload(), "test").is_err());
        // The device length under the root marker is neither.
        let mut padded = vec![0u8; 84];
        padded[..PAYLOAD.len()].copy_from_slice(PAYLOAD);
        assert!(RootCredential::parse(&padded).is_err());
        assert!(credential::receipt(&padded, "test").is_err());
    }

    #[test]
    fn the_payload_vector_of_the_contract_is_the_one_built_here() {
        let expected = concat!(
            "76697661632e6f7267616e697a6174696f6e2d726f6f742d6b65792e763100",
            "019740000000000000000000000661cd",
            "404142434445464748494a4b4c4d4e4f505152535455565758595a5b5c5d5e5f",
        );
        assert_eq!(root_payload(), hex(expected));
    }

    #[test]
    fn root_receipt_reports_the_fingerprint_and_no_device() {
        let bytes = root_payload();
        let receipt = RootCredential::parse(&bytes)
            .unwrap()
            .receipt("windows_current_user_dpapi");
        assert_eq!(
            serde_json::to_value(receipt).unwrap(),
            serde_json::json!({
                "credential_id": CREDENTIAL,
                "public_key": ROOT_PUBLIC_KEY,
                "root_fingerprint": ROOT_FINGERPRINT,
                "protection": "windows_current_user_dpapi",
                "status": "local_key_only"
            })
        );
        assert_eq!(ROOT_FINGERPRINT.len(), 64);
    }

    #[test]
    fn the_vector_seed_signs_the_acceptance_vector() {
        let bytes = root_payload();
        let credential = RootCredential::parse(&bytes).unwrap();
        let message = decode_root(&organization_acceptance());
        assert_eq!(
            credential.sign_acceptance(&message).to_vec(),
            organization_signature()
        );
    }

    #[test]
    fn the_root_key_refuses_every_device_table_message() {
        for (code, bytes, _, _) in device_messages() {
            assert!(
                OrganizationAcceptance::decode(&bytes).is_err(),
                "code {code}"
            );
        }
    }
}
