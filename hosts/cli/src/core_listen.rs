//! `artidir core --listen <address>`: the device listener (decision 40,
//! `spec/api.md` §1). It accepts TCP connections on a loopback address
//! and serves, on each, the helper channel's envelope lines for one device
//! and the guests it opens. A connection's first line is the device's
//! secret; the listener authenticates it against `devices.json` in machine
//! state, mints the device's capability, and binds a channel
//! (`artidir-channel`) to the connection. It is its own process, started
//! by the desktop app, or by `artidir serve` where no app runs, never the
//! shell's helper: the shell's principal is never served on a socket.
//!
//! A device that verifies the Mac speaks TLS, which the listener ends with
//! its own key (`listener_key`); the same lines go inside it (`wire`).
//!
//! Nothing it writes to standard error names a device, a secret, or a peer.

mod wire;

use crate::listener_key::ListenerKey;
use artidir_channel::{Channel, Host, refusal};
use artidir_core::limits;
use artidir_core::rpc::{Ctx, DeviceRecord, DeviceSettings, Dispatcher, ErrorReason, Principal};
use rustls::ServerConfig;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use wire::{Wire, waited};

/// `--listen`'s address: an IP literal on loopback, `127.0.0.0/8` or `::1`,
/// and a port. A name, even `localhost`, is refused, since it could
/// resolve elsewhere.
pub fn loopback(text: &str) -> Result<SocketAddr, String> {
    let address: SocketAddr = text.parse().map_err(|_| {
        format!("--listen takes an address and port, such as 127.0.0.1:7790, not {text:?}")
    })?;
    if !address.ip().is_loopback() {
        return Err(format!(
            "{address} is not a loopback address; the device listener listens on loopback only"
        ));
    }
    Ok(address)
}

/// Serves the device listener at `address` over the dispatcher `make`
/// returns, with the key at the path it returns, until accepting fails. It
/// neither seeds the workspace nor asks the system to show a path: both
/// are the shell's.
pub fn run(
    address: &str,
    make: impl FnOnce() -> Result<(Dispatcher, PathBuf), ExitCode>,
) -> ExitCode {
    let address = match loopback(address) {
        Ok(address) => address,
        Err(error) => {
            eprintln!("artidir core: {error}");
            return ExitCode::from(crate::EXIT_USAGE);
        }
    };
    let (dispatcher, key) = match make() {
        Ok((dispatcher, key)) => (Arc::new(dispatcher), key),
        Err(code) => return code,
    };
    let tls = match ListenerKey::at(&key).and_then(|key| key.server()) {
        Ok(tls) => tls,
        Err(error) => {
            eprintln!("artidir core: {error}");
            return ExitCode::from(crate::EXIT_INTERNAL);
        }
    };
    let listener = match TcpListener::bind(address) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("artidir core: cannot listen on {address}: {error}");
            return ExitCode::from(crate::EXIT_INTERNAL);
        }
    };
    match listener.local_addr() {
        Ok(bound) if bound.ip().is_loopback() => eprintln!("artidir core: listening on {bound}"),
        _ => {
            eprintln!("artidir core: the listener is not on loopback");
            return ExitCode::from(crate::EXIT_INTERNAL);
        }
    }
    ends_with_its_input();
    match serve(listener, dispatcher, tls, Bounds::of_limits()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("artidir core: {error}");
            ExitCode::from(crate::EXIT_INTERNAL)
        }
    }
}

/// Ends the process once standard input closes. The desktop app holds that
/// input and sends nothing on it, so the listener ends with the app, even
/// one that ends without quitting: a device reaches the Mac only while
/// the app runs (decision 40). A write the core had not finished is not
/// renamed into place, and its device is never told it was saved.
///
/// An app that was killed took the reader of standard error with it, so
/// what this says on the way out may reach no one: its failure is
/// ignored, never a panic that would leave the process running.
fn ends_with_its_input() {
    let watching = std::thread::Builder::new()
        .name("artidir-listener-input".into())
        .spawn(|| {
            let mut input = io::stdin().lock();
            let mut sink = [0_u8; 512];
            while input.read(&mut sink).is_ok_and(|n| n > 0) {}
            let _ = writeln!(
                io::stderr(),
                "artidir core: standard input closed; the listener ends"
            );
            std::process::exit(0);
        });
    if watching.is_err() {
        eprintln!("artidir core: cannot watch standard input");
        std::process::exit(i32::from(crate::EXIT_INTERNAL));
    }
}

