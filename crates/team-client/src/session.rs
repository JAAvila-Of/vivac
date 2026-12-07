//! The profile's states, on top of a connection.

use std::time::{Duration, Instant};

use vivac_team_core::transport::{
    Authenticate, CloseReason, Frame, Notice, SessionTranscript, Verdict,
};

use crate::connection::{Connection, Received};
use crate::error::{Error, Violation};
use crate::signer::{DeviceSigner, Identity};

/// How long a client waits for the answer to a Query before it calls the
/// server dead.
pub const LIVENESS_WINDOW: Duration = Duration::from_secs(30);

/// What one wait produced, after the server's own questions and its close are answered.
enum Event {
    Advanced,
    Answer(Frame),
    Elapsed,
}

/// An open session: the device is authenticated and the server answers in order.
pub struct Session {
    connection: Connection,
    opening: Notice,
    /// The highest revision received on this connection, and the one digest
    /// that came with it.
    highest: Notice,
    /// The latest notice of a newer revision that nobody has taken yet. It is a
    /// hint, so a newer one replaces an older one.
    pending: Option<Notice>,
    ended: bool,
}

impl Session {
    /// Waits for the Challenge, authenticates and waits for the Session
    /// answer, all within `within`.
    pub fn open(
        mut connection: Connection,
        identity: &Identity,
        signer: &dyn DeviceSigner,
        within: Duration,
    ) -> Result<Self, Error> {
        let deadline = Instant::now() + within;
        let challenge = match Self::expect(&mut connection, deadline)? {
            Frame::Challenge(challenge) => challenge,
            _ => return Err(Self::reject(&mut connection, Violation::Unexpected)),
        };
        let pin = connection.pin();
        let signature = {
            let message = SessionTranscript {
                organization: &identity.organization,
                principal: &identity.principal,
                device: &identity.device,
                credential: &identity.credential,
                pin: &pin,
                channel_binding: &connection.exporter()?,
                challenge: &challenge,
            }
            .message();
            match signer.sign(&message) {
                Ok(signature) => signature,
                Err(_) => {
                    connection.finish();
                    return Err(Error::Signer);
                }
            }
        };
        connection.send(&Frame::Authenticate(Authenticate {
            organization: identity.organization.clone(),
            principal: identity.principal.clone(),
            device: identity.device.clone(),
            credential: identity.credential.clone(),
            signature,
        }))?;
        match Self::expect(&mut connection, deadline)? {
            Frame::Session(opening) => Ok(Self {
                connection,
                opening,
                highest: opening,
                pending: None,
                ended: false,
            }),
            _ => Err(Self::reject(&mut connection, Violation::Unexpected)),
        }
    }

    /// The revision and digest the server reported when the session opened.
    /// Like every notice, it is a hint and never an accepted revision.
    pub fn opening(&self) -> Notice {
        self.opening
    }

    /// Sends one request and waits up to `within` for its Outcome. Notices of
    /// newer revisions that arrive in the wait are kept for [`Session::poll`]. A
    /// timeout closes the session with reason 5: the request has no Outcome,
    /// and the caller reconciles on a new session.
    pub fn submit(
        &mut self,
        kind: u8,
        request: Vec<u8>,
        signature: [u8; 64],
        within: Duration,
    ) -> Result<Verdict, Error> {
        self.alive()?;
        self.send(&Frame::Submit {
            kind,
            request,
            signature,
        })?;
        let deadline = Instant::now() + within;
        loop {
            match self.step(deadline)? {
                Event::Advanced => {}
                Event::Answer(Frame::Outcome(verdict)) => {
                    match verdict {
                        Verdict::Admitted(notice)
                        | Verdict::Conflict(notice)
                        | Verdict::Refused(notice)
                        | Verdict::Unavailable(notice) => self.observe(notice)?,
                        // Code 1 reports a historical checkpoint and code 5 none.
                        Verdict::ExactRetry(_) | Verdict::CommitUnknown => {}
                    }
                    return Ok(verdict);
                }
                Event::Answer(_) => return Err(self.violation(Violation::Unexpected)),
                Event::Elapsed => return Err(self.dead()),
            }
        }
    }

    /// Asks for the current revision, with the profile's 30 seconds.
    pub fn query(&mut self) -> Result<Notice, Error> {
        self.query_within(LIVENESS_WINDOW)
    }

