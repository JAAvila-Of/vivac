// These candidates remain outside the product's runtime and SQLite process.
use vivac_team_core as team_authority;

#[cfg(target_os = "linux")]
#[allow(dead_code)]
mod durable;

#[cfg(target_os = "linux")]
mod network;

#[allow(dead_code)]
mod approval;

#[cfg(all(target_os = "linux", feature = "coordinator-probe"))]
#[allow(dead_code)]
mod admission;

#[cfg_attr(not(test), allow(dead_code))]
mod registration;

// Reuse the product's strict proof parser and verifier without its key providers.
#[allow(dead_code)]
#[path = "../../../src/device_keys/proof.rs"]
mod enrollment_proof;

mod failure {
    #[derive(Debug)]
    pub(crate) struct Failure(pub(crate) String);

    impl std::fmt::Display for Failure {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str(&self.0)
        }
    }

    impl std::error::Error for Failure {}
}

fn refused(message: &str) -> failure::Failure {
    failure::Failure(message.to_owned())
}

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    network::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The authority store is not supported on this platform.");
    std::process::exit(2);
}
