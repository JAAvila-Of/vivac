//! The build without the `team` feature: team mode is not compiled in, and
//! what would reach it is refused plainly rather than half working (`d4495`).
#![cfg(not(feature = "team"))]

mod common;
use common::Sandbox;

#[test]
fn device_key_says_this_build_has_no_team_mode() {
    let s = Sandbox::new_empty("team-off-device-key");
    for args in [
        &["device-key", "show", "/tmp/x"][..],
        &["device-key", "--help"][..],
        &["device-key", "open-linux", "c1"][..],
    ] {
        let (out, code) = s.run(args);
        assert_eq!(code, 2, "{args:?}: {out}");
        assert!(out.contains("built without team mode"), "{args:?}: {out}");
        assert!(!out.contains("vivac device-key create"), "{args:?}: {out}");
    }
}

#[test]
fn internal_custody_arguments_are_refused_as_usage() {
    let s = Sandbox::new_empty("team-off-internal");
    for arg in [
        "--internal-linux-keeper",
        "--internal-linux-session-keeper",
        "--internal-linux-discover",
    ] {
        let (out, code) = s.run(&[arg]);
        assert_eq!(code, 2, "{arg}: {out}");
        assert!(!out.contains("panicked"), "{arg}: {out}");
    }
}
