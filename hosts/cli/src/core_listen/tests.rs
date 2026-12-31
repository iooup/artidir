//! These run twice, as `tests` and as `tests_over_tls`: a device that
//! verifies the Mac meets the same listener as one that does not.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use super::{Bounds, ListenerKey, Looks, STANDING_EVERY, Taking, Wire, loopback, serve};
use artidir_core::rpc::{Config, Dispatcher, Principal, SourceConfig, secret_digest};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Test secrets, never real ones.
const SECRET: &str = "a11ce000a11ce000a11ce000a11ce000a11ce000a11ce000a11ce000a11ce000";
const OTHER: &str = "b0b00000b0b00000b0b00000b0b00000b0b00000b0b00000b0b00000b0b00000";
const ID: &str = "d-00000000000000a1";
const OTHER_ID: &str = "d-00000000000000b0";

/// How long a test waits for what must come.
const PATIENCE: Duration = Duration::from_secs(10);

/// A scratch workspace with one app, `main:apps/w`, a note, and machine
/// state; removed afterwards.
struct Workspace {
    dir: PathBuf,
    dispatcher: Arc<Dispatcher>,
}

impl Workspace {
    fn new() -> Workspace {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "artidir-listen-{}-{}-{}",
            if over_tls() { "tls" } else { "plain" },
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ws/apps/w/data")).unwrap();
        std::fs::create_dir_all(dir.join("ws/notes")).unwrap();
        std::fs::create_dir_all(dir.join("state")).unwrap();
        std::fs::write(dir.join("ws/apps/w/app.html"), "<!doctype html><p>w</p>").unwrap();
        std::fs::write(dir.join("ws/notes/hello.md"), "hello\n").unwrap();
        let dispatcher = Dispatcher::new(Config {
            sources: vec![SourceConfig {
                id: "main".into(),
                root: dir.join("ws"),
            }],
            state: Some(dir.join("state")),
            workspace: None,
        })
        .unwrap();
        Workspace {
            dir,
            dispatcher: Arc::new(dispatcher),
        }
    }

    /// Writes `devices.json`: the two test devices, and the listener `on`.
    fn devices(&self, on: bool, name: &str) {
        let file = json!({"version": 1, "on": on, "devices": [
            {"id": ID, "name": name, "secret": secret_digest(SECRET)},
            {"id": OTHER_ID, "name": "Other device", "secret": secret_digest(OTHER)},
        ]});
        std::fs::write(self.dir.join("state/devices.json"), file.to_string()).unwrap();
    }

    /// Writes `devices.json` with the listener on: the test device, which
    /// may write the data of `apps`, and the other device.
    fn devices_writing(&self, apps: &[&str]) {
        let file = json!({"version": 1, "on": true, "devices": [
            {"id": ID, "name": "Test device", "secret": secret_digest(SECRET), "apps": apps},
            {"id": OTHER_ID, "name": "Other device", "secret": secret_digest(OTHER)},
        ]});
        std::fs::write(self.dir.join("state/devices.json"), file.to_string()).unwrap();
    }

    /// The files in `rel`, by name.
    fn names(&self, rel: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.join("ws").join(rel))
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok()?.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// A listener over this workspace on a free loopback port.
    fn listen(&self, bounds: Bounds) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let dispatcher = Arc::clone(&self.dispatcher);
        let key = ListenerKey::at(&self.dir.join("state/listener.key")).unwrap();
        let tls = key.server().unwrap();
        std::thread::spawn(move || serve(listener, dispatcher, tls, bounds));
        address
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Bounds short enough for a test.
fn short() -> Bounds {
    Bounds {
        hello: Duration::from_millis(300),
        hello_max: 1024,
        line_max: 4096,
        idle: Duration::from_secs(5),
        write: Duration::from_secs(5),
        connections: 4,
        linger: Duration::from_millis(500),
        owed: Duration::from_secs(5),
        taking: Taking::default(),
        looked: Taking::default(),
        cutting: Taking::default(),
    }
}

/// Whether these are the tests over TLS.
fn over_tls() -> bool {
    module_path!().ends_with("over_tls")
}

/// The device's end of `tcp`: plain, or TLS that trusts any key, since
/// what a device verifies is the device's own test.
fn wire(mut tcp: TcpStream) -> Wire {
    if !over_tls() {
        return Wire::plain(tcp);
    }
    let mut connection = AnyKey::connection();
    let _ = connection.complete_io(&mut tcp);
    Wire::over(tcp, connection.into())
}

/// Takes any certificate, as only a test may.
#[derive(Debug)]
struct AnyKey(WebPkiSupportedAlgorithms);

impl AnyKey {
    fn connection() -> ClientConnection {
        #[expect(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let any = AnyKey(provider.signature_verification_algorithms);
        let config = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(any))
            .with_no_client_auth();
        ClientConnection::new(Arc::new(config), "mac".try_into().unwrap()).unwrap()
    }
}

