use super::credential::{self, PAYLOAD, PAYLOAD_SIZE};
use super::root_credential::{self, PublicRootKey};
use super::{refused, rooted, PublicDeviceKey};
use crate::artifacts::{files, native};
use crate::failure::Failure;
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, File, OpenOptions, OpenOptionsExt};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, Prefix};
use std::ptr;
use vivac_team_core::signing::{DeviceTeamMessage, OrganizationAcceptance};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};
use zeroize::{Zeroize, Zeroizing};

const WRAPPER: &[u8] = b"vivac.dpapi-key.v1\0";
const ROOT_WRAPPER: &[u8] = b"vivac.dpapi-root-key.v1\0";
const MAX_FILE_SIZE: usize = 16 * 1024;
const FILE_NAME: &str = "device-key.bin";
const ROOT_FILE_NAME: &str = "organization-root-key.bin";
const PROTECTION: &str = "windows_current_user_dpapi";

/// What tells one package kind from the other: the wrapper that also serves as the
/// DPAPI entropy, and the single member the directory may hold.
struct Profile {
    wrapper: &'static [u8],
    member: &'static str,
}

const DEVICE: Profile = Profile {
    wrapper: WRAPPER,
    member: FILE_NAME,
};
const ROOT: Profile = Profile {
    wrapper: ROOT_WRAPPER,
    member: ROOT_FILE_NAME,
};

pub(super) fn create(path: &Path) -> Result<PublicDeviceKey, Failure> {
    create_with_entropy(path, |bytes| {
        getrandom::getrandom(bytes)
            .map_err(|_| refused("operating-system randomness is unavailable."))
    })
}

fn create_with_entropy(
    path: &Path,
    entropy: impl FnOnce(&mut [u8]) -> Result<(), Failure>,
) -> Result<PublicDeviceKey, Failure> {
    create_package(path, &DEVICE, || {
        let mut payload = Zeroizing::new(vec![0u8; PAYLOAD_SIZE]);
        payload[..PAYLOAD.len()].copy_from_slice(PAYLOAD);
        entropy(&mut payload[PAYLOAD.len()..])?;
        let receipt = public_identity(&payload)?;
        Ok((payload, receipt))
    })
}

pub(super) fn create_root(path: &Path) -> Result<PublicRootKey, Failure> {
    create_root_with_entropy(path, |bytes| {
        getrandom::getrandom(bytes)
            .map_err(|_| refused("operating-system randomness is unavailable."))
    })
    .map_err(rooted)
}

fn create_root_with_entropy(
    path: &Path,
    entropy: impl FnOnce(&mut [u8]) -> Result<(), Failure>,
) -> Result<PublicRootKey, Failure> {
    create_package(path, &ROOT, || {
        let mut payload = Zeroizing::new(vec![0u8; root_credential::PAYLOAD_SIZE]);
        payload[..root_credential::PAYLOAD.len()].copy_from_slice(root_credential::PAYLOAD);
        entropy(&mut payload[root_credential::PAYLOAD.len()..])?;
        let receipt = root_credential::receipt(&payload, PROTECTION)?;
        Ok((payload, receipt))
    })
}

