//! `vivac` — provenance of work.
//!
//! A tree where every node knows which node it was born from, so that "why
//! are we here?" can still be answered months later.
//!
//! It detects nothing and guesses nothing. That was the earlier thesis and it
//! failed both of its decision gates: what got detected was not the lost
//! thread. Capture is explicit and hangs off the seams of the work --a node
//! is opened when you start, closed when you finish-- because the one thing
//! actually measured is that an operation asking for a judgement of relevance
//! never gets called under load.

mod agents;
mod anchor;
mod args;
mod artifacts;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_attended_terminal.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
mod attended_terminal;
mod backup;
mod brief;
mod changes;
mod check;
mod clock;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_creation_ciphertext.rs"]
mod creation_ciphertext;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_attended_creation_input.rs"]
mod creation_input;
#[cfg(feature = "team")]
mod device_keys;
mod event;
mod failure;
mod frame;
mod glob;
mod id;
mod import;
mod index;
mod lane;
mod lane_finish;
mod lane_review;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_admission_storage.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
mod linux_admission_storage;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_creation_binding.rs"]
mod linux_creation_binding;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_creation_producer.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
mod linux_creation_producer;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_creation_record.rs"]
mod linux_creation_record;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_creation_storage.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
mod linux_creation_storage;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_current_admission.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
pub mod linux_current_admission;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_custody_anchor.rs"]
mod linux_custody_anchor;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_custody_provision.rs"]
mod linux_custody_provision;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_custody_retirement.rs"]
mod linux_custody_retirement;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_custody_root.rs"]
mod linux_custody_root;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_endpoint_codec.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
mod linux_endpoint_codec;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_endpoint_runtime.rs"]
mod linux_endpoint_runtime;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_gate.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
mod linux_gate;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_ipc.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
mod linux_ipc;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_loader.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
mod linux_loader;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_openssh_package.rs"]
mod linux_openssh_package;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_reservation.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
mod linux_reservation;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_resident_reader.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
mod linux_resident_reader;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_retained_removal.rs"]
mod linux_retained_removal;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_session.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
pub mod linux_session;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_session_cgroup.rs"]
mod linux_session_cgroup;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_session_closing.rs"]
mod linux_session_closing;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_session_control.rs"]
mod linux_session_control;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_session_keeper.rs"]
mod linux_session_keeper;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_session_opening.rs"]
mod linux_session_opening;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_session_record.rs"]
mod linux_session_record;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_spawn.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
pub mod linux_spawn;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_supervisor_start.rs"]
mod linux_supervisor_start;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_team_signing.rs"]
#[allow(
    dead_code,
    reason = "The team client's product signer calls it; until then only the custody acceptance does."
)]
mod linux_team_signing;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_user_manager.rs"]
mod linux_user_manager;
mod mcp;
mod model;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_opening_publication.rs"]
mod opening_publication;
mod ops;
mod outcome;
mod output;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_package_storage.rs"]
#[allow(
    dead_code,
    reason = "The shared custody module also serves the native probes."
)]
mod package;
mod params;
mod plan;
mod project;
mod reconcile;
mod redact;
mod registry;
mod relocate;
mod render;
mod repos;
#[cfg(test)]
mod sanitation;
mod session;
mod setup;
mod sites;
mod store;
mod style;
#[cfg(test)]
mod test_alloc;
#[cfg(all(target_os = "linux", feature = "team"))]
#[path = "device_keys/linux_ubuntu_provider.rs"]
mod ubuntu_provider;
mod update;
mod web;
mod width;

use args::Args;
use failure::Failure;
use output::outln;

pub(crate) const BACKUP_USAGE: &str =
    "vivac backup create <new-directory> [--lane-root <lane-id>=<directory>] [--json]\n\
vivac backup verify <backup-directory> [--json]\n\
vivac backup recover <backup-directory> --to <new-directory> --source-retired [--json]\n\n\
Create a private local copy of the tree, retained artifacts and managed agent files.\n\
Additional lane roots are explicit. Missing or changed custody files refuse the copy.\n\
Verify does not activate a project. Recover needs a new destination and refuses\n\
known live copies even when --source-retired is given. Local packages are not encrypted.\n";