/// What bounds the listener (`spec/limits.md`); tests shorten the times.
#[derive(Debug, Clone)]
pub struct Bounds {
    /// `DeviceHelloMs`: how long the whole first line may take.
    pub hello: Duration,
    /// `DeviceHelloMaxBytes`.
    pub hello_max: usize,
    /// `DeviceLineMaxBytes`.
    pub line_max: usize,
    /// `DeviceIdleSecs`.
    pub idle: Duration,
    /// How long one write to the device may wait; a device that reads
    /// nothing for so long is gone.
    pub write: Duration,
    /// `DeviceConnectionsMax`: devices served, and hellos read, at once.
    pub connections: usize,
    /// How long a refused connection is read, after its refusal, for the
    /// device to close it: a close with unread data may reset the stream
    /// over the refusal.
    pub linger: Duration,
    /// How long, from when the listener sees that a device's record
    /// changed or the listener was turned off, what it owes the device may
    /// take to be written: `GuestRequestMaxSecs`. What is not written by
    /// then is not: the connection is cut.
    pub owed: Duration,
    /// Called as a worker takes up a device's request, before it runs.
    pub taking: Taking,
    /// Called with a device's id at each look at its record.
    pub looked: Taking,
    /// Called with a device's id as its keeper cuts the connection, once
    /// what it was owed was not written within `owed`.
    pub cutting: Taking,
}

/// Called with a device's id as a worker takes up one of its requests or
/// its guests', before it runs, as the listener looks at its record, or
/// as the keeper cuts a connection; tests hold requests, and count looks
/// and cuts, there. Nothing by default.
#[derive(Clone, Default)]
pub struct Taking(pub Option<TakingFn>);

/// What `Taking` calls.
pub type TakingFn = Arc<dyn Fn(&str) + Send + Sync>;

impl Taking {
    fn call(&self, id: &str) {
        if let Some(taking) = &self.0 {
            taking(id);
        }
    }
}

impl std::fmt::Debug for Taking {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Taking(..)"
        } else {
            "Taking"
        })
    }
}

impl Bounds {
    pub fn of_limits() -> Bounds {
        Bounds {
            hello: Duration::from_millis(limits::DEVICE_HELLO_MS),
            hello_max: limits::as_usize::DEVICE_HELLO_MAX_BYTES,
            line_max: limits::as_usize::DEVICE_LINE_MAX_BYTES,
            idle: Duration::from_secs(limits::DEVICE_IDLE_SECS),
            write: Duration::from_secs(limits::GUEST_REQUEST_MAX_SECS),
            connections: limits::as_usize::DEVICE_CONNECTIONS_MAX,
            linger: Duration::from_secs(2),
            owed: Duration::from_secs(limits::GUEST_REQUEST_MAX_SECS),
            taking: Taking::default(),
            looked: Taking::default(),
            cutting: Taking::default(),
        }
    }
}

/// Accepts connections on `listener` and serves each on a thread of its
/// own, until accepting fails. At most `bounds.connections` connections
/// say hello at once; the next waits to be accepted.
pub fn serve(
    listener: TcpListener,
    dispatcher: Arc<Dispatcher>,
    tls: Arc<ServerConfig>,
    bounds: Bounds,
) -> io::Result<()> {
    let shared = Arc::new(Shared {
        dispatcher,
        tls,
        hellos: Slots::new(bounds.connections),
        served: Slots::new(bounds.connections),
        bounds,
        turns: Mutex::new(HashMap::new()),
        live: Mutex::new(HashMap::new()),
        next: AtomicU64::new(0),
    });
    loop {
        let permit = Slots::take(&shared.hellos);
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if transient(&error) => {
                if out_of_files(&error) {
                    // Every descriptor is in use: wait for one to close.
                    std::thread::sleep(Duration::from_millis(100));
                }
                continue;
            }
            Err(error) => return Err(error),
        };
        let serving = Arc::clone(&shared);
        // A thread that cannot start drops the connection, and its permit.
        let _ = std::thread::Builder::new()
            .name("artidir-device".into())
            .spawn(move || connection(&serving, stream, permit));
    }
}