impl ServerCertVerifier for AnyKey {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not spoken".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

/// Counts the listener's looks at a device's record.
fn counting() -> (Arc<AtomicUsize>, Taking) {
    let looks = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&looks);
    let looked = Taking(Some(Arc::new(move |_: &str| {
        counted.fetch_add(1, Ordering::SeqCst);
    })));
    (looks, looked)
}

/// One connection, as a device would hold it.
struct Device {
    stream: Wire,
    lines: BufReader<Wire>,
}

impl Device {
    fn connect(address: SocketAddr) -> Device {
        let tcp = TcpStream::connect(address).unwrap();
        tcp.set_read_timeout(Some(PATIENCE)).unwrap();
        let stream = wire(tcp);
        let lines = BufReader::new(stream.try_clone().unwrap());
        Device { stream, lines }
    }

    /// Connects and says hello with `secret`.
    fn hello(address: SocketAddr, secret: &str) -> Device {
        let mut device = Device::connect(address);
        device.send_line(&json!({"secret": secret}).to_string());
        device
    }

    /// Sends `line`. A connection the listener already ended may refuse
    /// it: what a test asserts is what comes back.
    fn send_line(&mut self, line: &str) {
        let _ = self
            .stream
            .write_all(line.as_bytes())
            .and_then(|()| self.stream.write_all(b"\n"));
    }

    fn send(&mut self, who: &str, id: u64, method: &str, params: Value) {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.send_line(&json!({"as": who, "msg": msg}).to_string());
    }

    /// The next line; none once the connection closed.
    fn next(&mut self) -> Option<Value> {
        let mut line = String::new();
        match self.lines.read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(serde_json::from_str(&line).unwrap()),
        }
    }

    /// The reply addressed `to` with `id`, passing over notifications.
    fn reply(&mut self, to: &str, id: u64) -> Option<Value> {
        loop {
            let line = self.next()?;
            if line["to"] == to && line["msg"]["id"] == id {
                return Some(line["msg"].clone());
            }
        }
    }

    fn call(&mut self, who: &str, id: u64, method: &str, params: Value) -> Option<Value> {
        self.send(who, id, method, params);
        self.reply(who, id)
    }

    /// Whether the listener closed the connection within `PATIENCE`:
    /// whatever it still writes is read, then the end. A wait that runs
    /// out is no end.
    fn closed(&mut self) -> bool {
        let mut line = String::new();
        loop {
            line.clear();
            match self.lines.read_line(&mut line) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(error) => {
                    return !matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    );
                }
            }
        }
    }
}

/// One read, whose interruptions are tried again, as a reader of lines
/// tries them.
fn came(stream: &mut Wire, buf: &mut [u8]) -> std::io::Result<usize> {
    loop {
        match stream.read(buf) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            read => return read,
        }
    }
}

fn reason(msg: &Value) -> &str {
    msg["error"]["data"]["reason"].as_str().unwrap_or("")
}

/// The one refusal a hello that fails gets, then the end.
fn refused(device: &mut Device, why: &str) {
    let line = device.next().unwrap_or_else(|| panic!("{why}: a refusal"));
    assert_eq!(line["to"], "device", "{why}: {line}");
    assert_eq!(reason(&line["msg"]), "forbidden", "{why}: {line}");
    assert!(line["msg"]["id"].is_null(), "{why}: {line}");
    assert!(device.closed(), "{why}: closed");
}

#[test]
fn the_address_is_a_loopback_literal_and_nothing_else() {
    for good in [
        "127.0.0.1:7790",
        "127.8.9.10:1",
        "[::1]:7790",
        "127.0.0.1:0",
    ] {
        assert!(loopback(good).is_ok(), "{good}");
    }
    for bad in [
        "0.0.0.0:7790",
        "[::]:7790",
        "192.168.1.20:7790",
        "100.64.0.1:7790",
        "localhost:7790",
        "7790",
        "127.0.0.1",
    ] {
        assert!(loopback(bad).is_err(), "{bad}");
    }
}