    /// Asks for the current revision. No answer within `within` means the
    /// server is dead: the client closes with reason 5.
    pub fn query_within(&mut self, within: Duration) -> Result<Notice, Error> {
        self.alive()?;
        self.send(&Frame::Query)?;
        let deadline = Instant::now() + within;
        loop {
            match self.step(deadline)? {
                Event::Advanced => {}
                Event::Answer(Frame::Session(notice)) => {
                    self.observe(notice)?;
                    return Ok(notice);
                }
                Event::Answer(_) => return Err(self.violation(Violation::Unexpected)),
                Event::Elapsed => return Err(self.dead()),
            }
        }
    }

    /// Waits up to `within` for a notice of a newer revision, answering the
    /// server's own questions.
    pub fn poll(&mut self, within: Duration) -> Result<Option<Notice>, Error> {
        self.alive()?;
        let deadline = Instant::now() + within;
        loop {
            if let Some(notice) = self.pending.take() {
                return Ok(Some(notice));
            }
            match self.step(deadline)? {
                Event::Advanced => {}
                // Nothing is pending, so no answer can be right.
                Event::Answer(_) => return Err(self.violation(Violation::Unexpected)),
                Event::Elapsed => return Ok(None),
            }
        }
    }

    /// Closes with the normal reason.
    pub fn close(mut self) {
        if !self.ended {
            self.connection.close(CloseReason::Normal);
        }
    }

    /// The frame layer under an authenticated session, for tests that
    /// continue with frames the profile forbids.
    #[cfg(feature = "test-hooks")]
    pub fn into_connection(self) -> Connection {
        self.connection
    }

    fn alive(&self) -> Result<(), Error> {
        if self.ended {
            Err(Error::Lost)
        } else {
            Ok(())
        }
    }

    fn send(&mut self, frame: &Frame) -> Result<(), Error> {
        self.connection.send(frame).inspect_err(|error| {
            if *error == Error::Lost {
                self.ended = true;
            }
        })
    }

    fn observe(&mut self, notice: Notice) -> Result<(), Error> {
        if notice.revision < self.highest.revision {
            return Err(self.violation(Violation::Lowered));
        }
        // One revision has one digest; another one means the server is not consistent.
        if notice.revision == self.highest.revision && notice.digest != self.highest.digest {
            return Err(self.violation(Violation::Conflicting));
        }
        self.highest = notice;
        Ok(())
    }

    fn violation(&mut self, kind: Violation) -> Error {
        self.ended = true;
        Self::reject(&mut self.connection, kind)
    }

    fn reject(connection: &mut Connection, kind: Violation) -> Error {
        connection.close(CloseReason::ProtocolViolation);
        Error::Violation(kind)
    }

    /// The server did not answer in time.
    fn dead(&mut self) -> Error {
        self.ended = true;
        self.connection.close(CloseReason::LivenessTimeout);
        Error::Liveness
    }

    /// The next frame while the session is still opening.
    fn expect(connection: &mut Connection, deadline: Instant) -> Result<Frame, Error> {
        match connection.next(deadline) {
            Ok(Received::Frame(Frame::Close(reason))) => Err(Error::Closed(reason)),
            Ok(Received::Frame(frame)) => Ok(frame),
            Ok(Received::Elapsed) => {
                connection.finish();
                Err(Error::TimedOut)
            }
            Err(Error::Violation(kind)) => Err(Self::reject(connection, kind)),
            Err(error) => Err(error),
        }
    }

    fn step(&mut self, deadline: Instant) -> Result<Event, Error> {
        loop {
            let received = match self.connection.next(deadline) {
                Ok(received) => received,
                Err(Error::Violation(kind)) => return Err(self.violation(kind)),
                Err(error) => {
                    self.ended = true;
                    return Err(error);
                }
            };
            match received {
                Received::Elapsed => return Ok(Event::Elapsed),
                Received::Frame(Frame::Ping(bytes)) => self.send(&Frame::Pong(bytes))?,
                Received::Frame(Frame::Close(reason)) => {
                    self.ended = true;
                    return Err(Error::Closed(reason));
                }
                Received::Frame(Frame::Advanced(notice)) => {
                    self.observe(notice)?;
                    self.pending = Some(notice);
                    return Ok(Event::Advanced);
                }
                Received::Frame(frame) => return Ok(Event::Answer(frame)),
            }
        }
    }
}