/// An accept error that ends one connection, not the listener.
fn transient(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::Interrupted
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::WouldBlock
    ) || out_of_files(error)
}

/// `EMFILE` or `ENFILE`: the process or the system has no descriptor left.
fn out_of_files(error: &io::Error) -> bool {
    error
        .raw_os_error()
        .is_some_and(|code| code == 24 || code == 23)
}

/// What every connection shares.
struct Shared {
    dispatcher: Arc<Dispatcher>,
    tls: Arc<ServerConfig>,
    bounds: Bounds,
    hellos: Arc<Slots>,
    served: Arc<Slots>,
    /// Each device's turn, by its id: held while the device takes over
    /// from its older connection, so two connections of one device never
    /// mint at once, and another device never waits for it.
    turns: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Each device's connection, by its id.
    live: Mutex<HashMap<String, Live>>,
    next: AtomicU64,
}

impl Shared {
    /// The turn of the device `id`.
    fn turn(&self, id: &str) -> Arc<Mutex<()>> {
        Arc::clone(
            self.turns
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(id.to_owned())
                .or_default(),
        )
    }
}

/// A device's connection, for a newer one to end.
struct Live {
    generation: u64,
    gate: Arc<Gate>,
    done: Arc<Done>,
}

/// Whether one connection's device still holds what it was given: its
/// record as it was when it connected, and the listener on (decision 40).
/// It looks afresh as each request starts to run
/// and before each notification is written to the device. The steps of
/// requests already running, the reader as it takes a line, the writer
/// after a line written, and the keeper while nothing moves look on the
/// connection's turns, one per `STANDING_EVERY`, and between turns take
/// the last answer; so once the device no longer holds it, the connection
/// ends as soon as what began is answered.
struct Gate {
    record: DeviceRecord,
    /// `devices.json` as last read.
    settings: Mutex<DeviceSettings>,
    /// Set once the record was found changed, or the listener off; it
    /// stays set.
    revoked: AtomicBool,
    /// Set once the connection is cut.
    cut: AtomicBool,
    /// The connection, to stop reading from once revoked, and to shut
    /// when it is cut.
    stream: TcpStream,
    /// When the record was first found changed, or the listener off.
    fell: OnceLock<Instant>,
    /// The connection's turns to look at the record, shared by its
    /// reader, its writer, its requests' steps, and its keeper.
    looks: Looks,
    /// Called with the device's id at each look.
    looked: Taking,
}

impl Gate {
    /// Whether the device's record is as it was and the listener on,
    /// reading `devices.json` again when it changed. A no stays a no. A
    /// folder the user took back from an app on the Mac since the last
    /// look ends here for the guests the device opened.
    fn stands(&self, dispatcher: &Dispatcher) -> bool {
        if self.is_revoked() || self.is_cut() {
            return false;
        }
        let same = {
            // Held across the read of `devices.json`, so looks of this
            // connection go one at a time: a state folder that answers
            // slowly holds this connection's lookers, and no other's.
            let mut settings = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
            let same = match dispatcher.device_settings_since(&Ctx::background(), &settings) {
                Some(now) => {
                    let same = now.on && now.record(&self.record.id) == Some(&self.record);
                    *settings = now;
                    same
                }
                None => true,
            };
            // Revoked before the record read is let go: a look that takes
            // it next finds nothing changed since, and must find the no.
            if !same {
                self.fell.get_or_init(Instant::now);
                self.revoked.store(true, Ordering::Release);
            }
            same
        };
        if same {
            dispatcher.end_unbound_folders(&Ctx::background(), &self.record.id);
        }
        self.looked.call(&self.record.id);
        same && !self.is_revoked()
    }

