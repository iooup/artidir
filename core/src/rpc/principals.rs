//! Minting the principals that hosts authenticate other than the shell and
//! guests (`spec/capabilities.md` §3): the CLI's capability from what its
//! command line names, and an MCP client's from its grants
//! (`spec/mcp.md` §2). The CLI, the MCP host, and the conformance runner
//! share these, so a flag means the same everywhere. Nothing is readable
//! by default, every grant includes `read` and `list` of what it covers,
//! and manifests never widen it.

use super::dispatch::{Dispatcher, Source};
use crate::catalog::{self, Folder};
use crate::ctx::Ctx;
use crate::fsroot::{Bounds, FsError, Root, Unlisted};
use crate::guest::data_grant;
use crate::manifest::{DATA, FILE as MANIFEST, State};
use crate::policy::{
    self, Agent, Capability, Grant, Level, Makes, Op, OpSet, Place, Principal, PrincipalKind,
    folded_within,
};
use crate::proposals::Made;
use crate::refs::{Ref, Rel, SourceId};
use crate::scope::{AGENT_INSTRUCTIONS, Pattern, protected};
use std::fmt;

/// What the command line names: `read` and `list` of each named Ref; for
/// `put`, `create` or `write` of that one file, and for `delete`, `delete`
/// of that one file, each only inside the `data/` of the app that holds
/// it, under that app's rules; with `propose`, the name of an agent whose
/// set `agents.json` holds, `propose` of each in their place (`put
/// --propose --as`).
#[derive(Debug, Clone, Default)]
pub struct CliGrants {
    pub named: Vec<String>,
    pub put: Option<String>,
    pub delete: Option<String>,
    pub propose: Option<String>,
}

/// An MCP client's grants (`spec/mcp.md` §2), from `agents.json` or flags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpGrants {
    /// `readAll`, `--read-all`: read and list every source.
    pub read_all: bool,
    /// `folders[]`, `--read`: read and list at and below each Ref.
    pub read: Vec<String>,
    /// `apps[].visible`, `--app`: each app, exposed in chats.
    pub apps: Vec<String>,
    /// `apps[].edit`, `--allow-write`: the `data/` of each app at or under
    /// each Ref.
    pub edit: Vec<String>,
    /// `--allow-write` alone: the `data/` of every app in every source.
    pub edit_everywhere: bool,
    /// `apps[].code`, `--allow-code`: the files outside `data/` of each app
    /// at or under each Ref.
    pub code: Vec<String>,
    /// `folders[].create`, `--allow-create`: new files directly inside.
    pub create: Vec<String>,
    /// `createApps`, `--allow-create-apps`: new app folders in `main:apps`.
    pub create_apps: bool,
    /// A named set's `apps[].edit` given as `"propose"`: a write in the
    /// `data/` of each app at or under each Ref when the set is minted is
    /// kept as a proposal (`spec/mcp.md` §2). Minted only with `agent`.
    pub propose_edit: Vec<String>,
    /// A named set's `apps[].code` given as `"propose"`: a write of a file
    /// outside `data/` of each app at or under each Ref when the set is
    /// minted is kept as a proposal. Minted only with `agent`.
    pub propose_code: Vec<String>,
    /// `artidir mcp --as <name>`: the agent whose named set these are, from
    /// the command line alone and never from what a client sends. What it
    /// writes is recorded by this name (`spec/mcp.md` §2).
    pub agent: Option<String>,
}

/// Why grants could not be minted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MintError {
    /// A Ref that breaks the grammar or names no source.
    InvalidRef(String),
    /// An agent's name (`--as`) outside `^[a-z0-9][a-z0-9-]{0,63}$`.
    InvalidName(String),
    /// An agent's name (`put --propose --as`) that the Agents settings
    /// hold no set for.
    UnknownAgent(String),
    /// The request stopped while a place its set proposes at was read:
    /// where the place resolves is not known, so nothing is minted.
    Stopped,
}

impl fmt::Display for MintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MintError::InvalidRef(text) => write!(f, "not a Ref of a known source: {text}"),
            MintError::InvalidName(text) => write!(
                f,
                "not an agent's name, which is lowercase letters, digits, and '-': {text:?}"
            ),
            MintError::UnknownAgent(text) => {
                write!(f, "the Agents settings hold no agent named {text}")
            }
            MintError::Stopped => write!(f, "the request stopped before its grants were minted"),
        }
    }
}

impl std::error::Error for MintError {}

