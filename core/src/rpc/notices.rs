//! Notifications to principals (`spec/api.md` §1, §4): one bounded queue
//! per principal that asked for them. What a full queue cannot take is
//! dropped; the subscription's next generation shows the consumer the gap
//! (`spec/events.md` §2).

use super::api::{Source, SourceChangedParams};
use crate::policy::Principal;
use crate::watch::{Health, Invalidation, Notice};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Mutex, PoisonError};

/// Notifications a principal may hold unread before more are dropped.
const QUEUE_MAX: usize = 1024;

/// One notification: the text of a JSON-RPC 2.0 notification object, on
/// one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    text: String,
}

impl Notification {
    pub fn text(&self) -> &str {
        &self.text
    }

    fn new(method: &str, params: Value) -> Notification {
        Notification {
            text: json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string(),
        }
    }
}

/// The queue of each principal that asked for notifications.
#[derive(Default)]
pub(crate) struct Queues {
    senders: Mutex<HashMap<Principal, SyncSender<Notification>>>,
}

impl Queues {
    fn senders(&self) -> std::sync::MutexGuard<'_, HashMap<Principal, SyncSender<Notification>>> {
        self.senders.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A fresh queue for `principal`, which replaces its earlier one.
    pub(crate) fn open(&self, principal: &Principal) -> Receiver<Notification> {
        let (sender, receiver) = sync_channel(QUEUE_MAX);
        self.senders().insert(principal.clone(), sender);
        receiver
    }

    /// Ends `principal`'s queue: its receiver sees the end.
    pub(crate) fn close(&self, principal: &Principal) {
        self.senders().remove(principal);
    }

    fn send(&self, to: &Principal, notification: &Notification) {
        let mut senders = self.senders();
        if let Some(sender) = senders.get(to)
            && let Err(TrySendError::Disconnected(_)) = sender.try_send(notification.clone())
        {
            senders.remove(to);
        }
    }

    /// Tells the shell the sources it sees now (`source.changed`).
    pub(crate) fn sources_changed(&self, sources: Vec<Source>) {
        let params = serde_json::to_value(SourceChangedParams { sources }).unwrap_or(Value::Null);
        self.send(
            &Principal::shell(),
            &Notification::new("source.changed", params),
        );
    }

    /// Sends what the watch tells: an invalidation to its subscription's
    /// owner; the health to the shell and to every principal holding a
    /// subscription.
    pub(crate) fn deliver(&self, notice: Notice) {
        match notice {
            Notice::Invalidated(invalidation) => {
                self.send(&invalidation.owner, &invalidated(&invalidation));
            }
            Notice::Health(health, owners) => {
                let notification = health_changed(&health);
                let shell = Principal::shell();
                if !owners.contains(&shell) {
                    self.send(&shell, &notification);
                }
                for owner in &owners {
                    self.send(owner, &notification);
                }
            }
        }
    }
}

fn invalidated(invalidation: &Invalidation) -> Notification {
    let refs: Vec<String> = invalidation.refs.iter().map(ToString::to_string).collect();
    Notification::new(
        "watch.invalidated",
        json!({
            "subscription": invalidation.subscription,
            "generation": invalidation.generation,
            "refs": refs,
            "reason": invalidation.reason.as_str(),
        }),
    )
}

fn health_changed(health: &Health) -> Notification {
    let mut params = json!({"state": health.state.as_str()});
    if let (Some(detail), Some(object)) = (&health.detail, params.as_object_mut()) {
        object.insert("detail".to_owned(), Value::from(detail.as_str()));
    }
    Notification::new("watch.health", params)
}