    /// Whether the device still holds what it was given; a no stops
    /// reading from it, so its reader ends and nothing more it sends is
    /// taken, while what began is still answered on the connection.
    fn holds(&self, dispatcher: &Dispatcher) -> bool {
        let stands = self.stands(dispatcher);
        if !stands {
            let _ = self.stream.shutdown(Shutdown::Read);
        }
        stands
    }

    /// As `holds`, looked at no more than once per `STANDING_EVERY` for
    /// the connection, a no already seen at once: for its reader, its
    /// writer, its requests' steps, and its keeper. Between looks the last
    /// yes stands, and a look is made by one caller while the others take
    /// that yes, so a request already running stops at its first step once
    /// a look has seen the change: within `STANDING_EVERY` and one look of
    /// the record. Each request
    /// is asked afresh, with `holds`, before it runs, and each
    /// notification before it is written.
    fn holds_soon(&self, dispatcher: &Dispatcher) -> bool {
        if self.is_revoked() || self.is_cut() {
            return false;
        }
        !self.looks.due() || self.holds(dispatcher)
    }

    /// Cuts the connection: its reader ends, nothing it sent that has not
    /// started is run, and nothing more is written to it.
    fn cut_off(&self) {
        self.cut.store(true, Ordering::Release);
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    fn is_revoked(&self) -> bool {
        self.revoked.load(Ordering::Acquire)
    }

    fn is_cut(&self) -> bool {
        self.cut.load(Ordering::Acquire)
    }

    /// When the listener first saw that the record changed, or that it was
    /// turned off.
    fn fell(&self) -> Option<Instant> {
        self.fell.get().copied()
    }
}

/// How often the listener looks at a device's record for the connection,
/// at most: between requests, at the steps of the requests already
/// running, as its reader takes a line and its writer writes one, and,
/// while nothing moves, by its keeper.
const STANDING_EVERY: Duration = Duration::from_millis(100);

/// Turns to look, one per `STANDING_EVERY`: when the next may be taken, in
/// nanoseconds from `born`.
struct Looks {
    born: Instant,
    next: AtomicU64,
}

impl Looks {
    fn new() -> Looks {
        Looks {
            born: Instant::now(),
            next: AtomicU64::new(0),
        }
    }

    /// Whether this caller looks now: `STANDING_EVERY` has passed since
    /// the last look, and no other caller took this turn.
    fn due(&self) -> bool {
        self.due_at(self.born.elapsed())
    }

    /// How long until the next turn may be taken; nothing once it may.
    fn until_due(&self) -> Duration {
        self.until_due_at(self.born.elapsed())
    }

    fn until_due_at(&self, since_born: Duration) -> Duration {
        let now = u64::try_from(since_born.as_nanos()).unwrap_or(u64::MAX);
        Duration::from_nanos(self.next.load(Ordering::Acquire).saturating_sub(now))
    }