/// An app found for a grant: its folder, resolved, its entry, and whether
/// its manifest lets it be written.
struct App {
    folder: Ref,
    entry: Rel,
    trusted: bool,
}

impl App {
    fn of(folder: &Folder) -> Option<App> {
        Some(App {
            folder: folder.resolved().clone(),
            entry: folder.entry.clone()?,
            trusted: folder.manifest().state != State::Ignored,
        })
    }

    fn data(&self) -> Option<Ref> {
        self.folder.join(DATA).ok()
    }
}

fn read_list(target: &Ref) -> Grant {
    Grant::new(
        target.source().clone(),
        target.rel().clone(),
        OpSet::of(&[Op::Read, Op::List]),
    )
}

/// Read and list the app folder, and watch its manifest and entry: an app
/// shown to agents.
fn visible(app: &App) -> Vec<Grant> {
    let mut grants = vec![read_list(&app.folder)];
    let files: Vec<Rel> = [Rel::parse(MANIFEST).ok(), Some(app.entry.clone())]
        .into_iter()
        .flatten()
        .filter_map(|rel| app.folder.join_rel(&rel).ok().map(|r| r.rel().clone()))
        .collect();
    grants.push(
        Grant::new(
            app.folder.source().clone(),
            app.folder.rel().clone(),
            OpSet::of(&[Op::Watch]),
        )
        .files(files),
    );
    grants
}

/// Write, create, and delete in the app's `data/`, while its manifest is
/// valid or absent, and read the whole app folder.
fn editable(app: &App) -> Vec<Grant> {
    let mut grants = vec![read_list(&app.folder)];
    if app.trusted
        && let Some(data) = app.data()
    {
        grants.push(data_grant(&data, &app.entry));
    }
    grants
}

/// Whether `folder`, a resolved Ref, is at or under one of `places`, as
/// [`Place::holds`] answers: the one test of "where the set proposes".
fn proposed_at(places: &[Place], folder: &Ref) -> bool {
    places.iter().any(|place| place.holds(folder))
}

/// Whether `grant` writes, creates, or deletes, and is no grant to
/// propose.
fn changes(grant: &Grant) -> bool {
    grant.ops.and(OpSet::CHANGES) != OpSet::NONE && grant.proposes == OpSet::NONE
}

/// `grant` with no op that changes a file; none when it holds no other.
fn without_changes(grant: Grant) -> Option<Grant> {
    let ops = grant.ops.without(OpSet::CHANGES);
    (ops != OpSet::NONE).then_some(Grant { ops, ..grant })
}

fn root_of(grant: &Grant) -> Ref {
    Ref::new(grant.source.clone(), grant.root.clone())
}

/// `grants`, each that changes files and is rooted at or under one of
/// `places` keeping only its other ops: where the set proposes a kind of
/// write, an entry that gives that kind gives none of it there
/// (`spec/mcp.md` §2).
fn held_back(grants: Vec<Grant>, places: &[Place]) -> Vec<Grant> {
    grants
        .into_iter()
        .filter_map(|grant| {
            if changes(&grant) && proposed_at(places, &root_of(&grant)) {
                without_changes(grant)
            } else {
                Some(grant)
            }
        })
        .collect()
}

/// No grant reaches into a place the set proposes (`spec/mcp.md` §2).
/// Each grant of `grants` that changes files, and is no grant to propose,
/// leaves out, with all below it and in every spelling, each of `places`
/// strictly below its root, as written and as it resolves, whether or not
/// a folder there is an app now; and the root of each grant to propose
/// writes at or below its root. One whose root lies within what such a
/// grant covers, or that cannot leave a place out, changes nothing. A
/// place at its root is held back by kind (`held_back`): the kind its
/// entry does not name is given there by the wider entry. The grants to
/// propose are those of each app at or under a place when the set is
/// minted: an app the set's own `code` makes inside a place afterwards is
/// fenced from the next minting, and an app `createApps` makes, which
/// joins at once (`join_created`), from then.
fn fence(grants: Vec<Grant>, places: &[Place]) -> Vec<Grant> {
    let proposing: Vec<Grant> = grants
        .iter()
        .filter(|grant| grant.proposes.contains(Op::Write))
        .cloned()
        .collect();
    let spellings: Vec<&Ref> = places.iter().flat_map(Place::spellings).collect();
    grants
        .into_iter()
        .filter_map(|grant| fenced(grant, &spellings, &proposing))
        .collect()
}

