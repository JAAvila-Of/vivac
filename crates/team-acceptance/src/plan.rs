//! The requests a `submit` run sends.
//!
//! Every request is a signed change of version 2 that turns
//! `SetOwnAdditionalDevice` on and off, in turn, for the principal itself.
//! The policy admits it as often as asked, each time under its own operation
//! identifier, and each admission moves the revision. Projects are no use
//! here, as a state holds at most 64 of them, and a receipt is kept per
//! operation, so one state takes at most `MAX_OPERATIONS` of them.

use ed25519_dalek::{Signer, SigningKey};
use vivac_team_client::Identity;
use vivac_team_core::signed::v2::{DeviceRequestV2, V2Action};
use vivac_team_core::transport::REQUEST_POLICY;
use vivac_team_core::{OperationId, MAX_OPERATIONS};

use crate::fixture;

/// Operation numbers start here, far above every identifier the fixture uses.
pub const OPERATION_ORIGIN: u64 = 1_000_000_000_000;
/// Positions available to each device.
pub const PER_DEVICE: u64 = 1_000_000;

/// The kind byte of the `Submit` frame that carries these requests.
pub const KIND: u8 = REQUEST_POLICY;

pub struct Request {
    pub bytes: Vec<u8>,
    pub signature: [u8; 64],
}

pub fn operation_number(device: u64, index: u64) -> u64 {
    OPERATION_ORIGIN + device * PER_DEVICE + index
}

/// A sequence from `start` for `count` requests fits one state's receipts.
pub fn within_budget(start: u64, count: u64) -> bool {
    start
        .checked_add(count)
        .is_some_and(|end| end <= MAX_OPERATIONS as u64)
}

/// The request at `index` of `device`'s sequence, against `base` as the
/// revision it expects. The same inputs always give the same bytes, which is
/// what a retry after a lost answer relies on.
pub fn build(
    identity: &Identity,
    key: &SigningKey,
    device: u64,
    index: u64,
    base: u64,
) -> Result<Request, String> {
    if index >= PER_DEVICE {
        return Err("the position is outside the device's range".to_owned());
    }
    let operation = OperationId::parse(&fixture::number(operation_number(device, index)))
        .map_err(|_| "the operation number is not an identifier".to_owned())?;
    let request = DeviceRequestV2 {
        organization: identity.organization.clone(),
        actor: identity.principal.clone(),
        device: identity.device.clone(),
        credential: identity.credential.clone(),
        operation,
        base_revision: base,
        action: V2Action::SetOwnAdditionalDevice {
            principal: identity.principal.clone(),
            enabled: index & 1 == 0,
        },
    };
    let bytes = request.canonical_bytes();
    let signature = key.sign(&bytes).to_bytes();
    Ok(Request { bytes, signature })
}