const USAGE: &str = r#"vivac - provenance of work

  The agent writes (the stack carries the tree on its own)

    vivac focus <id> [--reopen]               step back into a node
    vivac push "<title>" --why "<reason>"     open a node and stack it
          [--type goal|task|decision|question|constraint|finding|assumption
                  |pillar|rule]
          [--blocks]         its parent cannot close until this one closes
          [--parent N]       under N and not the focus; the stack goes to N
          [--root]           born at the root; the stack keeps only it
          [--ref R] [--governs G] [--supersedes d9]
          [--arm "<command>"]  what verifies a rule; vivac never runs it
          [--arm-dir <dir>]    where it runs, relative to where .vivac lives
          [--against "r12: <why>"]  on a decision: what it was judged against
    vivac pop ["<outcome>"] [--next "<...>"]  close the focus, back to the
                                              parent
    vivac park [<id>] ["<reason>"] [--until <date>]
                                              park it: feeds DO NOT TOUCH NOW
          [--until YYYY-MM-DD]  back in the brief on that date, under BACK
                                FROM PARKED
    vivac promote [<id>]                      the focus becomes a goal of its
                                              own
    vivac abandon [<id>] ["<reason>"] [--cascade]
          [--rescue <id>]    saves it and its own; it still hangs where it
                             was born, nothing is reparented

  Without touching the stack

    vivac add "<title>" [--parent N | --root] [--why "<reason>"] [--blocks]
          [--type goal|task|decision|question|constraint|finding|assumption
                  |pillar|rule]
          [--ref R] [--governs G] [--supersedes d9]
          [--arm "<command>"]  what verifies a rule; vivac never runs it
          [--arm-dir <dir>]    where it runs, relative to where .vivac lives
          [--against "r12: <why>"]  on a decision: what it was judged against
          [--pending]  on a finding: keep it open, it asks for something
          [--said "<words>"]  on a norm: the person's exact words, as they typed
                              them; without it the norm is a proposal
    vivac done <id> ["<outcome>"] [--force]
    vivac note [<id>] "<note>"
    vivac block <id> [--off]
    vivac arm <rule> "<command>" --dir <dir> [--off]
    vivac attest <id>... [--said "<words>"]   confirm a proposal: with the
                                              person's exact words, or with
                                              none at a terminal
    vivac declare <decision> --against "r12: <why>"
    vivac decide "<title>" --reason "<r>" [--parent N | --root]
          [--alternative X] [--supersedes d9] [--blocks]
          [--ref R] [--governs G]
          [--against "r12: <why>"]  what it was judged against; repeat it
    vivac flag <id> suspect|review|stale --why "<reason>"  [--off]
          [--on YYYY-MM-DD]  review only: it sleeps until that date

  Safe stops

    vivac save ["<label>"] [--next "<what you were about to do>"]
    vivac restore <v>                         rebuilds the stack, gives the diff
    vivac vivacs                              the stops, latest first

  The maintainer reads          (--json on all of them but the brief)

    vivac brief [--budget 1500] [--now <date>]
                                              where you are and what NOT to
                                              touch
    vivac why <id> [--full] [--only]          WHY WE ARE HERE
                                              --full: anchor, standing
                                              decisions and open siblings,
                                              per step of the path, and
                                              every note
                                              --only: the node alone
    vivac tree [id] [--all]                   the tree, with false closes marked
    vivac open [--all] [--dormant] [--now <date>]
                                              open fronts and their lineage
                                              --dormant: fronts untouched
                                              for 30 days or more
    vivac find "<text>" [--everywhere]        every node whose words match
                                              --everywhere: every project
                                              the registry knows
    vivac stack [--lanes]                     where you are right now
                                              --lanes: every folder of this
                                              product, and what it is on
    vivac parked                              DO NOT TOUCH NOW
    vivac flagged                             every flag, and the reviews to come
    vivac rules                               the pillars, rules and invariants
                                              that govern this project
    vivac triage                              what can be pruned, and with what
    vivac reconcile [--since <v>] [--all]     files that changed with nothing
                                              in the tree claiming them
    vivac changes [--since <v>|manual]        what moved since a stop, or
                                              since the last one you made
    vivac stats                               numbers
    vivac check [--gates]                     invariants; belongs in CI
          --gates    also every tree on this machine that nobody opens
    vivac doctor [claude-code|codex|antigravity|opencode]
                                              project setup and observed hooks
          --json     checks, statuses and steps to fix them

  Agent custody

    vivac agents [--json]                    inventory across project harnesses
    vivac agents sync                       sources/destinations, assignments, review
    vivac agents inventory                  read-only machine inventory
    vivac agents assist --selection <json|file>
                                              read pinned prompts and destination catalogs
    vivac agents plan --selection <json|file>  preview a complete selection
    vivac agents apply --selection <json|file> --plan-digest <sha256> --yes
                                              apply the exact reviewed plan
    vivac agents compare --selection <json|file>
                                              compare pinned native references
    vivac agents reconcile [<id>] [--harness H] [--yes|--dry-run]
                                              preview or apply independent plans
          --mode automatic|manual --yes --why "<reason>"
                                              authorize or disable lane automation
    vivac agents import [<id>] --harness H --path <relative>
          --yes --why "<reason>"              preserve the complete native prompt
    vivac agents scan [--harness H] [--json]  discover project agents
    vivac agents status [<id>] [--harness H] [--json]
                                              declared, configured and reported
    vivac agents show <id> [--json]          contract and explicit assignments
    vivac agents add --definition <file> --why "<reason>"
    vivac agents set <id> --definition <file> --why "<reason>"
          [--parent N] [--against "r12: <why>"]  revision provenance
    vivac agents bind <id> --harness H --path <relative>
    vivac agents adopt <id> --harness H --path <relative>
          --digest <sha256> --why "<reason>"  review an existing destination
    vivac agents diff <id> [--harness H] [--json]  materialization plan
    vivac agents sync [<id>] [--harness H] [--json]
          [--yes] [--dry-run] [--accept-digest <sha256>]
                                              preview, then materialize
    vivac agents detach <id> --harness H --path <relative>
    vivac agents retire <id> --why "<reason>" retire without deleting files
    vivac agents observe <id> --harness H --path <relative>
          --revision <node> --model M --effort E --evidence "<reason>"
                                              record reported runtime evidence
    Explicit operations and --json return JSON. Add, set, adopt and retire accept
    --parent N and --against "p12: <why>". Without a terminal sync previews;
    --dry-run always writes nothing, including when --yes is present.
    Guided sync shows the original model and effort, local catalog choices and
    configuration differences. It applies only the plan you review and confirm.
    Setup connects harnesses; it does not import or synchronize their agents.

  Local artifact custody

    vivac artifacts [--all] [--json]         selected deliveries; no byte checks
    vivac artifacts policy [--allow-insecure-artifacts=<true|false|1|0>] [--json]
                                            inspect or explicitly change project capture policy
    vivac artifacts capabilities [--json]    engine formats and limits; no project needed
    vivac artifacts capture <path> --from <node> --description <text> [--artifact <id>] [--json]
                                            retain UTF-8 locally, up to 100 MiB; strict privacy by default
    vivac artifacts capture --bundle <selection.json> --from <node> --description <text> [--artifact <id>] [--json]
                                            retain a complete frontend revision; query capabilities for SQLite
      --description <text>                  what the delivery does; one line, up to 280 characters
    vivac artifacts show <id> [--revision <id>] [--json]
    vivac artifacts check <id> [--revision <id>] [--json]
    vivac artifacts check --store [--json]    check retained bytes and unrecorded objects
    vivac artifacts restore <id> --revision <id> --to <new-path> [--json]
    vivac artifacts preview <id> --revision <id> [--no-open] [--json]
                                            open a retained HTML revision in a restricted browser view
    vivac artifacts restore --orphan <revision-id> --to <new-path> [--json]

  Session

    vivac session start [--hook]              the brief, ready to inject
      --context codex                        bounded complete JSON; requires --hook
      --context claude-module                experimental complete JSON; requires --hook
                                             module installed by setup claude-code
      --context antigravity                  complete JSON; requires --hook; also goes
                                             with session end and session prompt
      --context opencode                     plain text; requires --hook; also goes
                                             with session end and session prompt
    vivac session end   [--hook]              automatic stop at close
          --dry-run  what closing would do, and what the hook last did
    vivac session others                      other sessions active in this lane
    vivac session prompt [--hook]             a nudge when nothing was written
    vivac session guard --hook               non-blocking opening check; requires --hook
    vivac mcp                                 serve the tree over MCP
    vivac web [--port N] [--no-open]          the tree in a browser, and
          [--project P]                       nowhere but this machine

  Getting started

    vivac init [--dry-run] [--yes] [--undo] [--lane-name <name>]
                                              plant .vivac/ here, or answer
                                              which tree this folder belongs to
          [--name <name>]    the product's name, instead of the folder's;
                             only when init plants a tree
    vivac init --join <name|path> [--lane-name <name>]
                                              join this folder to a tree that
                                              lives somewhere else
    vivac init --new-tree                     plant here even if this
                                              folder's repositories already
                                              belong to a tracked product
    vivac share [on|off]                      whether other projects can find
                                              what this one knows
    vivac scope [legacy|work]                 whether a norm reaches a session
                                              only where its work applies
    vivac setup claude-code [--dry-run] [--yes] [--undo]
                                              write what Claude Code needs here:
                                              hooks, the MCP server, a skill
    vivac setup claude-code --user [--dry-run] [--yes] [--undo]
    vivac setup codex --user [--dry-run] [--yes] [--undo]
    vivac setup antigravity --user [--dry-run] [--yes] [--undo]
    vivac setup opencode --user [--dry-run] [--yes] [--undo]
                                              write it once in the harness's own
                                              configuration folder, for every
                                              folder, with no project file
    vivac setup codex [--dry-run] [--yes] [--undo]
                                              write what Codex needs here:
                                              hooks, the MCP server, a skill.
                                              Every flag above means the same
    vivac setup antigravity [--dry-run] [--yes] [--undo]
                                              write what Antigravity needs here:
                                              hooks, the MCP server, a skill
    vivac setup opencode [--dry-run] [--yes] [--undo]
                                              write what OpenCode needs here:
                                              a plugin, the MCP server, a skill
    vivac setup --refresh [--dry-run]         bring every setup on this
                                              machine up to this version,
                                              after one question
    vivac relocate <destination> [--lane-name <name>]
                                              move the tree there, run from the
                                              folder that holds it; this one
                                              stays a lane of it, with its own
                                              thread
    vivac lane finish [<lane>] [--yes <code>]
                                              close the open work born in a
                                              lane; without --yes, only list
                                              it and the code --yes takes
          [--keep <id>]      repeatable: leave that node open, and the
                             lane's own nodes above it
    vivac lane reopen [<lane>]                undo that finish: the work it
                                              closed comes back as it was
    vivac lane review                         which lanes quiet for 30 days
                                              can be finished, and what
                                              holds the rest
    vivac update                              how this vivac was installed
                                              and the command to replace
                                              it; on Windows, sets the
                                              running copy aside first,
                                              and offers the setup the
                                              new version needs
    vivac backup create <new-directory> [--lane-root <id>=<directory>] [--json]
                                              make a private local recovery copy
    vivac backup verify <backup-directory> [--json]
                                              verify it without activating it
    vivac backup recover <backup-directory> --to <new-directory>
          --source-retired [--json]           recover after retiring the source

  Rarely needed

    vivac import <tree.json>                  bring in a tree from the Python
                                              prototype vivac grew out of
    vivac device-key --help                   device keys for team mode,
                                              which is not there yet

  Exit codes
    0 fine   1 the model refuses   2 usage   3 redaction guard   4 no .vivac
    5 input/output error, a tree written by a newer vivac, or a tree
      another process kept locked
"#;

/// What `device-key` answers in a build without the `team` feature: the
/// command stays known, so it is refused for what it is (`d4495`).
#[cfg(not(feature = "team"))]
const NO_TEAM_MODE: &str = "this vivac was built without team mode, which is not released yet. \
     Device keys need a build with --features team.";

/// Whether a line of `USAGE` is one of its section headings: the lines
/// `print_usage` bolds on a terminal, and nothing else in the help ever is.
/// A heading is indented two spaces and everything under it four or more,
/// so the indent says which is which. A list of the headings was kept here
/// once, and two sections added later never made it onto it.
fn is_usage_heading(line: &str) -> bool {
    line.strip_prefix("  ")
        .is_some_and(|rest| rest.starts_with(|c: char| !c.is_whitespace()))
}

/// `USAGE`, as printed: unchanged without a terminal or `CLICOLOR_FORCE`
/// behind stdout, and with each of its headings bold on one. Styles and
/// wrapping exist only for a person at a terminal, and `USAGE` never wraps
/// by width regardless -- it is fixed prose, laid out by hand.
fn print_usage() {
    if !style::enabled(style::Stream::Out) {
        print!("{USAGE}");
        return;
    }
    let mut styled = String::with_capacity(USAGE.len());
    for line in USAGE.split_inclusive('\n') {
        let (body, newline) = match line.strip_suffix('\n') {
            Some(b) => (b, "\n"),
            None => (line, ""),
        };
        if is_usage_heading(body) {
            styled.push_str(&style::bold(style::Stream::Out, body));
        } else {
            styled.push_str(body);
        }
        styled.push_str(newline);
    }
    print!("{styled}");
}

