//! One team signature on the custody endpoint, under the team signing
//! protocol in `docs/LINUX-TEAM-SIGNING.md`. The request arrives as the first
//! packet of a connection; nothing here trusts the client to have checked it.

use super::super::linux_current_admission::CurrentAdmission;
use super::super::linux_endpoint_codec::{TeamRequestFrame, TeamSignatureFrame, DEVICE_CODES};
use super::super::linux_gate::{Error, RequestOutcome};
use super::super::linux_ipc::{registration::EndpointProofConnection, ConnectedPeerContext};
use super::endpoint_identity::{
    agent_held, before, connect, exchange, identity_blob, invalid, stage_error,
    AgentIdentitiesLost, Context, Held,
};
use super::{
    peer_credentials, peer_matches, require, take_string, NativeSession, SigningIdentity,
    NATIVE_DEADLINE,
};
use ed25519_dalek::{Signature, VerifyingKey};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use vivac_team_core::signing::DeviceTeamMessage;
use vivac_team_core::{CredentialId, DeviceId};

/// The device and credential of the admission record, in the codec's types.
fn device_identity(admission: &CurrentAdmission) -> io::Result<(DeviceId, CredentialId)> {
    let (device, credential) = admission.device_identity()?;
    Ok((
        DeviceId::parse(&device).map_err(|_| invalid())?,
        CredentialId::parse(&credential).map_err(|_| invalid())?,
    ))
}

/// Decodes a request under the device table and binds the message to the
/// admission's own device and credential. The purpose code must name the
/// message's own domain: a code that names another message refuses even if
/// the bytes decode under that one.
fn decode_device_request(
    request: &TeamRequestFrame,
    device: &DeviceId,
    credential: &CredentialId,
) -> io::Result<DeviceTeamMessage> {
    require(DEVICE_CODES.contains(&request.code))?;
    let message = DeviceTeamMessage::decode(&request.message).map_err(|_| invalid())?;
    require(message.code() == request.code)?;
    message
        .clone()
        .check_self_binding(device, credential)
        .map_err(|_| invalid())?;
    Ok(message)
}

impl SigningIdentity {
    /// The native identity for one device-table team message. It requires the
    /// admission's protected comment and public key, and binds the message to
    /// the admission's device and credential; the bytes it signs are the
    /// codec's canonical bytes, never the caller's.
    pub fn for_team_device(
        blob: Vec<u8>,
        comment: Vec<u8>,
        admission: &CurrentAdmission,
        message: DeviceTeamMessage,
    ) -> io::Result<Self> {
        let record = admission.endpoint_record()?;
        require(comment == record.comment)?;
        identity_blob(&blob, &record.public_key)?;
        let (device, credential) = device_identity(admission)?;
        let bound = message
            .check_self_binding(&device, &credential)
            .map_err(|_| invalid())?;
        Ok(Self {
            blob,
            public_key: record.public_key,
            challenge: bound.signed_bytes().to_vec(),
            _comment: comment,
        })
    }
}

/// The blob and comment of the one identity in an identities answer that
/// [`agent_held`] already found to be exactly the custody key.
fn only_identity(response: &[u8]) -> io::Result<(Vec<u8>, Vec<u8>)> {
    require(response.len() >= 5 && response[0] == 12)?;
    require(u32::from_be_bytes([response[1], response[2], response[3], response[4]]) == 1)?;
    let mut input = &response[5..];
    let blob = take_string(&mut input)?.to_vec();
    let comment = take_string(&mut input)?.to_vec();
    require(input.is_empty())?;
    Ok((blob, comment))
}

impl NativeSession {
    /// Answers a team signature request received as the connection's first
    /// packet. Any refusal shuts the connection down without a reply.
    pub(crate) fn answer_team_request(
        &self,
        connection: &mut EndpointProofConnection,
        admission: CurrentAdmission,
        request: TeamRequestFrame,
        peer: ConnectedPeerContext,
        before_send: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let result = self.team_signature(connection, admission, &request, peer, before_send);
        if result.is_err() {
            connection.refuse();
        }
        result
    }

