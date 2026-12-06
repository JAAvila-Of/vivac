//! The TLS settings the profile fixes, and the pin check built on them.

use std::sync::Arc;

use rustls::crypto::ring::{cipher_suite, kx_group};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::NoServerSessionStorage;
use rustls::{ServerConfig, SignatureScheme};
use vivac_team_core::transport::Pin;
use webpki::ring::ED25519;
use webpki::EndEntityCert;

pub(super) const ALPN: &[u8] = b"vivac-team/1";
pub(super) const EXPORTER_LABEL: &[u8] = b"EXPERIMENTAL-vivac-team-session-v1";

/// Ed25519 is the only handshake signature the profile accepts.
pub(super) static ED25519_ONLY: WebPkiSupportedAlgorithms = WebPkiSupportedAlgorithms {
    all: &[ED25519],
    mapping: &[(SignatureScheme::ED25519, &[ED25519])],
};

// The profile fixes the suites and the groups itself. Only the random
// source and the key loader come from the provider that carries the warning.
#[allow(deprecated)]
pub(super) fn crypto() -> Arc<CryptoProvider> {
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

/// No saved session state of any kind and no early data: a repeated handshake would
/// skip the pin check.
pub(super) fn server_config(
    certificate: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
) -> Result<Arc<ServerConfig>, rustls::Error> {
    let mut config = ServerConfig::builder_with_provider(crypto())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![certificate], PrivateKeyDer::Pkcs8(key))?;
    config.alpn_protocols = vec![ALPN.to_vec()];
    config.session_storage = Arc::new(NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    config.max_early_data_size = 0;
    Ok(Arc::new(config))
}

/// The pin of an X.509 chain entry: the digest of its `SubjectPublicKeyInfo`.
pub(super) fn spki_pin(certificate: &CertificateDer<'_>) -> Result<Pin, rustls::Error> {
    let parsed = EndEntityCert::try_from(certificate)
        .map_err(|_| rustls::Error::InvalidCertificate(rustls::CertificateError::BadEncoding))?;
    Ok(Pin::from_spki(parsed.subject_public_key_info().as_ref()))
}
