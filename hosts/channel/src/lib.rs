//! The core helper channel's service (`spec/api.md` §1): envelopes in, a
//! pool of workers that answer them through the dispatcher, and one writer
//! that puts each reply and notification on its own line. A binding feeds
//! it lines and takes its lines: `artidir core --stdio` over the helper's
//! standard input and output, and the iOS app's in-process channel through
//! a function call and a callback.
//!
//! A channel serves one **host principal** and the guests it opens: the
//! shell, over the helper's standard input, or a device, over one
//! connection of the device listener (`artidir core --listen`). `as` names
//! the host by its
//! channel name, or an instance that `guest.open` returned on this channel
//! and `guest.close` has not closed; anything else is refused, addressed to
//! the host. The workers run the host's requests before any guest's, with
//! one always left to the host and a deadline on each guest's request
//! (`spec/capabilities.md` §6). Notifications go to their principal: the
//! host's from the start, a guest's from the `guest.open` that made it until
//! its `guest.close`. Closing the channel answers what it took, then ends
//! what its principals hold — the guests it opened, and the host's
//! subscriptions and queue — and nothing of any other channel's. Cutting
//! it answers nothing more: what waits is dropped, and what its
//! principals hold ends before the requests already running finish; those
//! go on only while the host's steps say yes, and the device listener's
//! say no once it has cut the connection.
//!
//! A bounded host — a device — is held to more: its binding may say
//! whether the host still holds what it was given, asked before each
//! request runs, at each step of a request already running, and before
//! each notification is written. A no ends what the host was given and
//! keeps what it asked: nothing waiting runs, nothing more is taken, no
//! notification is written, a request already running stops at its next
//! step, and each request that began is answered (decision 40). At
//! most `QUEUED_MAX` requests and `QUEUED_MAX_BYTES` wait to run, and past
//! them taking input waits; at most `UNSENT_MAX_BYTES` of lines wait to be
//! written, and past them the workers wait; and a line the binding fails to
//! write cuts the channel.

use artidir_core::rpc::{Ctx, Dispatcher, ErrorReason, Principal};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::{HashSet, VecDeque};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

/// Workers that run requests at once.
pub(crate) const WORKERS: usize = 4;
/// Workers that may run guests' requests at once: one is always left to
/// the host, so guests whose reads are stuck on a slow disk never hold
/// every worker and freeze the host.
pub const GUEST_WORKERS: usize = WORKERS - 1;
/// Requests of a bounded host that wait to run, at most; past it, taking
/// input waits for one to start.
pub const QUEUED_MAX: usize = 64;
/// Bytes of a bounded host's requests that wait to run, at most; one
/// request alone may be larger.
pub const QUEUED_MAX_BYTES: usize = 32 * 1024 * 1024;
/// Bytes of lines for a bounded host that wait to be written, at most; one
/// line alone may be larger. Past it the workers wait, and so the requests.
pub const UNSENT_MAX_BYTES: usize = 32 * 1024 * 1024;

/// How long a guest's request may run (`GuestRequestMaxSecs`,
/// `spec/limits.md`): its `Ctx`'s deadline, so a long scan stops at its next
/// step and frees its worker.
const GUEST_REQUEST_MAX: Duration =
    Duration::from_secs(artidir_core::limits::GUEST_REQUEST_MAX_SECS);

/// The principal a channel serves, besides the guests it opens.
#[derive(Debug, Clone)]
pub struct Host {
    principal: Principal,
    /// What `as` and `to` call it on the channel.
    name: String,
    /// Whether it is held to a device's bounds: its requests under the
    /// guests' deadline, its input and output bounded, and a failed write
    /// the end. The shell's run without them.
    bounded: bool,
    /// Asked before each request runs; none admits every request.
    admit: Option<Admit>,
    /// Asked at each step of a request already running, unless
    /// `stepping` is given, and before each notification is written; none
    /// holds always.
    holding: Option<Admit>,
    /// Asked at each step of a request already running in `holding`'s
    /// place; none asks `holding`.
    stepping: Option<Admit>,
}

/// Whether the host still holds what it was given.
#[derive(Clone)]
struct Admit(Arc<dyn Fn() -> bool + Send + Sync>);