    fn due_at(&self, since_born: Duration) -> bool {
        let now = u64::try_from(since_born.as_nanos()).unwrap_or(u64::MAX);
        let every = u64::try_from(STANDING_EVERY.as_nanos()).unwrap_or(u64::MAX);
        let next = self.next.load(Ordering::Acquire);
        now >= next
            && self
                .next
                .compare_exchange(
                    next,
                    now.saturating_add(every),
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
    }
}

/// Looks at the device's record while its connection is open, as each of
/// the connection's turns comes, whoever took the last, so a change is
/// seen within `STANDING_EVERY` and one look of the record though nothing
/// moves on it;
/// and, `owed` after the listener saw the change, cuts the connection,
/// whatever it still owes the device. Ends with the connection.
fn keep(gate: &Gate, dispatcher: &Dispatcher, owed: Duration, cutting: &Taking, ended: &Done) {
    loop {
        // A millisecond at least, so a turn another caller has just
        // taken never spins it.
        let wait = gate.fell().map_or_else(
            || {
                gate.looks
                    .until_due()
                    .clamp(Duration::from_millis(1), STANDING_EVERY)
            },
            |fell| owed.saturating_sub(fell.elapsed()).min(STANDING_EVERY),
        );
        if ended.wait_for(wait) || gate.is_cut() {
            return;
        }
        match gate.fell() {
            Some(fell) if fell.elapsed() >= owed => {
                // Called first, so it has been called by the time the
                // cut lets the connection's place go.
                cutting.call(&gate.record.id);
                gate.cut_off();
                return;
            }
            Some(_) => {}
            None => {
                let _ = gate.holds_soon(dispatcher);
            }
        }
    }
}

/// The keeper of a connection, ended and joined when dropped.
struct Keeper {
    ended: Arc<Done>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.ended.finish();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Set once a connection has ended everything it held.
#[derive(Default)]
struct Done {
    finished: Mutex<bool>,
    told: Condvar,
}

impl Done {
    fn finish(&self) {
        *self.finished.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.told.notify_all();
    }

