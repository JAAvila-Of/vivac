//! A client for the tests: the pinning verifier and the signed session.
//! It moves to the product when the client ships.

use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ed25519_dalek::{Signer, SigningKey};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::Resumption;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, HandshakeKind, SignatureScheme,
};
use vivac_team_core::transport::{Authenticate, Frame, Pin, Sender as Side, SessionTranscript};

use super::super::link::{Broken, Link, Wait};
use super::super::tls::{crypto, spki_pin, ALPN, ED25519_ONLY, EXPORTER_LABEL};
use crate::team_authority::{CredentialId, DeviceId, OrganizationId, PrincipalId};

#[derive(Debug)]
struct PinVerifier {
    pin: Pin,
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let refusal = || {
            rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            )
        };
        if !chain.is_empty() {
            return Err(refusal());
        }
        match spki_pin(leaf) {
            Ok(found) if found == self.pin => Ok(ServerCertVerified::assertion()),
            _ => Err(refusal()),
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _certificate: &CertificateDer<'_>,
        _signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not offered".to_owned()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, certificate, signed, &ED25519_ONLY)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        ED25519_ONLY.supported_schemes()
    }
}

pub(super) fn client_config(pin: Pin, resumption: bool, alpn: &[&[u8]]) -> Arc<ClientConfig> {
    let mut config = ClientConfig::builder_with_provider(crypto())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3 is supported")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinVerifier { pin }))
        .with_no_client_auth();
    config.resumption = if resumption {
        Resumption::in_memory_sessions(8)
    } else {
        Resumption::disabled()
    };
    config.enable_early_data = false;
    config.alpn_protocols = alpn.iter().map(|value| value.to_vec()).collect();
    Arc::new(config)
}

pub(super) enum Got {
    Frame(Frame),
    Ended(Broken),
    Silent,
}

pub(super) struct Client {
    link: Link<ClientConnection>,
    pin: Pin,
}

#[derive(Clone)]
pub(super) struct Identity {
    pub(super) organization: OrganizationId,
    pub(super) principal: PrincipalId,
    pub(super) device: DeviceId,
    pub(super) credential: CredentialId,
}

impl Client {
    pub(super) fn connect(
        address: SocketAddr,
        config: Arc<ClientConfig>,
        pin: Pin,
    ) -> Result<Self, Broken> {
        let socket = TcpStream::connect(address).map_err(|_| Broken::Lost)?;
        let _ = socket.set_nodelay(true);
        let name = ServerName::IpAddress(IpAddr::from([127, 0, 0, 1]).into());
        let tls = ClientConnection::new(config, name).map_err(|_| Broken::Lost)?;
        let mut link = Link::new(tls, socket, Side::Server, None);
        link.handshake(Instant::now() + Duration::from_secs(5))?;
        Ok(Self { link, pin })
    }

    pub(super) fn handshake_kind(&self) -> Option<HandshakeKind> {
        self.link.tls().handshake_kind()
    }

    pub(super) fn selected_alpn(&self) -> Option<Vec<u8>> {
        self.link.tls().alpn_protocol().map(<[u8]>::to_vec)
    }

    pub(super) fn exporter(&self) -> [u8; 32] {
        self.link
            .tls()
            .export_keying_material([0_u8; 32], EXPORTER_LABEL, Some(&[]))
            .expect("the handshake is complete")
    }

    pub(super) fn send(&mut self, frame: &Frame) {
        self.link.send(frame).expect("the frame is written");
    }

    pub(super) fn send_raw(&mut self, bytes: &[u8]) {
        self.link.send_raw(bytes).expect("the bytes are written");
    }

    pub(super) fn recv_within(&mut self, within: Duration) -> Got {
        match self.link.next(Some(Instant::now() + within)) {
            Ok(Wait::Frame(frame)) => Got::Frame(frame),
            Ok(Wait::Signal | Wait::Elapsed) => Got::Silent,
            Err(broken) => Got::Ended(broken),
        }
    }

    pub(super) fn recv(&mut self) -> Frame {
        match self.recv_within(Duration::from_secs(5)) {
            Got::Frame(frame) => frame,
            Got::Ended(broken) => panic!("the connection ended: {broken:?}"),
            Got::Silent => panic!("no frame arrived"),
        }
    }

    pub(super) fn challenge(&mut self) -> [u8; 32] {
        match self.recv() {
            Frame::Challenge(challenge) => challenge,
            other => panic!("expected Challenge, got {:?}", other.kind()),
        }
    }

    /// The signature the profile asks for, over the given channel and
    /// challenge, which a test may take from somewhere else on purpose.
    pub(super) fn sign(
        &self,
        who: &Identity,
        key: &SigningKey,
        exporter: &[u8; 32],
        challenge: &[u8; 32],
    ) -> [u8; 64] {
        let message = SessionTranscript {
            organization: &who.organization,
            principal: &who.principal,
            device: &who.device,
            credential: &who.credential,
            pin: &self.pin,
            channel_binding: exporter,
            challenge,
        }
        .message();
        key.sign(&message).to_bytes()
    }

    pub(super) fn authenticate_with(&mut self, who: &Identity, signature: [u8; 64]) {
        self.send(&Frame::Authenticate(Authenticate {
            organization: who.organization.clone(),
            principal: who.principal.clone(),
            device: who.device.clone(),
            credential: who.credential.clone(),
            signature,
        }));
    }

    /// `Challenge`, `Authenticate` with a correct signature, and what comes back.
    pub(super) fn authenticate(&mut self, who: &Identity, key: &SigningKey) -> Frame {
        let challenge = self.challenge();
        let signature = self.sign(who, key, &self.exporter(), &challenge);
        self.authenticate_with(who, signature);
        self.recv()
    }

    /// True once the server has said all it will say and closed.
    pub(super) fn is_closed(&mut self) -> bool {
        matches!(self.recv_within(Duration::from_secs(5)), Got::Ended(_))
    }
}

#[allow(dead_code)]
pub(super) const ALPN_VALUE: &[u8] = ALPN;
