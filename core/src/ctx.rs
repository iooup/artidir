//! `Ctx`: the deadline and cancellation that every function doing I/O takes
//! first and honors (`ARCHITECTURE.md` §4, `spec/api.md` §1), the question
//! a device's request asks at each of its steps — whether the device still
//! holds what it was given — and the name and the run the request's writer
//! declared, and the agent whose proposal it accepts, which only history
//! keeps.

use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use artidir_fs::Check;
/// Why work stopped before it finished: `artidir-fs`'s, which every call
/// that touches a root asks through [`Check`].
pub(crate) use artidir_fs::Stop;

/// A request's deadline and cancellation, whether its device still holds
/// what it was given, and the name and the run its writer declared. Clones
/// share the cancellation.
#[derive(Debug, Clone, Default)]
pub struct Ctx {
    deadline: Option<Instant>,
    cancelled: Arc<AtomicBool>,
    /// Asked at each check, for a device's request and its guests':
    /// whether the device still holds what it was given. None for every
    /// other principal.
    standing: Option<Standing>,
    declared: Option<Arc<str>>,
    run: Option<Arc<str>>,
    /// The agent whose proposal a write accepts, from the proposal's own
    /// record (`proposals.accept`).
    proposed: Option<Arc<str>>,
    /// The checks a test's context still passes before it cancels itself.
    #[cfg(test)]
    passes: Option<Arc<AtomicU64>>,
}

impl Ctx {
    /// No deadline; stops only when cancelled.
    pub fn background() -> Ctx {
        Ctx::default()
    }

    /// Stops at `deadline` or when cancelled.
    pub fn with_deadline(deadline: Instant) -> Ctx {
        Ctx {
            deadline: Some(deadline),
            ..Ctx::default()
        }
    }

    /// The same context, for a request that goes on only while `stands`
    /// says its device still holds what it was given: asked at each check,
    /// so between any two files a request works on, and before each change
    /// (decision 40). Its first no cancels the
    /// context, so the request stops where it is, as a cancelled one does:
    /// what it changed stays changed and recorded, and nothing more is
    /// changed. The context that finishes a change does not ask it.
    pub fn standing(self, stands: impl Fn() -> bool + Send + Sync + 'static) -> Ctx {
        Ctx {
            standing: Some(Standing(Arc::new(stands))),
            ..self
        }
    }

    /// The same context, for a writer that declares `name`: an MCP client's
    /// `clientInfo.name`, or `artidir put --by`. History keeps it with the
    /// writes of a `cli` or `mcp` principal, as declared; it grants nothing
    /// (`spec/refs-and-storage.md` §8).
    pub fn declaring(self, name: &str) -> Ctx {
        Ctx {
            declared: Some(Arc::from(name)),
            ..self
        }
    }

    /// The name the writer declared, as given.
    pub(crate) fn declared(&self) -> Option<&str> {
        self.declared.as_deref()
    }

    /// The same context, for a write that names the run `id` it belongs
    /// to: `artidir put --run` or `ARTIDIR_RUN`, or the run the MCP host
    /// minted for a session. History keeps it with the writes of a `cli` or
    /// `mcp` principal, as declared, when it is a run's id; it grants
    /// nothing (`spec/refs-and-storage.md` §8).
    pub fn running(self, id: &str) -> Ctx {
        Ctx {
            run: Some(Arc::from(id)),
            ..self
        }
    }

    /// The run the writer named, as given.
    pub(crate) fn run(&self) -> Option<&str> {
        self.run.as_deref()
    }

    /// The same context, for a write that accepts `agent`'s proposal, made
    /// in `run`, or in none: both from the proposal's record, never from
    /// what the caller sends. History keeps them with the write, whoever
    /// accepts (`spec/refs-and-storage.md` §10).
    pub(crate) fn accepting(&self, agent: &str, run: Option<&str>) -> Ctx {
        Ctx {
            proposed: Some(Arc::from(agent)),
            run: run.map(Arc::from),
            ..self.clone()
        }
    }

    /// The agent whose proposal the write accepts, if it accepts one.
    pub(crate) fn proposed(&self) -> Option<&str> {
        self.proposed.as_deref()
    }

    /// The context that finishes what this one's request has changed: it
    /// keeps the declared name and run, and neither the request's deadline
    /// nor its cancellation reaches it. A request is stopped before its
    /// change, where it has changed nothing, and never between the change
    /// and its answer (`spec/refs-and-storage.md` §5).
    pub(crate) fn finishing(&self) -> Ctx {
        Ctx {
            declared: self.declared.clone(),
            run: self.run.clone(),
            proposed: self.proposed.clone(),
            ..Ctx::default()
        }
    }

