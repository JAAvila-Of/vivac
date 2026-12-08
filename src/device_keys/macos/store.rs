use super::{Manifest, PackageManifest, RootManifest, MAX_MANIFEST_SIZE, PROTECTION};
use crate::artifacts::{files, native};
use crate::device_keys::credential::{self, PAYLOAD, PAYLOAD_SIZE};
use crate::device_keys::macos_password::{self, Password, Purpose};
use crate::device_keys::proof::{Challenge, Proof};
use crate::device_keys::root_credential::{self, PublicRootKey};
use crate::device_keys::{refused, rooted, PublicDeviceKey};
use crate::failure::Failure;
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, DirBuilder, DirBuilderExt, File, MetadataExt, OpenOptions, OpenOptionsExt};
use core_foundation::base::TCFType;
use core_foundation::data::CFData;
use security_framework::item::{
    ItemAddOptions, ItemAddValue, ItemClass, ItemSearchOptions, Limit, Location, Reference,
    SearchResult,
};
use security_framework::os::macos::keychain::SecKeychain;
use security_framework::os::macos::keychain_item::SecKeychainItem;
use security_framework_sys::base::SecKeychainRef;
use sha2::{Digest, Sha256};
use std::ffi::CString;
use std::io::{Read, Seek, SeekFrom, Write};
use std::marker::PhantomData;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::ptr;
use vivac_team_core::signing::{DeviceTeamMessage, OrganizationAcceptance};
use zeroize::{Zeroize, Zeroizing};

const KEYCHAIN: &str = "device.keychain";
const DATABASE: &str = "device.keychain-db";
// Apple derives these `.fl` names from the first four `SHA-1` bytes.
const KEYCHAIN_MARKER: &str = ".fl4895E04B";
const DATABASE_MARKER: &str = ".flCB3D0700";
const MANIFEST: &str = "device-key.json";
const PENDING: &str = ".device-key.pending";
const SERVICE: &str = "org.vivac.device-key.v1";
const ROOT_KEYCHAIN: &str = "organization-root.keychain";
const ROOT_DATABASE: &str = "organization-root.keychain-db";
// The same rule over the root names: the first four `SHA-1` bytes of the name.
// The native acceptance test lists a real root package and asserts that the
// marker the framework wrote is the one named here.
const ROOT_KEYCHAIN_MARKER: &str = ".fl24F431B5";
const ROOT_DATABASE_MARKER: &str = ".fl480A40EC";
const ROOT_MANIFEST: &str = "organization-root.json";
const ROOT_PENDING: &str = ".organization-root.pending";
const ROOT_SERVICE: &str = "org.vivac.organization-root.v1";
const MAX_DATABASE_SIZE: u64 = 1024 * 1024;

/// What differs between a device package and a root package: the
/// member names, the keychain service, the payload and the manifest. Everything
/// else in this store is shared, so the two kinds cannot drift apart.
trait Kind {
    type Receipt: PartialEq;
    type Manifest: PackageManifest;
    /// How the key is called in messages to the person.
    const NOUN: &'static str;
    const KEYCHAIN: &'static str;
    const DATABASE: &'static str;
    const KEYCHAIN_MARKER: &'static str;
    const DATABASE_MARKER: &'static str;
    const MANIFEST: &'static str;
    const PENDING: &'static str;
    const SERVICE: &'static str;
    const PURPOSE: Purpose;

    /// A new payload with fresh identifiers and key, and the receipt it implies.
    fn generate() -> Result<(Zeroizing<Vec<u8>>, Self::Receipt), Failure>;
    /// The receipt of an authenticated payload; it refuses any other kind's.
    fn receipt(payload: &[u8]) -> Result<Self::Receipt, Failure>;
    fn credential_id(receipt: &Self::Receipt) -> &str;
    /// The serialized manifest for a receipt and the database digest in hex.
    fn encode_manifest(receipt: &Self::Receipt, digest: String) -> Result<Vec<u8>, Failure>;
    fn parse_manifest(bytes: &[u8]) -> Result<Self::Manifest, Failure>;
    fn check_manifest(manifest: &Self::Manifest, receipt: &Self::Receipt) -> Result<(), Failure>;
}

struct Device;
struct Root;

impl Kind for Device {
    type Receipt = PublicDeviceKey;
    type Manifest = Manifest;
    const NOUN: &'static str = "device key";
    const KEYCHAIN: &'static str = KEYCHAIN;
    const DATABASE: &'static str = DATABASE;
    const KEYCHAIN_MARKER: &'static str = KEYCHAIN_MARKER;
    const DATABASE_MARKER: &'static str = DATABASE_MARKER;
    const MANIFEST: &'static str = MANIFEST;
    const PENDING: &'static str = PENDING;
    const SERVICE: &'static str = SERVICE;
    const PURPOSE: Purpose = Purpose::Device;

    fn generate() -> Result<(Zeroizing<Vec<u8>>, PublicDeviceKey), Failure> {
        let mut payload = Zeroizing::new(vec![0u8; PAYLOAD_SIZE]);
        payload[..PAYLOAD.len()].copy_from_slice(PAYLOAD);
        getrandom::getrandom(&mut payload[PAYLOAD.len()..])
            .map_err(|_| refused("operating-system randomness is unavailable."))?;
        let receipt = Self::receipt(&payload)?;
        Ok((payload, receipt))
    }

    fn receipt(payload: &[u8]) -> Result<PublicDeviceKey, Failure> {
        credential::receipt(payload, PROTECTION)
    }

    fn credential_id(receipt: &PublicDeviceKey) -> &str {
        &receipt.credential_id
    }

    fn encode_manifest(receipt: &PublicDeviceKey, digest: String) -> Result<Vec<u8>, Failure> {
        serde_json::to_vec(&Manifest::from_receipt(receipt, digest)).map_err(|_| native_failure())
    }

    fn parse_manifest(bytes: &[u8]) -> Result<Manifest, Failure> {
        Manifest::parse(bytes)
    }

    fn check_manifest(manifest: &Manifest, receipt: &PublicDeviceKey) -> Result<(), Failure> {
        manifest.matches_credential(receipt)
    }
}

impl Kind for Root {
    type Receipt = PublicRootKey;
    type Manifest = RootManifest;
    const NOUN: &'static str = "organization root key";
    const KEYCHAIN: &'static str = ROOT_KEYCHAIN;
    const DATABASE: &'static str = ROOT_DATABASE;
    const KEYCHAIN_MARKER: &'static str = ROOT_KEYCHAIN_MARKER;
    const DATABASE_MARKER: &'static str = ROOT_DATABASE_MARKER;
    const MANIFEST: &'static str = ROOT_MANIFEST;
    const PENDING: &'static str = ROOT_PENDING;
    const SERVICE: &'static str = ROOT_SERVICE;
    const PURPOSE: Purpose = Purpose::Root;

    fn generate() -> Result<(Zeroizing<Vec<u8>>, PublicRootKey), Failure> {
        let mut payload = Zeroizing::new(vec![0u8; root_credential::PAYLOAD_SIZE]);
        payload[..root_credential::PAYLOAD.len()].copy_from_slice(root_credential::PAYLOAD);
        getrandom::getrandom(&mut payload[root_credential::PAYLOAD.len()..])
            .map_err(|_| refused("operating-system randomness is unavailable."))?;
        let receipt = Self::receipt(&payload)?;
        Ok((payload, receipt))
    }

    fn receipt(payload: &[u8]) -> Result<PublicRootKey, Failure> {
        root_credential::receipt(payload, PROTECTION)
    }

    fn credential_id(receipt: &PublicRootKey) -> &str {
        &receipt.credential_id
    }

    fn encode_manifest(receipt: &PublicRootKey, digest: String) -> Result<Vec<u8>, Failure> {
        serde_json::to_vec(&RootManifest::from_receipt(receipt, digest))
            .map_err(|_| native_failure())
    }

    fn parse_manifest(bytes: &[u8]) -> Result<RootManifest, Failure> {
        RootManifest::parse(bytes)
    }

    fn check_manifest(manifest: &RootManifest, receipt: &PublicRootKey) -> Result<(), Failure> {
        manifest.matches_credential(receipt)
    }
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    #[link_name = "SecKeychainLock"]
    fn keychain_lock(keychain: SecKeychainRef) -> i32;
    #[link_name = "SecKeychainGetStatus"]
    fn keychain_get_status(keychain: SecKeychainRef, status: *mut u32) -> i32;
}

fn native_failure() -> Failure {
    refused("the macOS protected key operation failed.")
}

