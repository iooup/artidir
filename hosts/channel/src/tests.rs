use super::{Channel, GUEST_WORKERS, Host, Pool, QUEUED_MAX, UNSENT_MAX_BYTES, WORKERS};
use artidir_core::rpc::{Config, Dispatcher, Principal, SourceConfig, secret_digest};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long a test waits for a reply that must come.
const PATIENCE: Duration = Duration::from_secs(10);

/// A scratch workspace with one app, `main:apps/w`.
struct Workspace {
    dir: PathBuf,
    dispatcher: Arc<Dispatcher>,
}

impl Workspace {
    fn new() -> Workspace {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "artidir-channel-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ws/apps/w")).unwrap();
        std::fs::write(dir.join("ws/apps/w/app.html"), "<!doctype html><p>w</p>").unwrap();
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
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A channel for the shell over a workspace's dispatcher, and the lines it
/// wrote.
struct Helper {
    channel: Option<Channel>,
    replies: Receiver<Value>,
}

impl Helper {
    fn start(workspace: &Workspace, pool: Pool) -> Helper {
        let (sent, replies) = mpsc::channel();
        let channel = Channel::start_with(
            Arc::clone(&workspace.dispatcher),
            Host::shell(),
            move |line: &str| {
                let value = serde_json::from_str(line).map_err(std::io::Error::other)?;
                let _ = sent.send(value);
                Ok(())
            },
            pool,
        )
        .unwrap();
        Helper {
            channel: Some(channel),
            replies,
        }
    }

    fn send(&self, who: &str, id: u64, method: &str, params: Value) {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let line = json!({"as": who, "msg": msg}).to_string();
        self.channel.as_ref().unwrap().push(&line).unwrap();
    }

    /// The next reply addressed `to` with `id`, passing over others; none
    /// within `PATIENCE`.
    fn reply(&self, to: &str, id: u64) -> Option<Value> {
        let start = Instant::now();
        loop {
            let wait = PATIENCE.checked_sub(start.elapsed())?;
            let line = self.replies.recv_timeout(wait).ok()?;
            if line["to"] == to && line["msg"]["id"] == id {
                return Some(line["msg"].clone());
            }
        }
    }

    fn open_guest(&self) -> String {
        self.send("shell", 1, "guest.open", json!({"ref": "main:apps/w"}));
        let opened = self.reply("shell", 1).expect("guest.open is answered");
        opened["result"]["instance"].as_str().unwrap().to_owned()
    }

    /// Closes the channel, which answers what it took, and gives the
    /// replies not yet taken.
    fn close(&mut self) -> Vec<Value> {
        let closed = self.channel.take().unwrap().close();
        assert!(closed.is_ok(), "{closed:?}");
        self.replies.try_iter().collect()
    }
}

/// Guests whose requests are stuck — reads on a slow disk, here held by
/// the test — fill every worker they may have, and the host's request is
/// still answered at once; theirs follow once they move.
#[test]
fn the_host_is_answered_while_guests_hold_every_worker_they_may() {
    let workspace = Workspace::new();
    let (release, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let holding = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&holding);
    let mut helper = Helper::start(
        &workspace,
        Pool {
            taking: Arc::new(move |principal: &Principal| {
                if *principal != Principal::shell() {
                    counted.fetch_add(1, Ordering::SeqCst);
                    let _ = held.lock().unwrap_or_else(PoisonError::into_inner).recv();
                }
            }),
            ..Pool::new()
        },
    );
    let guest = helper.open_guest();
    for id in 10..18 {
        helper.send(
            &guest,
            id,
            "file.read",
            json!({"ref": "main:apps/w/app.html"}),
        );
    }
    let start = Instant::now();
    while holding.load(Ordering::SeqCst) < GUEST_WORKERS && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(holding.load(Ordering::SeqCst), GUEST_WORKERS);
    helper.send("shell", 2, "catalog.list", json!({"ref": "main:apps"}));
    let listed = helper.reply("shell", 2);
    let held_now = holding.load(Ordering::SeqCst);
    drop(release);
    let rest = helper.close();
    let listed = listed.expect("the host is answered while guests are stuck");
    assert!(listed["result"]["entries"].is_array(), "{listed}");
    assert_eq!(held_now, GUEST_WORKERS, "no guest took the host's worker");
    let answered = rest.iter().filter(|r| r["to"] == guest).count();
    assert_eq!(answered, 8, "every guest request is answered: {rest:?}");
}