impl std::fmt::Debug for Admit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Admit")
    }
}

impl Host {
    /// The shell, as the desktop app's helper serves it: `"shell"` on the
    /// channel, its requests without a deadline.
    pub fn shell() -> Host {
        Host {
            principal: Principal::shell(),
            name: "shell".to_owned(),
            bounded: false,
            admit: None,
            holding: None,
            stepping: None,
        }
    }

    /// A device the device listener authenticated and minted (decision 40):
    /// `"device"` on the channel, its requests under the guests' deadline,
    /// `GuestRequestMaxSecs`, as its guests' are, and held to a device's
    /// bounds.
    pub fn device(principal: Principal) -> Host {
        Host {
            principal,
            name: "device".to_owned(),
            bounded: true,
            admit: None,
            holding: None,
            stepping: None,
        }
    }

    /// The host, asked through `admit` before each request runs, its own
    /// or a guest's, whether it still holds what it was given: once
    /// `admit` says no, that request neither runs nor is answered, nothing
    /// waiting runs, nothing more is taken, and no notification is
    /// written; each request already running is answered, unless the host
    /// cuts the channel (decision 40). `admit`
    /// runs on a worker, and may run on several at once.
    #[must_use]
    pub fn admitting(mut self, admit: impl Fn() -> bool + Send + Sync + 'static) -> Host {
        self.admit = Some(Admit(Arc::new(admit)));
        self
    }

    /// The host, asked through `holds` whether it still holds what it was
    /// given at each step of a request already running, its own or a
    /// guest's — the request's `Ctx` asks it, so between any two files it
    /// works on — unless `stepping` is given, and before each
    /// notification is written. A no stops the request at that step,
    /// answered as a cancelled request is; before a notification, the
    /// notification is not written; and either way the channel ends as
    /// after `admit`'s no. `holds` runs on the workers and on the writer,
    /// and may run on several at once.
    #[must_use]
    pub fn holding(mut self, holds: impl Fn() -> bool + Send + Sync + 'static) -> Host {
        self.holding = Some(Admit(Arc::new(holds)));
        self
    }

    /// The host, asked through `steps` in `holding`'s place at each step
    /// of a request already running: for a host that answers there from
    /// what it saw last, and looks again only now and then, while each
    /// notification still asks `holding`. A no is as `holding`'s. `steps`
    /// runs on the workers, and may run on several at once.
    #[must_use]
    pub fn stepping(mut self, steps: impl Fn() -> bool + Send + Sync + 'static) -> Host {
        self.stepping = Some(Admit(Arc::new(steps)));
        self
    }

    /// Whether the host's next request may run.
    fn admits(&self) -> bool {
        self.admit.as_ref().is_none_or(|admit| (admit.0)())
    }

    /// Whether the host still holds what it was given, for a
    /// notification.
    fn stands(&self) -> bool {
        self.holding.as_ref().is_none_or(|holds| (holds.0)())
    }

    /// Whether the host still holds what it was given, for a step of a
    /// request already running.
    fn steps(&self) -> bool {
        match &self.stepping {
            Some(steps) => (steps.0)(),
            None => self.stands(),
        }
    }

    /// The principal the channel serves.
    pub fn principal(&self) -> &Principal {
        &self.principal
    }
}

/// Why the channel took no input: it is closed or closing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed;

/// A dispatcher served for one host and its guests.
pub struct Channel {
    dispatcher: Arc<Dispatcher>,
    state: Arc<Served>,
    /// The writer's input while the channel takes input; none once closing.
    input: Mutex<Option<Out>>,
    workers: Vec<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
    writer_thread: ThreadId,
    /// The first error the writer met; it writes nothing after it.
    failed: Arc<Mutex<Option<io::Error>>>,
    closed: bool,
}