/// Every command the CLI actually dispatches, exactly as `USAGE` names
/// them: `commands_and_usage_stay_in_sync` keeps the two from drifting
/// apart. `unknown_command` walks this before anything else runs (`d772`),
/// so a command left off it would read as unknown no matter what
/// `dispatch` does with it further down.
///
/// `hooks` is deliberately not here: it is gone (`d557`) and answers with
/// its own tombstone, which `unknown_command` is never allowed to shadow --
/// see the `cmd != "hooks"` guard where this is read.
const COMMANDS: &[&str] = &[
    "focus",
    "push",
    "pop",
    "park",
    "promote",
    "abandon",
    "add",
    "done",
    "note",
    "block",
    "arm",
    "attest",
    "declare",
    "decide",
    "flag",
    "save",
    "restore",
    "vivacs",
    "brief",
    "why",
    "tree",
    "open",
    "find",
    "share",
    "scope",
    "stack",
    "parked",
    "flagged",
    "rules",
    "triage",
    "reconcile",
    "changes",
    "stats",
    "check",
    "doctor",
    "agents",
    "artifacts",
    "session",
    "mcp",
    "web",
    "init",
    "setup",
    "relocate",
    "lane",
    "update",
    "import",
    "backup",
    "device-key",
];

/// `vivac share [on|off]` (`d916`). Closing needs no terminal and no
/// question: it can only keep more to itself. Reopening does both, so that
/// what a person closed is only ever reopened by a person.
fn share(root: &std::path::Path, a: &Args) -> Result<i32, Failure> {
    let word = a.positional(0);
    if let Some(w) = word {
        if !matches!(w, "on" | "off") || !a.extra(1).is_empty() {
            return Err(Failure::usage("usage: vivac share [on|off]"));
        }
    }
    let mut tree = store::Store::open(root.to_path_buf())?;
    let name = render::project_name(root);
    match word {
        None if tree.config.shares() => {
            outln!("  {name} shares what it knows with the other projects on this machine.");
            outln!("  To keep it to itself:  vivac share off");
        }
        None => {
            outln!("  {name} keeps what it knows to itself.");
            outln!("  To share it again, from a terminal:  vivac share on");
        }
        Some("off") if !tree.config.shares() => {
            outln!("  {name} already keeps what it knows to itself.");
        }
        Some("off") => {
            tree.set_sharing(false)?;
            outln!("  {name} now keeps what it knows to itself: other projects on this machine no longer find it.");
            outln!("  To share it again, from a terminal:  vivac share on");
        }
        Some(_) if tree.config.shares() => {
            outln!("  {name} already shares what it knows.");
        }
        Some(_) => {
            if !setup::stdin_is_terminal() {
                return Err(Failure::Model(
                    "  Sharing again needs a person at a terminal, and there is none here.\n  \
                     An agent cannot reopen a project that was closed: type  vivac share on  in a terminal."
                        .to_string(),
                ));
            }
            let prompt = format!(
                "Other projects on this machine will find what {name} knows. Share it? [y/N] "
            );
            if setup::ask(&prompt) {
                tree.set_sharing(true)?;
                outln!("  {name} shares what it knows again.");
            } else {
                outln!("  Nothing changed.");
            }
        }
    }
    Ok(0)
}

/// `vivac scope [legacy|work]`. Reading it is free. Going back to `legacy`
/// only makes more norms reach a session, so it needs no question. Going to
/// `work` changes which norms reach every session, so it needs a person at
/// a terminal who has looked at the tree's norms, and an agent cannot do
/// it: it stays out of MCP.
fn scope(root: &std::path::Path, located: &store::Located, a: &Args) -> Result<i32, Failure> {
    let requested = match a.positional(0) {
        None => None,
        Some("legacy") => Some(event::Scope::Legacy),
        Some("work") => Some(event::Scope::Work),
        Some(_) => return Err(Failure::usage("usage: vivac scope [legacy|work]")),
    };
    if let [first, ..] = a.extra(1) {
        return Err(Failure::usage(format!(
            "scope does not take \"{first}\".

  It takes one word of its own: legacy or work."
        )));
    }
    let ctx = ops::Ctx::load(
        store::Store::open(root.to_path_buf())?,
        ops::Whose::Resolved(located),
    )?;
    let name = render::project_name(root);
    let current = ctx.tree.scope();
    let Some(requested) = requested else {
        match current {
            event::Scope::Legacy => {
                outln!("  {name} scope: legacy.");
                outln!("  A norm under a root task counts as the project's own, and one anywhere on the focus line reaches the brief.");
                outln!("  To scope norms by work, from a terminal:  vivac scope work");
            }
            event::Scope::Work => {
                outln!("  {name} scope: work.");
                outln!("  Only a norm with no parent is the project's own; one under a task reaches the brief while that task is on the focus line and not closed.");
                outln!("  To go back:  vivac scope legacy");
            }
        }
        return Ok(0);
    };
    if requested == current {
        outln!("  {name} is already in {} scope.", requested.word());
        return Ok(0);
    }
    if requested == event::Scope::Work {
        // Refused before the question: a yes could not be written anyway.
        ctx.refuse_finished()?;
        if !setup::stdin_is_terminal() {
            return Err(Failure::Model(
                "  Moving to work scope changes which norms reach a session, and there is no terminal here.
                   A person does it after reading the tree's norms: type  vivac rules  and then  vivac scope work  in a terminal."
                    .to_string(),
            ));
        }
        let prompt = format!(
            "Norms will reach a session only where their work applies. Scope {name} by work? [y/N] "
        );
        if !setup::ask(&prompt) {
            outln!("  Nothing changed.");
            return Ok(0);
        }
    }
    drop(ctx);
    let mut ctx = ops::Ctx::load_for_write(
        store::Store::open(root.to_path_buf())?,
        ops::Whose::Resolved(located),
    )?;
    ctx.lock_for_write()?;
    if ctx.tree.scope() == requested {
        outln!("  {name} is already in {} scope.", requested.word());
        return Ok(0);
    }
    ops::set_scope(&mut ctx, requested)?;
    outln!("  {name} is now in {} scope.", requested.word());
    Ok(0)
}

/// A synonym typed for a command that does exist, paired with the second
/// line `unknown_command` gives instead of guessing which flags it takes:
/// the word for a thing an agent already knows how to ask for, spelled
/// differently (`d772`, `f770`).
const COMMAND_HINTS: &[(&[&str], &str)] = &[
    (
        &[
            "show", "get", "read", "view", "cat", "info", "describe", "inspect",
        ],
        "  To read a node and why it exists:  vivac why <id>",
    ),
    (&["list", "ls"], "  What is still open:  vivac open"),
    (
        &["search", "grep", "query"],
        "  To search the tree:  vivac find \"<words>\"",
    ),
    (
        &["status", "where", "context"],
        "  Where you are and what not to touch:  vivac brief",
    ),
    (
        &["close", "finish", "complete", "resolve"],
        "  To close a node:  vivac done <id> \"<outcome>\", or the focus:  vivac pop",
    ),
    (
        &["new", "create", "start"],
        "  To open a node:  vivac push \"<title>\" --why \"<why>\"",
    ),
    (
        &["log", "history", "diff"],
        "  What moved since a stop:  vivac changes",
    ),
    (
        &["upgrade", "self-update", "selfupdate"],
        "  To install a new vivac:  vivac update",
    ),
];

/// Levenshtein edit distance: insert, delete and substitute each cost one.
/// Hand-rolled rather than pulled in, the same call `args.rs`'s own module
/// doc makes about the parser itself -- a command name is a handful of
/// characters, so the O(n*m) table this walks is never a cost worth a
/// dependency.
fn edit_distance(x: &str, y: &str) -> usize {
    let x: Vec<char> = x.chars().collect();
    let y: Vec<char> = y.chars().collect();
    let mut row: Vec<usize> = (0..=y.len()).collect();
    for (i, &p) in x.iter().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, &q) in y.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if p == q {
                prev
            } else {
                1 + prev.min(row[j]).min(above)
            };
            prev = above;
        }
    }
    row[y.len()]
}

/// The second line `unknown_command` gives, when it has one to give: a
/// known synonym's own hint first, and only then the closest real command
/// within two edits, ties broken alphabetically (`d772`).
fn unknown_command_hint(cmd: &str) -> Option<String> {
    for (words, hint) in COMMAND_HINTS {
        if words.contains(&cmd) {
            return Some(hint.to_string());
        }
    }
    let mut best: Option<(&str, usize)> = None;
    for &candidate in COMMANDS {
        let distance = edit_distance(cmd, candidate);
        if distance > 2 {
            continue;
        }
        best = match best {
            Some((word, current))
                if current < distance || (current == distance && word < candidate) =>
            {
                Some((word, current))
            }
            _ => Some((candidate, distance)),
        };
    }
    best.map(|(candidate, _)| format!("  Closest:  vivac {candidate}"))
}

