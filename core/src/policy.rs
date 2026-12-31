//! `core/policy`: who may do what to which Ref (`spec/capabilities.md`).
//! Pure and total: no I/O, no clock, no globals.
//!
//! A capability is a principal and the grants it holds. A Ref is covered by
//! a grant when its source matches, its rel is the grant's root or below
//! it, it is one of the grant's files if it names any, it matches an include
//! pattern if it has any, and it matches no exclude pattern. Denies fold,
//! allows match exact bytes: excludes match every spelling a filesystem that
//! ignores case and normalization would treat as the same, while roots,
//! files, and includes match only as written. Denial is the default and
//! grants only add.

use crate::refs::{OwnRoot, Ref, Rel, SourceId};
use crate::scope::{Pattern, fold};
use serde::{Deserialize, Serialize};

/// The kinds of principal (`spec/capabilities.md` §3): who calls, and who
/// made a change, on the wire (`$defs/Principal` in
/// `spec/schemas/api.v1.json`) and in history's records. They are in that
/// order, which reports keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrincipalKind {
    Shell,
    Guest,
    Cli,
    Mcp,
    Device,
}

impl PrincipalKind {
    /// Every kind, in order.
    #[cfg(test)]
    pub(crate) const ALL: [PrincipalKind; 5] = [
        PrincipalKind::Shell,
        PrincipalKind::Guest,
        PrincipalKind::Cli,
        PrincipalKind::Mcp,
        PrincipalKind::Device,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            PrincipalKind::Shell => "shell",
            PrincipalKind::Guest => "guest",
            PrincipalKind::Cli => "cli",
            PrincipalKind::Mcp => "mcp",
            PrincipalKind::Device => "device",
        }
    }

    #[cfg(test)]
    pub(crate) fn parse(text: &str) -> Option<PrincipalKind> {
        PrincipalKind::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
    }
}

/// An authenticated caller: its kind and its id ("shell", a guest instance
/// id, "cli", an MCP client id, or a device's id).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Principal {
    pub kind: PrincipalKind,
    pub id: String,
}

impl Principal {
    pub fn shell() -> Principal {
        Principal {
            kind: PrincipalKind::Shell,
            id: "shell".to_owned(),
        }
    }

    pub fn cli() -> Principal {
        Principal {
            kind: PrincipalKind::Cli,
            id: "cli".to_owned(),
        }
    }

    pub fn guest(instance: &str) -> Principal {
        Principal {
            kind: PrincipalKind::Guest,
            id: instance.to_owned(),
        }
    }

    pub fn mcp(client: &str) -> Principal {
        Principal {
            kind: PrincipalKind::Mcp,
            id: client.to_owned(),
        }
    }

    /// A device the user added on the Mac, by the id its record in
    /// `devices.json` holds (decision 40).
    pub fn device(id: &str) -> Principal {
        Principal {
            kind: PrincipalKind::Device,
            id: id.to_owned(),
        }
    }
}

/// An operation (`spec/capabilities.md` §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Op {
    List,
    Read,
    Write,
    Create,
    Delete,
    Watch,
    Open,
    Mount,
    Prefs,
    /// A write kept as a proposal for the user, which changes no file
    /// (`spec/capabilities.md` §1, decision 50).
    Propose,
    /// A read-only statement on one database, never a read of its file
    /// (`spec/capabilities.md` §1, decision 61).
    Query,
}

impl Op {
    pub(crate) const ALL: [Op; 11] = [
        Op::List,
        Op::Read,
        Op::Write,
        Op::Create,
        Op::Delete,
        Op::Watch,
        Op::Open,
        Op::Mount,
        Op::Prefs,
        Op::Propose,
        Op::Query,
    ];

    /// The name `spec/schemas/api.v1.json` gives the op.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Op::List => "list",
            Op::Read => "read",
            Op::Write => "write",
            Op::Create => "create",
            Op::Delete => "delete",
            Op::Watch => "watch",
            Op::Open => "open",
            Op::Mount => "mount",
            Op::Prefs => "prefs",
            Op::Propose => "propose",
            Op::Query => "query",
        }
    }

    #[cfg(test)]
    pub(crate) fn parse(text: &str) -> Option<Op> {
        Op::ALL.into_iter().find(|op| op.as_str() == text)
    }

    fn bit(self) -> u16 {
        1 << (self as u16)
    }
}

/// A set of operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct OpSet(u16);