#[test]
fn off_by_default_and_while_the_file_says_so_no_secret_is_taken() {
    let workspace = Workspace::new();
    let address = workspace.listen(short());
    refused(&mut Device::hello(address, SECRET), "no devices.json");
    workspace.devices(false, "Test device");
    refused(&mut Device::hello(address, SECRET), "off");
}

#[test]
fn a_hello_that_is_not_a_device_s_secret_is_refused_and_closed() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(short());
    let unknown = "0".repeat(64);
    refused(&mut Device::hello(address, &unknown), "another secret");
    refused(
        &mut Device::hello(address, &secret_digest(SECRET)),
        "the digest itself",
    );
    let mut extra = Device::connect(address);
    extra.send_line(&json!({"secret": SECRET, "name": "x"}).to_string());
    refused(&mut extra, "not that object");
    let mut long = Device::connect(address);
    long.send_line(&format!(
        "{{\"secret\": \"{SECRET}\", \"{}\": 1}}",
        "p".repeat(2000)
    ));
    refused(&mut long, "above DeviceHelloMaxBytes");
    let mut silent = Device::connect(address);
    let start = Instant::now();
    refused(&mut silent, "late");
    assert!(
        start.elapsed() >= Duration::from_millis(250),
        "after the hello's time"
    );
    let mut slow = Device::connect(address);
    slow.stream.write_all(b"{\"secret\":").unwrap();
    refused(&mut slow, "the whole line within DeviceHelloMs");
}

#[test]
fn a_device_is_served_as_device_and_as_the_guests_it_opened_only() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(short());
    let mut device = Device::hello(address, SECRET);
    let hello = device.call("device", 1, "core.hello", json!({})).unwrap();
    assert_eq!(hello["result"]["device"]["name"], "Test device", "{hello}");
    device.send("shell", 2, "source.mount", json!({"path": "/"}));
    let refused = device.reply("device", 2).expect("refused, to the device");
    assert_eq!(reason(&refused), "forbidden", "{refused}");
    let opened = device
        .call("device", 3, "guest.open", json!({"ref": "main:apps/w"}))
        .unwrap();
    let instance = opened["result"]["instance"].as_str().unwrap().to_owned();
    let read = device
        .call(
            &instance,
            4,
            "file.read",
            json!({"ref": "main:apps/w/app.html"}),
        )
        .unwrap();
    assert!(read["result"]["revision"].is_string(), "{read}");
    device.call("device", 5, "guest.close", json!({"instance": instance}));
    device.send(
        &instance,
        6,
        "file.read",
        json!({"ref": "main:apps/w/app.html"}),
    );
    let closed = device.reply("device", 6).expect("refused, to the device");
    assert_eq!(reason(&closed), "forbidden", "{closed}");
}

#[test]
fn a_line_above_device_line_max_bytes_is_too_large_and_closes() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(short());
    let mut device = Device::hello(address, SECRET);
    device.call("device", 1, "core.hello", json!({})).unwrap();
    device.send_line(&"x".repeat(5000));
    let line = device.next().expect("an answer");
    assert_eq!(reason(&line["msg"]), "too_large", "{line}");
    assert!(device.closed());
}

#[test]
fn a_device_that_sends_nothing_for_device_idle_secs_is_closed() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(Bounds {
        idle: Duration::from_millis(300),
        ..short()
    });
    let mut device = Device::hello(address, SECRET);
    // The clock starts before the last line is sent: the listener reads it
    // after, and starts waiting for the next before it answers, so a reply
    // that comes late, under load, shortens nothing measured from here.
    let start = Instant::now();
    device.call("device", 1, "core.hello", json!({})).unwrap();
    assert!(device.closed());
    assert!(start.elapsed() >= Duration::from_millis(250));
    // The connection is cut first, then what it held ends.
    while workspace.dispatcher.knows(&Principal::device(ID)) {
        assert!(start.elapsed() < PATIENCE, "its capability is taken away");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_change_to_the_device_s_record_or_the_listener_ends_its_connection_unanswered() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(short());
    let mut renamed = Device::hello(address, SECRET);
    renamed.call("device", 1, "core.hello", json!({})).unwrap();
    let mut other = Device::hello(address, OTHER);
    other.call("device", 1, "core.hello", json!({})).unwrap();
    workspace.devices(true, "Renamed device");
    renamed.send("device", 2, "core.hello", json!({}));
    assert_eq!(renamed.next(), None, "closed, unanswered");
    let still = other.call("device", 2, "core.hello", json!({}));
    assert!(still.is_some(), "another device's record did not change");
    workspace.devices(false, "Renamed device");
    other.send("device", 3, "core.hello", json!({}));
    assert_eq!(other.next(), None, "the listener was turned off");
    std::fs::write(workspace.dir.join("state/devices.json"), "{ broken").unwrap();
    refused(
        &mut Device::hello(address, OTHER),
        "a file that is not valid",
    );
}