/// `d772`: a command that is not one of `COMMANDS` -- and is not the
/// `hooks` tombstone below, which answers on its own -- is refused before
/// any flag, positional or tree-lookup check runs, so a typo never gets
/// treated as if the command it named actually existed.
fn unknown_command(cmd: &str) -> Failure {
    let mut msg = format!("\"{cmd}\" is not a vivac command.");
    if let Some(hint) = unknown_command_hint(cmd) {
        msg.push('\n');
        msg.push_str(&hint);
    }
    msg.push_str("\n  Every command:  vivac --help");
    Failure::usage(msg)
}

/// A root that reached the registry with no identity to be keyed by, and
/// the lane it was seen under (its id and folder, when the folder carries
/// one), kept so the attempt can be made again once the command has run.
/// See `note_late`.
static LATE_SIGHTING: std::sync::OnceLock<(
    std::path::PathBuf,
    Option<(String, std::path::PathBuf)>,
)> = std::sync::OnceLock::new();

fn main() {
    #[cfg(all(target_os = "linux", feature = "team"))]
    if let Some(code) = linux_supervisor_start::dispatch() {
        std::process::exit(code);
    }
    #[cfg(all(target_os = "linux", feature = "team"))]
    if let Some(code) = device_keys::dispatch_linux_custody() {
        std::process::exit(code);
    }
    let code = run();
    // `std::process::exit` skips `Drop`, so a line still sitting in
    // `output`'s buffer would be lost rather than reach the reader.
    //
    // Flushed *before* the registry is written, not after: writing it can
    // wait on another process holding the registry lock, and the answer
    // this command already produced must not sit in a buffer behind a wait
    // for a side effect nobody asked about (`f603`).
    output::flush();
    note_late();
    // The single seat for the copy warning (`t594`): by
    // now the command has either written or it has not, so this is the one
    // place left in the whole process that can answer honestly.
    registry::warn_if_wrote();
    std::process::exit(code);
}

/// The second and last attempt to register a project whose log was empty when
/// the command started. An empty tree has no identity under `d201` and must not
/// get one; a tree whose first node was planted a moment ago does, and this is
/// where it exists. Still unable to fail anything: the command has already
/// produced its answer by the time this runs, and the one thing this can still
/// add is leaving `noted` for `warn_if_wrote`, below, to decide about.
fn note_late() {
    let (Some((root, lane)), Some(store_dir)) = (LATE_SIGHTING.get(), store::store_dir()) else {
        return;
    };
    if let Some(project_id) = store::first_event_id(root) {
        let noted = registry::note(
            &store_dir,
            &project_id,
            registry::Sighting {
                root,
                lane: lane.as_ref().map(|(id, dir)| (id.as_str(), dir.as_path())),
                repos: None,
            },
        );
        registry::set_pending(noted);
    }
}

/// `d4610`: the reads that print the tree's text go out inside the data
/// frame when they are text and not on a terminal. `rules` and the listing
/// of `lane finish` frame only the part that is not a norm in force.
fn frame_reads(cmd: &str, a: &Args) {
    if a.has("json") || !frame::stdout_is_framed() {
        return;
    }
    let how = match cmd {
        "why" | "find" | "open" | "tree" | "parked" | "flagged" | "triage" | "stack" | "vivacs"
        | "changes" => output::Framing::Whole,
        "rules" => output::Framing::Marked,
        "lane" if a.positional(0) == Some("finish") => output::Framing::Marked,
        _ => return,
    };
    output::frame(how);
}

fn run() -> i32 {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = argv.first().cloned() else {
        print_usage();
        return 0;
    };
    if matches!(cmd.as_str(), "-h" | "--help" | "help") {
        print_usage();
        return 0;
    }
    if matches!(cmd.as_str(), "-V" | "--version" | "version") {
        outln!("vivac {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    let a = match Args::parse(argv.into_iter().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            let c = e.code();
            // Whatever ran before the refusal has to reach stdout before it
            // reaches stderr, or the two streams interleave out of order
            // once a terminal merges them. Nothing has printed yet here, but
            // `dispatch`'s own error arm below needs the same flush, and the
            // two are kept identical rather than one of them drifting.
            output::flush();
            e.print_to_stderr();
            return c;
        }
    };

    frame_reads(&cmd, &a);
    match dispatch(&cmd, &a) {
        Ok(code) => code,
        Err(e) => {
            let bounded_opening = cmd == "session"
                && a.positional(0) == Some("start")
                && a.has("hook")
                && a.opt("context")
                    .is_some_and(session::supports_opening_context)
                && !matches!(e, Failure::Usage(_));
            let c = if bounded_opening {
                session::opening_preparation_failed(a.opt("context").unwrap());
                0
            } else {
                e.code()
            };
            // Whatever `dispatch` already buffered has to reach stdout
            // before the refusal reaches stderr, or the two streams
            // interleave out of order once a terminal merges them.
            output::flush();
            e.print_to_stderr();
            c
        }
    }
}

/// The brief's own header, and the session hooks that feed it: `t640`,
/// point 10 -- the same effective name every other surface that used to
/// derive one from a folder now shows, `render::project_name` reads it
/// from rather than a second copy of the same derivation.
fn project_name(ctx: &ops::Ctx) -> String {
    render::project_name(&ctx.store.root)
}

