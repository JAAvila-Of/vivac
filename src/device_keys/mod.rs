#[cfg(any(windows, target_os = "macos", test))]
mod credential;
#[cfg(target_os = "linux")]
mod linux_create_command;
#[cfg(target_os = "linux")]
mod linux_custody_command;
#[cfg(target_os = "linux")]
mod linux_provision_command;
// The Linux custody candidate is compiled and tested by rust-launcher-probe.
#[cfg(all(target_os = "linux", test))]
#[allow(dead_code)]
mod linux_ssh_lifetime;
#[cfg(any(target_os = "macos", test))]
mod macos;
#[cfg(any(target_os = "macos", test))]
mod macos_password;
mod proof;
#[cfg(any(windows, target_os = "macos", test))]
mod root_credential;
#[cfg(test)]
pub(crate) mod team_vectors;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub(crate) use linux_custody_command::dispatch as dispatch_linux_custody;

use crate::args::Args;
use crate::artifacts::files;
use crate::failure::Failure;
use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use serde::de::DeserializeOwned;
#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
use serde::Serialize;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const MAX_PUBLIC_INPUT: u64 = 8 * 1024;

pub(crate) const USAGE: &str = "vivac device-key create <absolute-new-directory> [--json]\n\
vivac device-key show <absolute-directory> [--json]\n\
vivac device-key prove <absolute-key-directory> --challenge <absolute-file> [--json]\n\
vivac device-key verify-proof <absolute-file> [--json]\n\
vivac device-key inspect-proof <absolute-file> [--expected-candidate-sha256 <64-lowercase-hex-digits>] [--json]\n\
vivac device-key lock <absolute-directory> [--json]\n\
vivac device-key unlock <absolute-directory> [--json]\n\n\
Create or read a protected device key on Windows or macOS.\n\
Creation requires a new directory outside Git and .vivac.\n\
macOS requires a private parent and a terminal passphrase for creation or unlock.\n\
Lock and unlock require macOS; show and prove never prompt or unlock.\n\
Proof verification and candidate inspection work on every supported platform.\n\
Candidate reference matching does not establish trust or approval.\n\
Public receipts grant no membership or access and do not check challenge use.\n";

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct PublicDeviceKey {
    pub device_id: String,
    pub credential_id: String,
    pub public_key: String,
    pub protection: &'static str,
    pub status: &'static str,
}

fn refused(message: &str) -> Failure {
    Failure::usage(format!("Device key refused: {message}"))
}

/// The refusal of a root key: the same shape, its own noun.
#[cfg(any(windows, target_os = "macos", test))]
fn refused_root(message: &str) -> Failure {
    Failure::usage(format!("Root key refused: {message}"))
}

/// Re-labels a refusal raised by the code the two kinds share, so a root
/// operation never reports itself as a device key.
#[cfg(any(windows, target_os = "macos"))]
fn rooted(failure: Failure) -> Failure {
    match failure {
        Failure::Usage(message) => {
            Failure::Usage(message.replacen("Device key refused:", "Root key refused:", 1))
        }
        other => other,
    }
}

/// The team signing surface of the platform custody: typed messages in, a
/// signature out. No command calls it yet; `vivac team` will.
#[cfg(any(windows, target_os = "macos"))]
#[allow(dead_code)]
pub(crate) mod team {
    use super::root_credential::PublicRootKey;
    use crate::failure::Failure;
    use std::path::Path;
    use vivac_team_core::signing::{DeviceTeamMessage, OrganizationAcceptance};

    #[cfg(target_os = "macos")]
    use super::macos as backend;
    #[cfg(windows)]
    use super::windows as backend;

    /// Creates a root package. The directory must be new.
    pub(crate) fn create_root(path: &Path) -> Result<PublicRootKey, Failure> {
        backend::create_root(path)
    }

    pub(crate) fn show_root(path: &Path) -> Result<PublicRootKey, Failure> {
        backend::show_root(path)
    }

    /// Locks the root keychain explicitly.
    #[cfg(target_os = "macos")]
    pub(crate) fn lock_root(path: &Path) -> Result<(), Failure> {
        backend::lock_root(path)
    }

    /// Unlocks the root keychain, asking for its password on the terminal.
    /// Signing never prompts, so this comes first.
    #[cfg(target_os = "macos")]
    pub(crate) fn unlock_root(path: &Path) -> Result<(), Failure> {
        backend::unlock_root(path)
    }

    /// Signs with the device key. The message is bound to the identifiers the
    /// custody authenticates, never to ones the caller names.
    pub(crate) fn sign_device_message(
        path: &Path,
        message: DeviceTeamMessage,
    ) -> Result<[u8; 64], Failure> {
        backend::sign_team(path, message)
    }

    /// Signs the acceptance message with the root key.
    pub(crate) fn sign_organization_acceptance(
        path: &Path,
        message: &OrganizationAcceptance,
    ) -> Result<[u8; 64], Failure> {
        backend::sign_organization_acceptance(path, message)
    }
}

