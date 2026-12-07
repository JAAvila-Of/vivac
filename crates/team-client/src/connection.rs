//! Frames over one pinned TLS connection, read and written by a single thread.

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::pki_types::ServerName;
use rustls::{CertificateError, ClientConfig, ClientConnection};
use vivac_team_core::transport::{CloseReason, Frame, Header, Pin, Sender, HEADER_BYTES};

use crate::error::{Error, Violation};
use crate::profile::{ALPN, EXPORTER_LABEL};
use crate::tls;

/// A write that cannot finish in this long means the peer is not reading.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// What a wait produced.
#[derive(Debug)]
pub enum Received {
    Frame(Frame),
    Elapsed,
}

enum Step {
    Data,
    Elapsed,
}

/// A connection that has finished the TLS handshake and checked the protocol
/// name. It says nothing by itself: the caller sends and receives frames.
/// A frame that breaks the profile is reported, and answering it with Close 1
/// is the caller's part ([`crate::Session`] does it).
pub struct Connection {
    tls: ClientConnection,
    socket: TcpStream,
    plain: Vec<u8>,
    ended: bool,
    pin: Pin,
}

impl Connection {
    /// Opens the connection and completes the handshake within `within`. The
    /// handshake succeeds only if the server's key is the pinned one.
    pub fn connect(address: SocketAddr, pin: Pin, within: Duration) -> Result<Self, Error> {
        let config = tls::client_config(pin, false, &[ALPN]);
        Self::open(address, pin, config, true, within)
    }

    fn open(
        address: SocketAddr,
        pin: Pin,
        config: Arc<ClientConfig>,
        check_alpn: bool,
        within: Duration,
    ) -> Result<Self, Error> {
        let deadline = Instant::now() + within;
        let socket =
            TcpStream::connect_timeout(&address, within).map_err(|error| match error.kind() {
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Error::TimedOut,
                _ => Error::Lost,
            })?;
        let _ = socket.set_nodelay(true);
        socket
            .set_write_timeout(Some(WRITE_TIMEOUT))
            .map_err(|_| Error::Lost)?;
        // No name goes on the wire: the pin, not a host name, names the server.
        let name = ServerName::IpAddress(address.ip().into());
        let tls = ClientConnection::new(config, name).map_err(|_| Error::Tls)?;
        let mut connection = Self {
            tls,
            socket,
            plain: Vec::new(),
            ended: false,
            pin,
        };
        connection.handshake(deadline)?;
        if check_alpn && connection.selected_alpn() != Some(ALPN) {
            connection.finish();
            return Err(Error::Alpn);
        }
        Ok(connection)
    }

    /// The server pin this connection was opened against.
    pub fn pin(&self) -> Pin {
        self.pin
    }

    /// The protocol name the handshake settled on, if any.
    pub fn selected_alpn(&self) -> Option<&[u8]> {
        self.tls.alpn_protocol()
    }

    /// The channel binding of this connection: 32 bytes the TLS 1.3 handshake derives.
    pub fn exporter(&self) -> Result<[u8; 32], Error> {
        self.tls
            .export_keying_material([0_u8; 32], EXPORTER_LABEL, Some(&[]))
            .map_err(|_| Error::Tls)
    }

    pub fn send(&mut self, frame: &Frame) -> Result<(), Error> {
        let bytes = frame.encode().map_err(|_| Error::Request)?;
        self.write(&bytes)
    }

    /// Waits up to `within` for one whole frame.
    pub fn recv_within(&mut self, within: Duration) -> Result<Received, Error> {
        self.next(Instant::now() + within)
    }

    /// Sends Close, then `close_notify`, and gives the peer a moment to read
    /// both before the socket goes away.
    pub fn close(&mut self, reason: CloseReason) {
        let _ = self.send(&Frame::Close(reason));
        self.finish();
    }

    /// `close_notify` without a frame.
    pub fn finish(&mut self) {
        self.tls.send_close_notify();
        let _ = self.flush();
        let _ = self.socket.shutdown(Shutdown::Write);
        // Unread bytes at close would reset the connection and could drop
        // the `Close` that is still in flight, so read a little and drop it.
        let _ = self
            .socket
            .set_read_timeout(Some(Duration::from_millis(100)));
        let until = Instant::now() + Duration::from_secs(1);
        let mut sink = [0_u8; 4096];
        let mut total = 0;
        while Instant::now() < until && total < 65_536 {
            match self.socket.read(&mut sink) {
                Ok(0) | Err(_) => break,
                Ok(count) => total += count,
            }
        }
    }