/// What the reader, the workers, and the writer share.
struct Served {
    host: Host,
    jobs: Jobs,
    forwarders: Forwarders,
    /// The instances `guest.open` returned on this channel.
    instances: Mutex<HashSet<String>>,
    pool: Pool,
    /// Set once the writer delivers nothing more: the channel was cut, or
    /// the binding closed it from its own callback, where the writer
    /// cannot wait for itself.
    silenced: AtomicBool,
    /// Set once the host no longer holds what it was given: nothing more
    /// runs and no notification is written, and what began is answered.
    revoked: AtomicBool,
    /// What a bounded host's lines may hold while they wait to be written.
    unsent: Option<Budget>,
    /// The notifications handed to the writer: tests wait on it.
    #[cfg(test)]
    noticed: std::sync::atomic::AtomicUsize,
}

impl Served {
    /// Cuts the channel short: what waits to run is dropped, nothing more
    /// is taken or answered, and a worker waiting to send gives up.
    fn cut_off(&self) {
        self.jobs.cut();
        self.silenced.store(true, Ordering::Release);
        if let Some(unsent) = &self.unsent {
            unsent.give_up();
        }
    }

    /// Ends what the host was given and keeps what it asked: what waits to
    /// run is dropped, nothing more is taken, and no notification is
    /// written; replies are still written, so each request already
    /// running is answered.
    fn revoke(&self) {
        self.revoked.store(true, Ordering::Release);
        self.jobs.cut();
    }

    /// The context `principal`'s request runs under (`Pool::ctx`). Where
    /// the host is asked whether it still holds what it was given, the
    /// request's steps ask it through `still`.
    fn ctx(state: &Arc<Served>, principal: &Principal) -> Ctx {
        let ctx = state.pool.ctx(&state.host, principal);
        if state.host.holding.is_none() && state.host.stepping.is_none() {
            return ctx;
        }
        let served = Arc::clone(state);
        ctx.standing(move || served.still())
    }

    /// Whether a step of a request may go on: no once the channel was
    /// revoked; else the host is asked. A no revokes the channel.
    fn still(&self) -> bool {
        if self.revoked.load(Ordering::Acquire) {
            return false;
        }
        let stands = self.host.steps();
        if !stands {
            self.revoke();
        }
        stands
    }

    /// Whether a notification may be written now: only while the host
    /// still holds what it was given. A no revokes the channel.
    fn tells(&self) -> bool {
        if self.revoked.load(Ordering::Acquire) {
            return false;
        }
        let stands = self.host.stands();
        if !stands {
            self.revoke();
        }
        stands
    }
}

impl Channel {
    /// Serves `dispatcher` for `host`; each line the channel writes goes to
    /// `on_line`, without its line break, one at a time, from the channel's
    /// writer thread. Once `on_line` fails, the writer gives it nothing
    /// more, and [`Channel::close`] returns the error.
    pub fn start(
        dispatcher: Arc<Dispatcher>,
        host: Host,
        on_line: impl FnMut(&str) -> io::Result<()> + Send + 'static,
    ) -> io::Result<Channel> {
        Channel::start_with(dispatcher, host, on_line, Pool::new())
    }

