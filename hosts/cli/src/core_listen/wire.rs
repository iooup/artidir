//! A device's connection as the listener reads and writes it: plain TCP, or
//! TLS over it, ended here with the listener's key (`spec/api.md` §1). The
//! device chooses: a TLS connection begins with a handshake record, and the
//! plain one with the hello's line, so the first byte tells them apart.
//!
//! One connection is held by several threads, as a `TcpStream` is: one
//! reads, one writes, and any may shut it. So nothing waits on the socket
//! while it holds the session, and what is sealed leaves through one queue,
//! in the order it was sealed.

use rustls::{Connection, ServerConfig, ServerConnection};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The first byte of a TLS connection: a handshake record. A hello's line
/// never begins with it.
const HANDSHAKE: u8 = 0x16;

/// The most plaintext sealed at a time: one TLS record's.
const RECORD: usize = 16 * 1024;

pub struct Wire {
    tcp: TcpStream,
    tls: Option<Arc<Tls>>,
}

struct Tls {
    session: Mutex<Session>,
    /// What was sealed and not yet written. Taken before `session` by
    /// whoever takes both.
    sealed: Mutex<Vec<u8>>,
}

struct Session {
    connection: Connection,
    /// What was read of the socket and not yet opened.
    unopened: Vec<u8>,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a socket's timeout ran out: nothing was moved.
pub fn waited(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}

impl Wire {
    /// The connection `tcp`, by its first byte, waited for until
    /// `deadline`. One that sends none by then is plain, as its refusal is.
    pub fn accepted(tcp: TcpStream, config: &Arc<ServerConfig>, deadline: Instant) -> Option<Wire> {
        let mut first = [0_u8];
        let tls = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || tcp.set_read_timeout(Some(left)).is_err() {
                break false;
            }
            match tcp.peek(&mut first) {
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                peeked => break peeked.is_ok_and(|n| n > 0) && first == [HANDSHAKE],
            }
        };
        if !tls {
            return Some(Wire::plain(tcp));
        }
        let connection = ServerConnection::new(Arc::clone(config)).ok()?;
        Some(Wire::over(tcp, connection.into()))
    }

    pub fn plain(tcp: TcpStream) -> Wire {
        Wire { tcp, tls: None }
    }

    /// TLS over `tcp`, as either end of it.
    pub fn over(tcp: TcpStream, connection: Connection) -> Wire {
        let session = Session {
            connection,
            unopened: Vec::new(),
        };
        let tls = Tls {
            session: Mutex::new(session),
            sealed: Mutex::default(),
        };
        Wire {
            tcp,
            tls: Some(Arc::new(tls)),
        }
    }

    /// The socket under it, to shut or to clone.
    pub fn tcp(&self) -> &TcpStream {
        &self.tcp
    }

    pub fn try_clone(&self) -> io::Result<Wire> {
        Ok(Wire {
            tcp: self.tcp.try_clone()?,
            tls: self.tls.clone(),
        })
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.tcp.set_read_timeout(timeout)
    }

    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.tcp.set_write_timeout(timeout)
    }

    /// Ends what this side writes, once what it wrote is on its way: over
    /// TLS the end is said inside it too, so the device knows the last line
    /// for the last.
    pub fn finish(&mut self) {
        if let Some(tls) = &self.tls {
            held(&tls.session).connection.send_close_notify();
        }
        let _ = self.flush();
        let _ = self.tcp.shutdown(Shutdown::Write);
    }
}

impl Tls {
    /// Plaintext into `buf`, of what was read of the socket so far: none
    /// until more is read, and 0 once the device said it ends.
    fn open(&self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        let mut session = held(&self.session);
        let Session {
            connection,
            unopened,
        } = &mut *session;
        loop {
            match connection.reader().read(buf) {
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                read => return read.map(Some),
            }
            if unopened.is_empty() {
                return Ok(None);
            }
            let taken = connection.read_tls(&mut unopened.as_slice())?;
            if taken == 0 {
                return Ok(Some(0));
            }
            unopened.drain(..taken);
            connection
                .process_new_packets()
                .map_err(|error| io::Error::new(ErrorKind::InvalidData, error))?;
        }
    }

    /// Writes what is sealed, in order, after `plain` is sealed when there
    /// is any: how much of it was taken. A socket that takes nothing in its
    /// timeout is an error only while nothing of `plain` was taken; what is
    /// left goes first the next time.
    fn send(&self, mut tcp: &TcpStream, plain: &[u8]) -> io::Result<usize> {
        let mut sealed = held(&self.sealed);
        let mut write = |sealed: &mut Vec<u8>| {
            while !sealed.is_empty() {
                match tcp.write(sealed) {
                    Ok(0) => return Err(ErrorKind::WriteZero.into()),
                    Ok(n) => drop(sealed.drain(..n)),
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        };
        write(&mut sealed)?;
        let taken = {
            let connection = &mut held(&self.session).connection;
            let record = plain.get(..RECORD).unwrap_or(plain);
            // A session that failed takes nothing more, and still has the
            // alert that says why to send.
            let taken = connection.writer().write(record);
            while connection.wants_write() {
                connection.write_tls(&mut *sealed)?;
            }
            taken
        };
        let written = write(&mut sealed);
        let taken = taken?;
        match written {
            Err(error) if waited(&error) && taken > 0 => Ok(taken),
            written => written.map(|()| taken),
        }
    }
}

impl Read for Wire {
    /// Over TLS, one read of the socket at most: `Interrupted`, which every
    /// reader tries again, when it brought no plaintext, so a caller that
    /// counts time counts the handshake's too.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(tls) = &self.tls else {
            return self.tcp.read(buf);
        };
        if let Some(n) = tls.open(buf)? {
            return Ok(n);
        }
        let mut chunk = [0_u8; RECORD];
        let n = self.tcp.read(&mut chunk)?;
        if n == 0 {
            return Ok(0);
        }
        held(&tls.session)
            .unopened
            .extend_from_slice(chunk.get(..n).unwrap_or_default());
        let opened = tls.open(buf);
        // The handshake's answers, or the alert that says why there is
        // none; what the socket does not take now goes with the next write.
        if held(&tls.session).connection.wants_write() {
            let _ = tls.send(&self.tcp, &[]);
        }
        opened?.ok_or_else(|| ErrorKind::Interrupted.into())
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match &self.tls {
            Some(tls) => tls.send(&self.tcp, buf),
            None => self.tcp.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match &self.tls {
            Some(tls) => tls.send(&self.tcp, &[]).map(|_| ()),
            None => Ok(()),
        }
    }
}