fn fenced(mut grant: Grant, places: &[&Ref], proposing: &[Grant]) -> Option<Grant> {
    // `createApps`, the one grant that makes only folders, is not fenced:
    // it makes a new app's folder, never over one, and the app joins as
    // the set holds the place it lands in.
    if !changes(&grant) || grant.makes == Makes::Folders {
        return Some(grant);
    }
    let root = root_of(&grant);
    if proposing.iter().any(|p| reaches(p, &root)) {
        return without_changes(grant);
    }
    let depth = grant.root.segments().count();
    let below_root = |at: &Ref| folded_within(at, &root) && at.rel().segments().count() > depth;
    let fences: Vec<Ref> = places
        .iter()
        .map(|at| (*at).clone())
        .chain(proposing.iter().map(root_of))
        .filter(below_root)
        .collect();
    for at in fences {
        let below: Vec<&str> = at.rel().segments().skip(depth).collect();
        let Ok(pattern) = Pattern::literal_and_below(&below.join("/")) else {
            return without_changes(grant);
        };
        if !grant.exclude.iter().any(|p| p.as_str() == pattern.as_str()) {
            grant.exclude.push(pattern);
        }
    }
    Some(grant)
}

/// Whether the grant to propose `p` covers the folder `root` and what is
/// below it, in any spelling: `root` is its root or below it, and none of
/// its excludes leaves `root` out.
fn reaches(p: &Grant, root: &Ref) -> bool {
    if !folded_within(root, &root_of(p)) || !p.files.is_empty() || !p.include.is_empty() {
        return false;
    }
    let below: Vec<&str> = root
        .rel()
        .segments()
        .skip(p.root.segments().count())
        .collect();
    let below = below.join("/");
    !p.exclude.iter().any(|x| x.matches_any_spelling(&below))
}

/// `grants` with each op that changes a file turned into `propose` of
/// it, standing for `level`; every other op stays as it is
/// (`spec/capabilities.md` §1).
fn proposing(level: Level, grants: Vec<Grant>) -> Vec<Grant> {
    grants
        .into_iter()
        .flat_map(|grant| grant.proposing(level))
        .collect()
}

/// Write and create files outside the app's `data/`, never a delete, nor
/// a file a folder above the app names as its entry, and read the whole
/// app folder.
fn changeable(app: &App) -> Vec<Grant> {
    let not_data: Vec<Pattern> = [DATA, "data/**"]
        .iter()
        .filter_map(|p| Pattern::parse(p).ok())
        .collect();
    vec![
        read_list(&app.folder),
        Grant::new(
            app.folder.source().clone(),
            app.folder.rel().clone(),
            OpSet::of(&[Op::Write, Op::Create]),
        )
        .exclude(not_data)
        .makes(Makes::Files)
        .for_app(app.folder.rel()),
    ]
}

/// The apps at or under `rel` in `root` as they are when it is called,
/// when grants are minted or the host lists what it shows, within a
/// walk's bounds
/// (`ScanMaxEntries` entries listed, `ScanMaxDepth` deep), never through a
/// symlink. A folder that cannot be classified is passed over with what
/// is below it.
fn apps_under(ctx: &Ctx, root: &Root, rel: &Rel) -> Vec<App> {
    let mut apps = Vec::new();
    let mut walk = root.walk(ctx, rel, Bounds::scan(), &|_| true);
    while let Some(reached) = walk.next() {
        if let Err(Unlisted::Bound) = reached.listing {
            break;
        }
        match catalog::folder(ctx, root, &reached.rel) {
            Ok(classified) => apps.extend(App::of(&classified)),
            Err(_) => walk.prune(),
        }
    }
    apps
}

impl Dispatcher {
    fn known(&self, text: &str) -> Result<Ref, MintError> {
        let sources = self.snapshot();
        Ref::parse_known(text, |id| sources.iter().any(|s| &s.id == id))
            .map_err(|_| MintError::InvalidRef(text.to_owned()))
    }

    fn root_of(sources: &[Source], target: &Ref) -> Option<std::sync::Arc<Root>> {
        sources
            .iter()
            .find(|s| &s.id == target.source())
            .and_then(|s| s.root.clone())
    }