/// A guest's request runs under a deadline, and the shell's does not.
#[test]
fn a_guest_s_request_stops_at_its_deadline() {
    let workspace = Workspace::new();
    let mut helper = Helper::start(
        &workspace,
        Pool {
            guest_deadline: Duration::from_millis(20),
            taking: Arc::new(|_: &Principal| std::thread::sleep(Duration::from_millis(50))),
        },
    );
    let guest = helper.open_guest();
    helper.send(
        &guest,
        3,
        "file.read",
        json!({"ref": "main:apps/w/app.html"}),
    );
    let stopped = helper.reply(&guest, 3).expect("answered");
    assert_eq!(
        stopped["error"]["data"]["reason"], "unavailable",
        "{stopped}"
    );
    assert_eq!(stopped["error"]["data"]["detail"], "deadline", "{stopped}");
    helper.send(
        "shell",
        4,
        "file.read",
        json!({"ref": "main:apps/w/app.html"}),
    );
    let read = helper.reply("shell", 4).expect("answered");
    assert!(read["result"]["revision"].is_string(), "{read}");
    helper.close();
}

/// A device's own request runs under the guests' deadline, as its
/// guests' do, and a refusal it is sent goes to `"device"`.
#[test]
fn a_device_s_request_stops_at_the_guests_deadline() {
    let workspace = Workspace::new();
    std::fs::write(
        workspace.dir.join("state/devices.json"),
        json!({"version": 1, "on": true, "devices": [{"id": "d-0000000000000001",
            "name": "Test device", "secret": secret_digest(SECRET)}]})
        .to_string(),
    )
    .unwrap();
    let ctx = artidir_core::rpc::Ctx::background();
    let settings = workspace.dispatcher.device_settings(&ctx);
    let record = settings.authenticate(SECRET).expect("its secret");
    let device = workspace.dispatcher.mint_device(&ctx, record);
    let (sent, replies) = mpsc::channel();
    let mut helper = Helper {
        channel: Some(
            Channel::start_with(
                Arc::clone(&workspace.dispatcher),
                Host::device(device),
                move |line: &str| {
                    let _ = sent.send(serde_json::from_str(line).map_err(std::io::Error::other)?);
                    Ok(())
                },
                Pool {
                    guest_deadline: Duration::from_millis(20),
                    taking: Arc::new(|_: &Principal| std::thread::sleep(Duration::from_millis(50))),
                },
            )
            .unwrap(),
        ),
        replies,
    };
    helper.send(
        "device",
        1,
        "file.read",
        json!({"ref": "main:apps/w/app.html"}),
    );
    let stopped = helper.reply("device", 1).expect("answered");
    assert_eq!(stopped["error"]["data"]["detail"], "deadline", "{stopped}");
    helper.send("shell", 2, "core.hello", json!({}));
    let refused = helper.reply("device", 2).expect("refused, to the device");
    assert_eq!(refused["error"]["data"]["reason"], "forbidden", "{refused}");
    helper.close();
    assert!(
        !workspace
            .dispatcher
            .knows(&Principal::device("d-0000000000000001")),
        "closing the channel ends the device"
    );
}

/// A test secret, never a real one.
const SECRET: &str = "5ec7e75ec7e75ec7e75ec7e75ec7e75ec7e75ec7e75ec7e75ec7e75ec7e75ec7";

