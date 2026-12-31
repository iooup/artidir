//! `agents.json` as an MCP client's grants (`spec/mcp.md` §2,
//! `spec/refs-and-storage.md` §6): the set every client shares, or the
//! named set of the agent a client was started as (`artidir mcp --as`).
//! The MCP host reads it at start and asks before each request whether it
//! changed — a stat, then a digest only when the file's size or time
//! changed — so no timer polls it. What it names grants nothing until the
//! host mints it.

use super::api::{AgentAccess, AgentAccessApp, AgentSet, AgentSetApp, WriteGrant};
use super::dispatch::{Dispatcher, Sources};
use super::handlers::AGENTS;
use super::principals::McpGrants;
use crate::ctx::Ctx;
use crate::fsroot::Root;
use crate::policy::Principal;
use crate::prefs;
use crate::refs::{Ref, Rel};
use crate::store::{self, Revision};
use crate::watch::Target;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

/// What `agents.json` grants, and what it was read from.
pub struct AgentSettings {
    pub grants: McpGrants,
    /// `modelWrites`: models may save and delete app data themselves.
    pub model_writes: bool,
    seen: Mutex<Seen>,
}

/// The file as last read: its size and time (none while absent), its
/// revision, and the source table its Refs were checked against.
struct Seen {
    stamp: Option<(u64, Option<SystemTime>)>,
    revision: Option<Revision>,
    sources: Sources,
}

/// Whether `text` may name an agent's set (`spec/mcp.md` §2): the
/// grammar of an outbox file's id, `^[a-z0-9][a-z0-9-]{0,63}$`. A name is
/// a folder's name in machine state, so nothing else ever names one.
pub(crate) fn is_agent_name(text: &str) -> bool {
    crate::proposals::is_agent_name(text)
}

/// What a named set's `edit` or `code` gives (`spec/mcp.md` §2): `true`
/// a write, `"propose"` a proposal; anything else nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Given {
    Write,
    Propose,
}

impl Given {
    fn of(value: Option<&WriteGrant>) -> Option<Given> {
        match value? {
            serde_json::Value::Bool(true) => Some(Given::Write),
            serde_json::Value::String(word) if word == "propose" => Some(Given::Propose),
            _ => None,
        }
    }
}

/// One set of grants as `agents.json` holds it: the shared set's members,
/// or a named set's, read alike. Only a named set's `edit` and `code` may
/// propose; the shared set's are booleans.
struct Members {
    read_all: bool,
    create_apps: bool,
    model_writes: bool,
    folders: Vec<(String, bool)>,
    /// Each app's Ref, `visible`, and what its `edit` and `code` give.
    apps: Vec<(String, bool, Option<Given>, Option<Given>)>,
}