    /// The place `text` names, as written and, where it names a folder
    /// now, as that folder resolves. One that names nothing now, or no
    /// folder, is compared as written alone: an app made there again is
    /// still at the place.
    pub(super) fn place(
        &self,
        ctx: &Ctx,
        sources: &[Source],
        text: &str,
    ) -> Result<Place, MintError> {
        let written = self.known(text)?;
        let Some(root) = Dispatcher::root_of(sources, &written) else {
            return Ok(Place {
                written,
                resolved: None,
            });
        };
        // Where the place resolves, or, while it names nothing, where its
        // nearest folder does with the rest as written: a place written
        // through a link is where the link leads before anything is there.
        let mut at = written.rel().clone();
        let mut rest = Vec::new();
        let resolved = loop {
            match root.open_dir(ctx, &at) {
                Ok(dir) => {
                    let joined = rest
                        .iter()
                        .rev()
                        .try_fold(dir.resolved().clone(), |r, name: &String| r.join(name));
                    break joined.ok();
                }
                Err(FsError::Stopped(_)) => return Err(MintError::Stopped),
                Err(FsError::NotFound) => match (at.parent(), at.name()) {
                    (Some(parent), Some(name)) => {
                        rest.push(name.to_owned());
                        at = parent;
                    }
                    _ => break None,
                },
                Err(_) => break None,
            }
        };
        let resolved = resolved.filter(|r| r != &written);
        Ok(Place { written, resolved })
    }

    /// Whether the agent `principal` was minted as proposes, at the app
    /// `app`, its edits and its code: the test minting applies
    /// (`spec/mcp.md` §2), for a host that lists what it was given.
    pub fn proposes_at(&self, principal: &Principal, app: &str) -> (bool, bool) {
        let (Some(agent), Ok(app)) = (self.agent_of(principal), self.known(app)) else {
            return (false, false);
        };
        (
            proposed_at(&agent.propose_edit, &app),
            proposed_at(&agent.propose_code, &app),
        )
    }

    /// Mints the CLI's capability for what its command line names, and
    /// returns the principal to call as.
    pub fn mint_cli(&self, ctx: &Ctx, grants: &CliGrants) -> Result<Principal, MintError> {
        // A name the settings hold no set for proposes nothing, so every
        // proposal is counted against an agent the user made.
        if let Some(name) = &grants.propose {
            if !super::agents::is_agent_name(name) {
                return Err(MintError::InvalidName(name.clone()));
            }
            if !self.holds_agent(ctx, name) {
                return Err(MintError::UnknownAgent(name.clone()));
            }
        }
        let sources = self.snapshot();
        let mut minted = Vec::new();
        let changed = grants.put.iter().chain(grants.delete.iter());
        for text in grants.named.iter().chain(changed) {
            minted.push(read_list(&self.known(text)?));
        }
        let mut changes = Vec::new();
        for (text, grant) in [
            (
                &grants.put,
                put_grants as fn(&Ctx, &Root, &Ref) -> Vec<Grant>,
            ),
            (&grants.delete, delete_grants),
        ] {
            if let Some(text) = text {
                let target = self.known(text)?;
                changes.extend(
                    Dispatcher::root_of(&sources, &target)
                        .map(|root| grant(ctx, &root, &target))
                        .unwrap_or_default(),
                );
            }
        }
        let mut agent = None;
        match &grants.propose {
            None => minted.extend(changes),
            Some(name) => {
                if grants.put.is_some() || grants.delete.is_some() {
                    agent = Some(Agent {
                        name: name.clone(),
                        propose_edit: Vec::new(),
                        propose_code: Vec::new(),
                    });
                }
                minted.extend(proposing(Level::Data, changes));
            }
        }
        let principal = Principal::cli();
        self.mint(Capability {
            principal: principal.clone(),
            grants: minted,
            hosts: Vec::new(),
            agent,
        });
        Ok(principal)
    }