/// `as` names only an instance opened on this channel: another channel's
/// guest, open on the same core, is refused, and the refusal goes to the
/// host that sent it.
#[test]
fn a_channel_speaks_only_as_the_guests_it_opened() {
    let workspace = Workspace::new();
    let mut first = Helper::start(&workspace, Pool::new());
    let mut second = Helper::start(&workspace, Pool::new());
    let guest = first.open_guest();
    second.send(
        &guest,
        5,
        "file.read",
        json!({"ref": "main:apps/w/app.html"}),
    );
    let refused = second.reply("shell", 5).expect("refused, to the host");
    assert_eq!(refused["error"]["data"]["reason"], "forbidden", "{refused}");
    first.send(
        &guest,
        6,
        "file.read",
        json!({"ref": "main:apps/w/app.html"}),
    );
    let read = first.reply(&guest, 6).expect("answered");
    assert!(read["result"]["revision"].is_string(), "{read}");
    second.close();
    first.close();
}

/// Closing a channel closes the guests it opened, and no other channel's.
#[test]
fn closing_a_channel_ends_its_own_guests_only() {
    let workspace = Workspace::new();
    let mut first = Helper::start(&workspace, Pool::new());
    let mut second = Helper::start(&workspace, Pool::new());
    let mine = first.open_guest();
    let theirs = second.open_guest();
    first.close();
    let dispatcher = &workspace.dispatcher;
    assert!(
        !dispatcher.knows(&Principal::guest(&mine)),
        "closed with it"
    );
    assert!(
        dispatcher.knows(&Principal::guest(&theirs)),
        "left as it was"
    );
    second.send(
        &theirs,
        7,
        "file.read",
        json!({"ref": "main:apps/w/app.html"}),
    );
    let read = second.reply(&theirs, 7).expect("answered");
    assert!(read["result"]["revision"].is_string(), "{read}");
    second.close();
}

/// A binding may close the channel from its own callback: the writer
/// delivers nothing more, and closing does not wait for itself.
#[test]
fn the_callback_may_close_its_channel() {
    let workspace = Workspace::new();
    let slot: Arc<Mutex<Option<Channel>>> = Arc::new(Mutex::new(None));
    let (done, finished) = mpsc::channel::<()>();
    let in_callback = Arc::clone(&slot);
    let channel = Channel::start(
        Arc::clone(&workspace.dispatcher),
        Host::shell(),
        move |_: &str| {
            let taken = in_callback
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(channel) = taken {
                let _ = channel.close();
                let _ = done.send(());
            }
            Ok(())
        },
    )
    .unwrap();
    let line = json!({"as": "shell", "msg": {"jsonrpc": "2.0", "id": 8, "method": "core.hello"}});
    {
        let mut held = slot.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(channel).push(&line.to_string()).unwrap();
    }
    assert!(
        finished.recv_timeout(PATIENCE).is_ok(),
        "closed from its callback"
    );
}

/// A device minted over `workspace`, from a `devices.json` that names it.
fn minted_device(workspace: &Workspace) -> Principal {
    std::fs::write(
        workspace.dir.join("state/devices.json"),
        json!({"version": 1, "on": true, "devices": [{"id": "d-0000000000000001",
            "name": "Test device", "secret": secret_digest(SECRET)}]})
        .to_string(),
    )
    .unwrap();
    let ctx = artidir_core::rpc::Ctx::background();
    let settings = workspace.dispatcher.device_settings(&ctx);
    let record = settings.authenticate(SECRET).expect("its secret");
    workspace.dispatcher.mint_device(&ctx, record)
}