fn native_status(action: &'static str, status: i32) -> Failure {
    refused(&format!(
        "the macOS keychain {action} failed (OSStatus {status})."
    ))
}

pub(in crate::device_keys) fn create(path: &Path) -> Result<PublicDeviceKey, Failure> {
    create_package::<Device>(path, Device::generate, || {
        macos_password::read_confirmed(Device::PURPOSE)
    })
}

pub(in crate::device_keys) fn create_root(path: &Path) -> Result<PublicRootKey, Failure> {
    create_package::<Root>(path, Root::generate, || {
        macos_password::read_confirmed(Root::PURPOSE)
    })
    .map_err(rooted)
}

/// Builds a package of one kind. The payload and the password come in as
/// functions, so a test can supply them where a person would type.
fn create_package<K: Kind>(
    path: &Path,
    generate: impl FnOnce() -> Result<(Zeroizing<Vec<u8>>, K::Receipt), Failure>,
    read_password: impl FnOnce() -> Result<Password, Failure>,
) -> Result<K::Receipt, Failure> {
    let location = StoreLocation::open(path)?;
    location.require_absent(K::NOUN)?;
    let password = read_password()?;
    location.recheck_parent()?;
    location.require_absent(K::NOUN)?;
    disable_native_ui()?;
    let mut builder = DirBuilder::new();
    builder.mode(0o700);
    location.parent.create_dir_with(&location.name, &builder)?;
    let dir = location.parent.open_dir_nofollow(&location.name)?;
    let mut guard = Creation {
        location,
        dir,
        committed: false,
        marker: None,
    };
    guard.verify()?;
    let (payload, receipt) = generate()?;
    let native_path = keychain_path::<K>(&guard.location.path)?;
    let mut keychain = create_keychain(&native_path, password.as_str())?;
    guard.verify()?;
    let database_name = database_member::<K>(&guard.dir, &[])?;
    guard.marker = Some(prepare_marker::<K>(&guard.dir, database_name)?);
    guard.verify()?;
    // Only a new, unpublished store may tighten the native file's initial mode.
    let database_file = files::regular(&guard.dir, database_name)?;
    files::require_single_link(&database_file)?;
    let metadata = database_file.metadata()?;
    // SAFETY: geteuid has no arguments or borrowed storage.
    if metadata.uid() != unsafe { libc::geteuid() }
        || metadata.len() == 0
        || metadata.len() > MAX_DATABASE_SIZE
    {
        return Err(native_failure());
    }
    database_file.set_permissions(cap_std::fs::Permissions::from_std(
        std::fs::Permissions::from_mode(0o600),
    ))?;
    let mut database = HeldFile::from_file(
        &guard.dir,
        database_name,
        database_file,
        MAX_DATABASE_SIZE,
        false,
    )?;
    database.verify(&guard.dir)?;
    keychain
        .unlock(Some(password.as_str()))
        .map_err(|error| native_status("initial unlock", error.code()))?;
    guard.verify()?;
    database.verify(&guard.dir)?;
    require_unlocked(&keychain, K::NOUN)?;
    let mut add = ItemAddOptions::new(ItemAddValue::Data {
        class: ItemClass::generic_password(),
        data: CFData::from_buffer(&payload[..]),
    });
    add.set_service(K::SERVICE)
        .set_account_name(K::credential_id(&receipt))
        .set_location(Location::FileKeychain(keychain.clone()));
    add.add()
        .map_err(|error| native_status("item creation", error.code()))?;
    drop(add);
    database = refresh_created_database::<K>(&guard, &database)?;
    database.file.sync_all()?;
    guard.verify()?;
    database.verify(&guard.dir)?;
    database_member::<K>(&guard.dir, &[])?;
    verify_receipt::<K>(&keychain, &receipt)?;
    guard.verify()?;
    database.verify(&guard.dir)?;
    lock_keychain(&keychain)?;
    guard.verify()?;
    database.verify(&guard.dir)?;
    match keychain.unlock(Some("")) {
        Err(error) if error.code() == -25293 => {}
        Err(error) => return Err(native_status("empty passphrase check", error.code())),
        Ok(()) => return Err(refused("the new keychain accepted an empty passphrase.")),
    }
    require_locked(&keychain)?;
    guard.verify()?;
    database.verify(&guard.dir)?;
    keychain
        .unlock(Some(password.as_str()))
        .map_err(|error| native_status("unlock", error.code()))?;
    guard.verify()?;
    database.verify(&guard.dir)?;
    verify_receipt::<K>(&keychain, &receipt)?;
    drop(keychain);
    database.file.sync_all()?;
    guard.verify()?;
    database.verify(&guard.dir)?;
    database_member::<K>(&guard.dir, &[])?;
    let database_digest = database.digest(&guard.dir)?;
    let bytes = K::encode_manifest(
        &receipt,
        database_digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )?;
    let manifest = K::parse_manifest(&bytes)?;
    let mut options = OpenOptions::new();
    options
        .write(true)
        .read(true)
        .create_new(true)
        .mode(0o600)
        .follow(FollowSymlinks::No);
    let mut temporary = guard.dir.open_with(K::PENDING, &options)?;
    native::verify_private_file(&temporary)?;
    files::require_single_link(&temporary)?;
    temporary.write_all(&bytes)?;
    temporary.sync_all()?;
    let mut manifest_file = HeldFile::from_file(
        &guard.dir,
        K::PENDING,
        temporary,
        MAX_MANIFEST_SIZE as u64,
        true,
    )?;
    if manifest_file.read()? != bytes {
        return Err(native_failure());
    }
    guard.verify()?;
    database.verify(&guard.dir)?;
    manifest_file.verify(&guard.dir)?;
    manifest.matches_database_digest(&database.digest(&guard.dir)?)?;
    database_member::<K>(&guard.dir, &[K::PENDING])?;
    let pending = CString::new(K::PENDING).map_err(|_| native_failure())?;
    let committed = CString::new(K::MANIFEST).map_err(|_| native_failure())?;
    // SAFETY: both C strings and the owned directory FD remain live.
    let renamed = unsafe {
        libc::renameatx_np(
            guard.dir.as_raw_fd(),
            pending.as_ptr(),
            guard.dir.as_raw_fd(),
            committed.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    if renamed != 0 {
        return Err(native_failure());
    }
    // The manifest is the commit point, including when later checks fail.
    guard.committed = true;
    manifest_file.name = K::MANIFEST;
    files::sync_directory(&guard.dir)?;
    files::sync_directory(&guard.location.parent)?;
    guard.verify()?;
    manifest_file.verify(&guard.dir)?;
    database.verify(&guard.dir)?;
    manifest.matches_database_digest(&database.digest(&guard.dir)?)?;
    if manifest_file.read()? != bytes {
        return Err(native_failure());
    }
    database_member::<K>(&guard.dir, &[K::MANIFEST])?;
    Ok(receipt)
}

pub(in crate::device_keys) fn show(path: &Path) -> Result<PublicDeviceKey, Failure> {
    show_package::<Device>(path)
}

pub(in crate::device_keys) fn show_root(path: &Path) -> Result<PublicRootKey, Failure> {
    show_package::<Root>(path).map_err(rooted)
}

fn show_package<K: Kind>(path: &Path) -> Result<K::Receipt, Failure> {
    let package = Package::<K>::open(path)?;
    disable_native_ui()?;
    let keychain = package.keychain()?;
    let receipt = with_payload::<K, _>(&keychain, package.manifest.credential_id(), |payload| {
        let receipt = K::receipt(payload)?;
        K::check_manifest(&package.manifest, &receipt)?;
        Ok(receipt)
    })?;
    package.verify()?;
    Ok(receipt)
}

pub(in crate::device_keys) fn prove(
    path: &Path,
    challenge: &Challenge,
    now: u64,
) -> Result<Proof, Failure> {
    challenge.validate(now)?;
    use_device(path, |payload| credential::prove(payload, challenge, now))
}

/// Signs a team message with the device key at `path`. The keychain must
/// already be unlocked: signing never prompts. The binding is checked against
/// the keychain item's own payload, never against the public manifest.
pub(in crate::device_keys) fn sign_team(
    path: &Path,
    message: DeviceTeamMessage,
) -> Result<[u8; 64], Failure> {
    use_device(path, |payload| credential::sign_team(payload, message))
}

fn use_device<R>(
    path: &Path,
    use_payload: impl FnOnce(&[u8]) -> Result<R, Failure>,
) -> Result<R, Failure> {
    let package = Package::<Device>::open(path)?;
    disable_native_ui()?;
    let keychain = package.keychain()?;
    let result =
        with_payload::<Device, _>(&keychain, package.manifest.credential_id(), |payload| {
            Device::check_manifest(
                &package.manifest,
                &credential::receipt(payload, PROTECTION)?,
            )?;
            use_payload(payload)
        })?;
    package.verify()?;
    Ok(result)
}

/// Signs the acceptance message with the root key at `path`. Like the device
/// key's, it never prompts for the password.
pub(in crate::device_keys) fn sign_organization_acceptance(
    path: &Path,
    message: &OrganizationAcceptance,
) -> Result<[u8; 64], Failure> {
    let sign = || {
        let package = Package::<Root>::open(path)?;
        disable_native_ui()?;
        let keychain = package.keychain()?;
        let signature =
            with_payload::<Root, _>(&keychain, package.manifest.credential_id(), |payload| {
                Root::check_manifest(&package.manifest, &Root::receipt(payload)?)?;
                root_credential::sign_acceptance(payload, message)
            })?;
        package.verify()?;
        Ok(signature)
    };
    sign().map_err(rooted)
}

pub(in crate::device_keys) fn lock(path: &Path) -> Result<(), Failure> {
    lock_package::<Device>(path)
}

pub(in crate::device_keys) fn lock_root(path: &Path) -> Result<(), Failure> {
    lock_package::<Root>(path).map_err(rooted)
}

fn lock_package<K: Kind>(path: &Path) -> Result<(), Failure> {
    let package = Package::<K>::open(path)?;
    disable_native_ui()?;
    let keychain = package.keychain()?;
    lock_keychain(&keychain)?;
    package.verify()
}

pub(in crate::device_keys) fn unlock(path: &Path) -> Result<(), Failure> {
    unlock_package::<Device>(path, || macos_password::read_unlock(Device::PURPOSE))
}

pub(in crate::device_keys) fn unlock_root(path: &Path) -> Result<(), Failure> {
    unlock_package::<Root>(path, || macos_password::read_unlock(Root::PURPOSE)).map_err(rooted)
}

fn unlock_package<K: Kind>(
    path: &Path,
    read_password: impl FnOnce() -> Result<Password, Failure>,
) -> Result<(), Failure> {
    let package = Package::<K>::open(path)?;
    disable_native_ui()?;
    let mut keychain = package.keychain()?;
    let result = (|| {
        if !is_unlocked(&keychain)? {
            let password = read_password()?;
            package.verify()?;
            keychain
                .unlock(Some(password.as_str()))
                .map_err(|error| native_status("unlock", error.code()))?;
        }
        with_payload::<K, _>(&keychain, package.manifest.credential_id(), |payload| {
            K::check_manifest(&package.manifest, &K::receipt(payload)?)
        })?;
        package.verify()
    })();
    if result.is_err() {
        let _ = lock_keychain(&keychain);
    }
    result
}

struct StoreLocation {
    path: PathBuf,
    parent: Dir,
    name: String,
}

impl StoreLocation {
    fn open(path: &Path) -> Result<Self, Failure> {
        let text = path
            .to_str()
            .filter(|text| !text.as_bytes().contains(&0))
            .ok_or_else(|| refused("key storage requires an absolute UTF-8 path without NUL."))?;
        if !path.is_absolute() {
            return Err(refused("an explicit absolute directory is required."));
        }
        let mut names = Vec::new();
        for component in Path::new(text).components() {
            match component {
                Component::RootDir => {}
                Component::Normal(name) => {
                    let name = name.to_str().ok_or_else(native_failure)?;
                    if name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case(".vivac") {
                        return Err(refused("key storage must stay outside .git and .vivac."));
                    }
                    if name.to_ascii_lowercase().starts_with("login.keychain") {
                        return Err(refused(
                            "private key storage cannot use login.keychain path components.",
                        ));
                    }
                    names.push(name);
                }
                _ => return Err(refused("key storage cannot use parent traversal.")),
            }
        }
        let name = names.pop().ok_or_else(native_failure)?.to_owned();
        let mut parent = Dir::open_ambient_dir("/", cap_std::ambient_authority())?;
        reject_git(&parent)?;
        for component in names {
            parent = parent.open_dir_nofollow(component)?;
            reject_git(&parent)?;
        }
        native::verify_private_directory(&parent)?;
        Ok(Self {
            path: path.to_path_buf(),
            parent,
            name,
        })
    }

    fn require_absent(&self, noun: &str) -> Result<(), Failure> {
        match self.parent.symlink_metadata(&self.name) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(refused(&format!(
                "{noun} creation requires a new directory."
            ))),
        }
    }

    fn recheck_parent(&self) -> Result<(), Failure> {
        let current = Self::open(&self.path)?;
        native::same_directory(&self.parent, &current.parent)?;
        native::verify_private_directory(&self.parent)
    }

    fn verify(&self, directory: &Dir) -> Result<(), Failure> {
        self.recheck_parent()?;
        native::verify_private_directory(directory)?;
        reject_git(directory)?;
        native::same_directory(directory, &self.parent.open_dir_nofollow(&self.name)?)
    }
}

fn reject_git(directory: &Dir) -> Result<(), Failure> {
    match directory.symlink_metadata(".git") {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(refused("key storage must stay outside Git working trees.")),
    }
}

struct Creation {
    location: StoreLocation,
    dir: Dir,
    committed: bool,
    marker: Option<HeldFile>,
}

impl Creation {
    fn verify(&self) -> Result<(), Failure> {
        self.location.verify(&self.dir)?;
        if let Some(marker) = &self.marker {
            marker.verify(&self.dir)?;
        }
        Ok(())
    }
}

impl Drop for Creation {
    fn drop(&mut self) {
        if !self.committed
            && self.location.recheck_parent().is_ok()
            && self
                .location
                .parent
                .open_dir_nofollow(&self.location.name)
                .and_then(|current| {
                    native::same_directory(&self.dir, &current)
                        .map_err(|_| std::io::Error::other("directory identity changed"))
                })
                .is_ok()
        {
            // Capability cleanup never follows links and only owns this identity.
            let _ = self.location.parent.remove_dir_all(&self.location.name);
        }
    }
}

struct HeldFile {
    name: &'static str,
    file: File,
    identity: (u64, u64),
    size: u64,
    maximum: u64,
    fixed_size: bool,
}

impl HeldFile {
    fn open(
        directory: &Dir,
        name: &'static str,
        maximum: u64,
        fixed_size: bool,
    ) -> Result<Self, Failure> {
        let file = files::regular(directory, name)?;
        Self::from_file(directory, name, file, maximum, fixed_size)
    }

    fn from_file(
        directory: &Dir,
        name: &'static str,
        file: File,
        maximum: u64,
        fixed_size: bool,
    ) -> Result<Self, Failure> {
        let metadata = file.metadata()?;
        let held = Self {
            name,
            identity: (metadata.dev(), metadata.ino()),
            size: metadata.len(),
            file,
            maximum,
            fixed_size,
        };
        held.verify(directory)?;
        Ok(held)
    }

    fn verify(&self, directory: &Dir) -> Result<(), Failure> {
        for file in [&self.file, &files::regular(directory, self.name)?] {
            native::verify_private_file(file)?;
            files::require_single_link(file)?;
            let metadata = file.metadata()?;
            if (metadata.dev(), metadata.ino()) != self.identity
                || (metadata.len() == 0 && self.maximum != 0)
                || metadata.len() > self.maximum
                || (self.fixed_size && metadata.len() != self.size)
            {
                return Err(refused(
                    "the protected key package changed or has an invalid size.",
                ));
            }
        }
        Ok(())
    }

    fn read(&self) -> Result<Vec<u8>, Failure> {
        let mut file = self.file.try_clone()?;
        file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::with_capacity(self.size as usize);
        file.take(self.maximum + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != self.size {
            return Err(native_failure());
        }
        Ok(bytes)
    }

    fn digest(&self, directory: &Dir) -> Result<[u8; 32], Failure> {
        self.verify(directory)?;
        let before = self.file.metadata()?;
        let mut file = self.file.try_clone()?;
        file.seek(SeekFrom::Start(0))?;
        let mut input = file.take(self.maximum + 1);
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 8192];
        let mut size = 0u64;
        loop {
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            size += count as u64;
            if size > self.maximum {
                return Err(native_failure());
            }
            hasher.update(&buffer[..count]);
        }
        self.verify(directory)?;
        let after = self.file.metadata()?;
        if size != before.len()
            || before.len() != after.len()
            || before.modified()? != after.modified()?
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return Err(refused(
                "the protected key database changed while being read.",
            ));
        }
        Ok(hasher.finalize().into())
    }
}