/// How devices reach this Mac changes no device's record: a connection
/// made before it is served after it.
#[test]
fn how_devices_reach_this_mac_ends_no_connection() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(short());
    let mut device = Device::hello(address, SECRET);
    device.call("device", 1, "core.hello", json!({})).unwrap();
    let file = json!({"version": 1, "on": true, "reach": {"host": "my-mac.example.ts.net", "port": 443}, "devices": [
        {"id": ID, "name": "Test device", "secret": secret_digest(SECRET)},
        {"id": OTHER_ID, "name": "Other device", "secret": secret_digest(OTHER)},
    ]});
    std::fs::write(workspace.dir.join("state/devices.json"), file.to_string()).unwrap();
    let still = device.call("device", 2, "core.hello", json!({}));
    assert!(still.is_some(), "its record did not change");
    Device::hello(address, OTHER)
        .call("device", 1, "core.hello", json!({}))
        .expect("a hello is served under the new file");
}

#[test]
fn a_newer_connection_of_a_device_ends_the_older_and_keeps_what_it_holds() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(short());
    let mut older = Device::hello(address, SECRET);
    let opened = older
        .call("device", 1, "guest.open", json!({"ref": "main:apps/w"}))
        .unwrap();
    let guest = opened["result"]["instance"].as_str().unwrap().to_owned();
    older
        .call(
            "device",
            2,
            "watch.subscribe",
            json!({"refs": ["main:notes/hello.md"]}),
        )
        .unwrap();
    let mut newer = Device::hello(address, SECRET);
    let subscribed = newer
        .call(
            "device",
            1,
            "watch.subscribe",
            json!({"refs": ["main:notes/hello.md"]}),
        )
        .unwrap();
    let subscription = subscribed["result"]["subscription"].clone();
    assert!(older.closed(), "the older connection ends");
    assert!(
        !workspace.dispatcher.knows(&Principal::guest(&guest)),
        "its guest closed"
    );
    let read = newer
        .call(
            "device",
            2,
            "file.read",
            json!({"ref": "main:notes/hello.md"}),
        )
        .unwrap();
    assert!(read["result"]["revision"].is_string(), "{read}");
    std::fs::write(workspace.dir.join("ws/notes/hello.md"), "changed\n").unwrap();
    let start = Instant::now();
    loop {
        let line = newer.next().expect("the newer connection hears the change");
        if line["msg"]["method"] == "watch.invalidated" {
            assert_eq!(line["to"], "device");
            assert_eq!(line["msg"]["params"]["subscription"], subscription);
            break;
        }
        assert!(start.elapsed() < PATIENCE);
    }
}

#[test]
fn past_device_connections_max_a_device_is_busy_and_a_hello_still_is_read() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(Bounds {
        connections: 1,
        ..short()
    });
    let mut first = Device::hello(address, SECRET);
    first.call("device", 1, "core.hello", json!({})).unwrap();
    let mut second = Device::hello(address, OTHER);
    let line = second.next().expect("an answer, not a wait");
    assert_eq!(reason(&line["msg"]), "busy", "{line}");
    assert!(second.closed());
    let served = first.call("device", 2, "core.hello", json!({}));
    assert!(served.is_some(), "the device served is left as it was");
}

#[test]
fn a_connection_that_says_nothing_holds_its_hello_place_only_until_device_hello_ms() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(Bounds {
        connections: 1,
        ..short()
    });
    let _silent = Device::connect(address);
    std::thread::sleep(Duration::from_millis(50));
    let mut device = Device::hello(address, SECRET);
    let hello = device.call("device", 1, "core.hello", json!({}));
    assert!(hello.is_some(), "served once the silent one's time is up");
}

