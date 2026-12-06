//! The state directory: the TLS identity and the authority store.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use vivac_team_core::transport::Pin;

use super::identity::Identity;
use super::owner::Reopen;
use crate::durable::Checkpoint;
use crate::failure::Failure;

#[cfg(any(test, feature = "fixture-trust"))]
const TRUST_FILE: &str = "fixture-trust";
#[cfg(any(test, feature = "fixture-trust"))]
const STORE_DIRECTORY: &str = "store";

fn fail(message: &str) -> Failure {
    Failure(message.to_owned())
}

/// Creates the state directory when it is missing, private to its owner.
fn ensure(state: &Path) -> Result<(), Failure> {
    match fs::metadata(state) {
        Ok(found) if found.is_dir() => Ok(()),
        Ok(_) => Err(fail("the state path is not a directory")),
        Err(_) => DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(state)
            .map_err(|_| fail("cannot create the state directory")),
    }
}

/// Creates the TLS identity, and with a fixture file also the store it
/// serves. Returns the pin to hand to peers.
pub(crate) fn init(state: &Path, fixture: Option<&Path>) -> Result<Pin, Failure> {
    ensure(state)?;
    let identity = Identity::generate()?;
    let pin = identity.pin()?;
    if let Some(path) = fixture {
        create_store(state, path)?;
    }
    identity.save(state)?;
    Ok(pin)
}

#[cfg(any(test, feature = "fixture-trust"))]
fn create_store(state: &Path, fixture: &Path) -> Result<(), Failure> {
    use std::fs::File;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    use crate::durable::AuthorityStoreRegistered;

    let text =
        fs::read_to_string(fixture).map_err(|_| fail("cannot read the fixture trust file"))?;
    let trust = super::fixture::parse(&text)?;
    let directory = state.join(STORE_DIRECTORY);
    DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .map_err(|_| fail("the state already has a store"))?;
    let root = File::open(&directory).map_err(|_| fail("cannot open the store directory"))?;
    AuthorityStoreRegistered::create_new(root.into(), trust)
        .map_err(|_| fail("cannot create the authority store"))?;
    let mut copy = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(state.join(TRUST_FILE))
        .map_err(|_| fail("cannot keep the fixture trust"))?;
    copy.write_all(text.as_bytes())
        .and_then(|()| copy.sync_all())
        .map_err(|_| fail("cannot keep the fixture trust"))
}

#[cfg(not(any(test, feature = "fixture-trust")))]
fn create_store(_state: &Path, _fixture: &Path) -> Result<(), Failure> {
    Err(fail("this build cannot create a store"))
}

/// Opens the store the state holds, with the way to open it again.
#[cfg(any(test, feature = "fixture-trust"))]
pub(crate) fn open(state: &Path) -> Result<(Reopen, Checkpoint), Failure> {
    use std::fs::File;

    use crate::durable::AuthorityStoreRegistered;

    let text = fs::read_to_string(state.join(TRUST_FILE))
        .map_err(|_| fail("the state has no fixture trust; run init with one"))?;
    let trust = super::fixture::parse(&text)?;
    let directory = state.join(STORE_DIRECTORY);
    let expected = trust
        .bootstrap_checkpoint()
        .map_err(|_| fail("the fixture trust is not valid"))?;
    let open = {
        let trust = trust.clone();
        move |expected| {
            let root =
                File::open(&directory).map_err(|_| crate::durable::StoreError::Unavailable)?;
            AuthorityStoreRegistered::open_existing(root.into(), trust.clone(), expected)
        }
    };
    Ok((Box::new(open), expected))
}

#[cfg(not(any(test, feature = "fixture-trust")))]
pub(crate) fn open(_state: &Path) -> Result<(Reopen, Checkpoint), Failure> {
    Err(fail(
        "this build has no source of first trust, so it cannot open an authority store",
    ))
}