fn refresh_created_database<K: Kind>(
    guard: &Creation,
    previous: &HeldFile,
) -> Result<HeldFile, Failure> {
    guard.verify()?;
    if guard.committed
        || guard.marker.is_none()
        || database_member::<K>(&guard.dir, &[])? != previous.name
    {
        return Err(native_failure());
    }
    let current = HeldFile::open(&guard.dir, previous.name, MAX_DATABASE_SIZE, false)?;
    if current.identity == previous.identity {
        previous.verify(&guard.dir)?;
    } else {
        // Native item creation commits by replacing the database. Only this
        // creation seam may advance the held identity after the old file lost
        // its last link; ordinary readers retain their original identity.
        native::verify_private_file(&previous.file)?;
        let metadata = previous.file.metadata()?;
        if metadata.nlink() != 0
            || (metadata.dev(), metadata.ino()) != previous.identity
            || metadata.len() == 0
            || metadata.len() > MAX_DATABASE_SIZE
        {
            return Err(native_failure());
        }
    }
    guard.verify()?;
    if database_member::<K>(&guard.dir, &[])? != previous.name {
        return Err(native_failure());
    }
    current.verify(&guard.dir)?;
    Ok(current)
}

struct Package<K: Kind> {
    location: StoreLocation,
    dir: Dir,
    manifest: K::Manifest,
    manifest_file: HeldFile,
    manifest_bytes: Vec<u8>,
    database: HeldFile,
    marker: HeldFile,
    kind: PhantomData<K>,
}