    /// Mints an MCP client's capability from its grants (`spec/mcp.md`
    /// §2), and returns the principal to call as.
    pub fn mint_mcp(
        &self,
        ctx: &Ctx,
        client: &str,
        grants: &McpGrants,
    ) -> Result<Principal, MintError> {
        if let Some(name) = &grants.agent
            && !super::agents::is_agent_name(name)
        {
            return Err(MintError::InvalidName(name.clone()));
        }
        let sources = self.snapshot();
        let mut minted = Vec::new();
        if grants.read_all {
            minted.extend(
                sources.iter().map(|s| {
                    Grant::new(s.id.clone(), Rel::root(), OpSet::of(&[Op::Read, Op::List]))
                }),
            );
        }
        for text in &grants.read {
            minted.push(read_list(&self.known(text)?));
        }
        // Only a named agent proposes: a proposal is always one agent's.
        // An app at or under a place its set proposes is proposed there,
        // whatever wider or narrower entry gives it the write.
        let places = |texts: &[String]| -> Result<Vec<Place>, MintError> {
            texts
                .iter()
                .map(|text| self.place(ctx, &sources, text))
                .collect()
        };
        let agent = match &grants.agent {
            Some(name) => Some(Agent {
                name: name.clone(),
                propose_edit: places(&grants.propose_edit)?,
                propose_code: places(&grants.propose_code)?,
            }),
            None => None,
        };
        let none = Vec::new();
        let (no_edit, no_code) = agent
            .as_ref()
            .map_or((&none, &none), |a| (&a.propose_edit, &a.propose_code));
        let mut apps_at = |texts: &[String],
                           skip: &[Place],
                           each: fn(&App) -> Vec<Grant>|
         -> Result<(), MintError> {
            for text in texts {
                let target = self.known(text)?;
                if let Some(root) = Dispatcher::root_of(&sources, &target) {
                    for app in apps_under(ctx, &root, target.rel()) {
                        minted.extend(held_back(each(&app), skip));
                    }
                }
            }
            Ok(())
        };
        apps_at(&grants.apps, &[], visible)?;
        apps_at(&grants.edit, no_edit, editable)?;
        apps_at(&grants.code, no_code, changeable)?;
        if agent.is_some() {
            apps_at(&grants.propose_edit, &[], |app| {
                proposing(Level::Data, editable(app))
            })?;
            apps_at(&grants.propose_code, &[], |app| {
                proposing(Level::Code, changeable(app))
            })?;
        }
        if grants.edit_everywhere {
            for source in sources.iter() {
                if let Some(root) = &source.root {
                    for app in apps_under(ctx, root, &Rel::root()) {
                        minted.extend(held_back(editable(&app), no_edit));
                    }
                }
            }
        }
        for text in &grants.create {
            let folder = self.known(text)?;
            minted.push(read_list(&folder));
            // At or under a place the set proposes, its creates are
            // proposed too.
            if proposed_at(no_edit, &folder) || proposed_at(no_code, &folder) {
                minted.extend(proposing(Level::Folder, vec![create_only(&folder)]));
            } else {
                minted.push(create_only(&folder));
            }
        }
        // No grant reaches into a place the set proposes. `createApps`
        // makes a new folder, never over one, and the app made joins as
        // the set holds the place it lands in (`join_created`).
        if agent.is_some() {
            let places: Vec<Place> = no_edit.iter().chain(no_code).cloned().collect();
            minted = fence(minted, &places);
        }
        if grants.create_apps
            && let Ok(apps) = Rel::parse("apps")
        {
            minted.push(
                Grant::new(SourceId::main(), apps, OpSet::of(&[Op::Create]))
                    .include(Pattern::parse("*").into_iter().collect())
                    .makes(Makes::Folders),
            );
        }
        let principal = Principal::mcp(client);
        self.mint(Capability {
            principal: principal.clone(),
            grants: minted,
            hosts: Vec::new(),
            agent,
        });
        Ok(principal)
    }

    /// The apps an MCP client's grants expose (`spec/mcp.md` §4): each app
    /// at or under an `apps` Ref, resolved, sorted within each Ref, each
    /// once. Whether its manifest lets it be exposed is the MCP host's to
    /// ask, through the dispatcher.
    pub fn visible_apps(&self, ctx: &Ctx, grants: &McpGrants) -> Vec<String> {
        let sources = self.snapshot();
        let mut visible: Vec<String> = Vec::new();
        for text in &grants.apps {
            let Ok(target) = self.known(text) else {
                continue;
            };
            let Some(root) = Dispatcher::root_of(&sources, &target) else {
                continue;
            };
            let mut found: Vec<String> = apps_under(ctx, &root, target.rel())
                .iter()
                .map(|app| app.folder.to_string())
                .collect();
            found.sort();
            for app in found {
                if !visible.contains(&app) {
                    visible.push(app);
                }
            }
        }
        visible
    }

    /// The Ref of a native path a user typed (`spec/cli.md` §4): the
    /// source whose root holds it, and its rel there, or none when no
    /// source holds it. The path itself is never sent anywhere.
    pub fn ref_of_path(&self, path: &std::path::Path) -> Option<String> {
        let real = crate::fsroot::real_path_of(path)?;
        self.snapshot().iter().find_map(|source| {
            let root = source.root.as_ref()?.real_path().ok()?;
            let rel = crate::fsroot::rel_below(&root, &real)?;
            Some(Ref::new(source.id.clone(), rel).to_string())
        })
    }