impl Members {
    fn shared(access: &AgentAccess) -> Members {
        let give = |on: Option<bool>| (on == Some(true)).then_some(Given::Write);
        Members {
            read_all: access.read_all == Some(true),
            create_apps: access.create_apps == Some(true),
            model_writes: access.model_writes == Some(true),
            folders: access
                .folders
                .iter()
                .flatten()
                .map(|f| (f.r#ref.clone(), f.create == Some(true)))
                .collect(),
            apps: access
                .apps
                .iter()
                .flatten()
                .map(|a| {
                    (
                        a.r#ref.clone(),
                        a.visible == Some(true),
                        give(a.edit),
                        give(a.code),
                    )
                })
                .collect(),
        }
    }

    fn named(set: &AgentSet) -> Members {
        Members {
            read_all: set.read_all == Some(true),
            create_apps: set.create_apps == Some(true),
            model_writes: set.model_writes == Some(true),
            folders: set
                .folders
                .iter()
                .flatten()
                .map(|f| (f.r#ref.clone(), f.create == Some(true)))
                .collect(),
            apps: set
                .apps
                .iter()
                .flatten()
                .map(|a| {
                    (
                        a.r#ref.clone(),
                        a.visible == Some(true),
                        Given::of(a.edit.as_ref()),
                        Given::of(a.code.as_ref()),
                    )
                })
                .collect(),
        }
    }

    fn none() -> Members {
        Members {
            read_all: false,
            create_apps: false,
            model_writes: false,
            folders: Vec::new(),
            apps: Vec::new(),
        }
    }
}

impl Dispatcher {
    /// `agents.json` as grants: the set every client shares, or, for
    /// `agent`, the set the file names for it alone (`spec/mcp.md` §2).
    /// Nothing without machine state, while the file is absent, or when it
    /// does not parse; nothing for a name the file does not hold, or that
    /// is not a name. An entry whose Ref breaks the grammar or names no
    /// source grants nothing. The grants of a name carry it, so what they
    /// mint is that agent's, whatever its client declares.
    pub fn agent_settings(&self, ctx: &Ctx, agent: Option<&str>) -> AgentSettings {
        self.refresh(ctx);
        let sources = self.snapshot();
        let (stamp, revision, access) = match &self.state {
            Some(state) => {
                let stamp = stamp_of(ctx, state);
                let (revision, access) = read(ctx, state);
                (stamp, revision, access)
            }
            None => (None, None, AgentAccess::default()),
        };
        let known = |text: &str| {
            Ref::parse_known(text, |id| sources.iter().any(|s| &s.id == id))
                .ok()
                .map(|r| r.to_string())
        };
        let members = match agent {
            None => Members::shared(&access),
            Some(name) => access
                .named
                .as_ref()
                .filter(|_| is_agent_name(name))
                .and_then(|named| named.get(name))
                .map_or_else(Members::none, Members::named),
        };
        let mut grants = McpGrants {
            read_all: members.read_all,
            create_apps: members.create_apps,
            // As asked, so that minting refuses a name outside the grammar.
            agent: agent.map(str::to_owned),
            ..McpGrants::default()
        };
        for (folder, create) in &members.folders {
            let Some(shown) = known(folder) else {
                continue;
            };
            if *create {
                grants.create.push(shown.clone());
            }
            grants.read.push(shown);
        }
        for (app, visible, edit, code) in &members.apps {
            let Some(shown) = known(app) else {
                continue;
            };
            if *visible {
                grants.apps.push(shown.clone());
            }
            for (given, write, propose) in [
                (edit, &mut grants.edit, &mut grants.propose_edit),
                (code, &mut grants.code, &mut grants.propose_code),
            ] {
                match given {
                    Some(Given::Write) => write.push(shown.clone()),
                    Some(Given::Propose) => propose.push(shown.clone()),
                    None => {}
                }
            }
        }
        AgentSettings {
            grants,
            model_writes: members.model_writes,
            seen: Mutex::new(Seen {
                stamp,
                revision,
                sources,
            }),
        }
    }

    /// Whether `agents.json` holds a set by the name `agent`, read now:
    /// none without machine state, while the file is absent, or when it
    /// does not parse.
    pub(crate) fn holds_agent(&self, ctx: &Ctx, agent: &str) -> bool {
        let Some(state) = &self.state else {
            return false;
        };
        let (_, access) = read(ctx, state);
        is_agent_name(agent)
            && access
                .named
                .as_ref()
                .is_some_and(|named| named.contains_key(agent))
    }

    /// Whether `agents.json` changed since `since` was read — or the
    /// sources did, since a mount can make one of its Refs known. A stat
    /// decides, and a digest only when the file's size or time changed.
    pub fn agent_settings_changed(&self, ctx: &Ctx, since: &AgentSettings) -> bool {
        self.refresh(ctx);
        let mut seen = since.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if !Arc::ptr_eq(&seen.sources, &self.snapshot()) {
            return true;
        }
        let Some(state) = &self.state else {
            return false;
        };
        let stamp = stamp_of(ctx, state);
        if stamp == seen.stamp {
            return false;
        }
        if read(ctx, state).0 != seen.revision {
            return true;
        }
        seen.stamp = stamp;
        false
    }

    /// Subscribes `principal` to `agents.json`, so an invalidation in its
    /// queue says the settings may have changed (`spec/mcp.md` §2); none
    /// without machine state. Nothing polls.
    pub fn watch_agent_settings(&self, ctx: &Ctx, principal: &Principal) -> Option<String> {
        let state = self.state.as_ref()?;
        let rel = Rel::parse(AGENTS).ok()?;
        let target = Target::Files(vec![Ref::new(state.source().clone(), rel)]);
        self.watch
            .subscribe(ctx, principal, state, &target, &|_| true)
            .ok()
            .map(|(subscription, _)| subscription)
    }

    /// Records `app`, which an agent created, in `agents.json` as visible,
    /// editable, and changeable (`spec/mcp.md` §2), as a guarded replace:
    /// in the set every client shares, or, for `agent`, in that agent's
    /// set alone, so an app a named agent made widens no other client's
    /// grants. False without machine state, when the file does not parse,
    /// which is left as it is, and when it no longer holds the agent's set.
    /// The app is made, so the request's context no longer stops its
    /// record: an app that a cancelled request made would be its maker's
    /// only until the grants are read from the file again.
    pub fn record_agent_app(&self, ctx: &Ctx, app: &str, agent: Option<&str>) -> bool {
        let Some(state) = &self.state else {
            return false;
        };
        let ctx = &ctx.finishing();
        let sources = self.snapshot();
        if let Some(name) = agent {
            let holds = |access: &AgentAccess| {
                access
                    .named
                    .as_ref()
                    .is_some_and(|named| named.contains_key(name))
            };
            let loaded = prefs::load::<AgentAccess>(ctx, state, AGENTS);
            if !matches!(loaded, Ok(Some((ref access, _))) if holds(access)) {
                return false;
            }
            let mut held = false;
            let updated = prefs::update(ctx, state, AGENTS, |access: &mut AgentAccess| {
                let Some(set) = access.named.as_mut().and_then(|named| named.get_mut(name)) else {
                    held = false;
                    return;
                };
                held = true;
                let apps = set.apps.get_or_insert_with(Vec::new);
                // Never more than the set gives where the app lands: where
                // an entry at or above it proposes, so does the new app, by
                // the test minting applies (`Place::holds`).
                let made = Ref::parse(app).ok();
                let proposes = |member: fn(&AgentSetApp) -> Option<&WriteGrant>| {
                    apps.iter().any(|entry| {
                        Given::of(member(entry)) == Some(Given::Propose)
                            && self
                                .place(ctx, &sources, &entry.r#ref)
                                .is_ok_and(|at| made.as_ref().is_some_and(|made| at.holds(made)))
                    })
                };
                let give = |propose: bool| {
                    Some(if propose {
                        serde_json::Value::String("propose".to_owned())
                    } else {
                        serde_json::Value::Bool(true)
                    })
                };
                let edit = give(proposes(|a| a.edit.as_ref()));
                let code = give(proposes(|a| a.code.as_ref()));
                match apps.iter_mut().find(|a| a.r#ref == app) {
                    Some(entry) => {
                        entry.visible = Some(true);
                        entry.edit = edit;
                        entry.code = code;
                    }
                    None => apps.push(AgentSetApp {
                        code,
                        edit,
                        r#ref: app.to_owned(),
                        visible: Some(true),
                    }),
                }
            });
            return updated.is_ok() && held;
        }
        prefs::update(ctx, state, AGENTS, |access: &mut AgentAccess| {
            let apps = access.apps.get_or_insert_with(Vec::new);
            match apps.iter_mut().find(|a| a.r#ref == app) {
                Some(entry) => {
                    entry.visible = Some(true);
                    entry.edit = Some(true);
                    entry.code = Some(true);
                }
                None => apps.push(AgentAccessApp {
                    code: Some(true),
                    edit: Some(true),
                    r#ref: app.to_owned(),
                    visible: Some(true),
                }),
            }
        })
        .is_ok()
    }
}

fn stamp_of(ctx: &Ctx, state: &Root) -> Option<(u64, Option<SystemTime>)> {
    let rel = Rel::parse(AGENTS).ok()?;
    state.stat(ctx, &rel).ok().map(|m| (m.size, m.modified))
}

/// The file's revision and settings: none and nothing while it is absent
/// or too large; nothing when it does not parse.
fn read(ctx: &Ctx, state: &Root) -> (Option<Revision>, AgentAccess) {
    let Ok(rel) = Rel::parse(AGENTS) else {
        return (None, AgentAccess::default());
    };
    match store::read(ctx, state, &rel, prefs::SETTINGS, &|_| true) {
        Ok(read) => (
            Some(read.revision),
            serde_json::from_slice(&read.bytes).unwrap_or_default(),
        ),
        Err(_) => (None, AgentAccess::default()),
    }
}

#[cfg(test)]
mod tests;