impl<K: Kind> Package<K> {
    fn open(path: &Path) -> Result<Self, Failure> {
        let location = StoreLocation::open(path)?;
        let dir = location.parent.open_dir_nofollow(&location.name)?;
        location.verify(&dir)?;
        // Missing commit refuses before any native call or password prompt.
        let manifest_file = HeldFile::open(&dir, K::MANIFEST, MAX_MANIFEST_SIZE as u64, true)?;
        let manifest_bytes = manifest_file.read()?;
        let manifest = K::parse_manifest(&manifest_bytes)?;
        let database_name = database_member::<K>(&dir, &[K::MANIFEST])?;
        let database = HeldFile::open(&dir, database_name, MAX_DATABASE_SIZE, false)?;
        let marker = HeldFile::open(&dir, marker_name::<K>(database_name)?, 0, true)?;
        let package = Self {
            location,
            dir,
            manifest,
            manifest_file,
            manifest_bytes,
            database,
            marker,
            kind: PhantomData,
        };
        package.verify()?;
        Ok(package)
    }

    fn verify(&self) -> Result<(), Failure> {
        self.location.verify(&self.dir)?;
        self.manifest_file.verify(&self.dir)?;
        self.database.verify(&self.dir)?;
        self.marker.verify(&self.dir)?;
        if database_member::<K>(&self.dir, &[K::MANIFEST])? != self.database.name
            || self.manifest_file.read()? != self.manifest_bytes
        {
            return Err(native_failure());
        }
        self.manifest
            .matches_database_digest(&self.database.digest(&self.dir)?)?;
        Ok(())
    }

    fn keychain(&self) -> Result<SecKeychain, Failure> {
        self.verify()?;
        let keychain = SecKeychain::open(self.location.path.join(self.database.name))
            .map_err(|error| native_status("open", error.code()))?;
        self.verify()?;
        Ok(keychain)
    }
}

fn database_member<K: Kind>(directory: &Dir, others: &[&str]) -> Result<&'static str, Failure> {
    let mut database = None;
    let mut marker = None;
    let mut seen = 0;
    for entry in directory.entries()? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(native_failure)?;
        if (name == K::KEYCHAIN || name == K::DATABASE) && database.is_none() {
            database = Some(if name == K::KEYCHAIN {
                K::KEYCHAIN
            } else {
                K::DATABASE
            });
        } else if (name == K::KEYCHAIN_MARKER || name == K::DATABASE_MARKER) && marker.is_none() {
            marker = Some(if name == K::KEYCHAIN_MARKER {
                K::KEYCHAIN_MARKER
            } else {
                K::DATABASE_MARKER
            });
        } else if others.contains(&name) {
            seen += 1;
        } else {
            return Err(refused("the protected key package has unexpected members."));
        }
    }
    if seen != others.len() {
        return Err(native_failure());
    }
    let database = database.ok_or_else(native_failure)?;
    if marker != Some(marker_name::<K>(database)?) {
        return Err(refused(
            "the protected key package is missing its matching lock marker.",
        ));
    }
    Ok(database)
}

fn marker_name<K: Kind>(database: &str) -> Result<&'static str, Failure> {
    if database == K::KEYCHAIN {
        Ok(K::KEYCHAIN_MARKER)
    } else if database == K::DATABASE {
        Ok(K::DATABASE_MARKER)
    } else {
        Err(native_failure())
    }
}

fn prepare_marker<K: Kind>(directory: &Dir, database: &str) -> Result<HeldFile, Failure> {
    let name = marker_name::<K>(database)?;
    let file = files::regular(directory, name)?;
    files::require_single_link(&file)?;
    let metadata = file.metadata()?;
    // SAFETY: geteuid has no arguments or borrowed storage.
    if metadata.uid() != unsafe { libc::geteuid() } || metadata.len() != 0 {
        return Err(native_failure());
    }
    // Only a fresh store may remove the native marker's group/other access.
    file.set_permissions(cap_std::fs::Permissions::from_std(
        std::fs::Permissions::from_mode(0o400),
    ))?;
    file.sync_all()?;
    HeldFile::from_file(directory, name, file, 0, true)
}

fn keychain_path<K: Kind>(path: &Path) -> Result<CString, Failure> {
    CString::new(path.join(K::KEYCHAIN).to_str().ok_or_else(native_failure)?)
        .map_err(|_| native_failure())
}

fn disable_native_ui() -> Result<(), Failure> {
    // SAFETY: the native API receives only a false Boolean, with no buffers.
    let status =
        unsafe { security_framework_sys::keychain::SecKeychainSetUserInteractionAllowed(0) };
    if status != 0 {
        return Err(native_status("UI policy", status));
    }
    Ok(())
}

fn create_keychain(path: &CString, password: &str) -> Result<SecKeychain, Failure> {
    let mut keychain = ptr::null_mut();
    // SAFETY: path and zeroizing password storage remain borrowed throughout;
    // a successful create transfers exactly one retained, non-null CF owner.
    let status = unsafe {
        security_framework_sys::keychain::SecKeychainCreate(
            path.as_ptr(),
            password.len() as u32,
            password.as_ptr().cast(),
            0,
            ptr::null_mut(),
            &mut keychain,
        )
    };
    if status != 0 {
        return Err(native_status("creation", status));
    }
    if keychain.is_null() {
        return Err(native_failure());
    }
    // SAFETY: a successful create with non-null output transfers one owner.
    let keychain = unsafe { SecKeychain::wrap_under_create_rule(keychain) };
    Ok(keychain)
}

fn is_unlocked(keychain: &SecKeychain) -> Result<bool, Failure> {
    let mut status = 0u32;
    let reference = keychain.as_concrete_TypeRef();
    if reference.is_null() {
        return Err(native_failure());
    }
    // SAFETY: the non-null CF object remains retained; status is initialized
    // writable storage and this call cannot select a default keychain.
    let result = unsafe { keychain_get_status(reference, &mut status) };
    if result != 0 {
        return Err(native_status("status query", result));
    }
    Ok(status & 1 != 0)
}

fn require_unlocked(keychain: &SecKeychain, noun: &str) -> Result<(), Failure> {
    if !is_unlocked(keychain)? {
        return Err(refused(&format!(
            "the {noun} store is locked; unlock it explicitly."
        )));
    }
    Ok(())
}

fn require_locked(keychain: &SecKeychain) -> Result<(), Failure> {
    if is_unlocked(keychain)? {
        return Err(native_failure());
    }
    Ok(())
}

fn lock_keychain(keychain: &SecKeychain) -> Result<(), Failure> {
    let reference = keychain.as_concrete_TypeRef();
    if reference.is_null() {
        return Err(native_failure());
    }
    // SAFETY: the non-null CF object remains retained and explicitly selects
    // only this keychain, never all keychains or the default one.
    let result = unsafe { keychain_lock(reference) };
    if result != 0 {
        return Err(native_status("lock", result));
    }
    require_locked(keychain)
}