    fn team_signature(
        &self,
        connection: &mut EndpointProofConnection,
        admission: CurrentAdmission,
        request: &TeamRequestFrame,
        peer: ConnectedPeerContext,
        before_send: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        // Decoding and binding come before the native slot is taken.
        let message = device_identity(&admission)
            .and_then(|(device, credential)| decode_device_request(request, &device, &credential))
            .map_err(stage_error("team-decode"))?;
        let mut attempt = self
            .endpoint_attempt(connection.deadline())
            .map_err(stage_error("reserve-attempt"))?;
        self.consume_endpoint_attempt(&mut attempt)
            .map_err(stage_error("consume-attempt"))?;
        let mut context = Context {
            attempt,
            admission,
            peer,
            invalidated: false,
        };
        context
            .check_session(self)
            .map_err(stage_error("team-context"))?;
        let deadline = context.attempt.deadline()?;
        let resources = self.resources.as_ref().ok_or_else(invalid)?;
        // One native deadline from the connection to the agent covers the
        // identity list and the signature after it.
        let native_deadline = deadline.min(
            Instant::now()
                .checked_add(NATIVE_DEADLINE)
                .ok_or_else(invalid)?,
        );
        let response = {
            let mut check = || context.check_session(self);
            let mut agent = connect(&resources.socket, native_deadline, &mut check)
                .map_err(stage_error("team-agent-connect"))?;
            require(peer_matches(resources.peer, peer_credentials(&agent)?))
                .map_err(stage_error("team-agent-peer"))?;
            let response = exchange(&mut agent, native_deadline, &mut check)?;
            require(peer_matches(resources.peer, peer_credentials(&agent)?))
                .map_err(stage_error("team-agent-peer"))?;
            response
        };
        let record = context.admission.endpoint_record()?;
        match agent_held(&response, &record.public_key, &record.comment) {
            Held::Exact => {}
            Held::Other => {
                return Err(io::Error::new(io::ErrorKind::NotFound, AgentIdentitiesLost))
            }
            Held::Malformed => return Err(stage_error("team-agent-identity")(invalid())),
        }
        let (blob, comment) = only_identity(&response)?;
        let identity = SigningIdentity::for_team_device(blob, comment, &context.admission, message)
            .map_err(stage_error("team-agent-identity"))?;
        let (public_key, signed) = (identity.public_key, identity.challenge.clone());
        context
            .check_session(self)
            .map_err(stage_error("team-context"))?;
        before(native_deadline).map_err(stage_error("team-agent-deadline"))?;

        let gate = self.gate();
        let epoch = gate.snapshot().map_err(|_| invalid())?.epoch;
        let signer = self.signer(identity, native_deadline)?;
        let context = Arc::new(Mutex::new(context));
        let worker_context = context.clone();
        let id = gate
            .start_endpoint(move |request| {
                let eligible = || {
                    worker_context
                        .lock()
                        .map_err(|_| Error::Poisoned)?
                        .eligible_peer()
                };
                if !eligible()? {
                    return Ok(None);
                }
                // As for an endpoint proof, peer loss alone cannot interrupt
                // a native exchange once it starts; its result is dropped.
                let signature = signer.sign(request, |_| {
                    worker_context
                        .lock()
                        .map_err(|_| Error::Poisoned)?
                        .check_custody()
                        .map_err(|_| Error::LeaseInvalidated)
                })?;
                Ok(eligible()?.then_some(signature))
            })
            .map_err(|_| stage_error("team-sign")(invalid()))?;
        let outcome = gate
            .wait_request(id, deadline.saturating_duration_since(Instant::now()))
            .map_err(|error| match error {
                Error::Timeout => io::Error::from(io::ErrorKind::TimedOut),
                _ => invalid(),
            })?;
        require(outcome == RequestOutcome::Published)?;
        // Taken even if a later check fails, so the gate's slot is never kept.
        let signature = gate
            .take_ready_proof(id, epoch)
            .map_err(|_| invalid())?
            .ok_or_else(invalid)?;
        let mut context = Arc::try_unwrap(context)
            .map_err(|_| invalid())?
            .into_inner()
            .map_err(|_| invalid())?;
        context
            .check_session(self)
            .map_err(stage_error("team-validate"))?;
        VerifyingKey::from_bytes(&public_key)
            .map_err(|_| invalid())?
            .verify_strict(&signed, &Signature::from_bytes(&signature))
            .map_err(|_| stage_error("team-verify")(invalid()))?;
        let current = context.admission.endpoint_record()?;
        require(current.public_key == record.public_key && current.comment == record.comment)?;
        context
            .check_session(self)
            .map_err(stage_error("team-validate"))?;
        before(deadline).map_err(stage_error("team-deadline"))?;
        let wire = TeamSignatureFrame {
            code: request.code,
            signature,
        }
        .encode()?;
        before_send()?;
        gate.publish_endpoint_frame(id, epoch, || connection.send_signature(&wire))
            .map_err(stage_error("team-send"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wire_codes_are_the_codec_tables() {
        let device: Vec<u8> = vivac_team_core::signing::device_table()
            .iter()
            .map(|(code, _)| *code)
            .collect();
        assert_eq!(device, DEVICE_CODES.collect::<Vec<_>>());
        let root: Vec<u8> = vivac_team_core::signing::root_table()
            .iter()
            .map(|(code, _)| *code)
            .collect();
        assert_eq!(
            root,
            vec![super::super::super::linux_endpoint_codec::ROOT_CODE]
        );
    }

    use team_vectors::{
        device_messages, organization_acceptance, with_identifier, CREDENTIAL, DEVICE,
        OTHER_CREDENTIAL, OTHER_DEVICE,
    };

    // The same vectors the other custodies use. This file is also compiled
    // outside the binary's module tree, so they are included by path.
    #[allow(dead_code)]
    mod team_vectors {
        include!("../team_vectors.rs");
    }

    fn own() -> (DeviceId, CredentialId) {
        (
            DeviceId::parse(DEVICE).unwrap(),
            CredentialId::parse(CREDENTIAL).unwrap(),
        )
    }

    fn decode(code: u8, message: Vec<u8>) -> io::Result<DeviceTeamMessage> {
        let (device, credential) = own();
        decode_device_request(&TeamRequestFrame { code, message }, &device, &credential)
    }

    #[test]
    fn every_device_vector_decodes_under_its_own_code_only() {
        for (code, message, _, _) in device_messages() {
            assert_eq!(decode(code, message.clone()).unwrap().code(), code);
            for other in DEVICE_CODES.filter(|other| *other != code) {
                assert!(decode(other, message.clone()).is_err(), "{code} as {other}");
            }
            assert!(decode(16, message.clone()).is_err());
        }
    }

    #[test]
    fn a_session_message_under_the_change_code_refuses() {
        let session = device_messages()
            .into_iter()
            .find(|(code, ..)| *code == 4)
            .unwrap()
            .1;
        assert_eq!(session.len(), 222);
        assert!(decode(5, session).is_err());
    }

    #[test]
    fn a_message_naming_another_device_or_credential_refuses_before_any_native_work() {
        for (code, message, _, binding) in device_messages() {
            let Some((device_at, credential_at)) = binding else {
                continue;
            };
            for changed in [
                with_identifier(&message, device_at, OTHER_DEVICE),
                with_identifier(&message, credential_at, OTHER_CREDENTIAL),
            ] {
                assert!(decode(code, changed).is_err(), "code {code}");
            }
        }
    }

    #[test]
    fn the_root_table_and_other_domains_refuse_on_a_device_session() {
        assert!(decode(16, organization_acceptance()).is_err());
        // Under a device code the acceptance reaches dispatch, which reads
        // its full domain and finds it in no entry of the device table.
        for code in DEVICE_CODES {
            assert!(decode(code, organization_acceptance()).is_err());
        }
        let mut enrollment = b"vivac.device.enrollment-proof.v1\0".to_vec();
        enrollment.resize(120, 1);
        for code in DEVICE_CODES {
            assert!(decode(code, enrollment.clone()).is_err());
        }
    }

    #[test]
    fn a_message_one_byte_short_or_long_refuses() {
        for (code, message, _, _) in device_messages() {
            let mut short = message.clone();
            short.pop();
            assert!(decode(code, short).is_err());
            let mut long = message;
            long.push(0);
            assert!(decode(code, long).is_err());
        }
    }

    #[test]
    fn the_signed_bytes_are_the_vector_bytes() {
        let (device, credential) = own();
        for (code, message, signature, _) in device_messages() {
            let bound = decode(code, message.clone())
                .unwrap()
                .check_self_binding(&device, &credential)
                .unwrap();
            assert_eq!(bound.signed_bytes(), message.as_slice());
            let key = ed25519_dalek::SigningKey::from_bytes(&team_vectors::DEVICE_SEED);
            use ed25519_dalek::Signer;
            assert_eq!(
                key.sign(bound.signed_bytes()).to_bytes().to_vec(),
                team_vectors::hex(signature)
            );
        }
    }

    /// The first byte of a digest, commitment or pin in each message. The
    /// Linux acceptance changes these bytes and expects a signature over the
    /// changed message.
    const STILL_CANONICAL: [(u8, usize); 6] =
        [(1, 34), (2, 175), (3, 145), (4, 126), (5, 159), (6, 174)];

    #[test]
    fn a_changed_digest_still_decodes_and_binds() {
        for (code, at) in STILL_CANONICAL {
            let (_, mut message, _, _) = device_messages()
                .into_iter()
                .find(|(each, ..)| *each == code)
                .unwrap();
            message[at] ^= 0x5a;
            let decoded = decode(code, message.clone()).unwrap();
            let (device, credential) = own();
            let bound = decoded.check_self_binding(&device, &credential).unwrap();
            assert_eq!(bound.signed_bytes(), message.as_slice());
        }
    }

    #[test]
    fn only_identity_takes_the_one_blob_and_comment() {
        let mut response = vec![12, 0, 0, 0, 1];
        for field in [&b"blob"[..], b"comment"] {
            response.extend_from_slice(&(field.len() as u32).to_be_bytes());
            response.extend_from_slice(field);
        }
        assert_eq!(
            only_identity(&response).unwrap(),
            (b"blob".to_vec(), b"comment".to_vec())
        );
        response.push(0);
        assert!(only_identity(&response).is_err());
        response.pop();
        response[4] = 2;
        assert!(only_identity(&response).is_err());
    }
}