impl OpSet {
    pub(crate) const ALL: OpSet = OpSet((1 << Op::ALL.len()) - 1);

    pub(crate) fn of(ops: &[Op]) -> OpSet {
        OpSet(ops.iter().fold(0, |bits, op| bits | op.bit()))
    }

    pub(crate) fn contains(self, op: Op) -> bool {
        self.0 & op.bit() != 0
    }

    /// No operation.
    pub(crate) const NONE: OpSet = OpSet(0);

    /// The ops that change a file, which a proposal stands for.
    pub(crate) const CHANGES: OpSet =
        OpSet((1 << Op::Write as u16) | (1 << Op::Create as u16) | (1 << Op::Delete as u16));

    /// The ops of this set that `other` holds too.
    pub(crate) fn and(self, other: OpSet) -> OpSet {
        OpSet(self.0 & other.0)
    }

    /// The ops of this set that `other` does not hold.
    pub(crate) fn without(self, other: OpSet) -> OpSet {
        OpSet(self.0 & !other.0)
    }
}

/// What a grant's `create` may make (`spec/capabilities.md` §1): a
/// create-only folder receives files and never a folder, and "create apps"
/// makes app folders and never a loose file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Makes {
    #[default]
    Any,
    Files,
    Folders,
}

/// What one grant covers.
#[derive(Debug, Clone)]
pub(crate) struct Grant {
    pub(crate) source: SourceId,
    /// The subtree; `.` for the whole source.
    pub(crate) root: Rel,
    /// When not empty, the grant covers only these rels (of the source, and
    /// below the root).
    pub(crate) files: Vec<Rel>,
    /// When not empty, a covered rel, relative to the root, matches one.
    pub(crate) include: Vec<Pattern>,
    /// A covered rel, relative to the root, matches none in any spelling.
    pub(crate) exclude: Vec<Pattern>,
    pub(crate) ops: OpSet,
    /// What its `create` may make.
    pub(crate) makes: Makes,
    /// Whether what it writes, makes, or deletes is kept out of every
    /// app's code, judged at the write: no file a folder at or above names
    /// as its entry, and none in an app above outside that app's `data/`;
    /// and, where it answers a folder request (`bound`), none by which an
    /// app above asks or answers, and none in an agent's folder
    /// (`spec/capabilities.md` §1, §4).
    pub(crate) outside_code: bool,
    /// For a grant minted for an app: that app's folder, resolved. A
    /// write, create, or delete it alone allows touches no file that a
    /// folder above that folder names as its entry, judged at the write
    /// (`spec/capabilities.md` §1).
    pub(crate) app: Option<Rel>,
    /// For a grant that holds `propose`: the writes it stands for, of
    /// `write`, `create`, and `delete`. A write it covers is kept as a
    /// proposal and never made.
    pub(crate) proposes: OpSet,
    /// For a guest's grant on a folder or a database of a request: the
    /// request it answers (`spec/capabilities.md` §4). A tool call that
    /// names a request is resolved from here.
    pub(crate) bound: Option<Bound>,
    /// For a grant that holds `propose`: what it stands for.
    pub(crate) level: Option<Level>,
}

/// The request of an app's manifest that a grant answers, by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Bound {
    Folder(String),
    /// A database the user chose.
    Database(String),
    /// A database of the app's own, which its manifest names and no record
    /// gives or takes back.
    OwnDatabase(String),
}

/// What a grant to propose stands for (decision 50): an app's data, its
/// code, or a create-only folder. A proposal keeps it, so that an accept
/// judges the file as a proposal of it would be judged then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Level {
    Data,
    Code,
    Folder,
}

impl Grant {
    pub(crate) fn new(source: SourceId, root: Rel, ops: OpSet) -> Grant {
        Grant {
            source,
            root,
            files: Vec::new(),
            include: Vec::new(),
            exclude: Vec::new(),
            ops,
            makes: Makes::Any,
            outside_code: false,
            app: None,
            proposes: OpSet::NONE,
            bound: None,
            level: None,
        }
    }

    /// This grant with the ops that change a file turned into `propose`
    /// of them, where it covered: one grant with its other ops, if any,
    /// and one that holds `propose` alone, if it changed anything. No op
    /// that changes a file is left.
    pub(crate) fn proposing(self, level: Level) -> Vec<Grant> {
        let changes = self.ops.and(OpSet::CHANGES);
        let rest = self.ops.without(OpSet::CHANGES);
        let mut grants = Vec::new();
        if rest != OpSet::NONE {
            grants.push(Grant {
                ops: rest,
                ..self.clone()
            });
        }
        if changes != OpSet::NONE {
            grants.push(Grant {
                proposes: changes,
                ops: OpSet::of(&[Op::Propose]),
                level: Some(level),
                ..self
            });
        }
        grants
    }