    /// The same context without the question of `standing`: for work done
    /// under a lock every request of the process waits on, where a check
    /// must not read the disk (a device's question may). It keeps the
    /// deadline and the cancellation; the request asks again once the lock
    /// is let go.
    pub(crate) fn unstanding(&self) -> Ctx {
        Ctx {
            standing: None,
            ..self.clone()
        }
    }

    /// Cancels this context and every clone of it.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// A context that passes `checks` checks and is cancelled from the next
    /// on, clones counted with it: for a test that stops a request at each
    /// of its steps in turn.
    #[cfg(test)]
    pub(crate) fn stopping_after(checks: u64) -> Ctx {
        Ctx {
            passes: Some(Arc::new(AtomicU64::new(checks))),
            ..Ctx::default()
        }
    }

    /// Whether work may go on. Call before each step that does I/O.
    pub(crate) fn check(&self) -> Result<(), Stop> {
        #[cfg(test)]
        if let Some(passes) = &self.passes {
            let left =
                passes.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
            if left.is_err() {
                self.cancel();
            }
        }
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(Stop::Cancelled);
        }
        if let Some(deadline) = self.deadline
            && Instant::now() >= deadline
        {
            return Err(Stop::DeadlineExceeded);
        }
        if let Some(standing) = &self.standing
            && !(standing.0)()
        {
            self.cancel();
            return Err(Stop::Cancelled);
        }
        Ok(())
    }
}

/// Whether a device still holds what it was given, as its binding answers.
#[derive(Clone)]
struct Standing(Arc<dyn Fn() -> bool + Send + Sync>);

impl std::fmt::Debug for Standing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Standing")
    }
}

impl Check for Ctx {
    fn check(&self) -> Result<(), Stop> {
        Ctx::check(self)
    }
}

#[cfg(test)]
mod tests {
    use super::{Ctx, Stop};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    #[test]
    fn a_background_context_goes_on_until_cancelled() {
        let ctx = Ctx::background();
        assert_eq!(ctx.check(), Ok(()));
        let clone = ctx.clone();
        clone.cancel();
        assert_eq!(
            ctx.check(),
            Err(Stop::Cancelled),
            "clones share cancellation"
        );
    }

    #[test]
    fn a_deadline_stops_work_once_reached() {
        assert_eq!(
            Ctx::with_deadline(Instant::now()).check(),
            Err(Stop::DeadlineExceeded)
        );
        let later = Instant::now() + Duration::from_secs(3600);
        assert_eq!(Ctx::with_deadline(later).check(), Ok(()));
    }

    #[test]
    fn a_context_that_stops_after_its_checks_stays_stopped() {
        let ctx = Ctx::stopping_after(2);
        let clone = ctx.clone();
        assert_eq!(ctx.check(), Ok(()));
        assert_eq!(clone.check(), Ok(()), "clones are counted together");
        assert_eq!(ctx.check(), Err(Stop::Cancelled));
        assert_eq!(clone.check(), Err(Stop::Cancelled));
        assert_eq!(Ctx::stopping_after(0).check(), Err(Stop::Cancelled));
    }

    #[test]
    fn a_context_whose_device_no_longer_stands_is_cancelled_and_stays_so() {
        let asked = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&asked);
        let ctx = Ctx::background().standing(move || counted.fetch_add(1, Ordering::SeqCst) < 2);
        let clone = ctx.clone();
        assert_eq!(ctx.check(), Ok(()));
        assert_eq!(clone.check(), Ok(()), "clones ask the same question");
        assert_eq!(ctx.check(), Err(Stop::Cancelled), "the first no stops it");
        assert_eq!(clone.check(), Err(Stop::Cancelled));
        assert_eq!(asked.load(Ordering::SeqCst), 3, "asked no more once no");
        assert_eq!(
            ctx.finishing().check(),
            Ok(()),
            "a change in hand is finished"
        );
        assert_eq!(Ctx::background().check(), Ok(()), "others are never asked");
    }

    #[test]
    fn the_context_that_finishes_a_change_keeps_the_name_and_no_stop() {
        let request = Ctx::with_deadline(Instant::now())
            .declaring("writer")
            .running("nightly-1");
        request.cancel();
        let finishing = request.finishing();
        assert_eq!(finishing.check(), Ok(()));
        assert_eq!(finishing.declared(), Some("writer"));
        assert_eq!(finishing.run(), Some("nightly-1"));
        let counted = Ctx::stopping_after(0);
        assert_eq!(counted.finishing().check(), Ok(()));
        assert_eq!(counted.check(), Err(Stop::Cancelled));
    }
}
