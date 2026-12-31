//! `artidir serve`: the device listener as a host of its own, for a
//! machine with no desktop app (decision 54, `spec/cli.md` §1). It runs
//! `artidir core --listen` as the desktop app does — the same listener,
//! first line, limits, principal, and grants — on loopback at the port
//! `devices.json` holds, and only while it says the listener is on. It
//! holds the listener's standard input, so the listener ends with it,
//! however it ends.
//!
//! It follows the record itself: it reads it again each second, and on
//! any change to whether the listener is on, to its port, or to a
//! device's record, it ends the listener, and every connection with it,
//! and starts it again as the record now says, at the new port, or not
//! at all. A change to `reach` alone changes none of these, and ends
//! nothing.
//!
//! It takes no port from another program. While it waits it only
//! connects to the port, which binds nothing and so takes nothing from a
//! listener binding it meanwhile. Its listener's bind is its only one,
//! made once the port has refused connections at `FREE_LOOKS` looks in a
//! row, a second apart, so a listener the desktop app is restarting binds
//! it first. A listener of its own that ends, because another program
//! won that bind or on its own, is looked after the same way: if anything
//! answers at one of those looks, another program holds the port, and
//! serve waits for it again; if the port refuses them all, the listener
//! ended on its own, and serve ends with exit 3.
//!
//! It installs nothing, writes nothing but what every command's core
//! makes in machine state and the listener's key there, and prints no
//! secret and no device: nothing it says names one.

use crate::machine;
use artidir_core::rpc::{Ctx, DeviceRecord, DeviceSettings, Dispatcher};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, ExitCode, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// How often the record is read again.
const EVERY: Duration = Duration::from_secs(1);

/// How long a listener told to end may take before it is killed.
const ENDING: Duration = Duration::from_secs(5);

/// How long a connection to the port may take: one that takes longer
/// meets something there.
const ASKING: Duration = Duration::from_secs(1);

/// Looks in a row, `EVERY` apart, that must find the port refusing
/// connections before a listener is started there: three seconds.
const FREE_LOOKS: u32 = 4;

pub fn run() -> ExitCode {
    let dispatcher = match machine::config(&[], None, None).and_then(machine::core) {
        Ok(dispatcher) => dispatcher,
        Err(failure) => return failure.report("serve", false),
    };
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(error) => {
            eprintln!("artidir serve: cannot find its own program: {error}");
            return ExitCode::from(crate::EXIT_INTERNAL);
        }
    };
    match serve(&dispatcher, &program) {
        Ok(never) => match never {},
        Err(error) => {
            eprintln!("artidir serve: {error}");
            ExitCode::from(crate::EXIT_INTERNAL)
        }
    }
}

/// What of the record the listener follows: whether it is on, its port,
/// and each device's record. `reach` is not among them.
#[derive(PartialEq, Eq)]
struct Followed {
    on: bool,
    port: Option<u16>,
    devices: Vec<DeviceRecord>,
}

impl Followed {
    fn of(settings: DeviceSettings) -> Followed {
        Followed {
            on: settings.on,
            port: settings.port,
            devices: settings.devices,
        }
    }
}

/// What serve last said of where it listens, so each is said once.
#[derive(PartialEq, Eq, Clone, Copy)]
enum Said {
    Nothing,
    Off,
    NoPort,
    Held(u16),
    Listening(u16),
}

/// The listener it started, and the port it serves.
struct Running {
    child: Child,
    port: u16,
}

impl Running {
    /// Starts `artidir core --listen 127.0.0.1:<port>` with its standard
    /// input held open and its standard error the same as serve's, where
    /// it says where it listens.
    fn start(program: &Path, port: u16) -> io::Result<Running> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let child = Command::new(program)
            .arg("core")
            .arg("--listen")
            .arg(address.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()?;
        Ok(Running { child, port })
    }

