//! `core/schema`: the content check of `spec/refs-and-storage.md` §5.1
//! step 2 for files in an app's `data/` (`spec/format.md` §2, §8,
//! decision 7).
//!
//! A file whose name ends in `.json` (in any case) must be UTF-8 JSON
//! without a byte order mark, and must satisfy the schema its app maps to
//! it: the first `schemas` key, in manifest order, that matches its rel
//! below `data/`. It must also have the shape its app's manifest names for
//! it (`spec/format.md` §3.5, `core/shape`): an outbox file, the receipts
//! file, or the waiting file. A file whose mapped schema is unavailable — missing,
//! invalid, inside `data/`, or reaching outside the app folder — is
//! read-only, and so is every `.json` file of an app whose manifest is
//! ignored: without a trustworthy map, writes fail closed.
//!
//! A request that is stopped while a schema is read answers the stop
//! ([`compile`]): the schema is not told unavailable, so no file is told
//! read-only, or valid, by it.
//!
//! Schemas are JSON Schema draft 2020-12, compiled with `jsonschema`. A
//! `$ref` may name another schema file in the same app folder, outside
//! `data/`; nothing is ever fetched from anywhere else, and `pattern`
//! keywords run on the linear-time `regex` engine.

use crate::catalog::{self, KnownApp, KnownApps, Owner};
use crate::ctx::{Ctx, Stop};
use crate::fsroot::{FsError, Root};
use crate::manifest::{Manifest, Mapping, State, in_data};
use crate::refs::{Ref, Rel, percent_decode, percent_encode};
use crate::scope::fold;
use crate::shape::Shape;
use crate::store::{self, Rejection, Revision};
use jsonschema::{Draft, PatternOptions, Retrieve, Uri, Validator};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

/// The base URI a schema is compiled under: the app folder. A relative
/// `$ref` resolves below it and cannot climb out of it.
const BASE: &str = "artidir://app/";

/// Whether the file named `name` is a `.json` file, in any spelling a
/// filesystem may treat as the same.
pub(crate) fn is_json(name: &str) -> bool {
    fold(name).ends_with(".json")
}

/// Parses content that must be UTF-8 JSON without a byte order mark.
pub(crate) fn parse_json(content: &[u8]) -> Result<Value, Rejection> {
    let text = std::str::from_utf8(content).map_err(|e| Rejection::InvalidJson {
        offset: u64::try_from(e.valid_up_to()).unwrap_or(u64::MAX),
    })?;
    serde_json::from_str(text).map_err(|e| Rejection::InvalidJson {
        offset: offset(text, e.line(), e.column()),
    })
}

/// The byte offset of a 1-based line and column, clamped to the text.
fn offset(text: &str, line: usize, column: usize) -> u64 {
    let start: usize = text
        .split_inclusive('\n')
        .take(line.saturating_sub(1))
        .map(str::len)
        .sum();
    let at = start
        .saturating_add(column.saturating_sub(1))
        .min(text.len());
    u64::try_from(at).unwrap_or(u64::MAX)
}