/// Where the host gives `stepping`, the steps of its requests ask it and
/// never `holding`: a search through 300 files checks its context at each.
#[test]
fn the_steps_of_a_request_ask_stepping_in_holding_s_place() {
    let workspace = Workspace::new();
    let many = workspace.dir.join("ws/notes/many");
    std::fs::create_dir_all(&many).unwrap();
    for n in 0..300 {
        std::fs::write(many.join(format!("note-{n:03}.md")), "nothing to find\n").unwrap();
    }
    let device = minted_device(&workspace);
    let (held, stepped) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (holding, stepping) = (Arc::clone(&held), Arc::clone(&stepped));
    let (sent, replies) = mpsc::channel::<Value>();
    let channel = Channel::start(
        Arc::clone(&workspace.dispatcher),
        Host::device(device)
            .holding(move || {
                holding.fetch_add(1, Ordering::SeqCst);
                true
            })
            .stepping(move || {
                stepping.fetch_add(1, Ordering::SeqCst);
                true
            }),
        move |line: &str| {
            let _ = sent.send(serde_json::from_str(line).map_err(std::io::Error::other)?);
            Ok(())
        },
    )
    .unwrap();
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "catalog.search",
        "params": {"query": "absent", "content": true}});
    channel
        .push(&json!({"as": "device", "msg": msg}).to_string())
        .unwrap();
    let reply = replies.recv_timeout(PATIENCE).expect("answered");
    assert!(reply["msg"]["result"].is_object(), "{reply}");
    let stepped = stepped.load(Ordering::SeqCst);
    assert!(stepped >= 300, "asked at each step: {stepped}");
    assert_eq!(
        held.load(Ordering::SeqCst),
        0,
        "holding is not asked at a step"
    );
    assert!(channel.close().is_ok());
}

/// Cutting a channel answers nothing more: what waits is dropped, and the
/// host's capability ends before the requests already running finish.
#[test]
fn cutting_drops_what_waits_and_ends_the_host_before_what_runs_finishes() {
    let workspace = Workspace::new();
    let device = minted_device(&workspace);
    let (release, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let holding = Arc::new(AtomicUsize::new(0));
    let (counted, ran) = (Arc::clone(&holding), Arc::new(AtomicUsize::new(0)));
    let started = Arc::clone(&ran);
    let (sent, replies) = mpsc::channel::<Value>();
    let channel = Channel::start_with(
        Arc::clone(&workspace.dispatcher),
        Host::device(device.clone()),
        move |line: &str| {
            let _ = sent.send(serde_json::from_str(line).map_err(std::io::Error::other)?);
            Ok(())
        },
        Pool {
            taking: Arc::new(move |_: &Principal| {
                started.fetch_add(1, Ordering::SeqCst);
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = held.lock().unwrap_or_else(PoisonError::into_inner).recv();
            }),
            ..Pool::new()
        },
    )
    .unwrap();
    for id in 1..=20_u64 {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": "file.read",
            "params": {"ref": "main:apps/w/app.html"}});
        channel
            .push(&json!({"as": "device", "msg": msg}).to_string())
            .unwrap();
    }
    let start = Instant::now();
    while holding.load(Ordering::SeqCst) < WORKERS && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(holding.load(Ordering::SeqCst), WORKERS);
    let dispatcher = Arc::clone(&workspace.dispatcher);
    let cutting = std::thread::spawn(move || channel.cut());
    let start = Instant::now();
    while dispatcher.knows(&device) && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !dispatcher.knows(&device),
        "the device's capability ended while its requests still ran"
    );
    drop(release);
    assert!(cutting.join().unwrap().is_ok());
    assert_eq!(
        ran.load(Ordering::SeqCst),
        WORKERS,
        "only what ran finished"
    );
    assert_eq!(replies.try_iter().count(), 0, "nothing more is answered");
}