    /// The native path a Ref a user typed names (`spec/cli.md` §1): its
    /// source's folder joined with its rel; none when it is not a Ref of a
    /// source that is available. For a verb that works on folders, such as
    /// `check`; the path is never sent anywhere.
    pub fn path_of_ref(&self, text: &str) -> Option<std::path::PathBuf> {
        let target = self.known(text).ok()?;
        let sources = self.snapshot();
        let source = sources.iter().find(|s| &s.id == target.source())?;
        source.root.as_ref()?;
        let rel = target.rel();
        Some(if rel.is_root() {
            source.path.clone()
        } else {
            source.path.join(rel.as_str())
        })
    }

    /// An agent's new app joins its grants at once, as visible, editable,
    /// and changeable (`spec/mcp.md` §2): for a named agent whose set
    /// proposes at or above it, as a proposer there, never more than the
    /// set gives where it lands.
    pub(crate) fn join_created(&self, ctx: &Ctx, principal: &Principal, app: &Ref) {
        if principal.kind != PrincipalKind::Mcp {
            return;
        }
        let sources = self.snapshot();
        let Some(root) = Dispatcher::root_of(&sources, app) else {
            return;
        };
        let Some(found) = catalog::folder(ctx, &root, app.rel())
            .ok()
            .as_ref()
            .and_then(App::of)
        else {
            return;
        };
        let agent = self.agent_of(principal);
        let proposes = |places: fn(&Agent) -> &Vec<Place>| {
            agent
                .as_ref()
                .is_some_and(|agent| proposed_at(places(agent), &found.folder))
        };
        let mut added = visible(&found);
        added.extend(if proposes(|a| &a.propose_edit) {
            proposing(Level::Data, editable(&found))
        } else {
            editable(&found)
        });
        added.extend(if proposes(|a| &a.propose_code) {
            proposing(Level::Code, changeable(&found))
        } else {
            changeable(&found)
        });
        // What it gives is fenced as minting fences, and so is what the
        // principal held, from the grants to propose it adds.
        let places: Vec<Place> = agent
            .iter()
            .flat_map(|a| a.propose_edit.iter().chain(&a.propose_code))
            .cloned()
            .collect();
        self.change_minted(principal, |grants| {
            grants.extend(added);
            if agent.is_some() {
                *grants = fence(std::mem::take(grants), &places);
            }
        });
    }
}

/// The apps in the folder `root` is, as a walk finds them now: what a
/// device given everything is minted to write in. One past the walk's
/// bounds joins as the device looks at it (`Dispatcher::join_device`).
pub(super) fn apps_in(ctx: &Ctx, root: &Root) -> Vec<Ref> {
    apps_under(ctx, root, &Rel::root())
        .into_iter()
        .map(|app| app.folder)
        .collect()
}

/// A device's grants on the app at `target` (decision 40): read and list
/// its folder, and write, create, and delete in its `data/` while its
/// manifest is valid or absent, as an MCP client's `edit`; none when no
/// app is there.
pub(super) fn device_app_grants(ctx: &Ctx, root: &Root, target: &Ref) -> Vec<Grant> {
    catalog::folder(ctx, root, target.rel())
        .ok()
        .as_ref()
        .and_then(App::of)
        .map(|app| editable(&app))
        .unwrap_or_default()
}

/// The extensions a device's documents grant writes, as `include`
/// patterns: Markdown and text files, at any depth.
const DOCUMENTS: [&str; 3] = ["**/*.md", "**/*.markdown", "**/*.txt"];

/// The files a device's documents grant never writes, in any spelling
/// (decision 40): the instructions coding agents
/// read by name where they work, at any depth, such as the `AGENTS.md` the
/// seed puts at the workspace's top; and anything at the top of the
/// workspace, or of a mounted folder it is given documents in, where an
/// agent working in it starts and reads first.
fn kept_from_devices() -> Option<Vec<Pattern>> {
    AGENT_INSTRUCTIONS
        .iter()
        .map(|name| Pattern::parse(&format!("**/{name}")).ok())
        .chain([Pattern::parse("*").ok()])
        .collect()
}

/// Whether a device's documents grant leaves out the folder and all
/// below it: one that holds code, as the walk at the write judges it
/// ([`catalog::holds_code`]) — an app, a folder whose valid manifest
/// names an entry, there yet or not, and an agent folder, whose files an
/// agent works from; and a folder whose manifest is ignored, which may be
/// an app whose entry its broken manifest named. A folder whose valid
/// manifest only names it stays a folder.
fn kept_from_documents(folder: &Folder) -> bool {
    catalog::holds_code(folder) || folder.manifest().state == State::Ignored
}