    /// Ends the listener: its standard input closes, so it ends, and every
    /// connection with it, as the desktop app ends it; one that has not
    /// ended in time is killed.
    fn end(mut self) {
        drop(self.child.stdin.take());
        let started = Instant::now();
        while started.elapsed() < ENDING {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Follows the record until something fails: a listener ended on its
/// own, or the port cannot be reached.
fn serve(dispatcher: &Dispatcher, program: &Path) -> io::Result<std::convert::Infallible> {
    let ctx = Ctx::background();
    let mut followed: Option<Followed> = None;
    let mut running: Option<Running> = None;
    let mut said = Said::Nothing;
    // Looks in a row that found the port refusing connections, and the
    // listener of its own that ended since, by its port and how.
    let mut free = 0_u32;
    let mut ended: Option<(u16, ExitStatus)> = None;
    loop {
        let now = Followed::of(dispatcher.device_settings(&ctx));
        if followed.as_ref().is_some_and(|before| *before != now) {
            free = 0;
            ended = None;
            if let Some(listener) = running.take() {
                eprintln!(
                    "artidir serve: devices.json changed, or the folders a device given everything holds; the listener ends, and every connection with it"
                );
                listener.end();
                said = Said::Nothing;
            }
        }
        if let Some(listener) = running.as_mut()
            && let Some(status) = listener.child.try_wait()?
        {
            // It ended on its own, or another program won the bind: the
            // looks that follow tell which.
            ended = Some((listener.port, status));
            running = None;
            said = Said::Nothing;
            free = 0;
        }
        if running.is_none() {
            let port = match (now.on, now.port) {
                (false, _) => Err(Said::Off),
                (true, None) => Err(Said::NoPort),
                (true, Some(port)) if answers(port)? => Err(Said::Held(port)),
                (true, Some(port)) => Ok(port),
            };
            match port {
                Err(why) => {
                    free = 0;
                    ended = None;
                    tell(&mut said, why);
                }
                Ok(port) => {
                    free += 1;
                    if free >= FREE_LOOKS {
                        if let Some((port, status)) = ended {
                            return Err(io::Error::other(format!(
                                "the listener on port {port} ended on its own ({status})"
                            )));
                        }
                        running = Some(Running::start(program, port)?);
                        tell(&mut said, Said::Listening(port));
                        free = 0;
                    }
                }
            }
        }
        followed = Some(now);
        std::thread::sleep(EVERY);
    }
}

/// Says `next` when it differs from what serve last said.
fn tell(said: &mut Said, next: Said) {
    if next != *said {
        say(next);
        *said = next;
    }
}

/// Whether anything answers at `127.0.0.1:<port>`: a connection to it is
/// taken, or is neither taken nor refused within `ASKING`, as at a
/// listener too busy to take it. A program that holds the port on every
/// address answers on loopback too. The look binds nothing, so a listener
/// that binds the port meanwhile, as the desktop app's does when it
/// starts again, never meets it; one that listens takes the connection
/// and ends it, as it ends any that sends no hello, and one that never
/// takes it still answers, from its queue. A port bound but not listened
/// on refuses, and is not seen: the listener binds beside it where the
/// system allows that, and otherwise fails its bind and says so, the
/// looks after it find the port refusing, and serve ends with exit 3.
/// Any other error is an error.
fn answers(port: u16) -> io::Result<bool> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    match TcpStream::connect_timeout(&address, ASKING) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => Ok(false),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            Ok(true)
        }
        Err(error) => Err(io::Error::other(format!(
            "cannot reach 127.0.0.1:{port}: {error}"
        ))),
    }
}

/// Says where serve listens, or why nowhere. The listener itself says
/// the address it listens on.
fn say(said: Said) {
    match said {
        Said::Nothing | Said::Listening(_) => {}
        Said::Off => eprintln!(
            "artidir serve: the listener is off — devices.json says so, or is absent, or cannot be read — so nothing is served until it is on (artidir device on)"
        ),
        Said::NoPort => eprintln!(
            "artidir serve: devices.json names no port for the listener, so nothing is served until it does (artidir device on --port <port>)"
        ),
        Said::Held(port) => eprintln!(
            "artidir serve: port {port} is held by another program, perhaps the desktop app's listener; waiting for it to be free"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A listener on loopback answers; given back, its port refuses. One
    /// on every address answers too, which a test cannot show: tests
    /// listen on loopback alone.
    #[test]
    fn a_port_answers_while_a_listener_holds_it() {
        let holder = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap_or_else(|e| panic!("{e}"));
        let port = holder.local_addr().map(|a| a.port()).unwrap_or_default();
        assert!(answers(port).unwrap_or(false));
        drop(holder);
        assert!(!answers(port).unwrap_or(true));
    }
}