    /// The grant as one that answers the request `bound`.
    pub(crate) fn bound(self, bound: Bound) -> Grant {
        Grant {
            bound: Some(bound),
            ..self
        }
    }

    pub(crate) fn makes(self, makes: Makes) -> Grant {
        Grant { makes, ..self }
    }

    /// The grant, minted for the app whose folder is `app`.
    pub(crate) fn for_app(self, app: &Rel) -> Grant {
        Grant {
            app: Some(app.clone()),
            ..self
        }
    }

    /// The grant, whose writes, creates, and deletes are kept out of
    /// every app's code.
    pub(crate) fn outside_code(self) -> Grant {
        Grant {
            outside_code: true,
            ..self
        }
    }

    pub(crate) fn files(self, files: Vec<Rel>) -> Grant {
        Grant { files, ..self }
    }

    pub(crate) fn include(self, include: Vec<Pattern>) -> Grant {
        Grant { include, ..self }
    }

    pub(crate) fn exclude(self, exclude: Vec<Pattern>) -> Grant {
        Grant { exclude, ..self }
    }

    fn covers(&self, op: Op, target: &Ref) -> bool {
        let rel = target.rel();
        if !self.ops.contains(op) || target.source() != &self.source || !rel.is_within(&self.root) {
            return false;
        }
        if !self.files.is_empty() && !self.files.contains(rel) {
            return false;
        }
        let below = below(rel, &self.root);
        if !self.include.is_empty() && !self.include.iter().any(|p| p.matches(below)) {
            return false;
        }
        !self.exclude.iter().any(|p| p.matches_any_spelling(below))
    }
}

/// The part of `rel` below `root`, which it is within: empty for the root
/// itself.
fn below<'r>(rel: &'r Rel, root: &Rel) -> &'r str {
    if rel == root || rel.is_root() {
        ""
    } else if root.is_root() {
        rel.as_str()
    } else {
        rel.as_str().get(root.as_str().len() + 1..).unwrap_or("")
    }
}

/// A principal's authority. Lasts until revoked or until the principal
/// ends; none expires.
#[derive(Debug, Clone)]
pub(crate) struct Capability {
    pub(crate) principal: Principal,
    pub(crate) grants: Vec<Grant>,
    /// For a guest: the host names its user consented to.
    pub(crate) hosts: Vec<String>,
    /// For `mcp` and `cli`: the named agent the principal was minted as,
    /// from the command line (`spec/mcp.md` §2). Its writes are recorded
    /// by its name. It grants nothing by itself.
    pub(crate) agent: Option<Agent>,
}

/// The named agent a capability was minted as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Agent {
    pub(crate) name: String,
    /// The places its set gives as `"propose"`, for `edit` and for
    /// `code`: an app it makes there afterwards joins as a proposer.
    pub(crate) propose_edit: Vec<Place>,
    pub(crate) propose_code: Vec<Place>,
}

/// A place a named set gives as `"propose"` (`spec/mcp.md` §2): its Ref
/// as the user wrote it, and, where it names a folder now, the Ref that
/// folder resolves to, a link inside its source followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) written: Ref,
    pub(crate) resolved: Option<Ref>,
}

impl Place {
    /// The place as written, then as it resolves.
    pub(crate) fn spellings(&self) -> impl Iterator<Item = &Ref> {
        std::iter::once(&self.written).chain(self.resolved.iter())
    }

    /// Whether `folder`, a resolved Ref, is this place or lies below it,
    /// as written or as it resolves, in any spelling (`folded_within`).
    pub(crate) fn holds(&self, folder: &Ref) -> bool {
        self.spellings().any(|at| folded_within(folder, at))
    }
}

/// Whether `inner` is `outer` or lies below it, in the same source, each
/// of `outer`'s segments matched in any spelling, as denies match: a
/// filesystem that ignores case and normalization treats them as one.
pub(crate) fn folded_within(inner: &Ref, outer: &Ref) -> bool {
    let mut segments = inner.rel().segments();
    inner.source() == outer.source()
        && outer
            .rel()
            .segments()
            .all(|at| segments.next().is_some_and(|s| fold(s) == fold(at)))
}

