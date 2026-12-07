use ed25519_dalek::{Signer as _, SigningKey};
use vivac_team_core::transport::SESSION_MESSAGE_BYTES;
use vivac_team_core::{CredentialId, DeviceId, OrganizationId, PrincipalId};

/// Who the connection authenticates as.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Identity {
    pub organization: OrganizationId,
    pub principal: PrincipalId,
    pub device: DeviceId,
    pub credential: CredentialId,
}

/// The signer could not or would not sign.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SignerRefused;

/// Signs the session message with a device credential's Ed25519 key. The key
/// must already be unlocked: the handshake has a deadline and a person may
/// not answer in time.
pub trait DeviceSigner {
    fn sign(&self, message: &[u8; SESSION_MESSAGE_BYTES]) -> Result<[u8; 64], SignerRefused>;
}

/// A key held in memory, for tests and fixtures. A product build keeps the
/// device key in the platform's custody instead.
pub struct MemorySigner(SigningKey);

impl MemorySigner {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self(SigningKey::from_bytes(&seed))
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }
}

impl DeviceSigner for MemorySigner {
    fn sign(&self, message: &[u8; SESSION_MESSAGE_BYTES]) -> Result<[u8; 64], SignerRefused> {
        Ok(self.0.sign(message).to_bytes())
    }
}