struct SearchResults(Vec<SearchResult>);

impl Drop for SearchResults {
    fn drop(&mut self) {
        for result in &mut self.0 {
            if let SearchResult::Data(bytes) = result {
                bytes.zeroize();
            }
        }
    }
}

fn search<K: Kind>(
    keychain: &SecKeychain,
    account: &str,
    data: bool,
) -> Result<SearchResults, Failure> {
    let mut options = ItemSearchOptions::new();
    options
        .keychains(std::slice::from_ref(keychain))
        .class(ItemClass::generic_password())
        .service(K::SERVICE)
        .account(account)
        .load_refs(!data)
        .load_data(data)
        .limit(if data { Limit::Max(1) } else { Limit::All });
    options
        .search()
        .map(SearchResults)
        .map_err(|error| native_status("lookup", error.code()))
}

fn single_reference(results: &SearchResults) -> Result<&SecKeychainItem, Failure> {
    match results.0.as_slice() {
        [SearchResult::Ref(Reference::KeychainItem(item))] => Ok(item),
        _ => Err(refused("the protected key item is missing or ambiguous.")),
    }
}

fn with_payload<K: Kind, R>(
    keychain: &SecKeychain,
    account: &str,
    use_payload: impl FnOnce(&[u8]) -> Result<R, Failure>,
) -> Result<R, Failure> {
    require_unlocked(keychain, K::NOUN)?;
    let before = search::<K>(keychain, account, false)?;
    let reference = single_reference(&before)?;
    let data = search::<K>(keychain, account, true)?;
    let bytes = match data.0.as_slice() {
        [SearchResult::Data(bytes)] => bytes,
        _ => return Err(native_failure()),
    };
    let after = search::<K>(keychain, account, false)?;
    if reference.as_CFType() != single_reference(&after)?.as_CFType() {
        return Err(refused(
            "the protected key item changed during the operation.",
        ));
    }
    require_unlocked(keychain, K::NOUN)?;
    let result = use_payload(bytes)?;
    require_unlocked(keychain, K::NOUN)?;
    Ok(result)
}