/// A device's channel whose lines are not written stops taking input:
/// what waits to run and to be written is bounded, and nothing is lost
/// once lines move again.
#[test]
fn a_device_s_channel_stops_taking_input_while_its_lines_wait() {
    let workspace = Workspace::new();
    let device = minted_device(&workspace);
    let line_bytes = 1024 * 1024;
    std::fs::write(
        workspace.dir.join("ws/apps/w/big.txt"),
        "x".repeat(line_bytes),
    )
    .unwrap();
    let (open, stuck) = mpsc::channel::<()>();
    let stuck = Mutex::new(stuck);
    let written = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&written);
    let channel = Channel::start(
        Arc::clone(&workspace.dispatcher),
        Host::device(device),
        move |_: &str| {
            // Stuck until the test lets lines move.
            let _ = stuck.lock().unwrap_or_else(PoisonError::into_inner).recv();
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
    )
    .unwrap();
    let sent = 150_usize;
    let pushed = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for id in 1..=sent {
                let msg = json!({"jsonrpc": "2.0", "id": id, "method": "file.read",
                    "params": {"ref": "main:apps/w/big.txt"}});
                channel
                    .push(&json!({"as": "device", "msg": msg}).to_string())
                    .unwrap();
                pushed.fetch_add(1, Ordering::SeqCst);
            }
        });
        let mut last = 0;
        let mut same_since = Instant::now();
        let start = Instant::now();
        while same_since.elapsed() < Duration::from_millis(500) && start.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_millis(20));
            let now = pushed.load(Ordering::SeqCst);
            if now != last {
                last = now;
                same_since = Instant::now();
            }
        }
        let bound = QUEUED_MAX + WORKERS + UNSENT_MAX_BYTES / line_bytes + 2;
        assert!(
            last <= bound,
            "{last} requests taken while nothing was written; at most {bound}"
        );
        drop(open);
    });
    assert_eq!(pushed.load(Ordering::SeqCst), sent);
    assert!(channel.close().is_ok());
    assert_eq!(
        written.load(Ordering::SeqCst),
        sent,
        "every request answered"
    );
}

/// A device's request already running asks, at each step, whether the
/// device still holds what it was given: once it no longer does, the
/// request stops there and is answered as a cancelled one is (decision 40).
/// Here the device loses its grant after the
/// request was admitted and before it ran a step.
#[test]
fn a_device_s_running_request_stops_once_it_no_longer_holds_its_grant() {
    let workspace = Workspace::new();
    let device = minted_device(&workspace);
    let stands = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (asked, lost) = (Arc::clone(&stands), Arc::clone(&stands));
    let (sent, replies) = mpsc::channel::<Value>();
    let mut helper = Helper {
        channel: Some(
            Channel::start_with(
                Arc::clone(&workspace.dispatcher),
                Host::device(device).holding(move || asked.load(Ordering::SeqCst)),
                move |line: &str| {
                    let _ = sent.send(serde_json::from_str(line).map_err(std::io::Error::other)?);
                    Ok(())
                },
                Pool {
                    taking: Arc::new(move |_: &Principal| lost.store(false, Ordering::SeqCst)),
                    ..Pool::new()
                },
            )
            .unwrap(),
        ),
        replies,
    };
    helper.send(
        "device",
        1,
        "file.read",
        json!({"ref": "main:apps/w/app.html"}),
    );
    let stopped = helper.reply("device", 1).expect("answered");
    assert_eq!(
        stopped["error"]["data"]["reason"], "unavailable",
        "{stopped}"
    );
    assert_eq!(stopped["error"]["data"]["detail"], "cancelled", "{stopped}");
    helper.close();
}