    fn wait(&self) {
        let mut finished = self.finished.lock().unwrap_or_else(PoisonError::into_inner);
        while !*finished {
            finished = self
                .told
                .wait(finished)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Waits at most `timeout`; whether it finished.
    fn wait_for(&self, timeout: Duration) -> bool {
        let finished = self.finished.lock().unwrap_or_else(PoisonError::into_inner);
        let (finished, _) = self
            .told
            .wait_timeout_while(finished, timeout, |finished| !*finished)
            .unwrap_or_else(PoisonError::into_inner);
        *finished
    }
}

/// A count of places, taken and given back.
struct Slots {
    used: Mutex<usize>,
    freed: Condvar,
    max: usize,
}

/// A place taken, given back when dropped.
struct Slot(Arc<Slots>);

impl Slots {
    fn new(max: usize) -> Arc<Slots> {
        Arc::new(Slots {
            used: Mutex::new(0),
            freed: Condvar::new(),
            max: max.max(1),
        })
    }

    /// A place, once one is free.
    fn take(slots: &Arc<Slots>) -> Slot {
        let mut used = slots.used.lock().unwrap_or_else(PoisonError::into_inner);
        while *used >= slots.max {
            used = slots
                .freed
                .wait(used)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *used += 1;
        Slot(Arc::clone(slots))
    }

    /// A place, if one is free now.
    fn try_take(slots: &Arc<Slots>) -> Option<Slot> {
        let mut used = slots.used.lock().unwrap_or_else(PoisonError::into_inner);
        (*used < slots.max).then(|| {
            *used += 1;
            Slot(Arc::clone(slots))
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut used = self.0.used.lock().unwrap_or_else(PoisonError::into_inner);
        *used = used.saturating_sub(1);
        self.0.freed.notify_one();
    }
}

/// The first line a device sends.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hello {
    secret: String,
}

/// One connection: its hello, then, for a device, its channel.
fn connection(shared: &Shared, stream: TcpStream, permit: Slot) {
    let deadline = Instant::now() + shared.bounds.hello;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(shared.bounds.write));
    let Some(stream) = Wire::accepted(stream, &shared.tls, deadline) else {
        return;
    };
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);
    let ctx = Ctx::background();
    // Checked as it arrives, right or wrong: a guess at a 256-bit secret
    // needs no wait to fail, and a phone told at once that it is refused
    // stops trying (decision 40).
    let authenticated = read_hello(&mut reader, deadline, &shared.bounds).and_then(|secret| {
        let settings = shared.dispatcher.device_settings(&ctx);
        let record = settings.authenticate(&secret)?.clone();
        Some((settings, record))
    });
    let Some((settings, record)) = authenticated else {
        refuse(
            &mut reader,
            &shared.bounds,
            ErrorReason::Forbidden,
            "not a device this Mac knows",
        );
        return;
    };
    let taken = {
        let turn = shared.turn(&record.id);
        let _turn = turn.lock().unwrap_or_else(PoisonError::into_inner);
        end_older(shared, &record.id);
        Slots::try_take(&shared.served).and_then(|slot| {
            let gate = Arc::new(Gate {
                record: record.clone(),
                settings: Mutex::new(settings),
                revoked: AtomicBool::new(false),
                fell: OnceLock::new(),
                looks: Looks::new(),
                looked: shared.bounds.looked.clone(),
                cut: AtomicBool::new(false),
                stream: stream.tcp().try_clone().ok()?,
            });
            let principal = shared.dispatcher.mint_device(&ctx, &record);
            let generation = shared.next.fetch_add(1, Ordering::Relaxed);
            let done = Arc::new(Done::default());
            shared
                .live
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(
                    record.id.clone(),
                    Live {
                        generation,
                        gate: Arc::clone(&gate),
                        done: Arc::clone(&done),
                    },
                );
            Some((slot, principal, generation, done, gate))
        })
    };
    drop(permit);
    let Some((slot, principal, generation, done, gate)) = taken else {
        refuse(
            &mut reader,
            &shared.bounds,
            ErrorReason::Busy,
            "DeviceConnectionsMax devices are served",
        );
        return;
    };
    serve_device(shared, &stream, reader, &principal, &gate);
    let _ = stream.tcp().shutdown(Shutdown::Both);
    drop(slot);
    {
        let mut live = shared.live.lock().unwrap_or_else(PoisonError::into_inner);
        if live
            .get(&record.id)
            .is_some_and(|l| l.generation == generation)
        {
            live.remove(&record.id);
        }
    }
    done.finish();
}

/// Ends the device's older connection, if it has one, and waits until it
/// has ended everything it held, so nothing of it outlives the newer one's
/// minting. The older is cut: what it read and had not started is dropped,
/// so the wait is for the requests already running, each bounded by
/// `GuestRequestMaxSecs`.
fn end_older(shared: &Shared, id: &str) {
    let older = shared
        .live
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(id)
        .map(|live| (Arc::clone(&live.gate), Arc::clone(&live.done)));
    if let Some((gate, done)) = older {
        gate.cut_off();
        done.wait();
    }
}

/// The secret in a connection's first line, read whole by `deadline` and
/// at most `bounds.hello_max` bytes; none when the line is late, too long,
/// or not `{ "secret": … }`, or TLS failed before it.
fn read_hello(reader: &mut BufReader<Wire>, deadline: Instant, bounds: &Bounds) -> Option<String> {
    let mut line = Vec::new();
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())?;
        reader.get_ref().set_read_timeout(Some(left)).ok()?;
        let available = match reader.fill_buf() {
            Ok(available) => available,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        if available.is_empty() {
            return None;
        }
        let (taken, ended) = match available.iter().position(|b| *b == b'\n') {
            Some(at) => (at + 1, true),
            None => (available.len(), false),
        };
        line.extend_from_slice(available.get(..taken)?);
        reader.consume(taken);
        if line.len() > bounds.hello_max.saturating_add(2) {
            return None;
        }
        if ended {
            break;
        }
    }
    let text = trim_end(&line);
    if text.len() > bounds.hello_max {
        return None;
    }
    serde_json::from_slice::<Hello>(text)
        .ok()
        .map(|hello| hello.secret)
}

/// A line without its line break.
fn trim_end(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

/// Writes one refusal line for the device, outside any channel, and ends
/// the connection so that the line arrives: the listener stops writing,
/// then reads and drops what the device sent, at most a MiB and for at
/// most `bounds.linger`, until the device closes. A close with unread
/// data may reset the stream, and a reset may lose the line, which tells
/// a refused device not to try again.
fn refuse(reader: &mut BufReader<Wire>, bounds: &Bounds, reason: ErrorReason, message: &str) {
    let line = refusal("device", reason, message);
    let stream = reader.get_mut();
    let _ = stream.write_all(line.as_bytes());
    let _ = stream.write_all(b"\n");
    stream.finish();
    let deadline = Instant::now() + bounds.linger;
    let mut left: usize = 1024 * 1024;
    let mut sink = [0_u8; 16 * 1024];
    while left > 0 {
        let Some(wait) = deadline
            .checked_duration_since(Instant::now())
            .filter(|wait| !wait.is_zero())
        else {
            break;
        };
        if reader.get_ref().set_read_timeout(Some(wait)).is_err() {
            break;
        }
        match reader.read(&mut sink) {
            Ok(0) => break,
            Ok(n) => left = left.saturating_sub(n),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let _ = reader.get_ref().tcp().shutdown(Shutdown::Both);
}

/// How a device's connection ended.
enum End {
    /// The device closed it: what was taken is answered first, each
    /// request still only while the device holds what it was given.
    Closed,
    /// Its record changed or is gone, or the listener is off: what it sent
    /// that has not started never runs, no notification is written, and
    /// each request that began is answered before the connection ends.
    Revoked,
    /// It idled out, was replaced, or a line to it could not be written:
    /// it is cut at once, what it sent that has not started never runs,
    /// and nothing more is written.
    Cut,
    /// A line above `DeviceLineMaxBytes`: answered `too_large`, as a
    /// request is answered.
    TooLarge,
}

/// Serves the device's lines through a channel bound to the connection,
/// until the connection ends. `devices.json` is read again, when it
/// changed, before each request runs and before each notification; and,
/// on the connection's turns (`STANDING_EVERY`), at the steps of a request
/// already running, as a line is taken or written, and, while nothing
/// moves, by the connection's keeper. A record that changed or is gone, or
/// the listener turned off, ends the connection once each request that
/// began is answered, and nothing else is run or written; what is owed
/// and not written within `bounds.owed` of the listener's seeing the
/// change is cut. A device that takes nothing of a line for
/// `bounds.write` cuts it.
fn serve_device(
    shared: &Shared,
    stream: &Wire,
    mut reader: BufReader<Wire>,
    principal: &Principal,
    gate: &Arc<Gate>,
) {
    let Ok(mut out) = stream.try_clone() else {
        shared.dispatcher.end(principal);
        return;
    };
    let ended = Arc::new(Done::default());
    let keeper = {
        let (gate, dispatcher) = (Arc::clone(gate), Arc::clone(&shared.dispatcher));
        let (owed, ended) = (shared.bounds.owed, Arc::clone(&ended));
        let cutting = shared.bounds.cutting.clone();
        thread::Builder::new()
            .name("artidir-device-keeper".to_owned())
            .spawn(move || keep(&gate, &dispatcher, owed, &cutting, &ended))
    };
    let Ok(keeper) = keeper else {
        // Nothing would bound what is owed once the record changes.
        shared.dispatcher.end(principal);
        return;
    };
    let _keeper = Keeper {
        ended,
        thread: Some(keeper),
    };
    let taking = shared.bounds.taking.clone();
    let id = gate.record.id.clone();
    let (admitting, dispatcher) = (Arc::clone(gate), Arc::clone(&shared.dispatcher));
    let (holding, asking) = (Arc::clone(gate), Arc::clone(&shared.dispatcher));
    let (stepping, stepped) = (Arc::clone(gate), Arc::clone(&shared.dispatcher));
    let (writing, telling) = (Arc::clone(gate), Arc::clone(&shared.dispatcher));
    let host = Host::device(principal.clone())
        .admitting(move || {
            taking.call(&id);
            admitting.holds(&dispatcher)
        })
        .holding(move || holding.holds(&asking))
        .stepping(move || stepping.holds_soon(&stepped));
    let bound = shared.bounds.write;
    let channel = Channel::start(Arc::clone(&shared.dispatcher), host, move |line: &str| {
        // The channel writes a notification only while the device
        // holds what it was given, and a reply always: authority was
        // judged as its request began, and at each of its steps.
        let written = write_line(&mut out, line, &writing, bound);
        if written.is_err() {
            // A device that took nothing for so long is gone.
            writing.cut_off();
        } else {
            // A device that no longer holds what it was given is read
            // no more, so the connection ends once what began is
            // answered.
            writing.holds_soon(&telling);
        }
        written
    });
    let Ok(channel) = channel else {
        shared.dispatcher.end(principal);
        return;
    };
    // The writer takes control back each turn, to give up once the
    // connection is cut: a shutdown does not wake a write blocked in the
    // system on every system. `write_line` holds it to `bounds.write`.
    let _ = stream.set_write_timeout(Some(STANDING_EVERY));
    let _ = stream.set_read_timeout(Some(shared.bounds.idle));
    let cap = shared.bounds.line_max;
    let mut line = Vec::new();
    let end = loop {
        line.clear();
        let read = (&mut reader)
            .take(u64::try_from(cap).unwrap_or(u64::MAX).saturating_add(1))
            .read_until(b'\n', &mut line);
        match read {
            Ok(_) | Err(_) if gate.is_revoked() => break End::Revoked,
            Ok(0) if gate.is_cut() => break End::Cut,
            Ok(0) => break End::Closed,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break End::Cut,
        }
        let ended = line.last() == Some(&b'\n');
        if !ended && line.len() > cap {
            break End::TooLarge;
        }
        if !ended {
            break End::Closed;
        }
        if !gate.holds_soon(&shared.dispatcher) {
            break End::Revoked;
        }
        let Ok(text) = std::str::from_utf8(trim_end(&line)) else {
            // Not text: nothing to answer by id, and nothing to trust.
            break End::Cut;
        };
        if channel.push(text).is_err() {
            break if gate.is_revoked() {
                End::Revoked
            } else {
                End::Cut
            };
        }
    };
    match end {
        // Each request that began is answered; the channel admits nothing
        // more of a device that no longer holds what it was given, and
        // writes it no notification.
        End::Closed | End::Revoked => {
            let _ = channel.close();
        }
        End::Cut => {
            gate.cut_off();
            let _ = channel.cut();
        }
        End::TooLarge => {
            let _ = channel.close();
            let _ = stream.set_write_timeout(Some(shared.bounds.write));
            refuse(
                &mut reader,
                &shared.bounds,
                ErrorReason::TooLarge,
                "a line above DeviceLineMaxBytes",
            );
        }
    }
}

/// Writes `line` and its newline to the device, as much as it takes at a
/// time: an error once the connection is cut, or once it took nothing
/// for `bound`, as a device that reads nothing for so long is gone.
fn write_line(out: &mut Wire, line: &str, gate: &Gate, bound: Duration) -> io::Result<()> {
    let mut moved = Instant::now();
    for part in [line.as_bytes(), b"\n".as_slice()] {
        let mut rest = part;
        while !rest.is_empty() {
            match moving(&mut moved, gate, bound, || out.write(rest))? {
                0 => return Err(io::ErrorKind::WriteZero.into()),
                n => rest = rest.get(n..).unwrap_or_default(),
            }
        }
    }
    // Over TLS the last of it may still wait, sealed.
    moving(&mut moved, gate, bound, || out.flush())
}

/// What `write` gives, tried again while the device takes nothing, until
/// the connection is cut or `bound` has passed since it last took something,
/// at `moved`.
fn moving<T>(
    moved: &mut Instant,
    gate: &Gate,
    bound: Duration,
    mut write: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    loop {
        if gate.is_cut() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        match write() {
            Err(error) if waited(&error) || error.kind() == io::ErrorKind::Interrupted => {
                if moved.elapsed() >= bound {
                    return Err(io::ErrorKind::TimedOut.into());
                }
            }
            done => {
                *moved = Instant::now();
                return done;
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "core_listen/tests.rs"]
#[expect(clippy::duplicate_mod, reason = "the same tests, over the other wire")]
mod tests_over_tls;