    fn start_with(
        dispatcher: Arc<Dispatcher>,
        host: Host,
        mut on_line: impl FnMut(&str) -> io::Result<()> + Send + 'static,
        pool: Pool,
    ) -> io::Result<Channel> {
        let (send, lines) = mpsc::channel::<Line>();
        let bounded = host.bounded;
        let state = Arc::new(Served {
            host,
            jobs: Jobs::new(bounded.then_some(Bound {
                jobs: QUEUED_MAX,
                bytes: QUEUED_MAX_BYTES,
            })),
            forwarders: Forwarders::default(),
            instances: Mutex::new(HashSet::new()),
            pool,
            silenced: AtomicBool::new(false),
            revoked: AtomicBool::new(false),
            unsent: bounded.then(|| Budget::new(UNSENT_MAX_BYTES)),
            #[cfg(test)]
            noticed: std::sync::atomic::AtomicUsize::new(0),
        });
        let failed: Arc<Mutex<Option<io::Error>>> = Arc::new(Mutex::new(None));
        let writer = {
            let (served, failed) = (Arc::clone(&state), Arc::clone(&failed));
            thread::Builder::new()
                .name("artidir-channel-writer".to_owned())
                .spawn(move || {
                    // No lock is held while `on_line` runs: it may close the
                    // channel.
                    let mut broken = false;
                    for line in lines {
                        // A notification is written only while the host
                        // holds what it was given; a reply, always.
                        if !broken
                            && !served.silenced.load(Ordering::Acquire)
                            && (!line.notice || served.tells())
                            && let Err(error) = on_line(&line.text)
                        {
                            broken = true;
                            *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                            if served.host.bounded {
                                // A device that reads nothing is gone:
                                // nothing more of it runs.
                                served.cut_off();
                            }
                        }
                        if let Some(unsent) = &served.unsent {
                            unsent.give(line.text.len());
                        }
                    }
                })?
        };
        let out = Out {
            send,
            served: Arc::clone(&state),
        };
        let mut channel = Channel {
            writer_thread: writer.thread().id(),
            writer: Some(writer),
            dispatcher: Arc::clone(&dispatcher),
            state: Arc::clone(&state),
            input: Mutex::new(Some(out)),
            workers: Vec::with_capacity(WORKERS),
            failed,
            closed: false,
        };
        // From here a failure closes what started, as dropping the channel
        // does; every sender lives in the channel or in one of its threads,
        // so none outlives it and keeps the writer waiting.
        let closed = || io::Error::other("the channel closed as it started");
        let host_out = channel.sender().ok_or_else(closed)?;
        state.forwarders.start(
            &dispatcher,
            state.host.principal(),
            state.host.name.clone(),
            host_out,
        )?;
        for _ in 0..WORKERS {
            let (state, dispatcher, out) = (
                Arc::clone(&state),
                Arc::clone(&dispatcher),
                channel.sender().ok_or_else(closed)?,
            );
            let worker = thread::Builder::new()
                .name("artidir-channel-worker".to_owned())
                .spawn(move || work(&state, &dispatcher, &out))?;
            channel.workers.push(worker);
        }
        Ok(channel)
    }

    /// Another way into the writer, while the channel takes input.
    fn sender(&self) -> Option<Out> {
        self.input
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .cloned()
    }

    /// Takes one line of input, an envelope; a blank line is skipped. For
    /// a bounded host it first waits while `QUEUED_MAX` requests, or
    /// `QUEUED_MAX_BYTES`, wait to run. A channel cut, or closing, takes
    /// nothing.
    pub fn push(&self, text: &str) -> Result<(), Closed> {
        self.state.jobs.wait_for_room();
        // Held while the line is read, so closing waits for it and answers
        // it.
        let input = self.input.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(out) = input.as_ref() else {
            return Err(Closed);
        };
        if self.state.jobs.is_cut() {
            return Err(Closed);
        }
        if !text.trim().is_empty() {
            self.read(text, out);
        }
        Ok(())
    }