impl Capability {
    /// The shell's capability: every op on every source it is given, and
    /// `prefs` on its own settings in machine state, which no source holds,
    /// so a core with no source still keeps them
    /// (`spec/capabilities.md` §3).
    pub(crate) fn shell(sources: impl IntoIterator<Item = SourceId>) -> Capability {
        let mut grants: Vec<Grant> = sources
            .into_iter()
            .map(|source| Grant::new(source, Rel::root(), OpSet::ALL))
            .collect();
        grants.push(Grant::new(
            SourceId::own(OwnRoot::State),
            Rel::root(),
            OpSet::of(&[Op::Prefs]),
        ));
        Capability {
            principal: Principal::shell(),
            grants,
            hosts: Vec::new(),
            agent: None,
        }
    }

    /// The folder bound to the request `name`, if this capability holds
    /// a grant that answers it.
    pub(crate) fn folder(&self, name: &str) -> Option<Ref> {
        self.grants
            .iter()
            .find(|grant| matches!(&grant.bound, Some(Bound::Folder(of)) if of == name))
            .map(|grant| Ref::new(grant.source.clone(), grant.root.clone()))
    }

    /// The database of the request `name`, if this capability may query it.
    pub(crate) fn database(&self, name: &str) -> Option<Ref> {
        self.grants
            .iter()
            .filter(|grant| grant.ops.contains(Op::Query))
            .find(|grant| {
                matches!(&grant.bound, Some(Bound::Database(of) | Bound::OwnDatabase(of)) if of == name)
            })
            .map(|grant| Ref::new(grant.source.clone(), grant.root.clone()))
    }

    /// Ends what this capability holds on `source`: its grants there, a
    /// bound folder that lies in it among them.
    pub(crate) fn drop_source(&mut self, source: &SourceId) {
        self.grants.retain(|grant| &grant.source != source);
    }

    /// Ends the grants that answer the request `bound` and hold any of
    /// `ops`: all of them, or those that write.
    pub(crate) fn unbind(&mut self, bound: &Bound, ops: OpSet) {
        self.grants.retain(|grant| {
            grant.bound.as_ref() != Some(bound) || grant.ops.and(ops) == OpSet::NONE
        });
    }

    /// Whether any grant allows `op`, for methods that name no Ref.
    pub(crate) fn allows(&self, op: Op) -> bool {
        self.grants.iter().any(|grant| grant.ops.contains(op))
    }
}

/// A refusal: API reason `forbidden`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Denied;

/// The grants of `cap` that allow `op` on `target`.
#[cfg(test)]
pub(crate) fn covering<'c>(cap: &'c Capability, op: Op, target: &Ref) -> Vec<&'c Grant> {
    cap.grants
        .iter()
        .filter(|grant| grant.covers(op, target))
        .collect()
}

/// Whether `cap` allows `op` on `target` (`spec/capabilities.md` §2).
pub(crate) fn check(cap: &Capability, op: Op, target: &Ref) -> Result<(), Denied> {
    if cap.grants.iter().any(|grant| grant.covers(op, target)) {
        Ok(())
    } else {
        Err(Denied)
    }
}

/// How a write that only grants judged at the write allow is judged: by
/// a walk of the folders from `from` up to the source's top, which must
/// find none that names the file as its entry and, where `code`, no app
/// whose `data/` does not hold it (`spec/capabilities.md` §1); and, where
/// `page`, for a write a page makes through a binding, none that the file
/// speaks for, and a file that is no database (`spec/capabilities.md` §4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Walk {
    pub(crate) from: Rel,
    pub(crate) code: bool,
    pub(crate) page: bool,
}

/// What the grants that allow a write ask of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Walks {
    /// None allows it.
    Denied,
    /// One allows it with no walk.
    Free,
    /// Each allows it once its walk finds nothing; one is enough.
    Each(Vec<Walk>),
}