/// Why a schema is unavailable. Carries no path.
#[derive(Debug)]
struct Unavailable(&'static str);

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Unavailable {}

/// What a schema's compilation read: each document's rel in the app
/// folder, with the revision of its bytes, or none when they could not be
/// read.
type Trace = Mutex<Vec<(Rel, Option<Revision>)>>;

/// Reads a schema document at `rel`, relative to the app folder `app` (its
/// resolved Ref): never inside `data/`, and never reaching, through a
/// symlink, outside the app folder or into its `data/`. What it read, or
/// failed to, goes in `trace`.
fn read_document(
    ctx: &Ctx,
    root: &Root,
    app: &Ref,
    rel: &Rel,
    trace: &Trace,
) -> Result<Value, Unavailable> {
    let traced = |revision: Option<Revision>| {
        let mut trace = trace.lock().unwrap_or_else(PoisonError::into_inner);
        trace.push((rel.clone(), revision));
    };
    if in_data(rel) {
        traced(None);
        return Err(Unavailable("a schema inside data/"));
    }
    let Ok(path) = app.rel().join_rel(rel) else {
        traced(None);
        return Err(Unavailable("a schema path too long"));
    };
    let inside = |resolved: &Ref| {
        resolved.source() == app.source()
            && resolved
                .rel()
                .below(app.rel())
                .is_some_and(|below| !in_data(&below))
    };
    let read = store::read(ctx, root, &path, crate::limits::READ, &inside);
    traced(read.as_ref().ok().map(|read| read.revision.clone()));
    let read = read.map_err(|_| Unavailable("a schema that cannot be read"))?;
    serde_json::from_slice(&read.bytes).map_err(|_| Unavailable("a schema that is not JSON"))
}

/// Resolves the `$ref`s of one app's schemas to files in its folder.
struct AppFiles {
    ctx: Ctx,
    root: Arc<Root>,
    app: Ref,
    trace: Arc<Trace>,
}

impl Retrieve for AppFiles {
    fn retrieve(
        &self,
        uri: &Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        let rel = uri
            .as_str()
            .strip_prefix(BASE)
            .filter(|rest| !rest.contains(['?', '#']))
            .and_then(percent_decode)
            .and_then(|path| Rel::parse(&path).ok())
            .ok_or(Unavailable("a $ref outside the app folder"))?;
        Ok(read_document(
            &self.ctx,
            &self.root,
            &self.app,
            &rel,
            &self.trace,
        )?)
    }
}

#[cfg(test)]
thread_local! {
    static COMPILED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times this thread asked for a schema to be compiled.
#[cfg(test)]
pub(crate) fn compiled() -> u64 {
    COMPILED.with(std::cell::Cell::get)
}

/// Compiles the schema at `schema`, relative to the app folder whose
/// resolved Ref is `app`. None when it is unavailable.
///
/// A request that is stopped answers the stop, never that the schema is
/// unavailable: that would tell a file read-only, or valid, by a schema
/// nothing read.
pub(crate) fn compile(
    ctx: &Ctx,
    root: &Arc<Root>,
    app: &Ref,
    schema: &Rel,
) -> Result<Option<Validator>, Stop> {
    Ok(compile_traced(ctx, root, app, schema)?.0)
}

/// [`compile`], and the revision of what it read: a text that names each
/// document read, in rel order, with the revision of its bytes or that
/// they could not be read, and whether the schema compiled. Two
/// compilations that read the same bytes compile the same.
fn compile_traced(
    ctx: &Ctx,
    root: &Arc<Root>,
    app: &Ref,
    schema: &Rel,
) -> Result<(Option<Validator>, Revision), Stop> {
    #[cfg(test)]
    COMPILED.with(|n| n.set(n.get() + 1));
    let trace = Arc::new(Trace::default());
    let compiled = read_document(ctx, root, app, schema, &trace)
        .ok()
        .and_then(|document| {
            jsonschema::options()
                .with_draft(Draft::Draft202012)
                .with_base_uri(format!("{BASE}{}", percent_encode(schema.as_str(), b"/")))
                .with_retriever(AppFiles {
                    ctx: ctx.clone(),
                    root: Arc::clone(root),
                    app: app.clone(),
                    trace: Arc::clone(&trace),
                })
                .with_pattern_options(PatternOptions::regex())
                .build(&document)
                .ok()
        });
    if compiled.is_none() {
        // A stop may be why: in the schema's own read, or in the read of a
        // file it refers to, which the compiler tells only as a schema that
        // does not build. Once stopped, a context stays stopped, so this
        // check meets either.
        ctx.check()?;
    }
    let mut read = std::mem::take(&mut *trace.lock().unwrap_or_else(PoisonError::into_inner));
    read.sort();
    let mut text = String::new();
    for (rel, revision) in &read {
        let revision = revision.as_ref().map_or("-", Revision::as_str);
        let _ = writeln!(text, "read {} {revision}", rel.as_str().escape_default());
    }
    text.push_str(if compiled.is_some() {
        "compiled\n"
    } else {
        "unavailable\n"
    });
    Ok((compiled, Revision::of(text.as_bytes())))
}

/// Whether each of a valid manifest's schemas is available, in manifest
/// order.
pub(crate) fn availability(
    ctx: &Ctx,
    root: &Arc<Root>,
    app: &Ref,
    manifest: &Manifest,
) -> Result<Vec<bool>, Stop> {
    manifest
        .schemas
        .iter()
        .map(|mapping| Ok(usable(ctx, root, app, mapping)?.is_some()))
        .collect()
}

fn usable(
    ctx: &Ctx,
    root: &Arc<Root>,
    app: &Ref,
    mapping: &Mapping,
) -> Result<Option<Validator>, Stop> {
    if mapping.in_data {
        return Ok(None);
    }
    compile(ctx, root, app, &mapping.schema)
}

/// The first failure of `value` against `validator`.
pub(crate) fn validate(validator: &Validator, value: &Value) -> Result<(), Rejection> {
    validator
        .validate(value)
        .map_err(|error| Rejection::Schema {
            pointer: error.instance_path().as_str().to_owned(),
            keyword: error.kind().keyword().to_owned(),
        })
}

/// The content check of §5.1 step 2 for a write of `content` to `target` in
/// `root`, or for a delete when `content` is none. Every app whose `data/`
/// holds the target applies its rules: its `.json` files are read-only
/// while its manifest is ignored or their mapped schema is unavailable,
/// and a write must be JSON that satisfies the mapped schema and has the
/// shape the manifest names for the file.
pub(crate) fn guard(
    ctx: &Ctx,
    root: &Arc<Root>,
    target: &Ref,
    content: Option<&[u8]>,
) -> Result<(), Rejection> {
    Memo::default().guard(ctx, root, target, content)
}

/// Whether `rel` lies below a folder named `data` in any spelling, as a
/// file of an app's `data/` does: the cheap test before the apps above it
/// are looked for.
fn below_a_data_folder(rel: &Rel) -> bool {
    let parent = rel.parent().unwrap_or_else(Rel::root);
    parent
        .as_str()
        .split('/')
        .any(|segment| crate::scope::fold(segment) == crate::manifest::DATA)
}

/// What one request has learned while it checks data files: the apps it
/// met, and each schema compiled once. A request that judges many files —
/// `app.state`, `arti_read_many`, `catalog.agents` — keeps one, so an app's
/// manifest is read and each of its schemas compiled once for them all, and
/// every file is judged by the app as the request first met it. A check
/// alone ([`guard`], a read of one file) starts a new one: nothing outlives
/// a request, so a write is always checked against the manifest and the
/// schema on disk.
#[derive(Default)]
pub(crate) struct Memo {
    apps: KnownApps,
    /// By the app's resolved folder and the schema's rel in it: the
    /// validator, none for a schema that was unavailable, and the revision
    /// of what its compilation read. A compile that was stopped is not
    /// kept.
    validators: HashMap<(Ref, Rel), Compiled>,
}

/// A schema as a [`Memo`] compiled it: the validator, none when it was
/// unavailable, and the revision of what its compilation read.
type Compiled = (Option<Rc<Validator>>, Revision);

impl Memo {
    /// The app at `rel`, as this memo first met it; none when no app is
    /// there.
    pub(crate) fn app(
        &mut self,
        ctx: &Ctx,
        root: &Root,
        rel: &Rel,
    ) -> Result<Option<Rc<KnownApp>>, FsError> {
        self.apps.at(ctx, root, rel)
    }

    /// [`usable`], compiled once for this memo.
    fn usable(
        &mut self,
        ctx: &Ctx,
        root: &Arc<Root>,
        app: &Ref,
        mapping: &Mapping,
    ) -> Result<Option<Rc<Validator>>, Stop> {
        Ok(self
            .compiled(ctx, root, app, mapping)?
            .and_then(|(validator, _)| validator))
    }

    /// The schema `mapping` names in the app at `app`, compiled once for
    /// this memo, and the revision of what its compilation read; none for a
    /// schema inside `data/`, which is never read.
    fn compiled(
        &mut self,
        ctx: &Ctx,
        root: &Arc<Root>,
        app: &Ref,
        mapping: &Mapping,
    ) -> Result<Option<Compiled>, Stop> {
        if mapping.in_data {
            return Ok(None);
        }
        let key = (app.clone(), mapping.schema.clone());
        if let Some(known) = self.validators.get(&key) {
            return Ok(Some(known.clone()));
        }
        let (validator, read) = compile_traced(ctx, root, app, &mapping.schema)?;
        let compiled = (validator.map(Rc::new), read);
        self.validators.insert(key, compiled.clone());
        Ok(Some(compiled))
    }

    /// What [`Memo::conforms`] judges the file at `target` by, besides its
    /// bytes, as the revision of a text that names it: each app whose
    /// `data/` holds the file, where its folder resolved, the revision of
    /// its manifest and its state, and for each schema its manifest maps to
    /// the file, what its compilation read. Two judgements of the same
    /// bytes on the same basis agree, so what one learned may stand for
    /// the other (`store::Known`). None when the apps cannot be read now:
    /// such a judgement is not kept. A request that is stopped answers the
    /// stop.
    pub(crate) fn basis(
        &mut self,
        ctx: &Ctx,
        root: &Arc<Root>,
        target: &Ref,
    ) -> Result<Option<Revision>, Stop> {
        let owners = match self.apps.data_owners(ctx, root, target.rel()) {
            Ok(owners) => owners,
            Err(FsError::Stopped(stop)) => return Err(stop),
            Err(_) => return Ok(None),
        };
        let mut text = String::new();
        for Owner { folder, below, .. } in &owners {
            let manifest = folder.manifest();
            let revision = folder.revision().map_or("-", Revision::as_str);
            let _ = writeln!(
                text,
                "app {} {revision} {:?}",
                folder.resolved().to_string().escape_default(),
                manifest.state
            );
            if manifest.state != State::Valid {
                continue;
            }
            let Some(mapping) = manifest.schema_for(below.as_str()) else {
                continue;
            };
            let read = self
                .compiled(ctx, root, folder.resolved(), mapping)?
                .map(|(_, read)| read);
            let _ = writeln!(
                text,
                "schema {} {}",
                mapping.schema.as_str().escape_default(),
                read.as_ref().map_or("-", Revision::as_str)
            );
        }
        Ok(Some(Revision::of(text.as_bytes())))
    }

    /// [`guard`], by what this memo knows.
    pub(crate) fn guard(
        &mut self,
        ctx: &Ctx,
        root: &Arc<Root>,
        target: &Ref,
        content: Option<&[u8]>,
    ) -> Result<(), Rejection> {
        let json = target.rel().name().is_some_and(is_json);
        // An outbox holds its files alone (`spec/format.md` §3.5): a write
        // of any other path in it is refused, whatever its name.
        if !json && (content.is_none() || !below_a_data_folder(target.rel())) {
            return Ok(());
        }
        let owners = self
            .apps
            .data_owners(ctx, root, target.rel())
            .map_err(Rejection::Fs)?;
        if content.is_some()
            && owners.iter().any(|Owner { folder, below, .. }| {
                folder.manifest().state == State::Valid
                    && folder.manifest().stray_in_outbox(below.as_str())
            })
        {
            return Err(Rejection::ReadOnly);
        }
        if !json || owners.is_empty() {
            return Ok(());
        }
        let mut validators = Vec::new();
        let mut shapes = Vec::new();
        for Owner { folder, below, .. } in &owners {
            let manifest = folder.manifest();
            if manifest.state == State::Ignored {
                return Err(Rejection::ReadOnly);
            }
            if let Some(mapping) = manifest.schema_for(below.as_str()) {
                let validator = self
                    .usable(ctx, root, folder.resolved(), mapping)
                    .map_err(|stop| Rejection::Fs(FsError::Stopped(stop)))?
                    .ok_or(Rejection::ReadOnly)?;
                validators.push(validator);
            }
            shapes.extend(shaped(manifest, below));
        }
        let Some(content) = content else {
            return Ok(());
        };
        let value = parse_json(content)?;
        for validator in &validators {
            validate(validator, &value)?;
        }
        for (shape, name) in shapes {
            crate::shape::check(shape, name, &value)?;
        }
        Ok(())
    }

    /// Whether `value`, the content of the file at `target`, satisfies
    /// every available schema that the apps whose `data/` holds it map to
    /// it, and has the shape their manifests name for it as a reader
    /// judges it ([`crate::shape::check_read`]), by what this memo knows;
    /// what cannot be judged conforms. For a read's `state`. A request that is stopped judges nothing: it
    /// answers the stop.
    pub(crate) fn conforms(
        &mut self,
        ctx: &Ctx,
        root: &Arc<Root>,
        target: &Ref,
        value: &Value,
    ) -> Result<bool, Stop> {
        let owners = match self.apps.data_owners(ctx, root, target.rel()) {
            Ok(owners) => owners,
            Err(FsError::Stopped(stop)) => return Err(stop),
            Err(_) => return Ok(true),
        };
        for Owner { folder, below, .. } in &owners {
            let manifest = folder.manifest();
            if manifest.state != State::Valid {
                continue;
            }
            if shaped(manifest, below)
                .is_some_and(|(shape, name)| crate::shape::check_read(shape, name, value).is_err())
            {
                return Ok(false);
            }
            let Some(mapping) = manifest.schema_for(below.as_str()) else {
                continue;
            };
            let validator = self.usable(ctx, root, folder.resolved(), mapping)?;
            if validator.is_some_and(|validator| !validator.is_valid(value)) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// The shape `manifest` names for the file at `below`, its rel below the
/// app's `data/`, with the file's name (`spec/format.md` §3.5).
pub(crate) fn shaped<'a>(manifest: &Manifest, below: &'a Rel) -> Option<(Shape, &'a str)> {
    let shape = manifest.shape_for(below.as_str())?;
    Some((shape, below.name()?))
}

/// Whether an app keeps `target` read-only (`spec/api.md` §5, `forbidden`
/// with `read_only`): it lies in the `data/` of an app whose manifest is
/// ignored, or it is a `.json` file there whose mapped schema is
/// unavailable. What cannot be read is not judged so. A stop is neither
/// answer: a request that it kept from reading the app has not learned
/// which it is, and saying that the file is not read-only would send its
/// caller to ask for a grant that does not let it write.
pub(crate) fn read_only(ctx: &Ctx, root: &Arc<Root>, target: &Ref) -> Result<bool, Stop> {
    let owners = match catalog::data_owners(ctx, root, target.rel()) {
        Ok(owners) => owners,
        Err(FsError::Stopped(stop)) => return Err(stop),
        Err(_) => return Ok(false),
    };
    if owners
        .iter()
        .any(|owner| owner.folder.manifest().state == State::Ignored)
    {
        return Ok(true);
    }
    match guard(ctx, root, target, None) {
        Err(Rejection::ReadOnly) => Ok(true),
        Err(Rejection::Fs(FsError::Stopped(stop))) => Err(stop),
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests;