/// Once a device no longer holds what it was given, each request that
/// began is answered and no notification is written: here a reply waits
/// behind a line the binding is still writing, and a notification behind
/// it; the reply is written, the notification is not, and the channel
/// takes nothing more (decision 40). The shell's
/// channel, watching the same file, is the witness that the notification
/// was made before the grant went.
#[test]
fn a_device_that_lost_its_grant_is_answered_and_told_nothing() {
    let workspace = Workspace::new();
    std::fs::write(workspace.dir.join("ws/apps/w/note.md"), "a\n").unwrap();
    let device = minted_device(&workspace);
    let stands = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let asked = Arc::clone(&stands);
    let holding = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let held = Arc::clone(&holding);
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let (sent, replies) = mpsc::channel::<Value>();
    let channel = Channel::start(
        Arc::clone(&workspace.dispatcher),
        Host::device(device).holding(move || asked.load(Ordering::SeqCst)),
        move |line: &str| {
            let value: Value = serde_json::from_str(line).map_err(std::io::Error::other)?;
            if held.swap(false, Ordering::SeqCst) {
                let _ = released
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .recv();
            }
            let _ = sent.send(value);
            Ok(())
        },
    )
    .unwrap();
    // Held after the channel, so a failing assertion drops it first and
    // the writer it holds goes on, rather than the channel's drop waiting
    // for that writer for ever.
    let release = release;
    let push = |id: u64, method: &str, params: Value| {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        channel.push(&json!({"as": "device", "msg": msg}).to_string())
    };
    push(
        1,
        "watch.subscribe",
        json!({"refs": ["main:apps/w/note.md"]}),
    )
    .unwrap();
    let watched = replies.recv_timeout(PATIENCE).expect("subscribed");
    assert!(
        watched["msg"]["result"]["subscription"].is_string(),
        "{watched}"
    );
    let (heard, witnessed) = mpsc::channel::<Value>();
    let witness = Channel::start(
        Arc::clone(&workspace.dispatcher),
        Host::shell(),
        move |line: &str| {
            let value: Value = serde_json::from_str(line).map_err(std::io::Error::other)?;
            let _ = heard.send(value);
            Ok(())
        },
    )
    .unwrap();
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "watch.subscribe",
        "params": {"refs": ["main:apps/w/note.md"]}});
    witness
        .push(&json!({"as": "shell", "msg": msg}).to_string())
        .unwrap();
    let watching = witnessed
        .recv_timeout(PATIENCE)
        .expect("the witness subscribed");
    assert!(
        watching["msg"]["result"]["subscription"].is_string(),
        "{watching}"
    );
    // The next line the binding writes, the reply to 2, is held there.
    holding.store(true, Ordering::SeqCst);
    push(2, "file.read", json!({"ref": "main:apps/w/note.md"})).unwrap();
    let start = Instant::now();
    while holding.load(Ordering::SeqCst) && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !holding.load(Ordering::SeqCst),
        "the reply to 2 is being written"
    );
    push(3, "file.read", json!({"ref": "main:apps/w/note.md"})).unwrap();
    // Changed on disk, as an outside writer changes it, so both channels
    // are told: the core tells no writer of its own write.
    std::fs::write(workspace.dir.join("ws/apps/w/note.md"), "b\n").unwrap();
    // The reply to 3, and the notification of the write, wait behind 2's:
    // the witness hears the notification, and the device's is made with
    // it and passed to its writer's queue.
    let told = witnessed
        .recv_timeout(PATIENCE)
        .expect("the witness is told");
    assert_eq!(told["msg"]["method"], "watch.invalidated", "{told}");
    let start = Instant::now();
    while channel.state.noticed.load(Ordering::SeqCst) == 0 && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        channel.state.noticed.load(Ordering::SeqCst),
        1,
        "the device's notification waits for its writer"
    );
    stands.store(false, Ordering::SeqCst);
    drop(release);
    let mut lines = Vec::new();
    let start = Instant::now();
    while lines.len() < 2 && start.elapsed() < PATIENCE {
        if let Ok(line) = replies.recv_timeout(Duration::from_millis(50)) {
            lines.push(line);
        }
    }
    // The writer meets the notification, behind or between the replies,
    // asks the host, and revokes the channel.
    let start = Instant::now();
    while !channel.state.revoked.load(Ordering::SeqCst) && start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        push(4, "file.read", json!({"ref": "main:apps/w/note.md"})).is_err(),
        "nothing more is taken"
    );
    // Closing joins the writer: each line it was handed is written or
    // dropped by now.
    assert!(channel.close().is_ok());
    lines.extend(replies.try_iter());
    let ids: Vec<&Value> = lines.iter().map(|l| &l["msg"]["id"]).collect();
    assert_eq!(
        ids,
        [&json!(2), &json!(3)],
        "each request is answered: {lines:?}"
    );
    assert!(
        lines.iter().all(|l| l["msg"].get("method").is_none()),
        "no notification is written: {lines:?}"
    );
    assert!(witness.close().is_ok());
}