/// A wrong secret is refused at once and a right one served at once,
/// however many hellos failed before: a stale phone that keeps trying
/// learns it is refused, and stops, and the user's own phone still gets
/// in (decision 40). A guess at a 256-bit secret needs no wait to fail.
#[test]
fn every_hello_is_answered_at_once_whatever_failed_before() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(short());
    let wrong = "0".repeat(64);
    for guess in 0..30 {
        let start = Instant::now();
        let mut device = Device::hello(address, &wrong);
        device
            .stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        refused(&mut device, "a wrong secret");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "guess {guess} refused at once: {:?}",
            start.elapsed()
        );
    }
    let start = Instant::now();
    let mut device = Device::hello(address, SECRET);
    device
        .stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let hello = device.call("device", 1, "core.hello", json!({}));
    assert!(hello.is_some(), "the device gets in");
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "at once: {:?}",
        start.elapsed()
    );
}

/// Holds the requests of the device `id` as a worker takes them up, while
/// `on` says so, until the test lets them go: what a slow disk does.
struct Hold {
    on: Arc<std::sync::atomic::AtomicBool>,
    held: Arc<AtomicUsize>,
    release: Option<std::sync::mpsc::Sender<()>>,
}

impl Hold {
    fn new(id: &'static str) -> (Hold, Taking) {
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = Arc::new(std::sync::Mutex::new(released));
        let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let held = Arc::new(AtomicUsize::new(0));
        let (holding, counted) = (Arc::clone(&on), Arc::clone(&held));
        let taking = Taking(Some(Arc::new(move |device: &str| {
            if device == id && holding.load(Ordering::SeqCst) {
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = released
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .recv();
            }
        })));
        (
            Hold {
                on,
                held,
                release: Some(release),
            },
            taking,
        )
    }

    /// Waits until `n` requests are held.
    fn until_held(&self, n: usize) {
        let start = Instant::now();
        while self.held.load(Ordering::SeqCst) < n {
            assert!(start.elapsed() < PATIENCE, "{n} requests held");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Lets every request go, and holds none after.
    fn release(&mut self) {
        self.on.store(false, Ordering::SeqCst);
        self.release.take();
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.release();
    }
}

/// Waits until the files in `rel` stop changing for a while, and gives
/// them.
fn settled(workspace: &Workspace, rel: &str) -> Vec<String> {
    let start = Instant::now();
    let mut last = workspace.names(rel);
    let mut same_since = Instant::now();
    while same_since.elapsed() < Duration::from_millis(400) && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(50));
        let now = workspace.names(rel);
        if now != last {
            last = now;
            same_since = Instant::now();
        }
    }
    last
}

/// Requests the listener read before the device's record changed never
/// run once it changed: those waiting are dropped, and one a worker took
/// up finds the record gone before it runs (decision 40).
#[test]
fn requests_read_before_a_record_changes_never_run_after_it() {
    let workspace = Workspace::new();
    workspace.devices_writing(&["main:apps/w"]);
    let (mut hold, taking) = Hold::new(ID);
    let address = workspace.listen(Bounds { taking, ..short() });
    let mut device = Device::hello(address, SECRET);
    for id in 1..=40_u64 {
        device.send(
            "device",
            id,
            "file.create",
            json!({"ref": format!("main:apps/w/data/n{id}.json"), "content": "{}"}),
        );
    }
    hold.until_held(4);
    workspace.devices(true, "Renamed device");
    device.send("device", 100, "core.hello", json!({}));
    // What runs is answered before the connection ends: the held requests
    // let go, and find the record changed before they run.
    hold.release();
    assert!(device.closed(), "the connection ends");
    assert_eq!(
        settled(&workspace, "apps/w/data"),
        Vec::<String>::new(),
        "nothing it sent before the change ran after it"
    );
}

/// A device's newer connection waits for its older one to end; another
/// device connecting meanwhile does not wait for it.
#[test]
fn a_handover_holds_up_only_its_own_device() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let (mut hold, taking) = Hold::new(ID);
    hold.on.store(false, Ordering::SeqCst);
    let address = workspace.listen(Bounds { taking, ..short() });
    let mut older = Device::hello(address, SECRET);
    assert!(older.call("device", 1, "core.hello", json!({})).is_some());
    hold.on.store(true, Ordering::SeqCst);
    older.send("device", 2, "catalog.list", json!({"ref": "main:."}));
    hold.until_held(1);
    let newer = std::thread::spawn(move || {
        let mut newer = Device::hello(address, SECRET);
        newer.call("device", 3, "core.hello", json!({})).is_some()
    });
    // The newer connection is ending the older, which waits for its held
    // request: the other device is served all the same.
    std::thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    let mut other = Device::hello(address, OTHER);
    other
        .stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let served = other.call("device", 4, "core.hello", json!({}));
    let waited = start.elapsed();
    hold.release();
    assert!(served.is_some(), "the other device is served");
    assert!(
        waited < Duration::from_secs(2),
        "without waiting for another device's handover: {waited:?}"
    );
    assert!(
        newer.join().unwrap(),
        "the newer connection is served once the older ends"
    );
}

