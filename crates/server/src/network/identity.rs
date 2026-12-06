//! The server's TLS identity: one self-signed Ed25519 X.509 chain entry and its key.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::ServerConfig;
use vivac_team_core::transport::Pin;

use super::tls;
use crate::failure::Failure;

const KEY_FILE: &str = "tls-key.der";
const CERTIFICATE_FILE: &str = "tls-cert.der";
const MAX_FILE: u64 = 4096;

pub(crate) struct Identity {
    certificate: Vec<u8>,
    key: Vec<u8>,
}

fn failure(message: &str) -> Failure {
    Failure(message.to_owned())
}

impl Identity {
    pub(crate) fn generate() -> Result<Self, Failure> {
        let key_pair = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519)
            .map_err(|_| failure("cannot generate the TLS key"))?;
        let certificate = rcgen::CertificateParams::new(Vec::<String>::new())
            .and_then(|params| params.self_signed(&key_pair))
            .map_err(|_| failure("cannot create the TLS certificate"))?;
        Ok(Self {
            certificate: certificate.der().to_vec(),
            key: key_pair.serialize_der(),
        })
    }

    pub(crate) fn pin(&self) -> Result<Pin, Failure> {
        tls::spki_pin(&CertificateDer::from(self.certificate.as_slice()))
            .map_err(|_| failure("the TLS certificate has no usable public key"))
    }

    pub(crate) fn config(&self) -> Result<Arc<ServerConfig>, Failure> {
        tls::server_config(
            CertificateDer::from(self.certificate.clone()),
            PrivatePkcs8KeyDer::from(self.key.clone()),
        )
        .map_err(|_| failure("the TLS identity does not form a valid server configuration"))
    }

    /// Writes both files and refuses to replace either.
    pub(crate) fn save(&self, directory: &Path) -> Result<(), Failure> {
        let key = directory.join(KEY_FILE);
        let certificate = directory.join(CERTIFICATE_FILE);
        create(&key, &self.key)?;
        if let Err(error) = create(&certificate, &self.certificate) {
            let _ = fs::remove_file(&key);
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn load(directory: &Path) -> Result<Self, Failure> {
        Ok(Self {
            certificate: read(&directory.join(CERTIFICATE_FILE))?,
            key: read(&directory.join(KEY_FILE))?,
        })
    }
}

fn create(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::AlreadyExists => failure("the state already has a TLS identity"),
            _ => failure("cannot write the TLS identity"),
        })?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|_| failure("cannot write the TLS identity"))
}

fn read(path: &Path) -> Result<Vec<u8>, Failure> {
    let file = fs::File::open(path).map_err(|_| failure("cannot read the TLS identity"))?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| failure("cannot read the TLS identity"))?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_FILE {
        return Err(failure("the TLS identity files are malformed"));
    }
    Ok(bytes)
}