fn create_package<R>(
    path: &Path,
    profile: &Profile,
    build: impl FnOnce() -> Result<(Zeroizing<Vec<u8>>, R), Failure>,
) -> Result<R, Failure> {
    validate_location(path)?;
    let parent_path = path
        .parent()
        .ok_or_else(|| refused("a parent directory is required."))?;
    let (parent, name) = crate::backup::destination(path)?;
    let (payload, receipt) = build()?;
    let protected = protect(&payload, profile.wrapper)?;
    let wrapped = wrap(profile, &protected)?;
    recheck_parent(parent_path, &parent)?;
    let mut preparation = native::Preparation::new(&parent)?;
    native::verify_private_directory(&preparation.dir)?;
    let mut file = native::create_private_file(&preparation.dir, profile.member)?;
    let identity = file_identity(&file)?;
    native::verify_private_file(&file)?;
    file.write_all(&wrapped)?;
    file.sync_all()?;
    verify_file(&file, identity, wrapped.len() as u64)?;
    drop(file);
    let mut file = open_key(&preparation.dir, profile)?;
    verify_file(&file, identity, wrapped.len() as u64)?;
    verify_contents(&mut file, &wrapped)?;
    native::sync_preparation(&preparation.dir)?;
    recheck_parent(parent_path, &parent)?;
    native::verify_private_directory(&preparation.dir)?;
    verify_file(&file, identity, wrapped.len() as u64)?;
    verify_file(
        &open_key(&preparation.dir, profile)?,
        identity,
        wrapped.len() as u64,
    )?;
    verify_members(&preparation.dir, profile)?;
    drop(file);
    preparation.publish(&parent, &name)?;
    let mut file = open_key(&preparation.dir, profile)?;
    verify_file(&file, identity, wrapped.len() as u64)?;
    verify_contents(&mut file, &wrapped)?;
    verify_file(
        &open_key(&preparation.dir, profile)?,
        identity,
        wrapped.len() as u64,
    )?;
    recheck_parent(parent_path, &parent)?;
    verify_file(&file, identity, wrapped.len() as u64)?;
    native::verify_private_directory(&preparation.dir)?;
    verify_members(&preparation.dir, profile)?;
    native::verify_named_directory(&parent, &name, &preparation.dir)?;
    Ok(receipt)
}

pub(super) fn show(path: &Path) -> Result<PublicDeviceKey, Failure> {
    load_payload(path, &DEVICE, |payload| {
        credential::receipt(payload, PROTECTION)
    })
}

pub(super) fn show_root(path: &Path) -> Result<PublicRootKey, Failure> {
    load_payload(path, &ROOT, |payload| {
        root_credential::receipt(payload, PROTECTION)
    })
    .map_err(rooted)
}

/// Signs a team message with the device key at `path`. The binding to the
/// key's own device and credential is checked against the payload DPAPI returns.
pub(super) fn sign_team(path: &Path, message: DeviceTeamMessage) -> Result<[u8; 64], Failure> {
    load_payload(path, &DEVICE, |payload| {
        credential::sign_team(payload, message)
    })
}

/// Signs the acceptance message with the root key at `path`.
pub(super) fn sign_organization_acceptance(
    path: &Path,
    message: &OrganizationAcceptance,
) -> Result<[u8; 64], Failure> {
    load_payload(path, &ROOT, |payload| {
        root_credential::sign_acceptance(payload, message)
    })
    .map_err(rooted)
}

fn load_payload<R>(
    path: &Path,
    profile: &Profile,
    use_payload: impl FnOnce(&[u8]) -> Result<R, Failure>,
) -> Result<R, Failure> {
    validate_location(path)?;
    check_ancestry(&path.canonicalize()?)?;
    let parent_path = path
        .parent()
        .ok_or_else(|| refused("a parent directory is required."))?;
    let name = path
        .file_name()
        .ok_or_else(|| refused("a directory name is required."))?;
    let parent = files::open_root(parent_path)?;
    let directory = parent.open_dir_nofollow(name)?;
    native::verify_private_directory(&directory)?;
    verify_members(&directory, profile)?;
    let mut file = open_key(&directory, profile)?;
    let size = file.metadata()?.len();
    if size > MAX_FILE_SIZE as u64 {
        return Err(refused("the protected key exceeds its size limit."));
    }
    let identity = file_identity(&file)?;
    verify_file(&file, identity, size)?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(size as usize));
    (&mut file)
        .take(MAX_FILE_SIZE as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() != size as usize {
        return Err(refused("the protected key changed while being read."));
    }
    let protected = unwrap(profile, &bytes)?;
    let payload = unprotect(protected, profile.wrapper)?;
    let result = use_payload(&payload)?;
    verify_file(&file, identity, size)?;
    let current = open_key(&directory, profile)?;
    verify_file(&current, identity, size)?;
    verify_members(&directory, profile)?;
    native::verify_private_directory(&directory)?;
    recheck_parent(parent_path, &parent)?;
    native::same_directory(&directory, &parent.open_dir_nofollow(name)?)?;
    Ok(result)
}

pub(super) fn prove(
    path: &Path,
    challenge: &super::proof::Challenge,
    now: u64,
) -> Result<super::proof::Proof, Failure> {
    challenge.validate(now)?;
    load_payload(path, &DEVICE, |payload| {
        credential::prove(payload, challenge, now)
    })
}