/// A device that reads nothing it is sent: once a line cannot be written
/// within the bound, its connection is cut, and nothing it sends after
/// runs.
#[test]
fn a_device_that_reads_nothing_is_cut_and_runs_nothing_more() {
    let workspace = Workspace::new();
    workspace.devices_writing(&["main:apps/w"]);
    let big = "x".repeat(1024 * 1024);
    std::fs::write(workspace.dir.join("ws/notes/big.md"), &big).unwrap();
    let address = workspace.listen(Bounds {
        write: Duration::from_millis(300),
        ..short()
    });
    let mut device = Device::hello(address, SECRET);
    for id in 1..=40_u64 {
        device.send(
            "device",
            id,
            "file.read",
            json!({"ref": "main:notes/big.md"}),
        );
    }
    // Long enough for a write to wait out its bound.
    std::thread::sleep(Duration::from_millis(1500));
    let msg = json!({"jsonrpc": "2.0", "id": 50, "method": "file.create",
        "params": {"ref": "main:apps/w/data/late.json", "content": "{}"}});
    let _ = writeln!(device.stream, "{}", json!({"as": "device", "msg": msg}));
    assert_eq!(
        settled(&workspace, "apps/w/data"),
        Vec::<String>::new(),
        "nothing it sent after the cut ran"
    );
}

/// The phone sends its first request right behind its hello, so a
/// refusal is written while that request is unread. The refusal still
/// arrives, whole, before the connection ends: the listener stops
/// writing, then reads what is left before it closes, so the close does
/// not reset the stream over the line.
#[test]
fn a_refusal_arrives_though_the_device_sent_more_behind_it() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(short());
    for _ in 0..20 {
        let mut device = Device::connect(address);
        let hello = json!({"secret": "0".repeat(64)}).to_string();
        let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "core.hello"});
        let next = json!({"as": "device", "msg": msg}).to_string();
        device
            .stream
            .write_all(format!("{hello}\n{next}\n{next}\n").as_bytes())
            .unwrap();
        // The refusal is read late, after the listener closed.
        std::thread::sleep(Duration::from_millis(200));
        refused(&mut device, "a hello with more behind it");
    }
    let mut device = Device::hello(address, SECRET);
    let big = "x".repeat(short().line_max + 10);
    device.send_line(&big);
    let _ = device.stream.write_all(&vec![b'y'; 256 * 1024]);
    std::thread::sleep(Duration::from_millis(200));
    let line = device.next().expect("a refusal of the line");
    assert_eq!(reason(&line["msg"]), "too_large", "{line}");
}

/// A request that began while the device held what it was given is
/// answered though its record changes before the reply is written, and
/// the connection then ends: here the reply waits behind long lines the
/// device has not read yet, and the record changes before it reads on
/// (decision 40).
#[test]
fn a_request_that_began_before_a_record_changed_is_answered_then_the_connection_ends() {
    let workspace = Workspace::new();
    workspace.devices_writing(&["main:apps/w"]);
    let big = "x".repeat(2 * 1024 * 1024);
    std::fs::write(workspace.dir.join("ws/notes/big.md"), &big).unwrap();
    let address = workspace.listen(Bounds {
        write: Duration::from_secs(20),
        ..short()
    });
    let mut device = Device::hello(address, SECRET);
    for id in 1..=8_u64 {
        device.send(
            "device",
            id,
            "file.read",
            json!({"ref": "main:notes/big.md"}),
        );
    }
    // Long enough for the writer to be stuck on lines the device does
    // not read.
    std::thread::sleep(Duration::from_millis(500));
    device.send(
        "device",
        9,
        "file.create",
        json!({"ref": "main:apps/w/data/late.json", "content": "{}"}),
    );
    let start = Instant::now();
    while workspace.names("apps/w/data") != ["late.json"] && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        workspace.names("apps/w/data"),
        ["late.json"],
        "the create ran"
    );
    workspace.devices(true, "Renamed device");
    let mut answered = Vec::new();
    while let Some(line) = device.next() {
        answered.push(line["msg"]["id"].as_u64().unwrap_or(0));
        if line["msg"]["id"] == 9 {
            assert!(line["msg"]["result"]["revision"].is_string(), "{line}");
        }
    }
    answered.sort_unstable();
    assert_eq!(
        answered,
        (1..=9).collect::<Vec<u64>>(),
        "each request is answered"
    );
    assert!(device.closed(), "then the connection ends");
}

