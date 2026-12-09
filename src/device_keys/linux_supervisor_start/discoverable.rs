use super::{active_io, refused, short_deadline};
use crate::linux_current_admission::CurrentAdmission;
use crate::linux_custody_root::optional_collection::ENDPOINTS;
use crate::linux_endpoint_runtime::EndpointRuntime;
use crate::linux_ipc::registration::FirstPacket;
use crate::linux_ipc::{packet_pair, registration};
use crate::linux_session::NativeSession;
use crate::ubuntu_provider::UbuntuProvider;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Instant;

const MAX_RESPONSES: usize = 4;

/// Whether a served connection is kept for its verifier's final checks.
#[derive(Debug, Eq, PartialEq)]
enum Retain {
    Yes,
    No,
}

/// Whether an error is one of the supervisor's own decisions to end the
/// session, the only ones it declares to the keeper: the endpoint location or
/// peer confirmed to be another one, and an agent that no longer holds the key. A failed proof, a
/// provider that no longer validates, a dead agent and every other error are
/// not: they end the session as a loss.
pub(super) fn is_own_end(error: &io::Error) -> bool {
    crate::linux_session::agent_identities_lost(error)
        || crate::linux_endpoint_runtime::location_replaced(error)
}

pub(super) fn serve(
    controller: &OwnedFd,
    credential: &str,
    session: &NativeSession,
    provider: &UbuntuProvider,
) -> io::Result<()> {
    provider.revalidate()?;
    session.endpoint_witness()?;
    let admission = CurrentAdmission::open_fixed_namespace(credential)?;
    admission.with_endpoint_location(|name, directory| {
        let runtime = EndpointRuntime::from_named_directory(directory, name)?;
        let listener = runtime.bind_listener(short_deadline())?;
        let (runtime_ref, listener_ref) = (&runtime, &listener);
        let check_location = || {
            admission.with_endpoint_location(|_, current| {
                runtime_ref.check_listener(listener_ref, &current)
            })
        };
        let result = (|| {
            check_location()?;
            let (stop, watch) = packet_pair()?;
            let (ready, incoming) = mpsc::sync_channel(1);
            let gate = session.gate();
            let busy = AtomicBool::new(false);
            let stopping = AtomicBool::new(false);
            let (busy_ref, stopping_ref, gate_ref) = (&busy, &stopping, &*gate);
            std::thread::scope(|scope| {
                let watcher = std::thread::Builder::new().spawn_scoped(scope, move || {
                    active_io::coordinate(active_io::Coordinator {
                        controller,
                        stop: &watch,
                        runtime: runtime_ref,
                        listener: listener_ref,
                        gate: gate_ref,
                        ready,
                        busy: busy_ref,
                        stopping: stopping_ref,
                        // An idle wake reads metadata only; every connection
                        // still runs the full location check below.
                        location: &|| runtime_ref.check_bound(listener_ref, ENDPOINTS.name),
                    })
                })?;
                let serving = (|| {
                    // Ready is reported only while the agent holds the key.
                    session.confirm_key_held(&admission)?;
                    registration::send_session_child_step(
                        controller,
                        registration::EndpointSessionStep::Active,
                        short_deadline(),
                    )?;
                    let mut responses: Vec<registration::EndpointProofConnection> = Vec::new();
                    loop {
                        responses
                            .retain(registration::EndpointProofConnection::response_peer_is_live);
                        let next = if let Some(deadline) =
                            responses.iter().map(|item| item.deadline()).min()
                        {
                            match incoming
                                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                            {
                                Ok(request) => Some(request),
                                Err(RecvTimeoutError::Timeout) => continue,
                                Err(RecvTimeoutError::Disconnected) => None,
                            }
                        } else {
                            incoming.recv().ok()
                        };
                        let Some((socket, deadline)) = next else {
                            break;
                        };
                        if stopping.load(Ordering::Acquire) {
                            break;
                        }
                        responses
                            .retain(registration::EndpointProofConnection::response_peer_is_live);
                        if responses.len() == MAX_RESPONSES {
                            busy.store(false, Ordering::Release);
                            continue;
                        }
                        provider.revalidate()?;
                        check_location()?;
                        if let Ok(mut connection) =
                            registration::EndpointProofConnection::new(socket, deadline)
                        {
                            let before_send = || {
                                provider.revalidate()?;
                                check_location()?;
                                if stopping.load(Ordering::Acquire) {
                                    return Err(refused());
                                }
                                Ok(())
                            };
                            // Connection failures stay local as long as the
                            // provider and the session remain valid below.
                            let result = match connection.receive_first() {
                                Ok((FirstPacket::Proof(challenge), peer)) => session
                                    .answer_endpoint_challenge(
                                        &mut connection,
                                        CurrentAdmission::open_fixed_namespace(credential)?,
                                        challenge,
                                        peer,
                                        before_send,
                                    )
                                    .map(|()| Retain::Yes),
                                // A signing connection is closed once its one
                                // signature is sent: its client verifies
                                // against its own admission, not a live peer.
                                Ok((FirstPacket::Signature(request), peer)) => session
                                    .answer_team_request(
                                        &mut connection,
                                        CurrentAdmission::open_fixed_namespace(credential)?,
                                        request,
                                        peer,
                                        before_send,
                                    )
                                    .map(|()| Retain::No),
                                Err(error) => Err(error),
                            };
                            match result {
                                Ok(retain) => {
                                    if retain == Retain::Yes {
                                        responses.push(connection);
                                    }
                                    // The keeper's idle limit counts from the
                                    // last served proof or signature.
                                    registration::send_session_child_step(
                                        controller,
                                        registration::EndpointSessionStep::Served,
                                        short_deadline(),
                                    )?;
                                }
                                // An agent that no longer holds exactly the key
                                // ends the session, and the session must not go
                                // on reporting Ready.
                                Err(error) if is_own_end(&error) => return Err(error),
                                Err(_) => {}
                            }
                        }
                        provider.revalidate()?;
                        check_location()?;
                        if let Err(error) = session.endpoint_witness() {
                            if !stopping.load(Ordering::Acquire) {
                                return Err(error);
                            }
                        }
                        busy.store(false, Ordering::Release);
                    }
                    Ok(())
                })();
                drop(stop);
                let control = watcher
                    .join()
                    .map_err(|_| io::Error::other("Endpoint control thread failed."))?;
                serving.and(control)
            })
        })();
        result.and(runtime.close_listener(listener))
    })
}