pub(crate) fn run(args: &Args) -> Result<i32, Failure> {
    if args.has("help") {
        if !args.unknown(&["help"]).is_empty()
            || !args.extra(1).is_empty()
            || !args.list("help").is_empty()
        {
            return Err(refused("unexpected arguments with --help."));
        }
        crate::output::outln!("{USAGE}");
        #[cfg(target_os = "linux")]
        crate::output::outln!("{}", linux_provision_command::USAGE);
        #[cfg(target_os = "linux")]
        crate::output::outln!("{}", linux_provision_command::ENDPOINTS_USAGE);
        #[cfg(target_os = "linux")]
        crate::output::outln!("{}", linux_provision_command::SESSIONS_USAGE);
        #[cfg(target_os = "linux")]
        crate::output::outln!("{}", linux_create_command::USAGE);
        #[cfg(target_os = "linux")]
        crate::output::outln!("{}", linux_custody_command::USAGE);
        return Ok(0);
    }
    let command = args.positional(0).unwrap_or_default();
    #[cfg(target_os = "linux")]
    if command == "provision-linux" {
        return linux_provision_command::run(args);
    }
    #[cfg(target_os = "linux")]
    if command == "provision-linux-endpoints" {
        return linux_provision_command::run_endpoints(args);
    }
    #[cfg(target_os = "linux")]
    if command == "provision-linux-sessions" {
        return linux_provision_command::run_sessions(args);
    }
    #[cfg(target_os = "linux")]
    if command == "create-linux" {
        return linux_create_command::run(args);
    }
    let allowed: &[&str] = match command {
        "create" | "show" | "verify-proof" | "lock" | "unlock" => &["json"],
        "prove" => &["json", "challenge"],
        "inspect-proof" => &["json", "expected-candidate-sha256"],
        _ => {
            return Err(refused(
                "expected create, show, prove, verify-proof, inspect-proof, lock or unlock.",
            ))
        }
    };
    if !args.unknown(allowed).is_empty() || !args.extra(2).is_empty() {
        return Err(refused("unexpected arguments or options."));
    }
    let path = absolute_path(args.positional(1))?;
    if command == "inspect-proof" {
        let expected = if args.has("expected-candidate-sha256") {
            let values = args.list("expected-candidate-sha256");
            if values.len() != 1 || args.has_missing_value("expected-candidate-sha256") {
                return Err(refused(
                    "exactly one expected candidate reference is required.",
                ));
            }
            proof::decode_hex::<32>(&values[0])?;
            Some(values[0].clone())
        } else {
            None
        };
        let document: proof::Proof = read_public_json(path)?;
        document.verify(proof::current_time()?)?;
        let reference = document.challenge.candidate_reference()?;
        if expected
            .as_ref()
            .is_some_and(|expected| *expected != reference)
        {
            return Err(refused(
                "the candidate reference does not match the expected reference.",
            ));
        }
        let expected_reference = if expected.is_some() {
            "matched"
        } else {
            "not_supplied"
        };
        print_candidate(
            &document.challenge,
            &reference,
            expected_reference,
            args.has("json"),
        );
        return Ok(0);
    }
    if command == "verify-proof" {
        let document: proof::Proof = read_public_json(path)?;
        document.verify(proof::current_time()?)?;
        print_proof(&document, "verified", args.has("json"));
        return Ok(0);
    }
    if matches!(command, "lock" | "unlock") {
        #[cfg(not(target_os = "macos"))]
        {
            return Err(refused("explicit keychain locking requires macOS."));
        }
        #[cfg(target_os = "macos")]
        {
            let status = if command == "lock" {
                macos::lock(path)?;
                "locked"
            } else {
                macos::unlock(path)?;
                "unlocked"
            };
            if args.has("json") {
                crate::output::outln!(
                    "{}",
                    serde_json::json!({"status": status, "protection": macos::PROTECTION})
                );
            } else {
                crate::output::outln!("Device key store {status}.");
            }
            return Ok(0);
        }
    }
    let challenge_path = if command == "prove" {
        let values = args.list("challenge");
        if values.len() != 1 {
            return Err(refused("exactly one --challenge file is required."));
        }
        Some(absolute_path(Some(&values[0]))?.to_path_buf())
    } else {
        None
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (path, challenge_path);
        Err(refused(
            "protected device-key storage requires Windows or macOS.",
        ))
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        #[cfg(target_os = "macos")]
        use macos as backend;
        #[cfg(windows)]
        use windows as backend;
        if let Some(challenge_path) = challenge_path {
            let challenge: proof::Challenge = read_public_json(&challenge_path)?;
            let now = proof::current_time()?;
            challenge.validate(now)?;
            let document = backend::prove(path, &challenge, now)?;
            document.verify(proof::current_time()?)?;
            print_proof(&document, "created", args.has("json"));
            return Ok(0);
        }
        let receipt = match command {
            "create" => backend::create(path)?,
            "show" => backend::show(path)?,
            _ => unreachable!(),
        };
        if args.has("json") {
            crate::output::outln!("{}", serde_json::json!(receipt));
        } else {
            crate::output::outln!("Device {}", receipt.device_id);
            crate::output::outln!("Credential {}", receipt.credential_id);
            crate::output::outln!("Public key {}", receipt.public_key);
            let protection = match receipt.protection {
                "windows_current_user_dpapi" => "Windows current user",
                "macos_classic_keychain_passphrase" => "macOS classic keychain passphrase",
                _ => unreachable!(),
            };
            crate::output::outln!("Protection: {protection}");
            crate::output::outln!("Status: local key only");
        }
        Ok(0)
    }
}