/// A connection whose record changed ends though nothing moves on it: the
/// listener looks at the record while the connection is open.
#[test]
fn a_quiet_connection_ends_soon_after_its_record_changes() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let address = workspace.listen(Bounds {
        idle: Duration::from_secs(60),
        ..short()
    });
    let mut device = Device::hello(address, SECRET);
    device.call("device", 1, "core.hello", json!({})).unwrap();
    device
        .stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    workspace.devices(true, "Renamed device");
    assert!(device.closed(), "ended well before it idles out");
}

/// The steps of a device's request look at its record no more than once
/// per `STANDING_EVERY` for the connection: a search through 300 files
/// checks its context at each, and the record is looked at a handful of
/// times.
#[test]
fn the_steps_of_a_request_look_at_the_record_once_per_interval() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let many = workspace.dir.join("ws/notes/many");
    std::fs::create_dir_all(&many).unwrap();
    for n in 0..300 {
        std::fs::write(many.join(format!("note-{n:03}.md")), "nothing to find\n").unwrap();
    }
    let (looks, looked) = counting();
    let address = workspace.listen(Bounds { looked, ..short() });
    let mut device = Device::hello(address, SECRET);
    device.call("device", 1, "core.hello", json!({})).unwrap();
    let before = looks.load(Ordering::SeqCst);
    let start = Instant::now();
    let found = device.call(
        "device",
        2,
        "catalog.search",
        json!({"query": "absent", "content": true}),
    );
    let took = start.elapsed();
    assert!(found.unwrap()["result"].is_object());
    let looked = looks.load(Ordering::SeqCst) - before;
    // One as it starts, and one per turn of the connection's.
    let turns = usize::try_from(took.as_millis() / STANDING_EVERY.as_millis()).unwrap();
    assert!(looked <= 3 + turns, "looked {looked} times in {took:?}");
}

/// Each turn to look comes `STANDING_EVERY` after the last, and only one
/// caller takes it.
#[test]
fn a_turn_to_look_comes_once_per_interval() {
    let looks = Looks::new();
    let at = |ms: u64| Duration::from_millis(ms);
    let every = u64::try_from(STANDING_EVERY.as_millis()).unwrap();
    assert!(looks.due_at(at(0)), "the first caller looks");
    assert!(!looks.due_at(at(1)), "the next does not");
    assert!(!looks.due_at(at(every - 1)));
    assert!(looks.due_at(at(every)), "an interval on, one looks");
    assert!(!looks.due_at(at(every)), "and only one");
    assert!(looks.due_at(at(5 * every)), "after a pause, at once");
}

/// The keeper waits until the next turn comes, whoever took the last, so
/// a quiet connection is looked at within `STANDING_EVERY` of a change.
#[test]
fn the_keeper_waits_only_until_the_next_turn() {
    let looks = Looks::new();
    let at = |ms: u64| Duration::from_millis(ms);
    let every = u64::try_from(STANDING_EVERY.as_millis()).unwrap();
    assert_eq!(
        looks.until_due_at(at(0)),
        Duration::ZERO,
        "the first turn is now"
    );
    assert!(looks.due_at(at(0)), "another caller takes it");
    assert_eq!(
        looks.until_due_at(at(1)),
        at(every - 1),
        "the keeper waits the rest"
    );
    assert_eq!(looks.until_due_at(at(every)), Duration::ZERO);
    assert!(looks.due_at(at(every)), "and then looks");
    assert_eq!(
        looks.until_due_at(at(5 * every)),
        Duration::ZERO,
        "after a pause, at once"
    );
}