    /// Reads one envelope: a job for its principal, or a refusal to the
    /// host, which owns the channel.
    fn read(&self, text: &str, out: &Out) {
        let host = &self.state.host;
        let Ok(envelope) = serde_json::from_str::<Envelope<'_>>(text) else {
            let refusal = error("null", -32600, "invalid_request", "not an envelope");
            let _ = out.send(line(&host.name, &refusal));
            return;
        };
        let principal = if envelope.who == host.name {
            Some(host.principal.clone())
        } else {
            let guest = Principal::guest(&envelope.who);
            let opened_here = self
                .state
                .instances
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&envelope.who);
            (opened_here && self.dispatcher.knows(&guest)).then_some(guest)
        };
        let Some(principal) = principal else {
            // Neither the host nor an instance open on this channel: refused,
            // and the refusal goes to the host.
            if let Some(id) = serde_json::from_str::<Id<'_>>(envelope.msg.get())
                .ok()
                .and_then(|m| m.id)
            {
                let refusal = error(
                    id.get(),
                    -32012,
                    "forbidden",
                    &format!("not the {} or an open instance", host.name),
                );
                let _ = out.send(line(&host.name, &refusal));
            }
            return;
        };
        self.state.jobs.push(
            Job {
                to: envelope.who.clone(),
                principal,
                msg: envelope.msg.get().to_owned(),
            },
            host.principal(),
        );
    }

    /// Closes the channel: input ends, what it took is answered, the guests
    /// it opened close, the host's subscriptions and notifications end, and
    /// every thread ends. Returns the error the writer met, if any. Called
    /// from the channel's own callback, it delivers nothing more instead of
    /// waiting for the writer, which is the caller.
    pub fn close(mut self) -> io::Result<()> {
        self.shutdown(false)
    }

    /// Cuts the channel: input ends, and nothing more is answered. What
    /// waits to run is dropped; the guests it opened close, and the host's
    /// subscriptions, notifications, and capability end, so a request that
    /// starts after this is refused. A request already running goes on
    /// only while the host's steps say yes — the device listener's say no
    /// once it has cut the connection, so each stops at its next step —
    /// and what it did is not answered; then every thread ends. Returns
    /// the error the writer met, if any.
    pub fn cut(mut self) -> io::Result<()> {
        self.shutdown(true)
    }

    fn shutdown(&mut self, cut: bool) -> io::Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        if cut {
            self.state.cut_off();
        }
        let out = self
            .input
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        self.state.jobs.close();
        if cut {
            self.end_principals();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        // A guest a request opened as the channel ended ends too.
        self.end_principals();
        self.state.forwarders.join();
        // The last sender goes, so the writer delivers what is left and ends.
        drop(out);
        if let Some(writer) = self.writer.take() {
            if thread::current().id() == self.writer_thread {
                self.state.silenced.store(true, Ordering::Release);
            } else {
                let _ = writer.join();
            }
        }
        match self
            .failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Channel {
    /// Ends what the channel's principals hold: the guests it opened, and
    /// the host's subscriptions, notifications, and capability.
    fn end_principals(&self) {
        let instances: Vec<String> = self
            .state
            .instances
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
            .collect();
        for instance in instances {
            self.dispatcher.end(&Principal::guest(&instance));
        }
        self.dispatcher.end(self.state.host.principal());
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        let _ = self.shutdown(false);
    }
}

/// Runs jobs until the queue closes and empties.
fn work(state: &Arc<Served>, dispatcher: &Arc<Dispatcher>, out: &Out) {
    let host = state.host.principal();
    while let Some(job) = state.jobs.pop() {
        let _taken = Taken {
            jobs: &state.jobs,
            guest: job.principal != *host,
        };
        let ctx = Served::ctx(state, &job.principal);
        (state.pool.taking)(&job.principal);
        if !state.host.admits() {
            // The host no longer holds what it was given: nothing of it
            // runs, now or later, and what already runs is answered.
            state.revoke();
            continue;
        }
        let response = dispatcher.call(&ctx, &job.principal, &job.msg);
        if let Some(text) = response.text() {
            // A new instance is the channel's, and its notifications flow,
            // before the host learns its id.
            if job.principal == *host
                && let Some(instance) = opened(&job.msg, text)
            {
                state
                    .instances
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(instance.clone());
                let guest = Principal::guest(&instance);
                let _ = state
                    .forwarders
                    .start(dispatcher, &guest, instance, out.clone());
            }
            let _ = out.send(line(&job.to, text));
        }
    }
}

/// One request to run: who asked, as `as` named it, and the message.
struct Job {
    to: String,
    principal: Principal,
    msg: String,
}

/// Requests waiting: the host's first.
#[derive(Default)]
struct Queue {
    host: VecDeque<Job>,
    guests: VecDeque<Job>,
    /// The bytes of the requests waiting.
    bytes: usize,
    /// Guests' requests that workers are running.
    running_guests: usize,
    closed: bool,
    /// Cut short: nothing waits, and nothing more is taken.
    cut: bool,
}

impl Queue {
    fn waiting(&self) -> usize {
        self.host.len() + self.guests.len()
    }
}

/// How much may wait to run, for a bounded host.
#[derive(Debug, Clone, Copy)]
struct Bound {
    jobs: usize,
    bytes: usize,
}

struct Jobs {
    queue: Mutex<Queue>,
    ready: Condvar,
    /// Told when a request starts, or the queue closes.
    room: Condvar,
    bound: Option<Bound>,
}

impl Jobs {
    fn new(bound: Option<Bound>) -> Jobs {
        Jobs {
            queue: Mutex::new(Queue::default()),
            ready: Condvar::new(),
            room: Condvar::new(),
            bound,
        }
    }

    /// Waits while the bound is reached and the queue takes input; one
    /// request alone may hold more than its bytes.
    fn wait_for_room(&self) {
        let Some(bound) = self.bound else {
            return;
        };
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        while !queue.closed
            && (queue.waiting() >= bound.jobs || (queue.bytes > 0 && queue.bytes >= bound.bytes))
        {
            queue = self
                .room
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn push(&self, job: Job, host: &Principal) {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if queue.cut {
            return;
        }
        queue.bytes = queue.bytes.saturating_add(job.msg.len());
        if job.principal == *host {
            queue.host.push_back(job);
        } else {
            queue.guests.push_back(job);
        }
        self.ready.notify_one();
    }

    fn close(&self) {
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closed = true;
        self.ready.notify_all();
        self.room.notify_all();
    }

    /// Drops what waits and takes nothing more.
    fn cut(&self) {
        {
            let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue.closed = true;
            queue.cut = true;
            queue.host.clear();
            queue.guests.clear();
            queue.bytes = 0;
        }
        self.ready.notify_all();
        self.room.notify_all();
    }

    fn is_cut(&self) -> bool {
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cut
    }

    /// The next job, the host's first, and a guest's only while fewer
    /// than `GUEST_WORKERS` run; none once closed and empty.
    fn pop(&self) -> Option<Job> {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(job) = queue.host.pop_front() {
                queue.bytes = queue.bytes.saturating_sub(job.msg.len());
                self.room.notify_all();
                return Some(job);
            }
            if queue.running_guests < GUEST_WORKERS
                && let Some(job) = queue.guests.pop_front()
            {
                queue.running_guests += 1;
                queue.bytes = queue.bytes.saturating_sub(job.msg.len());
                self.room.notify_all();
                return Some(job);
            }
            if queue.closed && queue.guests.is_empty() {
                return None;
            }
            queue = self
                .ready
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Marks a guest's request that `pop` gave done.
    fn guest_done(&self) {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        queue.running_guests = queue.running_guests.saturating_sub(1);
        self.ready.notify_all();
    }
}

/// A request a worker took up: a guest's is marked done when this is
/// dropped, however the worker leaves it.
struct Taken<'j> {
    jobs: &'j Jobs,
    guest: bool,
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        if self.guest {
            self.jobs.guest_done();
        }
    }
}

/// How the workers run requests.
struct Pool {
    /// The deadline of each guest's request, from when a worker takes it up.
    guest_deadline: Duration,
    /// Called as a worker takes up a request, before it runs; tests hold
    /// guests' requests there.
    taking: Arc<dyn Fn(&Principal) + Send + Sync>,
}

impl Pool {
    fn new() -> Pool {
        Pool {
            guest_deadline: GUEST_REQUEST_MAX,
            taking: Arc::new(|_| {}),
        }
    }

    /// The context `principal`'s request runs under: a guest's, and a
    /// bounded host's, under `guest_deadline`; the shell's without one.
    fn ctx(&self, host: &Host, principal: &Principal) -> Ctx {
        if *principal == host.principal && !host.bounded {
            Ctx::background()
        } else {
            Ctx::with_deadline(Instant::now() + self.guest_deadline)
        }
    }
}

/// A line for the writer, and whether it is a notification, which is
/// written only while the host holds what it was given.
struct Line {
    text: String,
    notice: bool,
}

/// The way into the writer: for a bounded host, a line waits while
/// `UNSENT_MAX_BYTES` of lines wait to be written, and is dropped once the
/// channel was cut.
#[derive(Clone)]
struct Out {
    send: mpsc::Sender<Line>,
    served: Arc<Served>,
}

impl Out {
    /// Hands a reply to the writer; an error once nothing more is written.
    fn send(&self, line: String) -> Result<(), Closed> {
        self.hand(Line {
            text: line,
            notice: false,
        })
    }

    /// Hands a notification to the writer; an error once nothing more is
    /// written.
    fn notice(&self, line: String) -> Result<(), Closed> {
        let handed = self.hand(Line {
            text: line,
            notice: true,
        });
        #[cfg(test)]
        if handed.is_ok() {
            self.served.noticed.fetch_add(1, Ordering::SeqCst);
        }
        handed
    }

    fn hand(&self, line: Line) -> Result<(), Closed> {
        if let Some(unsent) = &self.served.unsent
            && !unsent.take(line.text.len())
        {
            return Err(Closed);
        }
        self.send.send(line).map_err(|_| Closed)
    }
}

/// Bytes that may wait to be written: taken before a line goes to the
/// writer, given back once it was written or dropped.
struct Budget {
    state: Mutex<(usize, bool)>,
    freed: Condvar,
    max: usize,
}

impl Budget {
    fn new(max: usize) -> Budget {
        Budget {
            state: Mutex::new((0, false)),
            freed: Condvar::new(),
            max,
        }
    }

    /// Takes `n` bytes, waiting while the budget is spent; a line alone
    /// may be larger. False once the writer gave up.
    fn take(&self, n: usize) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        while !state.1 && state.0 > 0 && state.0.saturating_add(n) > self.max {
            state = self
                .freed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if state.1 {
            return false;
        }
        state.0 = state.0.saturating_add(n);
        true
    }

    fn give(&self, n: usize) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.0 = state.0.saturating_sub(n);
        self.freed.notify_all();
    }

    /// Nothing more is written: every take answers false, at once.
    fn give_up(&self) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).1 = true;
        self.freed.notify_all();
    }
}