/// A device's documents grant (decision 40) in `source`, whose folder
/// `root` is: `main`, or a mounted source the user gave it documents in
/// under the same rules. `write` and `create` of
/// Markdown and text files there, never a folder, never a delete, and
/// outside every app folder a walk of the source finds now, and every folder
/// `kept_from_documents` names. Never an agent's instructions, and never
/// a file at the source's top. A folder
/// the walk cannot classify or list is left out with all below it, and a
/// file a folder at or above it names as its entry is never created. None when the
/// walk stops at its bounds, when the source's own folder is one
/// `kept_from_documents` names, or an app folder's name cannot be written as
/// a pattern: an app it could not exclude would be writable.
pub(super) fn documents_grant(ctx: &Ctx, source: &SourceId, root: &Root) -> Option<Grant> {
    let mut exclude = kept_from_devices()?;
    let mut leave_out = |rel: &Rel| -> Option<()> {
        if rel.is_root() {
            return None;
        }
        exclude.push(Pattern::parse(&format!("{}/**", rel.as_str())).ok()?);
        Some(())
    };
    let mut walk = root.walk(ctx, &Rel::root(), Bounds::scan(), &|_| true);
    while let Some(reached) = walk.next() {
        match reached.listing {
            Ok(_) => {}
            Err(Unlisted::Bound) => return None,
            Err(_) => {
                leave_out(&reached.rel)?;
                continue;
            }
        }
        match catalog::folder_judged(ctx, root, &reached.rel) {
            Ok(folder) if !kept_from_documents(&folder) => {}
            Ok(folder) => {
                leave_out(&reached.rel)?;
                leave_out(folder.resolved().rel())?;
                walk.prune();
            }
            Err(_) => {
                leave_out(&reached.rel)?;
                walk.prune();
            }
        }
    }
    if walk.truncated() {
        return None;
    }
    let include: Vec<Pattern> = DOCUMENTS
        .iter()
        .filter_map(|p| Pattern::parse(p).ok())
        .collect();
    Some(
        Grant::new(
            source.clone(),
            Rel::root(),
            OpSet::of(&[Op::Write, Op::Create]),
        )
        .include(include)
        .exclude(exclude)
        .makes(Makes::Files)
        .outside_code(),
    )
}

/// New files directly inside a folder, never a manifest or an app's
/// entry — a protected name, or a file a folder at or above it names as
/// its entry — never one in an app's code, outside its `data/`, and never
/// a folder.
fn create_only(folder: &Ref) -> Grant {
    Grant::new(
        folder.source().clone(),
        folder.rel().clone(),
        OpSet::of(&[Op::Create]),
    )
    .include(Pattern::parse("*").into_iter().collect())
    .exclude(protected(None))
    .makes(Makes::Files)
    .outside_code()
}

