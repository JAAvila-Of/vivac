//! A server that lies, for the acceptance runs and nothing else.
//!
//! Compiled only with the `fork-lab` feature, and active only in a process
//! whose environment says `VIVAC_FORK_LAB=lie`. Such a server shows every
//! session a digest it does not hold, in `Session` and `Advanced`, and reports
//! the checkpoint itself in each Outcome. A client that signs for what it
//! was shown therefore meets another digest at its own revision, which is the
//! case the client's fork rule exists for. Admission is untouched: the store
//! decides against its real history, so nothing signed for the shown one is
//! ever admitted.
//!
//! A release never builds this, and nothing else reads the environment.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};
use vivac_team_core::transport::Notice;

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Starts lying if the environment asks for it, and says so in the log.
pub(super) fn from_environment() {
    if std::env::var("VIVAC_FORK_LAB").as_deref() == Ok("lie") {
        ACTIVE.store(true, Ordering::SeqCst);
        let _ = writeln!(
            std::io::stderr(),
            "fork-lab: sessions are shown a digest this server does not hold"
        );
    }
}

pub(super) fn active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

/// The same revision with a digest the store never produced.
pub(super) fn forged_notice(notice: Notice) -> Notice {
    let mut digest = Sha256::new();
    digest.update(b"vivac.fork-lab\0");
    digest.update(notice.digest);
    Notice {
        revision: notice.revision,
        digest: digest.finalize().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forged_notice_keeps_its_revision_and_never_shows_the_real_digest() {
        let real = Notice {
            revision: 7,
            digest: [3; 32],
        };
        let shown = forged_notice(real);
        assert_eq!(shown.revision, 7);
        assert_ne!(shown.digest, real.digest);
        assert_eq!(forged_notice(real), shown);
    }
}