/// The threads that pass each principal's notifications to the writer.
#[derive(Default)]
struct Forwarders(Mutex<Vec<JoinHandle<()>>>);

impl Forwarders {
    /// Passes `principal`'s notifications to the writer, addressed `to`,
    /// until its queue ends.
    fn start(
        &self,
        dispatcher: &Dispatcher,
        principal: &Principal,
        to: String,
        send: Out,
    ) -> io::Result<()> {
        let received = dispatcher.notifications(principal);
        let thread = thread::Builder::new()
            .name("artidir-channel-notices".to_owned())
            .spawn(move || {
                for notification in received {
                    if send.notice(line(&to, notification.text())).is_err() {
                        return;
                    }
                }
            })?;
        let mut threads = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // A thread that ended keeps its stack for as long as its handle is
        // held, so a closed guest's is let go of here.
        threads.retain(|thread| !thread.is_finished());
        threads.push(thread);
        Ok(())
    }

    fn join(&self) {
        let threads = std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner));
        for thread in threads {
            let _ = thread.join();
        }
    }
}

#[derive(Deserialize)]
struct Method {
    #[serde(default)]
    method: Option<String>,
}

/// The instance a `guest.open` answer names, when `request` was one.
fn opened(request: &str, response: &str) -> Option<String> {
    let method: Method = serde_json::from_str(request).ok()?;
    if method.method.as_deref() != Some("guest.open") {
        return None;
    }
    let response: serde_json::Value = serde_json::from_str(response).ok()?;
    response["result"]["instance"].as_str().map(str::to_owned)
}

#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(rename = "as")]
    who: String,
    #[serde(borrow)]
    msg: &'a RawValue,
}

#[derive(Deserialize)]
struct Id<'a> {
    #[serde(borrow, default)]
    id: Option<&'a RawValue>,
}

/// A reply line: `{ "to": …, "msg": … }`.
fn line(to: &str, msg: &str) -> String {
    let to = serde_json::to_string(to).unwrap_or_else(|_| "\"shell\"".to_owned());
    format!("{{\"to\":{to},\"msg\":{msg}}}")
}

/// A line a binding writes for itself, before or instead of the channel: a
/// refusal with no id, `reason` and its code, addressed to `to`.
pub fn refusal(to: &str, reason: ErrorReason, message: &str) -> String {
    let reason_text = serde_json::to_value(reason)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "internal".to_owned());
    line(to, &error("null", reason.code(), &reason_text, message))
}

fn error(id: &str, code: i64, reason: &str, message: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":{code},\"message\":{},\"data\":{{\"reason\":\"{reason}\"}}}}}}",
        serde_json::to_string(message).unwrap_or_default()
    )
}

#[cfg(test)]
mod tests;
