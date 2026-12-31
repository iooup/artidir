//! Telling a client that the tools changed (`spec/mcp.md` §4). The host
//! watches, as its client, the manifest and entry of every visible app and,
//! when the grants come from it, `agents.json`. A thread passes each
//! invalidation of that client on as a signal; a task then asks the core
//! for the tools it would list now and compares them with those it last
//! announced. Only a difference is told — an app that became valid or
//! invalid, was shown or hidden, or renamed, or a grant that adds or takes
//! a tool: to a session that initialized, as
//! `notifications/tools/list_changed`, and on each `subscriptions/listen`
//! stream that asked for it. Nothing polls.

use rmcp::service::SubscriptionSink;
use rmcp::{Peer, RoleServer};
use std::sync::{Mutex, PoisonError};
use tokio::sync::mpsc;

/// A tool as a client sees it in a listing: its name and description.
pub(crate) type Listed = Vec<(String, String)>;

/// Who hears of a change, and what they were last told.
pub(crate) struct Changes {
    /// Sessions that initialized (earlier protocol versions).
    sessions: Mutex<Vec<Peer<RoleServer>>>,
    /// `subscriptions/listen` streams, by their request's id.
    streams: Mutex<Vec<(String, SubscriptionSink)>>,
    announced: Mutex<Listed>,
    /// The signals the invalidations raise, until the task takes them.
    signals: Mutex<Option<mpsc::Receiver<()>>>,
}

/// Raises a signal: one pending signal is enough, since the task compares
/// what it would list now.
pub(crate) fn signaller() -> (mpsc::Sender<()>, mpsc::Receiver<()>) {
    mpsc::channel(1)
}

impl Changes {
    pub(crate) fn new(announced: Listed, signals: mpsc::Receiver<()>) -> Changes {
        Changes {
            sessions: Mutex::new(Vec::new()),
            streams: Mutex::new(Vec::new()),
            announced: Mutex::new(announced),
            signals: Mutex::new(Some(signals)),
        }
    }

    /// The signals, once: for the task that answers them.
    pub(crate) fn take_signals(&self) -> Option<mpsc::Receiver<()>> {
        self.signals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    pub(crate) fn add_session(&self, peer: Peer<RoleServer>) {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(peer);
    }

    pub(crate) fn add_stream(&self, id: String, sink: SubscriptionSink) {
        self.streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((id, sink));
    }

    pub(crate) fn remove_stream(&self, id: &str) {
        self.streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(stream, _)| stream != id);
    }

    /// Records `now` as announced; true when it differs from what was.
    pub(crate) fn differs(&self, now: Listed) -> bool {
        let mut announced = self
            .announced
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *announced == now {
            return false;
        }
        *announced = now;
        true
    }

    /// Tells every session and every stream that the tools changed.
    pub(crate) async fn announce(&self) {
        let sessions = self
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for peer in sessions {
            let _ = peer.notify_tool_list_changed().await;
        }
        let streams: Vec<SubscriptionSink> = self
            .streams
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(_, sink)| sink.clone())
            .collect();
        for sink in streams {
            let _ = sink.notify_tool_list_changed().await;
        }
    }
}