/// What `grants`, which allow `op` on `target` as `allows` picks them,
/// ask of a write of a file there. A grant kept out of every app's code
/// walks from the file's own folder, `code` too, and `page` where it
/// answers a folder request; a grant minted for an app walks from the
/// folder above that app's, and allows it with no walk where the app is
/// the source's top; any other allows it with no walk.
fn walks_of<'g>(
    grants: impl Iterator<Item = &'g Grant>,
    target: &Ref,
    allows: impl Fn(&Grant) -> bool,
) -> Walks {
    let mut walks = Vec::new();
    let mut any = false;
    for grant in grants.filter(|grant| allows(grant)) {
        any = true;
        let walk = if grant.outside_code {
            target.rel().parent().map(|from| Walk {
                from,
                code: true,
                page: grant.bound.is_some(),
            })
        } else if let Some(app) = &grant.app {
            match app.parent() {
                Some(from) => Some(Walk {
                    from,
                    code: false,
                    page: false,
                }),
                None => return Walks::Free,
            }
        } else {
            return Walks::Free;
        };
        if let Some(walk) = walk.filter(|walk| !walks.contains(walk)) {
            walks.push(walk);
        }
    }
    match (any, walks.is_empty()) {
        (false, _) => Walks::Denied,
        (true, true) => Walks::Free,
        (true, false) => Walks::Each(walks),
    }
}

/// What a write of `op` — a `write`, a `create` of a file, or a `delete`
/// — at `target` asks of `cap`'s grants that allow it, or, where
/// `proposed`, of those that propose it (`check_propose`).
pub(crate) fn walks(cap: &Capability, op: Op, target: &Ref, proposed: bool) -> Walks {
    let files =
        |grant: &Grant| op != Op::Create || matches!(grant.makes, Makes::Any | Makes::Files);
    if proposed {
        if cap.agent.is_none() || !matches!(op, Op::Write | Op::Create | Op::Delete) {
            return Walks::Denied;
        }
        walks_of(cap.grants.iter(), target, |grant| {
            grant.proposes.contains(op) && files(grant) && grant.covers(Op::Propose, target)
        })
    } else {
        walks_of(cap.grants.iter(), target, |grant| {
            files(grant) && grant.covers(op, target)
        })
    }
}

/// [`walks`] of `grants`, which no capability holds: what minting them
/// would ask of a write.
pub(crate) fn grants_walks(grants: &[Grant], op: Op, target: &Ref) -> Walks {
    let files =
        |grant: &Grant| op != Op::Create || matches!(grant.makes, Makes::Any | Makes::Files);
    walks_of(grants.iter(), target, |grant| {
        files(grant) && grant.covers(op, target)
    })
}

/// Whether `cap` may propose `op` — a `write`, `create`, or `delete` —
/// on `target` (`spec/capabilities.md` §2): a grant that holds `propose`
/// there and stands for `op`, and, for a create, may make `made`. Only a
/// named agent proposes. A caller asks only once `check` refused `op`; a
/// named set mints no write where it proposes (`spec/mcp.md` §2). The
/// level is the first such grant's, in the order minted.
pub(crate) fn check_propose(
    cap: &Capability,
    op: Op,
    target: &Ref,
    made: Option<Makes>,
) -> Result<Level, Denied> {
    proposers(cap, op, target, made)
        .first()
        .and_then(|grant| grant.level)
        .ok_or(Denied)
}

/// Each grant of `cap` that may propose `op` on `target`, as
/// [`check_propose`] finds them, in the order minted; none for a
/// principal that is no named agent.
pub(crate) fn proposers<'c>(
    cap: &'c Capability,
    op: Op,
    target: &Ref,
    made: Option<Makes>,
) -> Vec<&'c Grant> {
    if cap.agent.is_none() || !matches!(op, Op::Write | Op::Create | Op::Delete) {
        return Vec::new();
    }
    let fits =
        |grant: &Grant| made.is_none_or(|made| grant.makes == Makes::Any || grant.makes == made);
    cap.grants
        .iter()
        .filter(|grant| {
            grant.proposes.contains(op)
                && grant.level.is_some()
                && fits(grant)
                && grant.covers(Op::Propose, target)
        })
        .collect()
}

/// What a write at `target` that `grant` alone allows, or proposes, asks.
pub(crate) fn grant_walks(grant: &Grant, target: &Ref) -> Walks {
    walks_of(std::iter::once(grant), target, |_| true)
}

/// Whether `cap` allows creating `made` — a file or a folder — at
/// `target`: `check` for `create`, by a grant that may make it.
pub(crate) fn check_create(cap: &Capability, target: &Ref, made: Makes) -> Result<(), Denied> {
    let fits = |grant: &Grant| grant.makes == Makes::Any || grant.makes == made;
    if cap
        .grants
        .iter()
        .any(|grant| fits(grant) && grant.covers(Op::Create, target))
    {
        Ok(())
    } else {
        Err(Denied)
    }
}

#[cfg(test)]
mod tests;