fn dispatch(cmd: &str, a: &Args) -> Result<i32, Failure> {
    // `d772`: ahead of every other check below -- flags, positionals, the
    // tree underfoot -- because none of those mean anything for a command
    // that does not exist. `hooks` answers with its own tombstone further
    // down and must not be shadowed by this.
    if !COMMANDS.contains(&cmd) && cmd != "hooks" {
        return Err(unknown_command(cmd));
    }
    let cwd = std::env::current_dir().map_err(Failure::Io)?;

    if cmd == "agents" {
        return agents::run(&cwd, a);
    }
    if cmd == "artifacts" {
        return artifacts::run(&cwd, a);
    }
    if cmd == "backup" {
        return backup::run(&cwd, a);
    }
    if cmd == "device-key" {
        #[cfg(feature = "team")]
        return device_keys::run(a);
        #[cfg(not(feature = "team"))]
        return Err(Failure::usage(NO_TEAM_MODE));
    }

    // Valid options per command. One that is not here is an error and not
    // silence: see `Args::unknown`.
    //
    // `--json` is listed command by command, and it used to be common to all
    // of them. Common meant every command took it and ten did something with
    // it: `vivac brief --json` and `vivac push "x" --json` both printed text
    // and left with a 0. A flag allowed everywhere and read in ten places is
    // the very failure this table exists to prevent, one level up (`f51`).
    //
    // This runs before every command below, including the ones that return
    // before ever touching a store: a command that does its job and along
    // the way ignores what it did not understand is exactly what `f51`
    // describes.
    let allowed: &[&str] = match cmd {
        "push" => &[
            "why",
            "type",
            "blocks",
            "root",
            "parent",
            "ref",
            "governs",
            "arm",
            "arm-dir",
            "against",
            "supersedes",
        ],
        "pop" => &["force", "next"],
        "decide" => &[
            "parent",
            "reason",
            "alternative",
            "supersedes",
            "ref",
            "governs",
            "blocks",
            "against",
            "root",
        ],
        "flag" => &["why", "off", "on"],
        "save" => &["next"],
        // The brief does not speak JSON, and that is a decision and not a
        // gap: the shape would have to be designed, it has no consumer
        // today, and the agent reads the brief as prose. `d53`.
        "brief" => &["budget", "now"],
        "session" => &["hook", "next", "budget", "now", "dry-run", "context"],
        "add" => &[
            "parent",
            "why",
            "type",
            "blocks",
            "ref",
            "governs",
            "arm",
            "arm-dir",
            "against",
            "root",
            "supersedes",
            "pending",
            "said",
        ],
        "done" => &["force"],
        "abandon" => &["cascade", "rescue"],
        "focus" => &["reopen"],
        "block" => &["off"],
        "arm" => &["dir", "off"],
        "attest" => &["said"],
        "declare" => &["against"],
        "tree" => &["all", "json"],
        "reconcile" => &["since", "all", "json"],
        "changes" => &["since", "json"],
        "web" => &["port", "no-open", "project"],
        "mcp" => &["context"],
        "hooks" => &[],
        // `d723` piece A: the same six `setup` already took, with the same
        // meaning -- planting is `init`'s job now, and these are what a
        // plant needs to say. A bare `init` still takes none of them, the
        // same as before this piece: see the guard below, ahead of the
        // block these six actually reach.
        "init" => &[
            "dry-run",
            "yes",
            "undo",
            "join",
            "new-tree",
            "lane-name",
            "name",
        ],
        // `--user` is setup's alone (`d4262`): it installs into a harness's
        // own configuration folder, which a tree has nothing to say about.
        "setup" => &[
            "dry-run",
            "yes",
            "undo",
            "join",
            "new-tree",
            "lane-name",
            "name",
            "user",
            "refresh",
        ],
        "relocate" => &["lane-name"],
        // `--yes` here is followed by the code the list printed
        // (`Args::positional_after`), and stays a switch everywhere else.
        "lane" => &["yes", "keep", "now"],
        // `update` takes no flags at all: it prepares installing a new
        // vivac, not a node's own fields. Listed on its own so it reads
        // next to its own dispatch further down, rather than folded into
        // the shared `&[]` arm below.
        "update" => &[],
        // The reads that speak JSON, spelled out. No shorthand: a shorthand
        // is what let the brief claim it for two releases.
        // `open` also takes `--all`, the same escape hatch `tree` gives the
        // list it caps (`d383`): the cap must never cost access to the rest.
        "open" => &["json", "all", "now", "dormant"],
        // `--lanes` is `stack`'s own, `t594` §5.5: every lane's own
        // stack, not only this folder's, is nothing the other reads in
        // this arm take.
        "stack" => &["json", "lanes"],
        "parked" | "flagged" | "triage" | "stats" | "vivacs" | "rules" => &["json"],
        // `--gates` is its own on top of `--json`: the machine-wide scan
        // `d351` adds is nothing the other reads in this arm take.
        "check" => &["json", "gates"],
        "doctor" => &["json"],
        // `--full` is its own on top of `--json`, so `why` cannot share the
        // arm above without granting every other read a flag it does not
        // read. `--project` is `d273`'s second half: it answers from
        // another tree entirely, the same fan-out `find --everywhere`
        // already reads the registry for.
        "why" => &["json", "full", "project", "only"],
        // `--everywhere` is `find`'s own for the same reason: the registry
        // fan-out (`d273`) is not something any other read takes.
        "find" => &["json", "everywhere"],
        // `share` (`d916`) takes one word and no flag: `--yes` is exactly
        // what must stay unknown, since reopening asks a person.
        "share" => &[],
        "scope" => &[],
        "park" => &["until"],
        "promote" | "note" | "import" | "restore" => &[],
        _ => &[],
    };

    // `update` needs no tree -- it prepares installing a new vivac -- so it
    // dispatches before any store lookup, the same as `--version`, `init`
    // and `setup` below. It also answers its own usage error rather than
    // falling into the generic "does not take" one further down: an agent
    // typing `vivac update t5 "..."` means "update a node", and the
    // sentence below names that mistake instead of just listing flags.
    if cmd == "update" {
        if !a.positionals.is_empty() || !a.unknown(allowed).is_empty() {
            return Err(Failure::usage(
                "update takes no arguments: it prepares installing a new vivac.\n  \
                 To add to a node:  vivac note <id> \"<note>\"",
            ));
        }
        return update::run().map(|_| 0);
    }

    let unknown = a.unknown(allowed);
    if !unknown.is_empty() {
        let takes = if allowed.is_empty() {
            "none".to_string()
        } else {
            allowed
                .iter()
                .map(|o| format!("--{o}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        // `d919`: a value that starts with `--` is read as a flag, and the
        // flag before it goes empty. Say so, and how such a value is passed,
        // rather than leave the reader wondering why prose became a flag.
        // Only when the emptied flag is one this command takes: otherwise it
        // is not the value that went astray.
        let attached: String = unknown
            .iter()
            .filter_map(|u| a.emptied_by(u))
            .filter(|(flag, _)| allowed.contains(flag))
            .map(|(flag, word)| {
                format!(
                    "\n\n  --{flag} got no value: \"{word}\" came right after it and was read\n  \
                     as a flag. A value that starts with -- goes attached to its flag:\n    \
                     --{flag}=\"{word}\""
                )
            })
            .collect();
        return Err(Failure::usage(format!(
            "{} does not take {}.

  It takes: {takes}{attached}",
            cmd,
            unknown
                .iter()
                .map(|o| format!("--{o}"))
                .collect::<Vec<_>>()
                .join(" ")
        )));
    }

    // `d4551`: the Antigravity app starts one server for every conversation,
    // from its own folder, so this one answers each call from the tree its
    // conversation's hooks kept and needs no tree here.
    if cmd == "mcp" && a.has("context") {
        return match a.opt("context") {
            Some("antigravity") => mcp::serve_antigravity(cwd).map(|_| 0),
            other => Err(Failure::usage(format!(
                "mcp does not take --context {}.\n\n  It takes: --context antigravity",
                other.unwrap_or_default()
            ))),
        };
    }

    if cmd == "init" {
        // `d723` piece A / `f721`: every run, flagged or bare, walks the
        // same tree path `setup` already walked through `tree.rs`
        // (`setup::init`). A bare run used to take an old, separate path
        // straight through `Store::create`, which never called
        // `tree::plan` and so never ran the guard against two trees of one
        // product either -- planting quietly succeeded where the flagged
        // path already refused. One path only, so which flags a run
        // carries can no longer decide whether that guard exists.
        //
        // `t594` keeps one guard of its own ahead of this dispatch: a
        // folder whose own `.vivac/lane` cannot be resolved to any tree --
        // exactly what `relocate` leaves the origin holding -- reaches
        // `store::locate` inside `resolve_roots` and fails there with
        // `TreeNotFound`'s generic sentence and exit code, shared with
        // every other command that loses a lane's tree. `init` alone kept
        // a sharper answer and its own exit 1 before this piece, and
        // still does: a lane that resolves fine, to its own tree or to
        // another one, carries on into `setup::init` unchanged, which is
        // where both of those are decided now.
        if let Some(lane) = lane::read(&cwd.join(store::DIR))? {
            let is_own_tree = store::already_planted(&cwd)
                && store::first_event_id(&cwd).as_deref() == Some(lane.project.as_str());
            if !is_own_tree && matches!(store::locate(&cwd), Err(Failure::TreeNotFound(_))) {
                return Err(Failure::already_a_lane());
            }
        }
        return setup::init(&cwd, a);
    }

    // A tombstone, not a plain unknown command: `vivac hooks` is gone
    // (`d557`), and whoever has it written down in a note somewhere still
    // gets sent to where it went, instead of just "unknown command".
    if cmd == "hooks" {
        return Err(Failure::usage(
            "vivac hooks is gone: vivac setup claude-code writes the hooks itself,\n  \
             after showing them.",
        ));
    }

    // `setup` may need to plant the tree, the same reason `init` returns up
    // here: there may be no root at all yet, and its own root search knows
    // to fall back to the current directory (`t565` §7.2).
    if cmd == "setup" {
        return setup::dispatch(&cwd, a);
    }

    // Diagnose before the usual loader: it can rebuild config and index.
    if cmd == "doctor" {
        return setup::doctor::run(&cwd, a);
    }

    // `--everywhere` reads the registry instead of the tree underfoot, so
    // it has to work with no root at all -- the same reason `init` and
    // `setup` return up here rather than past the check below. `d273`,
    // first half.
    //
    // `d916`: the project asking is whichever tree this directory resolves
    // to, if any; a closed tree is skipped for every other one.
    if cmd == "find" && a.has("everywhere") {
        let own = store::locate(&cwd)
            .ok()
            .flatten()
            .and_then(|l| store::project_id_of(&l.root));
        return render::find_everywhere(a, own.as_deref()).map(|_| 0);
    }

    // `web` opens from any directory (`d199`), so it returns up here for the
    // same reason `find --everywhere` does: its roots come from the registry
    // rather than from the tree underfoot, and there may be no tree underfoot
    // at all. What the working directory still decides is where `/` lands.
    //
    // Same reason as `mcp` for building its own registry, over one or more
    // roots instead of one: the server outlives this call, so it cannot take
    // the `ctx` below.
    if cmd == "web" {
        let explicit: Vec<std::path::PathBuf> = a
            .list("project")
            .iter()
            .map(std::path::PathBuf::from)
            .collect();
        let located_here = store::locate(&cwd)?;
        let cwd_root = located_here.as_ref().map(|l| l.root.clone());
        // `d810`: a root named with `--project`, or the one the working
        // directory sits in, is required -- a failure there stays the error
        // it always was. Every other root the machine's registry names is
        // optional: it can be missing from the registry too (a tree whose
        // first use since the registry existed is this very command), and
        // it can also have moved or been deleted since the registry last
        // heard, which is the case `optional` exists to survive. Either way
        // `Registry::open` collapses a root named twice by canonical path,
        // and keeps it required if either naming of it was.
        let (required, optional) = if explicit.is_empty() {
            let from_registry = store::store_dir()
                .map(|d| registry::roots(&d))
                .unwrap_or_default();
            (cwd_root.clone().into_iter().collect(), from_registry)
        } else {
            (explicit, Vec::new())
        };
        let port =
            match a.opt("port") {
                None => None,
                Some(p) => Some(p.parse::<u16>().map_err(|_| {
                    Failure::usage(format!("--port needs a port number, not \"{p}\""))
                })?),
            };
        return web::serve(required, optional, located_here, port, !a.has("no-open")).map(|_| 0);
    }

    // `session prompt` (`d779`) is intercepted here, ahead of `store::locate`'s
    // own `?`: it runs on every message a person sends, and it must never
    // fail that turn. No tree, a `locate` that itself errors, a log this
    // version cannot read -- everything downstream of this line reads the
    // same as "nothing to say", so none of it is allowed to become a
    // non-zero exit the way it would for every other command.
    // Every hook drains its input first, whatever it does next: exiting
    // with the harness's payload unread leaves the harness writing into a
    // closed pipe.
    //
    // `style::plain_only()` runs ahead of that read: a harness that exports
    // `CLICOLOR_FORCE` and `COLUMNS` into a hook's own environment is not
    // lying about a terminal that is not there, and an escape code on this
    // channel is a token nobody renders.
    if cmd == "session" && a.has("hook") {
        style::plain_only();
        session::hook_stdin();
    }
    // Antigravity and OpenCode run all three hooks with their context; the
    // others are the opening's alone.
    if cmd == "session"
        && a.has("context")
        && !(a.has("hook")
            && match a.positional(0) {
                Some("start") => a
                    .opt("context")
                    .is_some_and(session::supports_opening_context),
                Some("prompt" | "end") => {
                    matches!(a.opt("context"), Some("antigravity" | "opencode"))
                }
                Some("tool") => matches!(a.opt("context"), Some("antigravity" | "opencode")),
                Some("ended") => a.opt("context") == Some("opencode"),
                _ => false,
            })
    {
        return Err(Failure::usage(
            "--context codex, claude-module or claude-fallback requires session start --hook; --context antigravity and opencode also go with session prompt --hook and session end --hook.",
        ));
    }
    // `session prompt` runs before every model call under Antigravity, and
    // only the first of a turn has anything to say: the rest leave here,
    // before any tree is looked for.
    if cmd == "session"
        && a.positional(0) == Some("prompt")
        && a.opt("context") == Some("antigravity")
        && !session::antigravity_turn_opens()
    {
        return Ok(0);
    }
    // `d4205`: an Antigravity subagent runs in a conversation of its own,
    // rooted at the one that started it. It opens no vivac session, so none
    // of the three hooks does anything for it, and they leave before any
    // tree is looked for.
    if cmd == "session"
        && a.has("hook")
        && a.opt("context") == Some("antigravity")
        && session::antigravity_subagent()
    {
        // Its tool calls still take the fingerprints of what it reads, since
        // what it finds goes back to the conversation that started it
        // (`d4600`). Nothing else of the hook runs, and no session is kept.
        if a.positional(0) == Some("tool") {
            session::keep_subagent_reads(&cwd);
        }
        return Ok(0);
    }
    // `d935`: a rehearsal is a person looking at what the close hook
    // does, so it goes with `session end` alone and never with `--hook`.
    if cmd == "session" && a.has("dry-run") && (a.positional(0) != Some("end") || a.has("hook")) {
        return Err(Failure::usage(
            "--dry-run goes with session end, without --hook: it shows what closing would do.",
        ));
    }
    // `session ended` reads no tree and writes only the store: the harness says
    // a session is over, and that is all it does.
    if cmd == "session" && a.positional(0) == Some("ended") {
        if !a.has("hook") {
            return Err(Failure::usage("session ended requires --hook."));
        }
        session::ended(a.opt("context"));
        return Ok(0);
    }
    if cmd == "session" && a.positional(0) == Some("guard") {
        if !a.has("hook") {
            return Err(Failure::usage("session guard requires --hook."));
        }
        session::guard();
        return Ok(0);
    }
    if cmd == "session"
        && a.positional(0) == Some("start")
        && a.has("hook")
        && a.opt("context").is_some_and(session::fallback_covered)
    {
        return Ok(0);
    }
    // `d4146`: a session's hooks run from wherever its shell is standing,
    // and the session is the folder it started in. Resolved only here, past
    // the hooks that read no tree -- `guard`, and a fallback the module
    // already covered -- because keeping that folder writes to the store.
    //
    // `d4165`: a command a person or an agent types answers for the folder
    // its session started in too, when the harness says which session it
    // is. `init`, `setup` and `doctor` have returned by now, and so has
    // everything else that takes a folder of its own; `relocate` is the
    // last one, its destination is relative to where it was typed and it
    // refuses to run anywhere but the folder holding the tree. The folder
    // the work was really in is kept as the visited one, for the anchors
    // of the stops it writes (`d4159`).
    let real_cwd = cwd.clone();
    let cwd = if cmd == "session" && a.has("hook") {
        session::hook_folder(cwd, a.opt("context"))
    } else if cmd != "relocate" {
        session::manual_folder(&cwd).unwrap_or(cwd)
    } else {
        cwd
    };
    let visited = (!anchor::same_folder(&real_cwd, &cwd)).then_some(real_cwd);
    if cmd == "session" && a.positional(0) == Some("prompt") {
        session::prompt(&cwd, a);
        return Ok(0);
    }
    if cmd == "session" && a.positional(0) == Some("tool") {
        if !a.has("hook") {
            return Err(Failure::usage("session tool requires --hook."));
        }
        session::tool(&cwd, a);
        return Ok(0);
    }

    let Some(mut located) = store::locate(&cwd)? else {
        // The hooks stay quiet where there is no tree. One that fails in
        // every unrelated directory gets switched off within two days, and
        // the two that matter go with it.
        if cmd == "session" && a.has("hook") {
            if a.positional(0) == Some("start") {
                session::start_absent(&cwd, a.opt("context"));
            } else if let Some(context) = a.opt("context") {
                session::opening_absent(context);
            }
            return Ok(0);
        }
        if cmd == "mcp" {
            return mcp::serve_without_tree().map(|_| 0);
        }
        return Err(Failure::NoStore);
    };
    located.visited = visited;
    let root = located.root.clone();
    // A side effect of using a project, not a step of any one command: every
    // command past this point runs once per process, so this is where the
    // registry learns where the project lives. It never fails the command
    // that triggered it -- `registry::note` swallows its own errors.
    //
    // A tree that was just planted has no first event, so nothing to be keyed
    // by, and this used to end there. It cannot: the command about to run is
    // often the one that writes that first event, so the project stayed out of
    // the registry -- and out of `find --everywhere` -- until whatever came
    // next, without saying so. `f277`. So the root is kept and tried again on
    // the way out, where the event exists.
    if let Some(store_dir) = store::store_dir() {
        let lane = located
            .lane
            .as_ref()
            .map(|l| (l.id.clone(), located.lane_dir.clone()));
        match store::first_event_id(&root) {
            Some(project_id) => {
                let noted = registry::note(
                    &store_dir,
                    &project_id,
                    registry::Sighting {
                        root: &root,
                        lane: lane.as_ref().map(|(id, dir)| (id.as_str(), dir.as_path())),
                        repos: None,
                    },
                );
                // Left for `warn_if_wrote` to decide, once this command is
                // done running and can say whether it actually wrote
                // anything (`t594`) -- never here, where
                // nothing has written yet no matter which verb this is.
                registry::set_pending(noted);
            }
            None => {
                let _ = LATE_SIGHTING.set((root.clone(), lane));
            }
        }
    }
    // `share` (`d916`) writes one field of the tree's own config, under the
    // tree's own write lock, and no event: it is not an operation on the
    // tree the way the commands below are, and it stays out of MCP -- an
    // agent cannot reopen what a person closed.
    if cmd == "share" {
        // `d4462`: `on` and `off` write; asking does not.
        if a.positional(0).is_some() {
            ops::refuse_finished_folder(&located)?;
        }
        return share(&root, a);
    }
    if cmd == "scope" {
        return scope(&root, &located, a);
    }
    // Out of MCP (`d4463`): a person sees the list before anything closes.
    if cmd == "lane" {
        const LANE_USAGE: &str =
            "usage: vivac lane finish [<lane>] [--keep <id>]... [--yes <code>]\n       \
                                  vivac lane reopen [<lane>]\n       \
                                  vivac lane review";
        return match a.positional(0) {
            // Only `review` reads a clock; elsewhere `--now` would be
            // accepted and silently ignored.
            Some("finish" | "reopen") if a.has("now") => Err(Failure::usage(LANE_USAGE)),
            Some("finish") => lane_finish::finish(&root, &located, a),
            Some("reopen") => lane_finish::reopen(&root, &located, a),
            Some("review") => lane_review::review(&root, &located, a),
            _ => Err(Failure::usage(LANE_USAGE)),
        };
    }
    // `relocate` moves data outright rather than updating or undoing a
    // step, the shapes the rest of this dispatch is built around, so it
    // manages its own store and its own lock instead of going through
    // `Ctx`. That is also why it stays out of MCP (`t594` §4.6): every
    // tool there either reads or undoes one step, and this does neither.
    if cmd == "relocate" {
        if let [first, ..] = a.extra(1) {
            return Err(Failure::usage(format!(
                "{cmd} does not take \"{first}\".

  It takes one word of its own. Everything else goes behind a --flag, and a flag
  that repeats is written out again:  --governs a --governs b"
            )));
        }
        let destination = match a.positional(0) {
            Some(d) if !d.is_empty() => d,
            _ => {
                return Err(Failure::usage(
                    "relocate needs a destination: vivac relocate <destination>",
                ))
            }
        };
        return relocate::run(
            &located,
            std::path::Path::new(destination),
            a.opt("lane-name"),
            &cwd,
        );
    }
    // The server outlives its calls and it is not the only writer, so it
    // loads the tree itself and reloads it when the log moves. Everything
    // below assumes one command, one process, one fold.
    if cmd == "mcp" {
        return mcp::serve(root, Some(located)).map(|_| 0);
    }

    // Its own load, ahead of the generic one below, for the same reason as
    // `mcp` and `web`: the generic one folds the log and drops the events,
    // and `changes` is the one command that needs them back. Reading here
    // and again below would read the log twice for nothing.
    if cmd == "changes" {
        let (ctx, log) =
            ops::Ctx::load_with_log(store::Store::open(root)?, ops::Whose::Resolved(&located))?;
        return changes::changes(&ctx.tree, &log, a);
    }

    // `why`'s plain read goes through the derived index again, the same as
    // every other read: `t594` §5.4's "born in lane" line reads straight off
    // the node it is asked about now (`Node::born_seq`, `Node::born_lane`),
    // and only `--full`'s own three fields -- `anchor`, `standing`,
    // `open_then` -- still need the whole log folded (`Full::from_log`), for
    // `open_then`'s question about a moment in the past that closing has
    // already folded away. `changes` above is unrelated: it asks about the
    // events themselves, not about the tree they fold into, so it always
    // reads the log regardless. The "one word of its own" limit is checked
    // here rather than left to the generic path below, so `vivac why t1
    // extra` still refuses it exactly as it always has -- after the load, so
    // a store that cannot be opened is still reported before a usage error
    // that was already true beforehand.
    if cmd == "why" {
        let extra_word = |a: &Args| -> Result<(), Failure> {
            if let [first, ..] = a.extra(1) {
                return Err(Failure::usage(format!(
                    "{cmd} does not take \"{first}\".

  It takes one word of its own. Everything else goes behind a --flag, and a flag
  that repeats is written out again:  --governs a --governs b"
                )));
            }
            Ok(())
        };
        // `--project` answers from another tree entirely: `d273`'s second
        // half. It resolves against the registry the same way
        // `find --everywhere` reads it, and the tree loads through the
        // local index with `allow_persist: false` for the same reason --
        // opening another project's node must never write inside that
        // project's `.vivac/`. `--full` needs the raw log (`Full::from_log`)
        // and a foreign log is never read that way, so the two refuse each
        // other instead of `--full` silently answering half its question.
        if let Some(spec) = a.opt("project") {
            let foreign_root = registry::resolve(spec)?;
            // No `for_lane`: this folder is not a lane of the foreign
            // tree, so it reads that tree's founding lane, the same as
            // any tree nobody ran `setup` in. Defensible and not a lie
            // today; it stops being one the day a foreign tree has a
            // second lane (`t594`).
            let foreign = store::Store::open_from_elsewhere(foreign_root)?;
            // `d916`: a tree that keeps what it knows to itself is closed
            // to every project but its own.
            if foreign
                .config
                .closed_to(store::project_id_of(&root).as_deref())
            {
                return Err(Failure::Model(format!(
                    "  {} keeps what it knows to itself: other projects cannot read it.",
                    render::project_name(&foreign.root)
                )));
            }
            let tree = index::load(&foreign, false)?;
            extra_word(a)?;
            if a.has("full") {
                return Err(Failure::usage(
                    "why --project does not take --full: --full reads the whole log, \
                     and a foreign project's log is never read that way.

  Drop --full or drop --project."
                        .to_string(),
                ));
            }
            return render::why(&tree, &[], a).map(|_| 0);
        }
        if a.has("full") {
            let (ctx, log) =
                ops::Ctx::load_with_log(store::Store::open(root)?, ops::Whose::Resolved(&located))?;
            extra_word(a)?;
            return render::why(&ctx.tree, &log, a).map(|_| 0);
        }
        let ctx = ops::Ctx::load(store::Store::open(root)?, ops::Whose::Resolved(&located))?;
        extra_word(a)?;
        return render::why(&ctx.tree, &[], a).map(|_| 0);
    }

    // `may_append` is checked here, once, rather than passed down: it is
    // exactly the set `write_op` below already dispatches, plus `session`
    // and `import`, which append through a path of their own. `LOADING.md`
    // §4, on when the index is rewritten: a command that might write never pays
    // to rewrite the derived index, even though reading a warm or stale one
    // stays free either way.
    // `check` reads without rewriting the index either (`f940`): it is the
    // command that says what the tree holds, and it writes nothing.
    let mut ctx = if cmd == "session"
        && a.positional(0) == Some("start")
        && a.has("hook")
        && a.opt("context")
            .is_some_and(session::supports_opening_context)
    {
        ops::Ctx::load_for_opening(store::Store::open(root)?, ops::Whose::Resolved(&located))?
    } else if may_append(cmd) || cmd == "check" {
        ops::Ctx::load_for_write(store::Store::open(root)?, ops::Whose::Resolved(&located))?
    } else {
        ops::Ctx::load(store::Store::open(root)?, ops::Whose::Resolved(&located))?
    };

    // `check` is the only one with an exit code of its own: it separates
    // store corruption from a finding about the project.
    if cmd == "check" {
        let (events, broken) = ctx.store.read_all()?;
        let fresh = model::fold(&events, broken);
        return check::check(&fresh, &ctx.tree, &ctx.store.root, a);
    }

    // Words each command takes of its own. Anything past that is refused for
    // the same reason an unknown flag is: the table above only ever covered
    // half the command line, and the other half went through in silence
    // (`f52`).
    let takes: usize = match cmd {
        "park" | "abandon" | "done" | "note" | "flag" | "arm" => 2,
        "focus" | "push" | "pop" | "promote" | "add" | "block" | "decide" | "save" | "restore"
        | "import" | "tree" | "session" | "find" | "declare" => 1,
        "attest" => usize::MAX,
        _ => 0,
    };
    if let [first, ..] = a.extra(takes) {
        let room = match takes {
            0 => "no words of its own".to_string(),
            1 => "one word of its own".to_string(),
            n => format!("{n} words of its own"),
        };
        return Err(Failure::usage(format!(
            "{cmd} does not take \"{first}\".

  It takes {room}. Everything else goes behind a --flag, and a flag
  that repeats is written out again:  --governs a --governs b"
        )));
    }

    // `d598`: a command that may append holds the tree's write lock from
    // here until it returns, and writes against the tree as it is once the
    // lock is held. It is taken after the command line is checked, so a
    // usage error never waits on another writer. `session` and `restore`
    // take their own: session once the brief is out, so a held lock never
    // costs the agent its brief, and restore once git has answered, so a
    // slow git never holds every other writer. `save` keeps the lock for its
    // write and lets it go itself before the check that follows the stop,
    // which also starts git.
    if may_append(cmd) && !matches!(cmd, "session" | "restore") {
        ctx.lock_for_write()?;
    }

    if let Some(mut o) = write_op(cmd, &mut ctx, a)? {
        // The stop is written. What it looks at next starts `git`, so the
        // lock this run took at the top is let go first, and by the one
        // that took it (`f602`); the MCP server reaches the same function
        // the same way, after `Project::write` has released its own.
        if cmd == "save" {
            ctx.unlock();
            ops::check_after_save(&ctx, &mut o);
        }
        print!("{}", outcome::to_text(&o));
        // Trap: `focus` and `restore` used to end by delegating to
        // `render::stack`, which reads `--json` off `a` on its own. Neither
        // is allowed `--json` in the table above, so that branch was never
        // reachable from either call site; the call just moves here, right
        // after the `Outcome` each one now returns is printed.
        if matches!(cmd, "focus" | "restore") {
            render::stack(&ctx.tree, &ctx.store.root, a)?;
        }
        return Ok(0);
    }

    let r: failure::R = match cmd {
        "import" => import::import(&mut ctx, a),
        "brief" => {
            let project = project_name(&ctx);
            brief::brief(&ctx.tree, &ctx.store.root, &ctx.lane_dir, a, &project)
        }
        "vivacs" => render::vivacs(&ctx.tree, a),
        "session" => {
            let project = project_name(&ctx);
            session::dispatch(&mut ctx, a, &project, &located)
        }
        "tree" => render::tree(&ctx.tree, a),
        "open" => render::open(&ctx.tree, a),
        "rules" => render::rules(&ctx.tree, a),
        "find" => render::find(&ctx.tree, a),
        "stack" => render::stack(&ctx.tree, &ctx.store.root, a),
        "parked" => render::parked(&ctx.tree, a),
        "flagged" => render::flagged(&ctx.tree, a),
        "triage" => render::triage(&ctx.tree, a),
        "reconcile" => reconcile::reconcile(&ctx.tree, &ctx.store.root, &ctx.lane_dir, a),
        "stats" => render::stats(&ctx.tree, a),
        other => {
            print_usage();
            return Err(Failure::usage(format!("unknown command: {other}")));
        }
    };
    r.map(|_| 0)
}

/// Whether `cmd` might append to the log this run: the fifteen names
/// `write_op` below matches, plus `session` (a hook can write an opening or
/// an automatic stop) and `import` (writes the events it brings in). Every
/// other command only ever reads.
fn may_append(cmd: &str) -> bool {
    matches!(
        cmd,
        "push"
            | "pop"
            | "done"
            | "park"
            | "add"
            | "note"
            | "block"
            | "arm"
            | "attest"
            | "promote"
            | "abandon"
            | "focus"
            | "flag"
            | "decide"
            | "declare"
            | "save"
            | "restore"
            | "session"
            | "import"
    )
}

/// The fifteen write operations, matched once so that printing an `Outcome`
/// lives in exactly one place in `dispatch` below. `None` means `cmd` names
/// one of the reads instead, which go on printing for themselves --
/// `render.rs` and `brief.rs` are not part of this: they are not writes.
fn write_op(cmd: &str, ctx: &mut ops::Ctx, a: &Args) -> Result<Option<outcome::Outcome>, Failure> {
    Ok(Some(match cmd {
        "push" => ops::push(ctx, params::Push::from_args(a)?)?,
        "pop" => ops::pop(ctx, params::Pop::from_args(a)?)?,
        "done" => ops::done(ctx, params::Done::from_args(a)?)?,
        "park" => ops::park(ctx, params::Park::from_args(a)?)?,
        "add" => ops::add(ctx, params::Add::from_args(a)?)?,
        "note" => ops::note(ctx, params::Note::from_args(a)?)?,
        "block" => ops::block(ctx, params::Block::from_args(a)?)?,
        "arm" => ops::arm(ctx, params::Arm::from_args(a)?)?,
        "attest" => ops::attest(ctx, params::Attest::from_args(a)?)?,
        "promote" => ops::promote(ctx, params::Promote::from_args(a)?)?,
        "abandon" => ops::abandon(ctx, params::Abandon::from_args(a)?)?,
        "focus" => ops::focus(ctx, params::Focus::from_args(a)?)?,
        "flag" => ops::flag(ctx, params::Flag::from_args(a)?)?,
        "decide" => ops::decide(ctx, params::Decide::from_args(a)?)?,
        "declare" => ops::declare(ctx, params::Declare::from_args(a)?)?,
        "save" => ops::save(ctx, params::Save::from_args(a)?)?,
        "restore" => ops::restore(ctx, params::Restore::from_args(a)?)?,
        _ => return Ok(None),
    }))
}

#[cfg(test)]
mod tests {
    use super::{COMMANDS, USAGE};
    use crate::failure::Failure;
    use crate::redact;
    use std::collections::BTreeSet;

    /// Every command `USAGE` actually shows, parsed rather than
    /// hand-copied: a line whose trimmed text starts with `vivac ` names one
    /// in the word right after it. Lines that only mention `vivac` in
    /// passing -- "vivac never runs it", the exit-code sentence about "a
    /// tree written by a newer vivac" -- do not start that way, and drop
    /// out on their own.
    fn commands_in_usage(help: &str) -> BTreeSet<&str> {
        help.lines()
            // The title line, `vivac - provenance of work`, sits at column
            // zero and would otherwise read as a command named `-`; every
            // real example is indented under one of the sections below it.
            .filter(|l| l.starts_with(' '))
            .filter_map(|l| l.trim_start().strip_prefix("vivac "))
            .filter_map(|rest| rest.split_whitespace().next())
            .collect()
    }

    /// `d772`: `COMMANDS` is what `unknown_command` checks a typed command
    /// against, and `USAGE` is what a person reads to learn the real ones.
    /// The two have to agree in both directions, or a command could be
    /// refused as unknown while `USAGE` still lists it, or dispatched while
    /// nobody reading `USAGE` would know it exists.
    #[test]
    fn commands_and_usage_stay_in_sync() {
        let listed = commands_in_usage(USAGE);
        let declared: BTreeSet<&str> = COMMANDS.iter().copied().collect();
        assert_eq!(
            listed, declared,
            "COMMANDS and USAGE's own `vivac <command>` lines have drifted."
        );
    }

    /// Every section of `USAGE` opens on a heading after a blank line, and
    /// only those lines are headings: a section added with its heading at
    /// another indent would print without bold, as `Agent custody` and
    /// `Local artifact custody` did while the headings were a list.
    #[test]
    fn every_section_of_usage_opens_on_a_heading() {
        let lines: Vec<&str> = USAGE.lines().collect();
        for (i, line) in lines.iter().enumerate().skip(1) {
            let opens_section =
                lines[i - 1].is_empty() && !line.is_empty() && !line.starts_with("    ");
            assert_eq!(
                super::is_usage_heading(line),
                opens_section,
                "line {} of USAGE: {line:?}",
                i + 1
            );
        }
        for heading in ["Agent custody", "Local artifact custody", "Rarely needed"] {
            assert!(
                USAGE.contains(&format!("\n\n  {heading}\n")),
                "{heading} is not a heading of USAGE"
            );
        }
    }

    /// `d772`: a hint is one line of an answer an agent reads in a terminal,
    /// so it keeps to the 76 columns every other line of help does. The
    /// `close` hint first came in at 83.
    #[test]
    fn every_unknown_command_hint_fits_76_columns() {
        for (_, hint) in super::COMMAND_HINTS {
            assert!(
                hint.chars().count() <= 76,
                "a hint is {} columns wide: {hint:?}",
                hint.chars().count()
            );
        }
    }

    /// Every number in the `Exit codes` block of the help text: the codes
    /// this binary claims to be able to return. Parsed rather than
    /// hand-copied, so the check below breaks the moment the block and the
    /// code drift apart, not the moment somebody happens to read both and
    /// disagree.
    fn exit_codes_in_usage(help: &str) -> BTreeSet<i32> {
        let block = help
            .split_once("Exit codes")
            .expect("USAGE lost its `Exit codes` section")
            .1;
        block
            .split_whitespace()
            .filter_map(|word| word.parse().ok())
            .collect()
    }

    /// One instance of every `Failure` variant, and the code each one
    /// actually returns. The instances are matched with no catch-all arm on
    /// purpose: a variant added to `Failure` and left out of this array
    /// still compiles the array itself, but the match right below refuses to
    /// build until the new variant is given a line here too. `Redaction`'s
    /// sample comes from `redact::check_field` rather than being built by
    /// hand, so it is a real `Finding` and not a guess at the shape of one.
    fn exit_codes_failure_can_return() -> BTreeSet<i32> {
        let finding = redact::check_field("token", "ghp_16C7e42F292c6912E7710c838347Ae178B4a")
            .expect("a known credential prefix, refused by redact.rs's own tests too");
        let variants = [
            Failure::Model("the parent still has an open blocker".into()),
            Failure::usage("unknown command: bogus"),
            Failure::Redaction(Box::new(finding)),
            Failure::NoStore,
            Failure::SetupNoTree,
            Failure::Io(std::io::Error::other("disk full")),
            Failure::newer_vivac("this log holds an event this version does not know"),
            Failure::busy(std::time::Duration::from_secs(5)),
            Failure::not_a_lane(),
            Failure::tree_not_found(),
            Failure::set_aside(std::io::Error::other("disk full")),
            Failure::NotInstalled("cargo is not on this machine".into()),
        ];
        variants
            .into_iter()
            .map(|f| match &f {
                Failure::Model(_) => f.code(),
                Failure::Usage(_) => f.code(),
                Failure::Redaction(_) => f.code(),
                Failure::NoStore => f.code(),
                Failure::SetupNoTree => f.code(),
                Failure::Io(_) => f.code(),
                Failure::NewerVivac(_) => f.code(),
                Failure::Busy(_) => f.code(),
                Failure::NotALane(_) => f.code(),
                Failure::TreeNotFound(_) => f.code(),
                Failure::SetAside(_) => f.code(),
                Failure::NotInstalled(_) => f.code(),
            })
            .collect()
    }

    /// The two have to agree in both directions: no code `Failure::code` can
    /// return left off the help, and no code on the help that nothing
    /// returns. `0` is added by hand rather than through the match above: it
    /// is the exit code of success, and success is not a `Failure` variant.
    /// `f462`: `Io` has returned 5 since it existed, and the help never said
    /// so.
    #[test]
    fn usage_lists_every_exit_code_failure_can_return() {
        let listed = exit_codes_in_usage(USAGE);
        let mut real = exit_codes_failure_can_return();
        real.insert(0);
        assert_eq!(
            listed, real,
            "USAGE's `Exit codes` block and what `Failure::code` can return \
             (plus 0, for success) have drifted."
        );
    }
}