/// Whether a proposal made as `made`, of `op` on `target`, is one its
/// level reaches now for the app it names, judged as minting gives it and
/// never by any set (decision 50), the walk its grant asks at the write
/// included: for `Data`, the `data/` of that app, never its entry, where
/// its manifest is not ignored; for `Code`, that app's folder, outside its
/// `data/`; for both, never a file a folder above that app names as its
/// entry, so a file an inner app's code proposed, which the app around it
/// came to name, is not reached; for `Folder`, a file made in its folder
/// under a name no create-only folder keeps back, outside every app's
/// code.
pub(in crate::rpc) fn level_reaches(
    ctx: &Ctx,
    root: &Root,
    made: &Made,
    op: Op,
    target: &Ref,
) -> Result<bool, FsError> {
    let reaches = |grants: Vec<Grant>| -> Result<bool, FsError> {
        // Only the grants minted for the app the proposal names, or, for a
        // create-only folder's, those minted for none.
        let grants: Vec<Grant> = grants
            .into_iter()
            .filter(|grant| grant.app.as_ref() == made.app())
            .collect();
        let walks = policy::grants_walks(&grants, op, target);
        match catalog::walks_find(ctx, root, target, &walks) {
            Ok(named) => Ok(named == catalog::Named::No),
            Err(stop) => Err(FsError::Stopped(stop)),
        }
    };
    match made.level() {
        Level::Data => {
            for owner in catalog::data_owners(ctx, root, target.rel())? {
                if let Some(app) = App::of(&owner.folder)
                    && reaches(editable(&app))?
                {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Level::Code => {
            let mut up = target.rel().parent();
            while let Some(rel) = up {
                up = rel.parent();
                match catalog::folder(ctx, root, &rel) {
                    Ok(folder) if folder.is_app() => {
                        if let Some(app) = App::of(&folder)
                            && reaches(changeable(&app))?
                        {
                            return Ok(true);
                        }
                    }
                    Ok(_) | Err(FsError::NotFound | FsError::NotAFolder | FsError::Forbidden) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(false)
        }
        Level::Folder => {
            if op != Op::Create {
                return Ok(false);
            }
            match target.rel().parent() {
                Some(parent) => reaches(vec![create_only(&Ref::new(
                    target.source().clone(),
                    parent,
                ))]),
                None => Ok(false),
            }
        }
    }
}

/// The app whose `data/` holds `target`, where the command line may change
/// it: an app whose manifest is valid or absent, `target` inside its
/// `data/` and not its entry, in any spelling. With that `data/`, and
/// whether `target` is the receipts file the outbox of that app, or of an
/// app around it whose `data/` holds it too, names: as named, or where
/// links take that name. Where that cannot be told, it is.
struct Holder {
    app: App,
    data: Ref,
    receipts: bool,
}

impl Holder {
    fn of(ctx: &Ctx, root: &Root, target: &Ref) -> Option<Holder> {
        let owners = catalog::data_owners(ctx, root, target.rel()).ok()?;
        let owner = owners.last()?;
        let app = App::of(&owner.folder)?;
        let data = app.data()?;
        let is = |rel: &Rel| {
            crate::scope::fold(rel.as_str()) == crate::scope::fold(target.rel().as_str())
        };
        let is_entry = app
            .folder
            .join_rel(&app.entry)
            .is_ok_and(|entry| is(entry.rel()));
        if !app.trusted || is_entry || !target.rel().is_within(data.rel()) {
            return None;
        }
        let receipts = owners.iter().any(|owner| {
            let named = owner
                .folder
                .manifest()
                .outbox
                .as_ref()
                .and_then(|outbox| outbox.receipts.as_ref());
            let data = owner.folder.resolved().join(DATA).ok();
            let Some(file) = data
                .zip(named)
                .and_then(|(data, receipts)| data.join_rel(receipts).ok())
            else {
                return false;
            };
            if is(file.rel()) {
                return true;
            }
            match root.stat(ctx, file.rel()) {
                Ok(meta) => is(meta.resolved.rel()),
                Err(FsError::NotFound | FsError::NotAFolder) => false,
                Err(_) => true,
            }
        });
        Some(Holder {
            app,
            data,
            receipts,
        })
    }
}

/// `put`'s grants: `create` or `write` of the one file, only when it lies
/// in the `data/` of an app whose manifest is valid or absent, and never
/// its entry nor a file a folder above the app names as its entry; and `create` of the folders between that `data/` and the
/// file, as a guest save makes them.
fn put_grants(ctx: &Ctx, root: &Root, target: &Ref) -> Vec<Grant> {
    let Some(Holder { app, data, .. }) = Holder::of(ctx, root, target) else {
        return Vec::new();
    };
    let mut folders = Vec::new();
    let mut up = target.rel().parent();
    while let Some(folder) = up {
        if !folder.is_within(data.rel()) {
            break;
        }
        up = folder.parent();
        folders.push(folder);
    }
    vec![
        Grant::new(
            target.source().clone(),
            target.rel().clone(),
            OpSet::of(&[Op::Write, Op::Create]),
        )
        .files(vec![target.rel().clone()])
        .makes(Makes::Files)
        .for_app(app.folder.rel()),
        Grant::new(
            data.source().clone(),
            data.rel().clone(),
            OpSet::of(&[Op::Create]),
        )
        .files(folders)
        .makes(Makes::Folders),
    ]
}

/// `delete`'s grant: `delete` of the one file, where `put` would write it,
/// but never the receipts file the app's outbox names, which `take` and
/// `settle` keep; nothing else, and no folder.
fn delete_grants(ctx: &Ctx, root: &Root, target: &Ref) -> Vec<Grant> {
    let Some(Holder { app, receipts, .. }) = Holder::of(ctx, root, target) else {
        return Vec::new();
    };
    if receipts {
        return Vec::new();
    }
    vec![
        Grant::new(
            target.source().clone(),
            target.rel().clone(),
            OpSet::of(&[Op::Delete]),
        )
        .files(vec![target.rel().clone()])
        .makes(Makes::Files)
        .for_app(app.folder.rel()),
    ]
}

#[cfg(test)]
mod tests;