    pub(crate) fn next(&mut self, deadline: Instant) -> Result<Received, Error> {
        loop {
            self.drain()?;
            if let Some(frame) = self.parse()? {
                return Ok(Received::Frame(frame));
            }
            if self.ended {
                return Err(Error::Lost);
            }
            match self.receive(deadline).map_err(|_| Error::Lost)? {
                Step::Data => {}
                Step::Elapsed => return Ok(Received::Elapsed),
            }
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.tls
            .writer()
            .write_all(bytes)
            .map_err(|_| Error::Lost)?;
        self.flush()
    }

    fn handshake(&mut self, deadline: Instant) -> Result<(), Error> {
        loop {
            self.flush()?;
            if !self.tls.is_handshaking() {
                return Ok(());
            }
            match self.receive(deadline)? {
                Step::Data => {}
                Step::Elapsed => return Err(Error::TimedOut),
            }
        }
    }

    fn flush(&mut self) -> Result<(), Error> {
        while self.tls.wants_write() {
            match self.tls.write_tls(&mut self.socket) {
                Ok(0) | Err(_) => return Err(Error::Lost),
                Ok(_) => {}
            }
        }
        Ok(())
    }

    fn receive(&mut self, deadline: Instant) -> Result<Step, Error> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(Step::Elapsed);
            }
            self.socket
                .set_read_timeout(Some(left.max(Duration::from_millis(1))))
                .map_err(|_| Error::Lost)?;
            match self.tls.read_tls(&mut self.socket) {
                Ok(0) => return Err(Error::Lost),
                Ok(_) => break,
                Err(error) => match error.kind() {
                    io::ErrorKind::Interrupted => {}
                    // Unix reports a read timeout as `WouldBlock`, Windows as `TimedOut`.
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {}
                    _ => return Err(Error::Lost),
                },
            }
        }
        if let Err(error) = self.tls.process_new_packets() {
            // The error it queued is worth sending; nothing else is.
            let _ = self.flush();
            return Err(match error {
                rustls::Error::InvalidCertificate(
                    CertificateError::ApplicationVerificationFailure,
                ) => Error::Untrusted,
                _ => Error::Tls,
            });
        }
        self.flush()?;
        Ok(Step::Data)
    }

    fn drain(&mut self) -> Result<(), Error> {
        let mut buffer = [0_u8; 4096];
        loop {
            match self.tls.reader().read(&mut buffer) {
                Ok(0) => {
                    self.ended = true;
                    return Ok(());
                }
                Ok(count) => self.plain.extend_from_slice(&buffer[..count]),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(_) => return Err(Error::Lost),
            }
        }
    }

    fn parse(&mut self) -> Result<Option<Frame>, Error> {
        let malformed = Error::Violation(Violation::Malformed);
        let Some(head) = self.plain.get(..HEADER_BYTES) else {
            return Ok(None);
        };
        let header = Header::parse([head[0], head[1], head[2], head[3]]).map_err(|_| malformed)?;
        let total = HEADER_BYTES + usize::from(header.length);
        let Some(payload) = self.plain.get(HEADER_BYTES..total) else {
            return Ok(None);
        };
        let frame = Frame::from_payload(header, payload).map_err(|_| malformed)?;
        self.plain.drain(..total);
        let sender = frame.kind().sender();
        if sender != Sender::Either && sender != Sender::Server {
            return Err(malformed);
        }
        Ok(Some(frame))
    }
}

/// Ways to break the profile from the client's side, so the server's tests
/// can see it refused. Nothing in a product build can reach them.
#[cfg(feature = "test-hooks")]
mod hooks {
    use super::*;

    /// A client configuration that may reuse old sessions, offer other protocol
    /// names, or skip the name check. Clones share one session cache, which is
    /// what a test of reuse needs.
    #[derive(Clone)]
    pub struct Hooks {
        pin: Pin,
        config: Arc<ClientConfig>,
        check_alpn: bool,
    }

    impl Hooks {
        pub fn new(pin: Pin, resumption: bool, alpn: &[&[u8]], check_alpn: bool) -> Self {
            Self {
                pin,
                config: tls::client_config(pin, resumption, alpn),
                check_alpn,
            }
        }

        pub fn connect(&self, address: SocketAddr, within: Duration) -> Result<Connection, Error> {
            Connection::open(
                address,
                self.pin,
                self.config.clone(),
                self.check_alpn,
                within,
            )
        }
    }

    impl Connection {
        pub fn handshake_kind(&self) -> Option<rustls::HandshakeKind> {
            self.tls.handshake_kind()
        }

        /// Bytes that are not necessarily a valid frame.
        pub fn send_raw(&mut self, bytes: &[u8]) -> Result<(), Error> {
            self.write(bytes)
        }
    }
}

#[cfg(feature = "test-hooks")]
pub use hooks::Hooks;