fn validate_location(path: &Path) -> Result<(), Failure> {
    if !path.is_absolute() {
        return Err(refused("an explicit absolute directory is required."));
    }
    let drive = match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(drive) => drive,
            _ => return Err(refused("key storage requires a local drive path.")),
        },
        _ => return Err(refused("key storage requires a local drive path.")),
    };
    let root = [u16::from(drive), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: the drive root is a retained, terminated UTF-16 string.
    let drive_type =
        unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) };
    if !local_drive_type(drive_type) {
        return Err(refused("key storage requires an available local drive."));
    }
    let device = [u16::from(drive), u16::from(b':'), 0];
    let mut target = [0u16; 1024];
    // SAFETY: both UTF-16 buffers are retained and the output length is exact.
    let count = unsafe {
        windows_sys::Win32::Storage::FileSystem::QueryDosDeviceW(
            device.as_ptr(),
            target.as_mut_ptr(),
            target.len() as u32,
        )
    };
    if count == 0 {
        return Err(refused("the local drive mapping could not be verified."));
    }
    let end = target
        .iter()
        .position(|value| *value == 0)
        .ok_or_else(|| refused("the local drive mapping is invalid."))?;
    let target = String::from_utf16(&target[..end])
        .map_err(|_| refused("the local drive mapping is invalid."))?;
    if !native_drive_target(&target) {
        return Err(refused("key storage cannot use a substituted drive alias."));
    }
    check_ancestry(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| refused("a parent directory is required."))?;
    check_ancestry(&parent.canonicalize()?)
}

fn local_drive_type(kind: u32) -> bool {
    matches!(kind, 2 | 3 | 6)
}

fn native_drive_target(target: &str) -> bool {
    target.starts_with(r"\Device\")
}

fn check_ancestry(path: &Path) -> Result<(), Failure> {
    if path.components().any(|part| match part {
        Component::Normal(value) => {
            let value = value.to_string_lossy();
            let value = value.trim_end_matches(['.', ' ']);
            value.eq_ignore_ascii_case(".vivac") || value.eq_ignore_ascii_case(".git")
        }
        Component::ParentDir => true,
        _ => false,
    }) {
        return Err(refused(
            "key storage must stay outside .git and .vivac directories and parent traversal.",
        ));
    }
    for ancestor in path.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    return Err(refused(
                        "key storage cannot traverse links or reparse points.",
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        match std::fs::symlink_metadata(ancestor.join(".git")) {
            Ok(_) => return Err(refused("key storage must stay outside Git working trees.")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn recheck_parent(path: &Path, retained: &Dir) -> Result<(), Failure> {
    check_ancestry(path)?;
    check_ancestry(&path.canonicalize()?)?;
    native::same_directory(retained, &files::open_root(path)?)
}

fn verify_members(directory: &Dir, profile: &Profile) -> Result<(), Failure> {
    let mut entries = directory.entries()?;
    let entry = entries
        .next()
        .ok_or_else(|| refused("the protected key is missing."))??;
    if entry.file_name() != profile.member || entries.next().is_some() {
        return Err(refused("the key directory contains unexpected members."));
    }
    Ok(())
}

fn open_key(directory: &Dir, profile: &Profile) -> Result<File, Failure> {
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
    let checked = files::regular(directory, profile.member)?;
    let identity = file_identity(&checked)?;
    let mut options = OpenOptions::new();
    options
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .follow(FollowSymlinks::No);
    let file = directory.open_with(profile.member, &options)?;
    verify_file(&file, identity, checked.metadata()?.len())?;
    Ok(file)
}

fn verify_contents(file: &mut File, expected: &[u8]) -> Result<(), Failure> {
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(expected.len()));
    file.take(MAX_FILE_SIZE as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.as_slice() != expected {
        return Err(refused(
            "the protected key bytes changed during the operation.",
        ));
    }
    Ok(())
}

fn verify_file(file: &File, identity: (u64, [u8; 16]), size: u64) -> Result<(), Failure> {
    let metadata = file.metadata()?;
    files::reject_link(&metadata)?;
    files::require_single_link(file)?;
    native::verify_private_file(file)?;
    if !metadata.is_file() || metadata.len() != size || file_identity(file)? != identity {
        return Err(refused(
            "the protected key file changed during the operation.",
        ));
    }
    Ok(())
}

fn file_identity(file: &File) -> Result<(u64, [u8; 16]), Failure> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO,
    };
    let mut information = FILE_ID_INFO::default();
    // SAFETY: the owned handle and correctly sized output buffer remain live.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&mut information as *mut FILE_ID_INFO).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok((
        information.VolumeSerialNumber,
        information.FileId.Identifier,
    ))
}

fn public_identity(payload: &[u8]) -> Result<PublicDeviceKey, Failure> {
    credential::receipt(payload, PROTECTION)
}

fn wrap(profile: &Profile, protected: &[u8]) -> Result<Zeroizing<Vec<u8>>, Failure> {
    let wrapper = profile.wrapper;
    if protected.is_empty() || wrapper.len() + 4 + protected.len() > MAX_FILE_SIZE {
        return Err(refused("the protected key exceeds its size limit."));
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(wrapper.len() + 4 + protected.len()));
    bytes.extend_from_slice(wrapper);
    bytes.extend_from_slice(&(protected.len() as u32).to_be_bytes());
    bytes.extend_from_slice(protected);
    Ok(bytes)
}

fn unwrap<'a>(profile: &Profile, bytes: &'a [u8]) -> Result<&'a [u8], Failure> {
    let wrapper = profile.wrapper;
    if bytes.len() > MAX_FILE_SIZE || bytes.len() < wrapper.len() + 4 || !bytes.starts_with(wrapper)
    {
        return Err(refused(
            "the protected key wrapper has an unsupported size or version.",
        ));
    }
    let size =
        u32::from_be_bytes(bytes[wrapper.len()..wrapper.len() + 4].try_into().unwrap()) as usize;
    let total = (wrapper.len() + 4).checked_add(size);
    if size == 0 || size > MAX_FILE_SIZE - wrapper.len() - 4 || total != Some(bytes.len()) {
        return Err(refused("the protected key wrapper length is invalid."));
    }
    Ok(&bytes[wrapper.len() + 4..])
}