#[cfg(target_os = "linux")]
fn deliver_linux_reply(mut output: String) -> std::io::Result<()> {
    use std::io::Write;
    output.push('\n');
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(output.as_bytes())?;
    stdout.flush()
}

fn absolute_path(value: Option<&str>) -> Result<&Path, Failure> {
    value
        .filter(|value| !value.is_empty())
        .map(Path::new)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| refused("an explicit absolute path is required."))
}

fn print_proof(document: &proof::Proof, operation: &str, json: bool) {
    if json {
        crate::output::outln!("{}", serde_json::json!(document));
    } else {
        crate::output::outln!("Device enrollment possession proof {operation}.");
        crate::output::outln!("Device {}", document.challenge.device_id);
        crate::output::outln!("Credential {}", document.challenge.credential_id);
        crate::output::outln!("Signature {}", document.signature);
        crate::output::outln!("Authority and challenge use were not checked.");
    }
}

fn print_candidate(candidate: &proof::Challenge, reference: &str, expected: &str, json: bool) {
    if json {
        crate::output::outln!(
            "{}",
            serde_json::json!({
                "version": 1,
                "candidate": candidate,
                "candidate_sha256": reference,
                "expected_reference": expected,
                "status": "possession_only",
                "authority": "not_checked",
                "approval": "not_checked",
                "challenge_use": "not_checked",
            })
        );
    } else {
        crate::output::outln!("Device enrollment candidate possession proof verified.");
        crate::output::outln!("Version {}", candidate.version);
        crate::output::outln!("Intended organization {}", candidate.organization_id);
        crate::output::outln!("Intended principal {}", candidate.principal_id);
        crate::output::outln!("Device {}", candidate.device_id);
        crate::output::outln!("Credential {}", candidate.credential_id);
        crate::output::outln!("Public key {}", candidate.public_key);
        crate::output::outln!("Operation {}", candidate.operation_id);
        crate::output::outln!("Base revision {}", candidate.base_revision);
        crate::output::outln!("Nonce {}", candidate.nonce);
        crate::output::outln!("Issued at {}", candidate.issued_at);
        crate::output::outln!("Expires at {}", candidate.expires_at);
        crate::output::outln!("Candidate SHA-256 {reference}");
        crate::output::outln!("Expected reference: {expected}");
        crate::output::outln!("Authority, approval and challenge use were not checked.");
    }
}

fn read_public_json<T: DeserializeOwned>(path: &Path) -> Result<T, Failure> {
    let bytes = read_public_file(path).map_err(|error| match error {
        Failure::Io(error) => Failure::Io(std::io::Error::new(
            error.kind(),
            "public proof input could not be read safely",
        )),
        other => other,
    })?;
    serde_json::from_slice(&bytes)
        .map_err(|_| refused("the public proof input is malformed or has unsupported fields."))
}

fn read_public_file(path: &Path) -> Result<Vec<u8>, Failure> {
    let mut anchor = PathBuf::new();
    let mut names = Vec::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => anchor.push(component.as_os_str()),
            Component::Normal(name) => names.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(refused("public input cannot use parent traversal."))
            }
        }
    }
    let leaf = names
        .pop()
        .and_then(|name| name.to_str())
        .ok_or_else(|| refused("public input requires a named UTF-8 file."))?;
    let mut directory = Dir::open_ambient_dir(&anchor, cap_std::ambient_authority())?;
    for name in names {
        directory = directory.open_dir_nofollow(name)?;
    }
    let mut file = files::regular(&directory, leaf)?;
    files::require_single_link(&file)?;
    let size = file.metadata()?.len();
    if size > MAX_PUBLIC_INPUT {
        return Err(refused("public proof input exceeds 8 KiB."));
    }
    let mut bytes = Vec::with_capacity(size as usize);
    (&mut file)
        .take(MAX_PUBLIC_INPUT + 1)
        .read_to_end(&mut bytes)?;
    files::require_single_link(&file)?;
    if bytes.len() as u64 != size || file.metadata()?.len() != size {
        return Err(refused("public proof input changed while being read."));
    }
    Ok(bytes)
}