/// What a device is owed once its record changed is written within
/// `owed` of the listener's seeing the change, and what is not written by
/// then is cut: a device that reads slowly, a little at a time so that no
/// write waits out its own bound, holds its connection no longer. The
/// listener lets the connection go, and the next device takes its place;
/// what the system had already taken to send may still reach the device.
#[test]
fn a_device_that_reads_slowly_after_its_record_changed_is_cut_once_owed_runs_out() {
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let big = "x".repeat(2 * 1024 * 1024);
    std::fs::write(workspace.dir.join("ws/notes/big.md"), &big).unwrap();
    let (taken, taking) = counting();
    let (cuts, cutting) = counting();
    let owed = Duration::from_secs(1);
    let address = workspace.listen(Bounds {
        write: Duration::from_secs(30),
        idle: Duration::from_secs(60),
        connections: 1,
        owed,
        taking,
        cutting,
        ..short()
    });
    let mut device = Device::hello(address, SECRET);
    for id in 1..=8_u64 {
        device.send(
            "device",
            id,
            "file.read",
            json!({"ref": "main:notes/big.md"}),
        );
    }
    let start = Instant::now();
    while taken.load(Ordering::SeqCst) < 8 && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(taken.load(Ordering::SeqCst), 8, "each request was taken up");
    let mut stream = device.stream.try_clone().unwrap();
    let mut chunk = vec![0_u8; 8 * 1024];
    assert!(
        came(&mut stream, &mut chunk).unwrap() > 0,
        "the first reply is being written"
    );
    // Before the change, so the listener cannot see it earlier.
    let changed = Instant::now();
    workspace.devices(true, "Renamed device");
    // Slowly: 8 KiB every 50 ms, far below what is owed, until the end or
    // the test's own bound.
    let reading = std::thread::spawn(move || {
        let mut read = 0_usize;
        while changed.elapsed() < Duration::from_secs(25) {
            match came(&mut stream, &mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => read += n,
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        read
    });
    let freed = loop {
        let mut other = Device::hello(address, OTHER);
        if other
            .call("device", 1, "core.hello", json!({}))
            .is_some_and(|m| m["result"].is_object())
        {
            break Some(changed.elapsed());
        }
        if changed.elapsed() > Duration::from_secs(20) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let freed = freed.expect("the listener let the connection go");
    // The keeper's cut let it go, and not before `owed` ran out: no
    // other bound — `write`, `idle` — falls within the test's own.
    assert_eq!(cuts.load(Ordering::SeqCst), 1, "the keeper cut it");
    assert!(freed >= owed, "not before owed ran out: {freed:?}");
    let read = reading.join().unwrap();
    assert!(
        read < 8 * big.len(),
        "the rest was not written: {read} bytes read"
    );
}

/// A look that finds the record changed revokes the gate before it lets
/// the record it read go: a look made while the first is still on its
/// way out finds the gate revoked, so nothing — a notification above all
/// — is let through after the change.
#[test]
fn a_look_made_while_another_finds_the_change_says_no() {
    use super::{Gate, Looks};
    use artidir_core::rpc::Ctx;
    use std::sync::atomic::AtomicBool;
    use std::sync::{Mutex, OnceLock, mpsc};
    let workspace = Workspace::new();
    workspace.devices(true, "Test device");
    let settings = workspace.dispatcher.device_settings(&Ctx::background());
    let record = settings.record(ID).unwrap().clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let _device = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (stream, _) = listener.accept().unwrap();
    // The first look waits, once it has looked, until the second is done.
    let (inside, entered) = mpsc::channel::<()>();
    let (go, wait) = mpsc::channel::<()>();
    let (first, wait) = (AtomicBool::new(true), Mutex::new(wait));
    let looked = Taking(Some(Arc::new(move |_: &str| {
        if first.swap(false, Ordering::SeqCst) {
            inside.send(()).unwrap();
            let _ = wait.lock().unwrap().recv_timeout(PATIENCE);
        }
    })));
    let gate = Arc::new(Gate {
        record,
        settings: Mutex::new(settings),
        revoked: AtomicBool::new(false),
        fell: OnceLock::new(),
        looks: Looks::new(),
        looked,
        cut: AtomicBool::new(false),
        stream,
    });
    workspace.devices(true, "Renamed device");
    let dispatcher = Arc::clone(&workspace.dispatcher);
    let looking = Arc::clone(&gate);
    let first_look = std::thread::spawn(move || looking.holds(&dispatcher));
    entered.recv_timeout(PATIENCE).unwrap();
    let second = gate.holds(&workspace.dispatcher);
    go.send(()).unwrap();
    assert!(
        !first_look.join().unwrap(),
        "the first look finds the change"
    );
    assert!(!second, "a look made meanwhile says no");
}