struct DpapiAllocation(CRYPT_INTEGER_BLOB);

impl Drop for DpapiAllocation {
    fn drop(&mut self) {
        if !self.0.pbData.is_null() {
            // SAFETY: DPAPI owns this output allocation until `LocalFree`. Clear
            // its full reported length before returning it to the native heap.
            unsafe {
                std::slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                LocalFree(self.0.pbData.cast());
            }
        }
    }
}

fn protect(bytes: &[u8], entropy: &[u8]) -> Result<Zeroizing<Vec<u8>>, Failure> {
    crypt(bytes, entropy, true)
}

fn unprotect(bytes: &[u8], entropy: &[u8]) -> Result<Zeroizing<Vec<u8>>, Failure> {
    crypt(bytes, entropy, false)
}

fn crypt(bytes: &[u8], entropy: &[u8], encrypt: bool) -> Result<Zeroizing<Vec<u8>>, Failure> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: entropy.len() as u32,
        pbData: entropy.as_ptr().cast_mut(),
    };
    let mut output = DpapiAllocation(CRYPT_INTEGER_BLOB::default());
    // SAFETY: DPAPI reads the retained input and entropy slices. Optional
    // arguments are null; the flags forbid prompts and the output is owned.
    let result = unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                ptr::null(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )
        }
    };
    if result == 0 {
        return Err(refused("Windows current-user key protection failed."));
    }
    if output.0.pbData.is_null() || output.0.cbData == 0 || output.0.cbData as usize > MAX_FILE_SIZE
    {
        return Err(refused("Windows returned an invalid protected key size."));
    }
    // SAFETY: successful DPAPI output owns this many initialized bytes. The
    // native allocation is cleared by its owner after the guarded copy.
    Ok(Zeroizing::new(
        unsafe { std::slice::from_raw_parts(output.0.pbData, output.0.cbData as usize) }.to_vec(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_policy_rejects_remote_unknown_and_substituted_targets() {
        for kind in [0, 1, 4, 5, 7, u32::MAX] {
            assert!(!local_drive_type(kind));
        }
        for kind in [2, 3, 6] {
            assert!(local_drive_type(kind));
        }
        assert!(native_drive_target(r"\Device\HarddiskVolume4"));
        assert!(!native_drive_target(r"\DeviceAlias\volume"));
        assert!(!native_drive_target(r"\??\C:\project"));
        assert!(!native_drive_target(r"\DosDevices\C:\project"));
        assert!(!native_drive_target(""));
    }

    #[test]
    fn protected_packages_reload_and_are_distinct() {
        let parent = std::env::temp_dir().join(format!("vivac-device-key-{}", crate::id::ulid()));
        std::fs::create_dir(&parent).unwrap();
        let first = parent.join("first");
        let second = parent.join("second");
        let receipt = create(&first).unwrap();
        assert_eq!(receipt, show(&first).unwrap());
        let other = create(&second).unwrap();
        assert_ne!(receipt.device_id, other.device_id);
        assert_ne!(receipt.credential_id, other.credential_id);
        assert_ne!(receipt.public_key, other.public_key);
        assert!(create(&first).is_err());
        let temporary = std::env::temp_dir().canonicalize().unwrap();
        let target = parent.canonicalize().unwrap();
        assert!(target.starts_with(&temporary) && target != temporary);
        std::fs::remove_dir_all(target).unwrap();
    }

    #[test]
    fn package_changes_during_key_use_refuse_the_result() {
        let parent = std::env::temp_dir().join(format!("vivac-device-key-{}", crate::id::ulid()));
        std::fs::create_dir(&parent).unwrap();
        let path = parent.join("key");
        create(&path).unwrap();
        let result = load_payload(&path, &DEVICE, |payload| {
            std::fs::write(path.join("unexpected"), b"synthetic test member")?;
            credential::receipt(payload, PROTECTION)
        });
        let temporary = std::env::temp_dir().canonicalize().unwrap();
        let target = parent.canonicalize().unwrap();
        assert!(target.starts_with(&temporary) && target != temporary);
        std::fs::remove_dir_all(target).unwrap();
        assert!(result.is_err());
    }

    #[test]
    fn stored_ciphertext_hides_the_seed_and_checks_bytes_and_identity() {
        let parent = std::env::temp_dir().join(format!("vivac-device-key-{}", crate::id::ulid()));
        std::fs::create_dir(&parent).unwrap();
        let path = parent.join("key");
        let mut payload = Zeroizing::new([0u8; PAYLOAD_SIZE]);
        payload[..PAYLOAD.len()].copy_from_slice(PAYLOAD);
        payload[PAYLOAD.len()..PAYLOAD.len() + 16].fill(0x11);
        payload[PAYLOAD.len() + 16..PAYLOAD.len() + 32].fill(0x22);
        payload[PAYLOAD.len() + 32..].fill(0x33);
        let receipt = create_with_entropy(&path, |bytes| {
            bytes.copy_from_slice(&payload[PAYLOAD.len()..]);
            Ok(())
        })
        .unwrap();
        assert_eq!(receipt, public_identity(&payload[..]).unwrap());
        let stored = std::fs::read(path.join(FILE_NAME)).unwrap();
        assert!(stored
            .windows(32)
            .all(|part| part != &payload[PAYLOAD_SIZE - 32..]));
        let directory = files::open_root(&path).unwrap();
        let mut file = open_key(&directory, &DEVICE).unwrap();
        verify_contents(&mut file, &stored).unwrap();
        assert!(verify_contents(&mut file, b"different protected bytes").is_err());
        let (volume, identifier) = file_identity(&file).unwrap();
        assert!(verify_file(&file, (volume ^ 1, identifier), stored.len() as u64).is_err());
        assert!(verify_file(&file, (volume, identifier), stored.len() as u64 + 1).is_err());
        drop(file);
        drop(directory);
        let temporary = std::env::temp_dir().canonicalize().unwrap();
        let target = parent.canonicalize().unwrap();
        assert!(target.starts_with(&temporary) && target != temporary);
        std::fs::remove_dir_all(target).unwrap();
    }

    #[test]
    fn entropy_failure_creates_nothing() {
        let parent = std::env::temp_dir().join(format!("vivac-device-key-{}", crate::id::ulid()));
        std::fs::create_dir(&parent).unwrap();
        assert!(create_with_entropy(&parent.join("key"), |_| Err(refused(
            "test entropy failure"
        )))
        .is_err());
        assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0);
        std::fs::remove_dir(&parent).unwrap();
    }

    #[test]
    fn protected_payload_roundtrip_and_refusals() {
        let mut payload = Zeroizing::new([0x39; PAYLOAD_SIZE]);
        payload[..PAYLOAD.len()].copy_from_slice(PAYLOAD);
        let protected = protect(&payload[..], WRAPPER).unwrap();
        assert!(protected
            .windows(32)
            .all(|part| part != &payload[PAYLOAD_SIZE - 32..]));
        let bytes = wrap(&DEVICE, &protected).unwrap();
        let decoded = unprotect(unwrap(&DEVICE, &bytes).unwrap(), WRAPPER).unwrap();
        assert_eq!(&decoded[..], &payload[..]);
        assert!(public_identity(&decoded).is_ok());
        assert!(unprotect(&protected, b"foreign entropy").is_err());
        assert!(unprotect(&protected[..protected.len() / 2], WRAPPER).is_err());
        let mut changed = protected.clone();
        let last = changed.len() - 1;
        changed[last] ^= 0x80;
        assert!(unprotect(&changed, WRAPPER).is_err());
        for cut in 0..bytes.len() {
            assert!(unwrap(&DEVICE, &bytes[..cut]).is_err());
        }
        let mut invalid = bytes.clone();
        invalid[0] ^= 1;
        assert!(unwrap(&DEVICE, &invalid).is_err());
        let oversized = vec![0; MAX_FILE_SIZE + 1];
        assert!(unwrap(&DEVICE, &oversized).is_err());
        assert!(public_identity(&payload[..PAYLOAD_SIZE - 1]).is_err());
        payload[0] ^= 1;
        assert!(public_identity(&payload[..]).is_err());
    }

    use super::super::team_vectors as vectors;

    fn temporary_parent() -> std::path::PathBuf {
        let parent = std::env::temp_dir().join(format!("vivac-root-key-{}", crate::id::ulid()));
        std::fs::create_dir(&parent).unwrap();
        parent
    }

    fn remove(parent: &Path) {
        let temporary = std::env::temp_dir().canonicalize().unwrap();
        let target = parent.canonicalize().unwrap();
        assert!(target.starts_with(&temporary) && target != temporary);
        std::fs::remove_dir_all(target).unwrap();
    }

    fn members(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// A package of `profile` holding any payload under the profile's entropy.
    fn package_with(path: &Path, profile: &Profile, payload: &[u8]) {
        create_package(path, profile, || Ok((Zeroizing::new(payload.to_vec()), ()))).unwrap();
    }

    fn vector_device(path: &Path) -> PublicDeviceKey {
        create_with_entropy(path, |bytes| {
            bytes.copy_from_slice(&vectors::device_payload()[PAYLOAD.len()..]);
            Ok(())
        })
        .unwrap()
    }

    fn vector_root(path: &Path) -> PublicRootKey {
        create_root_with_entropy(path, |bytes| {
            bytes.copy_from_slice(&vectors::root_payload()[root_credential::PAYLOAD.len()..]);
            Ok(())
        })
        .unwrap()
    }

    #[test]
    fn root_package_has_one_member_and_the_contract_wrapper() {
        let parent = temporary_parent();
        let path = parent.join("root");
        let receipt = vector_root(&path);
        assert_eq!(receipt.public_key, vectors::ROOT_PUBLIC_KEY);
        assert_eq!(receipt.root_fingerprint, vectors::ROOT_FINGERPRINT);
        assert_eq!(receipt.credential_id, vectors::CREDENTIAL);
        assert_eq!(receipt.protection, "windows_current_user_dpapi");
        assert_eq!(receipt.status, "local_key_only");
        assert_eq!(receipt, show_root(&path).unwrap());
        assert_eq!(members(&path), ["organization-root-key.bin"]);
        let stored = std::fs::read(path.join(ROOT_FILE_NAME)).unwrap();
        assert!(stored.len() <= MAX_FILE_SIZE);
        assert_eq!(ROOT_WRAPPER.len(), 24);
        assert!(stored.starts_with(b"vivac.dpapi-root-key.v1\0"));
        let length = u32::from_be_bytes(stored[24..28].try_into().unwrap()) as usize;
        assert_eq!(stored.len(), 28 + length);
        assert!(stored.windows(32).all(|part| part != vectors::ROOT_SEED));
        assert!(create_root(&path).is_err());
        let other = create_root(&parent.join("other")).unwrap();
        assert_ne!(receipt.credential_id, other.credential_id);
        assert_ne!(receipt.public_key, other.public_key);
        remove(&parent);
    }

    #[test]
    fn real_dpapi_root_signature_matches_the_vector() {
        let parent = temporary_parent();
        let path = parent.join("root");
        vector_root(&path);
        let message = vectors::decode_root(&vectors::organization_acceptance());
        let signature = sign_organization_acceptance(&path, &message).unwrap();
        assert_eq!(signature.to_vec(), vectors::organization_signature());
        remove(&parent);
    }

    #[test]
    fn real_dpapi_device_key_signs_every_team_vector_and_binds_itself() {
        let parent = temporary_parent();
        let path = parent.join("device");
        let receipt = vector_device(&path);
        assert_eq!(receipt.device_id, vectors::DEVICE);
        for (code, message, signature, offsets) in vectors::device_messages() {
            let signed = sign_team(&path, vectors::decode_device(&message)).unwrap();
            assert_eq!(signed.to_vec(), vectors::hex(signature), "code {code}");
            if let Some((device, credential)) = offsets {
                for (at, other) in [
                    (device, vectors::OTHER_DEVICE),
                    (credential, vectors::OTHER_CREDENTIAL),
                ] {
                    let changed = vectors::with_identifier(&message, at, other);
                    let decoded = vectors::decode_device(&changed);
                    assert!(sign_team(&path, decoded).is_err(), "code {code}");
                }
            }
        }
        remove(&parent);
    }

    /// The text of a refusal, to check why a loader said no.
    fn reason<T>(result: Result<T, Failure>) -> String {
        match result {
            Err(Failure::Usage(message)) => message,
            Err(other) => panic!("unexpected failure kind: {other:?}"),
            Ok(_) => panic!("the loader accepted a package it must refuse"),
        }
    }

    const WRAPPER_REASON: &str = "wrapper has an unsupported size or version";
    const ENTROPY_REASON: &str = "key protection failed";
    const PAYLOAD_REASON: &str = "payload has an unsupported size or version";
    const MEMBERS_REASON: &str = "unexpected members";

    fn root_dir_for_device(parent: &Path) -> std::path::PathBuf {
        let root = parent.join("root-for-device");
        vector_root(&root);
        root
    }

    #[test]
    fn each_loader_refuses_the_other_kinds_package_for_the_member() {
        let parent = temporary_parent();
        let device = parent.join("device");
        let root = parent.join("root");
        vector_device(&device);
        vector_root(&root);
        assert!(reason(show(&root)).contains(MEMBERS_REASON));
        assert!(reason(show_root(&device)).contains(MEMBERS_REASON));
        let session = vectors::decode_device(&vectors::device_messages()[3].1);
        assert!(reason(sign_team(&root, session.clone())).contains(MEMBERS_REASON));
        let acceptance = vectors::decode_root(&vectors::organization_acceptance());
        assert!(reason(sign_organization_acceptance(&device, &acceptance)).contains(MEMBERS_REASON));
        // A directory with both members is neither package.
        std::fs::copy(device.join(FILE_NAME), root.join(FILE_NAME)).unwrap();
        assert!(reason(show_root(&root)).contains(MEMBERS_REASON));
        std::fs::copy(root.join(ROOT_FILE_NAME), device.join(ROOT_FILE_NAME)).unwrap();
        assert!(reason(show(&device)).contains(MEMBERS_REASON));
        remove(&parent);
    }

    #[test]
    fn a_root_file_renamed_as_the_device_member_fails_at_the_wrapper_and_the_reverse() {
        let parent = temporary_parent();
        // The packages are private directories made by the package rules, so
        // the loader reaches the wrapper instead of stopping at privacy. Only
        // the member's name changes, inside the private directory.
        let renamed = parent.join("renamed");
        vector_root(&renamed);
        std::fs::rename(renamed.join(ROOT_FILE_NAME), renamed.join(FILE_NAME)).unwrap();
        assert_eq!(members(&renamed), ["device-key.bin"]);
        assert!(reason(show(&renamed)).contains(WRAPPER_REASON));
        let reverse = parent.join("reverse");
        vector_device(&reverse);
        std::fs::rename(reverse.join(FILE_NAME), reverse.join(ROOT_FILE_NAME)).unwrap();
        assert!(reason(show_root(&reverse)).contains(WRAPPER_REASON));
        remove(&parent);
    }

    #[test]
    fn a_foreign_blob_under_the_right_wrapper_fails_at_the_entropy_and_then_the_payload() {
        let parent = temporary_parent();
        // Wrapper right, entropy wrong: the root blob under the device wrapper.
        let entropy = parent.join("entropy");
        vector_root(&entropy);
        let root_file = std::fs::read(entropy.join(ROOT_FILE_NAME)).unwrap();
        let blob = unwrap(&ROOT, &root_file).unwrap().to_vec();
        std::fs::write(
            entropy.join(ROOT_FILE_NAME),
            &wrap(&DEVICE, &blob).unwrap()[..],
        )
        .unwrap();
        std::fs::rename(entropy.join(ROOT_FILE_NAME), entropy.join(FILE_NAME)).unwrap();
        assert!(reason(show(&entropy)).contains(ENTROPY_REASON));
        // Wrapper and entropy right, payload of the other kind.
        let device_payload = Zeroizing::new(vectors::device_payload());
        let root_payload = Zeroizing::new(vectors::root_payload());
        let in_root = parent.join("device-payload-in-root");
        package_with(&in_root, &ROOT, &device_payload);
        assert!(reason(show_root(&in_root)).contains(PAYLOAD_REASON));
        let in_device = parent.join("root-payload-in-device");
        package_with(&in_device, &DEVICE, &root_payload);
        assert!(reason(show(&in_device)).contains(PAYLOAD_REASON));
        remove(&parent);
    }

    #[test]
    fn root_refusals_name_the_root_key() {
        let parent = temporary_parent();
        let device = parent.join("device");
        vector_device(&device);
        assert!(reason(show_root(&device)).starts_with("  Root key refused:"));
        assert!(reason(show(&root_dir_for_device(&parent))).starts_with("  Device key refused:"));
        remove(&parent);
    }

    #[test]
    fn the_wrapper_entropy_and_payload_checks_each_refuse_at_function_level() {
        let root_payload = Zeroizing::new(vectors::root_payload());
        let device_payload = Zeroizing::new(vectors::device_payload());
        let root_blob = protect(&root_payload, ROOT_WRAPPER).unwrap();
        let device_blob = protect(&device_payload, WRAPPER).unwrap();
        let root_file = wrap(&ROOT, &root_blob).unwrap();
        let device_file = wrap(&DEVICE, &device_blob).unwrap();
        assert!(unwrap(&DEVICE, &root_file).is_err());
        assert!(unwrap(&ROOT, &device_file).is_err());
        assert!(unprotect(&root_blob, WRAPPER).is_err());
        assert!(unprotect(&device_blob, ROOT_WRAPPER).is_err());
    }

    #[test]
    fn root_wrapper_refuses_every_truncation_and_oversize() {
        let blob = protect(&vectors::root_payload(), ROOT_WRAPPER).unwrap();
        let bytes = wrap(&ROOT, &blob).unwrap();
        assert_eq!(unwrap(&ROOT, &bytes).unwrap(), &blob[..]);
        for cut in 0..bytes.len() {
            assert!(unwrap(&ROOT, &bytes[..cut]).is_err());
        }
        let mut longer = bytes.to_vec();
        longer.push(0);
        assert!(unwrap(&ROOT, &longer).is_err());
        assert!(wrap(&ROOT, &vec![1; MAX_FILE_SIZE]).is_err());
        assert!(wrap(&ROOT, &[]).is_err());
        assert!(unwrap(&ROOT, &vec![0; MAX_FILE_SIZE + 1]).is_err());
    }
}