fn verify_receipt<K: Kind>(keychain: &SecKeychain, receipt: &K::Receipt) -> Result<(), Failure> {
    with_payload::<K, _>(keychain, K::credential_id(receipt), |payload| {
        if K::receipt(payload)? != *receipt {
            return Err(refused(
                "the protected key does not match its generated identity.",
            ));
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::DirBuilderExt as _;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("vivac-macos-store-{}", crate::id::ulid()));
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .unwrap();
            Self(path)
        }

        fn creation(&self, name: &str) -> Creation {
            let location = StoreLocation::open(&self.0.join(name)).unwrap();
            let mut builder = DirBuilder::new();
            builder.mode(0o700);
            location.parent.create_dir_with(name, &builder).unwrap();
            let dir = location.parent.open_dir_nofollow(name).unwrap();
            Creation {
                location,
                dir,
                committed: false,
                marker: None,
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let temporary = std::env::temp_dir().canonicalize().unwrap();
            let path = self.0.canonicalize().unwrap();
            assert!(path.starts_with(&temporary) && path != temporary);
            std::fs::remove_dir_all(path).unwrap();
        }
    }

    #[test]
    fn preflight_refuses_existing_destinations_git_and_linked_ancestors() {
        let fixture = Fixture::new();
        let existing = fixture.creation("existing");
        assert!(create(&fixture.0.join("existing")).is_err());
        for forbidden in [".git", ".GiT", ".vivac", ".ViVaC"] {
            assert!(StoreLocation::open(&fixture.0.join(forbidden).join("key")).is_err());
        }
        assert!(StoreLocation::open(&fixture.0.join("../key")).is_err());
        assert!(StoreLocation::open(Path::new("relative/key")).is_err());
        std::os::unix::fs::symlink(&fixture.0, fixture.0.join("alias")).unwrap();
        assert!(StoreLocation::open(&fixture.0.join("alias/key")).is_err());
        std::fs::write(fixture.0.join(".git"), b"synthetic Git marker").unwrap();
        assert!(StoreLocation::open(&fixture.0.join("new")).is_err());
        std::fs::remove_file(fixture.0.join(".git")).unwrap();
        drop(existing);
    }

    #[test]
    fn missing_commit_refuses_every_reader_before_native_or_tty() {
        let fixture = Fixture::new();
        let stage = fixture.creation("incomplete");
        let path = fixture.0.join("incomplete");
        assert!(Package::<Device>::open(&path).is_err());
        assert!(show(&path).is_err());
        assert!(lock(&path).is_err());
        assert!(unlock(&path).is_err());
        assert_eq!(stage.dir.entries().unwrap().count(), 0);
    }

    #[test]
    fn cleanup_preserves_commit_and_replaced_identity_without_following_links() {
        let fixture = Fixture::new();
        let stage = fixture.creation("temporary");
        std::os::unix::fs::symlink(&fixture.0, fixture.0.join("temporary/link")).unwrap();
        drop(stage);
        assert!(!fixture.0.join("temporary").exists());
        assert!(fixture.0.exists());

        let mut committed = fixture.creation("committed");
        committed.committed = true;
        drop(committed);
        assert!(fixture.0.join("committed").is_dir());

        let replaced = fixture.creation("replaced");
        std::fs::rename(fixture.0.join("replaced"), fixture.0.join("original")).unwrap();
        std::fs::create_dir(fixture.0.join("replaced")).unwrap();
        std::fs::write(fixture.0.join("replaced/kept"), b"replacement").unwrap();
        drop(replaced);
        assert_eq!(
            std::fs::read(fixture.0.join("replaced/kept")).unwrap(),
            b"replacement"
        );
        assert!(fixture.0.join("original").is_dir());
    }

    #[test]
    fn retained_files_reject_links_replacement_and_permission_changes() {
        let fixture = Fixture::new();
        let stage = fixture.creation("store");
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        let mut file = stage.dir.open_with(MANIFEST, &options).unwrap();
        file.write_all(b"synthetic public manifest").unwrap();
        drop(file);
        let held = HeldFile::open(&stage.dir, MANIFEST, 2048, true).unwrap();
        std::fs::hard_link(
            fixture.0.join("store").join(MANIFEST),
            fixture.0.join("extra"),
        )
        .unwrap();
        assert!(held.verify(&stage.dir).is_err());
        std::fs::remove_file(fixture.0.join("extra")).unwrap();
        held.verify(&stage.dir).unwrap();
        held.file
            .set_permissions(cap_std::fs::Permissions::from_std(
                std::fs::Permissions::from_mode(0o644),
            ))
            .unwrap();
        assert!(held.verify(&stage.dir).is_err());
        held.file
            .set_permissions(cap_std::fs::Permissions::from_std(
                std::fs::Permissions::from_mode(0o600),
            ))
            .unwrap();
        std::fs::rename(
            fixture.0.join("store").join(MANIFEST),
            fixture.0.join("original"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            fixture.0.join("original"),
            fixture.0.join("store").join(MANIFEST),
        )
        .unwrap();
        assert!(held.verify(&stage.dir).is_err());
    }

    #[test]
    fn database_members_require_the_exact_paired_atomic_marker() {
        assert_eq!(marker_name::<Device>(KEYCHAIN).unwrap(), ".fl4895E04B");
        assert_eq!(marker_name::<Device>(DATABASE).unwrap(), ".flCB3D0700");
        for database in [KEYCHAIN, DATABASE] {
            let fixture = Fixture::new();
            let stage = fixture.creation("store");
            let mut options = OpenOptions::new();
            options.write(true).create_new(true).mode(0o600);
            let mut file = stage.dir.open_with(database, &options).unwrap();
            file.write_all(b"synthetic encrypted database").unwrap();
            assert!(database_member::<Device>(&stage.dir, &[]).is_err());
            let marker = marker_name::<Device>(database).unwrap();
            stage.dir.open_with(marker, &options).unwrap();
            assert_eq!(
                database_member::<Device>(&stage.dir, &[]).unwrap(),
                database
            );
            let other_database = if database == KEYCHAIN {
                DATABASE
            } else {
                KEYCHAIN
            };
            let other_marker = marker_name::<Device>(other_database).unwrap();
            stage.dir.remove_file(marker).unwrap();
            stage.dir.open_with(other_marker, &options).unwrap();
            assert!(database_member::<Device>(&stage.dir, &[]).is_err());
            stage.dir.open_with(marker, &options).unwrap();
            assert!(database_member::<Device>(&stage.dir, &[]).is_err());
            stage.dir.remove_file(other_marker).unwrap();
            stage.dir.open_with(".fl00000000", &options).unwrap();
            assert!(database_member::<Device>(&stage.dir, &[]).is_err());
            stage.dir.remove_file(".fl00000000").unwrap();
            stage.dir.open_with(other_database, &options).unwrap();
            assert!(database_member::<Device>(&stage.dir, &[]).is_err());
        }
    }

    #[test]
    fn empty_marker_profile_does_not_allow_empty_databases_or_manifests() {
        let fixture = Fixture::new();
        let stage = fixture.creation("store");
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        for (name, maximum) in [
            (DATABASE, MAX_DATABASE_SIZE),
            (MANIFEST, MAX_MANIFEST_SIZE as u64),
        ] {
            stage.dir.open_with(name, &options).unwrap();
            assert!(HeldFile::open(&stage.dir, name, maximum, true).is_err());
        }
        let marker = marker_name::<Device>(DATABASE).unwrap();
        let mut file = stage.dir.open_with(marker, &options).unwrap();
        let held = HeldFile::open(&stage.dir, marker, 0, true).unwrap();
        held.verify(&stage.dir).unwrap();
        file.write_all(b"x").unwrap();
        assert!(held.verify(&stage.dir).is_err());
        assert!(HeldFile::open(&stage.dir, marker, 0, true).is_err());
        file.set_len(0).unwrap();
        held.verify(&stage.dir).unwrap();
        stage.dir.remove_file(marker).unwrap();
        stage.dir.open_with(marker, &options).unwrap();
        assert!(held.verify(&stage.dir).is_err());
    }

    #[test]
    fn fresh_marker_tightening_requires_empty_single_link_and_retains_identity() {
        let fixture = Fixture::new();
        let mut stage = fixture.creation("store");
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).mode(0o444);
        let mut file = stage.dir.open_with(DATABASE_MARKER, &options).unwrap();
        file.set_permissions(cap_std::fs::Permissions::from_std(
            std::fs::Permissions::from_mode(0o444),
        ))
        .unwrap();
        file.write_all(b"unexpected marker content").unwrap();
        assert!(prepare_marker::<Device>(&stage.dir, DATABASE).is_err());
        assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o444);
        file.set_len(0).unwrap();
        let extra = fixture.0.join("extra");
        std::fs::hard_link(fixture.0.join("store").join(DATABASE_MARKER), &extra).unwrap();
        assert!(prepare_marker::<Device>(&stage.dir, DATABASE).is_err());
        assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o444);
        std::fs::remove_file(extra).unwrap();
        let marker = prepare_marker::<Device>(&stage.dir, DATABASE).unwrap();
        assert_eq!(marker.file.metadata().unwrap().mode() & 0o777, 0o400);
        stage.marker = Some(marker);
        stage.verify().unwrap();
        stage.dir.remove_file(DATABASE_MARKER).unwrap();
        stage.dir.open_with(DATABASE_MARKER, &options).unwrap();
        assert!(stage.verify().is_err());
    }

    fn retained_creation_database(fixture: &Fixture) -> (Creation, HeldFile) {
        let mut stage = fixture.creation("store");
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        let mut file = stage.dir.open_with(DATABASE, &options).unwrap();
        file.write_all(b"original encrypted bytes").unwrap();
        let database =
            HeldFile::from_file(&stage.dir, DATABASE, file, MAX_DATABASE_SIZE, false).unwrap();
        stage.dir.open_with(DATABASE_MARKER, &options).unwrap();
        stage.marker = Some(prepare_marker::<Device>(&stage.dir, DATABASE).unwrap());
        (stage, database)
    }

    fn replace_creation_database(stage: &Creation, bytes: &[u8], mode: u32) {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).mode(mode);
        let mut file = stage.dir.open_with("replacement", &options).unwrap();
        file.set_permissions(cap_std::fs::Permissions::from_std(
            std::fs::Permissions::from_mode(mode),
        ))
        .unwrap();
        file.write_all(bytes).unwrap();
        file.sync_all().unwrap();
        stage
            .dir
            .rename("replacement", &stage.dir, DATABASE)
            .unwrap();
    }

    #[test]
    fn creation_accepts_atomic_commit_only_after_original_database_is_unlinked() {
        let fixture = Fixture::new();
        let (mut stage, previous) = retained_creation_database(&fixture);
        let unchanged = refresh_created_database::<Device>(&stage, &previous).unwrap();
        assert_eq!(unchanged.identity, previous.identity);
        replace_creation_database(&stage, b"updated encrypted bytes", 0o600);
        assert_eq!(previous.file.metadata().unwrap().nlink(), 0);
        assert!(previous.verify(&stage.dir).is_err());
        let current = refresh_created_database::<Device>(&stage, &previous).unwrap();
        assert_ne!(current.identity, previous.identity);
        current.verify(&stage.dir).unwrap();
        stage.committed = true;
        assert!(refresh_created_database::<Device>(&stage, &current).is_err());
    }

    #[test]
    fn creation_refuses_database_replacement_while_original_keeps_a_link() {
        let fixture = Fixture::new();
        let (stage, previous) = retained_creation_database(&fixture);
        std::fs::rename(
            fixture.0.join("store").join(DATABASE),
            fixture.0.join("original"),
        )
        .unwrap();
        replace_creation_database(&stage, b"updated encrypted bytes", 0o600);
        assert_eq!(previous.file.metadata().unwrap().nlink(), 1);
        assert!(refresh_created_database::<Device>(&stage, &previous).is_err());
    }

    #[test]
    fn creation_refuses_replacement_with_shared_mode_empty_bytes_or_extra_links() {
        for (mode, bytes, linked) in [
            (0o644, b"updated encrypted bytes".as_slice(), false),
            (0o600, b"".as_slice(), false),
            (0o600, b"updated encrypted bytes".as_slice(), true),
        ] {
            let fixture = Fixture::new();
            let (stage, previous) = retained_creation_database(&fixture);
            replace_creation_database(&stage, bytes, mode);
            if linked {
                std::fs::hard_link(
                    fixture.0.join("store").join(DATABASE),
                    fixture.0.join("extra"),
                )
                .unwrap();
            }
            assert_eq!(previous.file.metadata().unwrap().nlink(), 0);
            assert!(refresh_created_database::<Device>(&stage, &previous).is_err());
        }
    }

    #[test]
    fn opened_package_rejects_same_size_database_corruption() {
        let fixture = Fixture::new();
        let stage = fixture.creation("store");
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        let mut database = stage.dir.open_with(DATABASE, &options).unwrap();
        database.write_all(b"abc").unwrap();
        database.sync_all().unwrap();
        stage.dir.open_with(DATABASE_MARKER, &options).unwrap();
        let manifest = serde_json::json!({
            "version": 1,
            "device_id": "00000000000000000000000003",
            "credential_id": "00000000000000000000000004",
            "public_key": "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
            "database_digest": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        });
        let mut file = stage.dir.open_with(MANIFEST, &options).unwrap();
        file.write_all(&serde_json::to_vec(&manifest).unwrap())
            .unwrap();
        file.sync_all().unwrap();
        let package = Package::<Device>::open(&fixture.0.join("store")).unwrap();
        package.verify().unwrap();
        database.seek(SeekFrom::Start(0)).unwrap();
        database.write_all(b"abd").unwrap();
        database.sync_all().unwrap();
        assert!(package.verify().is_err());
        assert!(Package::<Device>::open(&fixture.0.join("store")).is_err());
        assert_eq!(stage.dir.entries().unwrap().count(), 3);
    }

    /// The first four bytes of the SHA-1 of a name, in uppercase hexadecimal,
    /// after Apple's `.fl` prefix: the rule the lock markers follow.
    fn marker_from_digest(name: &str) -> String {
        let mut message = name.as_bytes().to_vec();
        let bits = (message.len() as u64) * 8;
        message.push(0x80);
        while message.len() % 64 != 56 {
            message.push(0);
        }
        message.extend_from_slice(&bits.to_be_bytes());
        let mut state: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
        for block in message.chunks(64) {
            let mut words = [0u32; 80];
            for (index, word) in block.chunks(4).enumerate() {
                words[index] = u32::from_be_bytes(word.try_into().unwrap());
            }
            for index in 16..80 {
                words[index] =
                    (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                        .rotate_left(1);
            }
            let [mut a, mut b, mut c, mut d, mut e] = state;
            for (index, word) in words.iter().enumerate() {
                let (choice, constant) = match index {
                    0..=19 => ((b & c) | (!b & d), 0x5A827999),
                    20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                    40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                    _ => (b ^ c ^ d, 0xCA62C1D6u32),
                };
                let next = a
                    .rotate_left(5)
                    .wrapping_add(choice)
                    .wrapping_add(e)
                    .wrapping_add(constant)
                    .wrapping_add(*word);
                e = d;
                d = c;
                c = b.rotate_left(30);
                b = a;
                a = next;
            }
            for (slot, value) in state.iter_mut().zip([a, b, c, d, e]) {
                *slot = slot.wrapping_add(value);
            }
        }
        format!(".fl{:08X}", state[0])
    }

    #[test]
    fn the_lock_markers_of_both_kinds_follow_the_hash_rule() {
        for (name, marker) in [
            (KEYCHAIN, KEYCHAIN_MARKER),
            (DATABASE, DATABASE_MARKER),
            (ROOT_KEYCHAIN, ROOT_KEYCHAIN_MARKER),
            (ROOT_DATABASE, ROOT_DATABASE_MARKER),
        ] {
            assert_eq!(marker_from_digest(name), marker, "{name}");
        }
        assert_eq!(ROOT_KEYCHAIN_MARKER, ".fl24F431B5");
        assert_eq!(ROOT_DATABASE_MARKER, ".fl480A40EC");
        assert_eq!(marker_name::<Root>(ROOT_KEYCHAIN).unwrap(), ".fl24F431B5");
        assert_eq!(marker_name::<Root>(ROOT_DATABASE).unwrap(), ".fl480A40EC");
        assert!(marker_name::<Root>(KEYCHAIN).is_err());
        assert!(marker_name::<Device>(ROOT_DATABASE).is_err());
    }

    #[test]
    fn root_members_need_their_own_paired_marker_and_never_both_databases() {
        for database in [ROOT_KEYCHAIN, ROOT_DATABASE] {
            let fixture = Fixture::new();
            let stage = fixture.creation("store");
            let mut options = OpenOptions::new();
            options.write(true).create_new(true).mode(0o600);
            stage.dir.open_with(database, &options).unwrap();
            assert!(database_member::<Root>(&stage.dir, &[]).is_err());
            let marker = marker_name::<Root>(database).unwrap();
            stage.dir.open_with(marker, &options).unwrap();
            assert_eq!(database_member::<Root>(&stage.dir, &[]).unwrap(), database);
            // The device loader reads the same directory as foreign members.
            assert!(database_member::<Device>(&stage.dir, &[]).is_err());
            let other = if database == ROOT_KEYCHAIN {
                ROOT_DATABASE
            } else {
                ROOT_KEYCHAIN
            };
            stage.dir.open_with(other, &options).unwrap();
            assert!(database_member::<Root>(&stage.dir, &[]).is_err());
        }
    }

    #[test]
    fn a_root_package_directory_is_refused_by_the_device_readers_and_the_reverse() {
        let fixture = Fixture::new();
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        // A stage removes its directory when dropped, so both stay alive.
        let mut stages = Vec::new();
        for (kind, database, manifest) in [
            ("root", ROOT_DATABASE, ROOT_MANIFEST),
            ("device", DATABASE, MANIFEST),
        ] {
            let stage = fixture.creation(kind);
            let mut file = stage.dir.open_with(database, &options).unwrap();
            file.write_all(b"abc").unwrap();
            file.sync_all().unwrap();
            let marker = if kind == "root" {
                ROOT_DATABASE_MARKER
            } else {
                DATABASE_MARKER
            };
            stage.dir.open_with(marker, &options).unwrap();
            let public = if kind == "root" {
                serde_json::json!({
                    "version": 1,
                    "credential_id": "00000000000000000000000004",
                    "public_key": "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
                    "database_digest": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                })
            } else {
                serde_json::json!({
                    "version": 1,
                    "device_id": "00000000000000000000000003",
                    "credential_id": "00000000000000000000000004",
                    "public_key": "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
                    "database_digest": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                })
            };
            let mut file = stage.dir.open_with(manifest, &options).unwrap();
            file.write_all(&serde_json::to_vec(&public).unwrap())
                .unwrap();
            file.sync_all().unwrap();
            stages.push(stage);
        }
        assert!(Package::<Root>::open(&fixture.0.join("root")).is_ok());
        assert!(Package::<Device>::open(&fixture.0.join("device")).is_ok());
        assert!(Package::<Device>::open(&fixture.0.join("root")).is_err());
        assert!(Package::<Root>::open(&fixture.0.join("device")).is_err());
        // The readers refuse before any native call or terminal prompt.
        assert!(show(&fixture.0.join("root")).is_err());
        assert!(show_root(&fixture.0.join("device")).is_err());
    }

    /// The tests below touch Keychain Services, so they run only when asked
    /// (`--ignored`) and only through `tools/test-macos-device-keys.py
    /// --cargo-native-tests`. That runner applies the profile's guard (hosted
    /// runner, or the pinned disposable account with its provisioning record),
    /// checks the keychain inventory before and after, and names the mode in
    /// `VIVAC_NATIVE_KEYCHAIN_PROFILE`. Each test repeats the cheap checks of
    /// that mode. Every store lives in a temporary directory; no maintainer
    /// keychain is read.
    mod native {
        use super::super::*;
        use super::Fixture;
        use crate::device_keys::macos_password::from_text;
        use crate::device_keys::team_vectors as vectors;
        use vivac_team_core::signing::DeviceTeamMessage;

        const PASSPHRASE: &str = "TEST-ONLY-public-fixture-team-key-2026";
        const WRONG: &str = "TEST-ONLY-public-fixture-wrong-key-2026";

        fn require_authorized_profile() {
            let profile = std::env::var("VIVAC_NATIVE_KEYCHAIN_PROFILE").unwrap_or_default();
            // SAFETY: these calls take no arguments and borrow nothing.
            let (real, effective) = unsafe { (libc::getuid(), libc::geteuid()) };
            assert_eq!(real, effective, "real and effective user must agree");
            match profile.as_str() {
                "github-hosted" => {
                    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
                    assert_eq!(
                        std::env::var("RUNNER_ENVIRONMENT").as_deref(),
                        Ok("github-hosted")
                    );
                }
                "disposable-user" => {
                    assert!(std::env::var_os("GITHUB_ACTIONS").is_none());
                    assert!(std::env::var_os("RUNNER_ENVIRONMENT").is_none());
                    assert_eq!(std::env::var("HOME").as_deref(), Ok("/Users/vivac-test"));
                    // SAFETY: the lookup returns a pointer into static storage
                    // that is read at once.
                    let name = unsafe {
                        let entry = libc::getpwuid(effective);
                        assert!(!entry.is_null());
                        std::ffi::CStr::from_ptr((*entry).pw_name)
                            .to_str()
                            .unwrap()
                            .to_owned()
                    };
                    assert_eq!(name, "vivac-test");
                }
                _ => {
                    panic!("run these through tools/test-macos-device-keys.py --cargo-native-tests")
                }
            }
        }

        /// What the framework wrote beside a new package: the marker files it
        /// named, which the constants must equal.
        fn observe_markers(path: &Path, database: &str, expected: &str) {
            let found: Vec<String> = names(path)
                .into_iter()
                .filter(|name| name.starts_with(".fl"))
                .collect();
            eprintln!("observed database {database} with lock marker(s) {found:?}");
            assert_eq!(found, [expected], "the framework's marker for {database}");
        }

        fn device_package(path: &Path) -> PublicDeviceKey {
            create_package::<Device>(
                path,
                || {
                    let payload = Zeroizing::new(vectors::device_payload());
                    let receipt = Device::receipt(&payload)?;
                    Ok((payload, receipt))
                },
                || from_text(PASSPHRASE, Purpose::Device),
            )
            .unwrap()
        }

        fn root_package(path: &Path) -> PublicRootKey {
            create_package::<Root>(
                path,
                || {
                    let payload = Zeroizing::new(vectors::root_payload());
                    let receipt = Root::receipt(&payload)?;
                    Ok((payload, receipt))
                },
                || from_text(PASSPHRASE, Purpose::Root),
            )
            .unwrap()
        }

        fn names(path: &Path) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(path)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }

        #[test]
        #[ignore = "uses Keychain Services; run only in the disposable account"]
        fn root_package_signs_the_vector_and_never_prompts() {
            require_authorized_profile();
            let fixture = Fixture::new();
            let path = fixture.0.join("root");
            let receipt = root_package(&path);
            assert_eq!(receipt.public_key, vectors::ROOT_PUBLIC_KEY);
            assert_eq!(receipt.root_fingerprint, vectors::ROOT_FINGERPRINT);
            let members = names(&path);
            assert_eq!(members.len(), 3, "{members:?}");
            let produced = members
                .iter()
                .find(|name| name.as_str() == ROOT_KEYCHAIN || name.as_str() == ROOT_DATABASE)
                .unwrap();
            let expected = if produced.as_str() == ROOT_KEYCHAIN {
                ROOT_KEYCHAIN_MARKER
            } else {
                ROOT_DATABASE_MARKER
            };
            observe_markers(&path, produced, expected);
            assert!(members.contains(&ROOT_MANIFEST.to_owned()));
            let database = members
                .iter()
                .find(|name| *name == ROOT_KEYCHAIN || *name == ROOT_DATABASE)
                .unwrap();
            assert!(members.contains(&marker_name::<Root>(database).unwrap().to_owned()));
            let manifest = std::fs::read_to_string(path.join(ROOT_MANIFEST)).unwrap();
            assert!(!manifest.contains("device_id"));
            assert_eq!(show_root(&path).unwrap(), receipt);
            let message = vectors::decode_root(&vectors::organization_acceptance());
            let sign = || sign_organization_acceptance(&path, &message);
            assert_eq!(sign().unwrap().to_vec(), vectors::organization_signature());
            lock_root(&path).unwrap();
            assert!(
                sign().is_err(),
                "a locked root store refuses without prompting"
            );
            assert!(show_root(&path).is_err());
            let wrong = || from_text(WRONG, Purpose::Root);
            assert!(unlock_package::<Root>(&path, wrong).is_err());
            assert!(sign().is_err());
            unlock_package::<Root>(&path, || from_text(PASSPHRASE, Purpose::Root)).unwrap();
            assert_eq!(sign().unwrap().to_vec(), vectors::organization_signature());
            lock_root(&path).unwrap();
        }

        #[test]
        #[ignore = "uses Keychain Services; run only in the disposable account"]
        fn device_package_signs_every_team_vector_and_binds_to_its_payload() {
            require_authorized_profile();
            let fixture = Fixture::new();
            let path = fixture.0.join("device");
            let receipt = device_package(&path);
            assert_eq!(receipt.device_id, vectors::DEVICE);
            let produced = names(&path)
                .into_iter()
                .find(|name| name == KEYCHAIN || name == DATABASE)
                .unwrap();
            let expected = if produced == KEYCHAIN {
                KEYCHAIN_MARKER
            } else {
                DATABASE_MARKER
            };
            observe_markers(&path, &produced, expected);
            for (code, message, signature, offsets) in vectors::device_messages() {
                let signed = sign_team(&path, vectors::decode_device(&message)).unwrap();
                assert_eq!(signed.to_vec(), vectors::hex(signature), "code {code}");
                if let Some((device, credential)) = offsets {
                    for (at, other) in [
                        (device, vectors::OTHER_DEVICE),
                        (credential, vectors::OTHER_CREDENTIAL),
                    ] {
                        let changed = vectors::with_identifier(&message, at, other);
                        let decoded = DeviceTeamMessage::decode(&changed).unwrap();
                        assert!(sign_team(&path, decoded).is_err(), "code {code}");
                    }
                }
            }
            lock(&path).unwrap();
            let message = vectors::decode_device(&vectors::device_messages()[3].1);
            assert!(sign_team(&path, message).is_err());
        }

        /// A package of the base kind whose item breaks one rule: another
        /// kind's service, or another kind's payload.
        trait Sample: Kind {
            const OTHER_SERVICE: &'static str;
            fn sample() -> Self::Receipt;
            fn own_payload() -> Vec<u8>;
            fn other_payload() -> Vec<u8>;
        }

        impl Sample for Device {
            const OTHER_SERVICE: &'static str = ROOT_SERVICE;
            fn sample() -> PublicDeviceKey {
                Device::receipt(&vectors::device_payload()).unwrap()
            }
            fn own_payload() -> Vec<u8> {
                vectors::device_payload()
            }
            fn other_payload() -> Vec<u8> {
                vectors::root_payload()
            }
        }

        impl Sample for Root {
            const OTHER_SERVICE: &'static str = SERVICE;
            fn sample() -> PublicRootKey {
                Root::receipt(&vectors::root_payload()).unwrap()
            }
            fn own_payload() -> Vec<u8> {
                vectors::root_payload()
            }
            fn other_payload() -> Vec<u8> {
                vectors::device_payload()
            }
        }

        struct Broken<B, const OTHER_SERVICE: bool>(PhantomData<B>);

        impl<B: Sample, const OTHER_SERVICE: bool> Kind for Broken<B, OTHER_SERVICE> {
            type Receipt = B::Receipt;
            type Manifest = B::Manifest;
            const NOUN: &'static str = B::NOUN;
            const KEYCHAIN: &'static str = B::KEYCHAIN;
            const DATABASE: &'static str = B::DATABASE;
            const KEYCHAIN_MARKER: &'static str = B::KEYCHAIN_MARKER;
            const DATABASE_MARKER: &'static str = B::DATABASE_MARKER;
            const MANIFEST: &'static str = B::MANIFEST;
            const PENDING: &'static str = B::PENDING;
            const SERVICE: &'static str = if OTHER_SERVICE {
                B::OTHER_SERVICE
            } else {
                B::SERVICE
            };
            const PURPOSE: Purpose = B::PURPOSE;

            fn generate() -> Result<(Zeroizing<Vec<u8>>, B::Receipt), Failure> {
                // With the other service the payload is the right kind's; with
                // the right service it is the other kind's.
                let payload = if OTHER_SERVICE {
                    B::own_payload()
                } else {
                    B::other_payload()
                };
                Ok((Zeroizing::new(payload), B::sample()))
            }

            fn receipt(_: &[u8]) -> Result<B::Receipt, Failure> {
                Ok(B::sample())
            }

            fn credential_id(receipt: &B::Receipt) -> &str {
                B::credential_id(receipt)
            }

            fn encode_manifest(receipt: &B::Receipt, digest: String) -> Result<Vec<u8>, Failure> {
                B::encode_manifest(receipt, digest)
            }

            fn parse_manifest(bytes: &[u8]) -> Result<B::Manifest, Failure> {
                B::parse_manifest(bytes)
            }

            fn check_manifest(manifest: &B::Manifest, receipt: &B::Receipt) -> Result<(), Failure> {
                B::check_manifest(manifest, receipt)
            }
        }

        fn broken<B: Sample, const OTHER_SERVICE: bool>(path: &Path) {
            create_package::<Broken<B, OTHER_SERVICE>>(
                path,
                Broken::<B, OTHER_SERVICE>::generate,
                || from_text(PASSPHRASE, B::PURPOSE),
            )
            .unwrap();
        }

        #[test]
        #[ignore = "uses Keychain Services; run only in the disposable account"]
        fn cross_refusals_hold_against_the_real_framework() {
            require_authorized_profile();
            let fixture = Fixture::new();
            let device = fixture.0.join("device");
            let root = fixture.0.join("root");
            device_package(&device);
            root_package(&root);
            // Each loader refuses the other's package, in both directions.
            assert!(show(&root).is_err());
            assert!(show_root(&device).is_err());
            assert!(sign_team(
                &root,
                vectors::decode_device(&vectors::device_messages()[3].1)
            )
            .is_err());
            assert!(sign_organization_acceptance(
                &device,
                &vectors::decode_root(&vectors::organization_acceptance())
            )
            .is_err());
            assert!(lock_root(&device).is_err());
            assert!(lock(&root).is_err());
            // An item under the other kind's service is never found.
            let wrong_service_root = fixture.0.join("root-device-service");
            broken::<Root, true>(&wrong_service_root);
            assert!(show_root(&wrong_service_root).is_err());
            let wrong_service_device = fixture.0.join("device-root-service");
            broken::<Device, true>(&wrong_service_device);
            assert!(show(&wrong_service_device).is_err());
            // The other kind's payload under the right service and account.
            let device_in_root = fixture.0.join("root-84");
            broken::<Root, false>(&device_in_root);
            assert!(show_root(&device_in_root).is_err());
            let root_in_device = fixture.0.join("device-79");
            broken::<Device, false>(&root_in_device);
            assert!(show(&root_in_device).is_err());
            let _ = lock(&device);
            let _ = lock_root(&root);
        }
    }
}
