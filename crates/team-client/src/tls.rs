//! The TLS settings the profile fixes, and the pin check built on them.

use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::Resumption;
use rustls::crypto::ring::{cipher_suite, kx_group};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use vivac_team_core::transport::Pin;
use webpki::ring::ED25519;
use webpki::EndEntityCert;

pub(crate) const ALPN: &[u8] = b"vivac-team/1";
pub(crate) const EXPORTER_LABEL: &[u8] = b"EXPERIMENTAL-vivac-team-session-v1";

/// Ed25519 is the only handshake signature the profile accepts.
static ED25519_ONLY: WebPkiSupportedAlgorithms = WebPkiSupportedAlgorithms {
    all: &[ED25519],
    mapping: &[(SignatureScheme::ED25519, &[ED25519])],
};

// The profile fixes the suites and the groups itself. Only the random
// source and the key loader come from the provider that carries the warning.
#[allow(deprecated)]
pub(crate) fn crypto() -> Arc<CryptoProvider> {
    let ring = rustls::crypto::ring::default_provider();
    Arc::new(CryptoProvider {
        cipher_suites: vec![
            cipher_suite::TLS13_AES_128_GCM_SHA256,
            cipher_suite::TLS13_AES_256_GCM_SHA384,
            cipher_suite::TLS13_CHACHA20_POLY1305_SHA256,
        ],
        kx_groups: vec![kx_group::X25519, kx_group::SECP256R1],
        signature_verification_algorithms: ED25519_ONLY,
        secure_random: ring.secure_random,
        key_provider: ring.key_provider,
    })
}

/// The pin of an X.509 chain entry: the digest of its `SubjectPublicKeyInfo`.
pub(crate) fn spki_pin(certificate: &CertificateDer<'_>) -> Result<Pin, rustls::Error> {
    let parsed = EndEntityCert::try_from(certificate)
        .map_err(|_| rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding))?;
    Ok(Pin::from_spki(parsed.subject_public_key_info().as_ref()))
}

/// Accepts one key, whatever the X.509 entry around it says, and leaves the
/// handshake signature to the TLS library.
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

/// No saved session state and no early data: a resumed handshake would skip
/// the pin check. The two last arguments exist so the server's tests can
/// break both on purpose; the product passes `false` and the profile's value.
pub(crate) fn client_config(pin: Pin, resumption: bool, alpn: &[&[u8]]) -> Arc<ClientConfig> {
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
