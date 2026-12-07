//! The state directory: the TLS identity and the authority store.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use vivac_team_core::transport::Pin;

use super::identity::Identity;
use super::owner::{Reopen, Retain};
use crate::durable::Checkpoint;
use crate::failure::Failure;

#[cfg(any(test, feature = "fixture-trust"))]
const TRUST_FILE: &str = "fixture-trust";
#[cfg(any(test, feature = "fixture-trust"))]
const STORE_DIRECTORY: &str = "store";
#[cfg(any(test, feature = "fixture-trust"))]
const CHECKPOINT_FILE: &str = "checkpoint";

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
    let bootstrap = trust
        .bootstrap_checkpoint()
        .map_err(|_| fail("the fixture trust is not valid"))?;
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
        .map_err(|_| fail("cannot keep the fixture trust"))?;
    write_checkpoint(state, bootstrap).map_err(|_| fail("cannot keep the checkpoint"))
}

/// The checkpoint the last run accepted: eight bytes of revision, then the
/// digest. A missing or malformed file is not a fresh start, it is a refusal.
#[cfg(any(test, feature = "fixture-trust"))]
pub(super) fn read_checkpoint(state: &Path) -> Result<Checkpoint, Failure> {
    let bytes = fs::read(state.join(CHECKPOINT_FILE))
        .map_err(|_| fail("the state has no retained checkpoint"))?;
    if bytes.len() != 40 {
        return Err(fail("the retained checkpoint is malformed"));
    }
    Ok(Checkpoint {
        revision: u64::from_be_bytes(bytes[..8].try_into().expect("eight bytes")),
        digest: bytes[8..].try_into().expect("thirty-two bytes"),
    })
}

/// Write to a temporary file, flush it, rename it over the old one, then
/// flush the directory, so a crash leaves the old checkpoint or the new one.
#[cfg(any(test, feature = "fixture-trust"))]
pub(super) fn write_checkpoint(state: &Path, checkpoint: Checkpoint) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let mut bytes = checkpoint.revision.to_be_bytes().to_vec();
    bytes.extend_from_slice(&checkpoint.digest);
    let temporary = state.join(format!("{CHECKPOINT_FILE}.tmp"));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    fs::rename(&temporary, state.join(CHECKPOINT_FILE))?;
    fs::File::open(state)?.sync_all()
}

#[cfg(not(any(test, feature = "fixture-trust")))]
fn create_store(_state: &Path, _fixture: &Path) -> Result<(), Failure> {
    Err(fail("this build cannot create a store"))
}

/// Opens the store the state holds, with the way to open it again.
#[cfg(any(test, feature = "fixture-trust"))]
pub(crate) fn open(state: &Path) -> Result<(Reopen, Retain, Checkpoint), Failure> {
    open_as(state, true)
}

/// `open`, without the exclusive lock: for tests that change the store from
/// another connection while the owner runs.
#[cfg(test)]
pub(crate) fn open_shared(state: &Path) -> Result<(Reopen, Retain, Checkpoint), Failure> {
    open_as(state, false)
}

#[cfg(any(test, feature = "fixture-trust"))]
fn open_as(state: &Path, exclusive: bool) -> Result<(Reopen, Retain, Checkpoint), Failure> {
    use std::fs::File;

    use crate::durable::AuthorityStoreRegistered;

    let text = fs::read_to_string(state.join(TRUST_FILE))
        .map_err(|_| fail("the state has no fixture trust; run init with one"))?;
    let trust = super::fixture::parse(&text)?;
    let directory = state.join(STORE_DIRECTORY);
    trust
        .bootstrap_checkpoint()
        .map_err(|_| fail("the fixture trust is not valid"))?;
    // Opening with what an earlier run accepted is what makes an older copy
    // of the store, or a history that diverged, fail to start.
    let expected = read_checkpoint(state)?;
    let kept = state.to_owned();
    let open = {
        let trust = trust.clone();
        move |expected| {
            let root =
                File::open(&directory).map_err(|_| crate::durable::StoreError::Unavailable)?;
            if exclusive {
                AuthorityStoreRegistered::open_exclusive(root.into(), trust.clone(), expected)
            } else {
                AuthorityStoreRegistered::open_existing(root.into(), trust.clone(), expected)
            }
        }
    };
    let retain = move |checkpoint| write_checkpoint(&kept, checkpoint);
    Ok((Box::new(open), Box::new(retain), expected))
}

#[cfg(not(any(test, feature = "fixture-trust")))]
pub(crate) fn open(_state: &Path) -> Result<(Reopen, Retain, Checkpoint), Failure> {
    Err(fail(
        "this build has no source of first trust, so it cannot open an authority store",
    ))
}
