//! `app.create` (`spec/api.md` §3): a new app folder — its manifest and
//! its files — checked before anything is staged, for the caps of
//! `spec/limits.md` and for names a filesystem may take for one, then
//! staged whole, published under a free name with a no-replace rename, and
//! recorded in history as created. It never replaces anything.

use super::guest::{app_contract, app_holds};
use super::{Form, Result, allow, fs_error, open_source, recording, store_error};
use crate::catalog;
use crate::fsroot::{FsError, OpenDir, Root};
use crate::limits::{self, CREATE_APP_MAX_BYTES, CREATE_APP_MAX_FILES};
use crate::manifest::{DATA, DEFAULT_ENTRY, FILE as MANIFEST};
use crate::policy::{self, Makes, Op};
use crate::refs::{Ref, Rel, SourceId};
use crate::report;
use crate::rpc::api::{AppCreateParams, AppCreateResult, Issue};
use crate::rpc::dispatch::{Call, reply};
use crate::rpc::error::RpcError;
use crate::schema;
use crate::scope::fold;
use crate::store::{self, Allow, Change, Keeper, Op as StoreOp, Revision, Stage, StoreError};
use crate::templates;
use serde_json::value::RawValue;
use std::path::Path;
use std::sync::Arc;

/// Where `app.create` makes apps: `main:apps`.
const APPS: &str = "apps";
/// The longest slug, in bytes.
const SLUG_MAX_BYTES: usize = 48;
/// How many suffixed names are tried before giving up.
const NAMES_TRIED: usize = 1000;

/// A folder name from an app's name: lowercase ASCII letters and digits,
/// runs of anything else as one `-`, at most 48 bytes, `app` when nothing
/// is left.
pub(crate) fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    slug.truncate(SLUG_MAX_BYTES);
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "app".to_owned()
    } else {
        slug.to_owned()
    }
}

/// `slug`, then `slug-2`, `slug-3`, …
fn names(slug: &str) -> impl Iterator<Item = String> + '_ {
    std::iter::once(slug.to_owned()).chain((2..=NAMES_TRIED).map(move |n| format!("{slug}-{n}")))
}

/// Whether a rel names a manifest, in any spelling.
fn is_manifest(rel: &Rel) -> bool {
    rel.name().is_some_and(|n| fold(n) == fold(MANIFEST))
}

/// The folder `apps` of `root`, made when it is absent. The store makes it,
/// as it makes every folder in a source, and syncs its entry before the
/// app is published into it; the check on the new app's folder covers it.
fn folder_or_new(call: &Call<'_>, root: &Root, apps: &Ref) -> Result<OpenDir> {
    store::ensure_folder(call.ctx, root, apps.rel(), &|_| true).map_err(|e| match e {
        StoreError::Fs(error) => fs_error(call, error, None, Op::Create),
        other => super::store_error(call, other, apps, Op::Create, None),
    })?;
    root.open_dir(call.ctx, apps.rel())
        .map_err(|e| fs_error(call, e, None, Op::Create))
}

/// Records each file of a published app as created (`spec/refs-and-storage.md`
/// §8: a create is recorded without bytes).
fn record_created(call: &Call<'_>, path: &Path, files: &[(Ref, Revision)]) {
    let Some(history) = &call.dispatcher.history else {
        return;
    };
    let keeper = recording(history, call, path);
    for (target, revision) in files {
        keeper.record(
            call.ctx,
            &Change {
                op: StoreOp::Create,
                target,
                before: None,
                after: Some(revision),
                kept: None,
            },
        );
    }
}

/// A new app's contents, each file with where the request named it.
struct NewFolder {
    manifest: String,
    /// Each file, and the JSON Pointer of its name in the params; none
    /// for a template's.
    files: Vec<(Rel, Vec<u8>, Option<String>)>,
}

/// A rel as a filesystem may compare it: in any spelling.
fn folded(rel: &Rel) -> String {
    fold(rel.as_str())
}

impl NewFolder {
    fn new(manifest: String) -> NewFolder {
        NewFolder {
            manifest,
            files: Vec::new(),
        }
    }

    /// A template's file, which the request's files replace.
    fn template_file(&mut self, rel: Rel, bytes: Vec<u8>) {
        self.files.push((rel, bytes, None));
    }

    /// A file the request names at `at`, in place of a template's of the
    /// same name in any spelling; `invalid_params` at `at` when another of
    /// the request's has that name.
    fn file(&mut self, rel: Rel, bytes: Vec<u8>, at: String) -> Result<()> {
        let name = folded(&rel);
        if self
            .files
            .iter()
            .any(|(other, _, named)| named.is_some() && folded(other) == name)
        {
            return Err(RpcError::invalid_params(&at, "another file has this name"));
        }
        self.files.retain(|(other, _, _)| folded(other) != name);
        self.files.push((rel, bytes, Some(at)));
        Ok(())
    }

    /// The caps: at most `CreateAppMaxFiles` files, and
    /// `CreateAppMaxBytes` in all. The manifest, the core's own, is not
    /// one of them.
    fn within_caps(&self) -> Result<()> {
        let total: u64 = self
            .files
            .iter()
            .map(|(_, bytes, _)| u64::try_from(bytes.len()).unwrap_or(u64::MAX))
            .fold(0, u64::saturating_add);
        if total > CREATE_APP_MAX_BYTES {
            return Err(RpcError::too_large(limits::CREATE_APP_BYTES, total));
        }
        let entries = u64::try_from(self.files.len()).unwrap_or(u64::MAX);
        if entries > CREATE_APP_MAX_FILES {
            return Err(RpcError::too_large(limits::CREATE_APP_FILES, entries));
        }
        Ok(())
    }

    /// Stages it in the open folder `holder` of the source at `path`, and
    /// publishes it under `slug`, `slug-2`, … that `may` accepts; records
    /// each file as created, and returns the new folder's Ref.
    fn publish(
        &self,
        call: &Call<'_>,
        holder: &OpenDir,
        path: &Path,
        slug: &str,
        may: Allow<'_>,
    ) -> Result<Ref> {
        let parent = holder.resolved();
        let failed = |e: StoreError| match e {
            StoreError::Fs(FsError::Exists) => {
                RpcError::unsupported("no free folder name for the new app")
            }
            other => super::store_error(call, other, parent, Op::Create, None),
        };
        let mut stage = Stage::new(call.ctx, holder).map_err(failed)?;
        let manifest = Rel::parse(MANIFEST).map_err(|_| call.internal("arti.json"))?;
        stage
            .add(call.ctx, &manifest, self.manifest.as_bytes())
            .map_err(failed)?;
        for (rel, bytes, _) in &self.files {
            stage.add(call.ctx, rel, bytes).map_err(failed)?;
        }
        let name = stage.publish(call.ctx, names(slug), may).map_err(failed)?;
        let created = holder
            .resolved()
            .join(&name)
            .map_err(|_| RpcError::invalid_ref())?;
        let mut recorded = vec![(
            created
                .join_rel(&manifest)
                .map_err(|_| RpcError::invalid_ref())?,
            Revision::of(self.manifest.as_bytes()),
        )];
        for (rel, bytes, _) in &self.files {
            let file = created.join_rel(rel).map_err(|_| RpcError::invalid_ref())?;
            recorded.push((file, Revision::of(bytes)));
        }
        record_created(call, path, &recorded);
        call.dispatcher.index.invalidate(created.source());
        Ok(created)
    }
}

/// The bytes of the page `from` names, read as the caller reads a file:
/// an `.html` file, as `guest.open` opens a lone page, under the caller's
/// read grants for the file it resolves to, at most `CreateAppMaxBytes`.
fn page_of(call: &Call<'_>, from: &str) -> Result<Vec<u8>> {
    let page = call.parse_ref(from)?;
    let not_a_page = || RpcError::invalid_params("/from", "not an .html file");
    // The dispatcher checks only what the schema types as a Ref; `from` is
    // checked here, as it would check a Ref the method reads.
    policy::check(call.capability, Op::Read, &page).map_err(|_| call.refused(&page, Op::Read))?;
    if !super::guest::is_page(&page) {
        return Err(not_a_page());
    }
    let (root, _) = open_source(call, &page)?;
    let read = store::read(
        call.ctx,
        root,
        page.rel(),
        limits::CREATE_APP_BYTES,
        &allow(call, Op::Read),
    )
    .map_err(|e| store_error(call, e, &page, Op::Read, None))?;
    if !super::guest::is_page(&read.resolved) {
        return Err(not_a_page());
    }
    Ok(read.bytes)
}

/// `app.create`: a new app folder under `main:apps/`, named from `name`.
pub(super) fn app_create(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: AppCreateParams = call.params()?;
    if params.from.is_some() && params.template.is_some() {
        return Err(RpcError::invalid_params(
            "/from",
            "one of template and from",
        ));
    }
    let template = match &params.template {
        Some(name) => Some(
            serde_json::to_value(name)
                .ok()
                .and_then(|v| v.as_str().and_then(templates::named))
                .ok_or_else(|| RpcError::invalid_params("/template", "not a template"))?,
        ),
        None => None,
    };
    let apps = Ref::new(
        SourceId::main(),
        Rel::parse(APPS).map_err(|_| call.internal("the apps folder"))?,
    );
    let (root, path) = open_source(call, &apps)?;
    let slug = slug(&params.name);
    let first = apps.join(&slug).map_err(|_| RpcError::invalid_ref())?;
    policy::check_create(call.capability, &first, Makes::Folders)
        .map_err(|_| RpcError::forbidden(Some(&first), Some(Op::Create)))?;
    let manifest = templates::manifest(template, &params.name)
        .ok_or_else(|| call.internal("a template's manifest does not parse"))?;
    let mut made = NewFolder::new(manifest);
    // A template's files come first; `files` replace any of the same name.
    for (rel, bytes) in template.iter().flat_map(|t| t.files) {
        let named = templates::named_file(rel, bytes, &params.name);
        let rel = Rel::parse(rel).map_err(|_| call.internal("a template's file"))?;
        if !is_manifest(&rel) {
            made.template_file(rel, named);
        }
    }
    for (i, file) in params.files.iter().flatten().enumerate() {
        let at = |key: &str| format!("/files/{i}/{key}");
        let rel = Rel::parse(&file.file)
            .ok()
            .filter(|r| !r.is_root())
            .ok_or_else(|| RpcError::invalid_params(&at("file"), "not a rel"))?;
        if is_manifest(&rel) {
            // The core writes the manifest itself.
            return Err(RpcError::forbidden(Some(&first), Some(Op::Create)));
        }
        let (text, form) = match (&file.text, &file.base64) {
            (Some(text), None) => (text, Form::Utf8),
            (None, Some(encoded)) => (encoded, Form::Base64),
            _ => {
                return Err(RpcError::invalid_params(
                    &at("file"),
                    "one of text and base64",
                ));
            }
        };
        let bytes = form
            .bytes(text)
            .ok_or_else(|| RpcError::invalid_params(&at("base64"), "not base64"))?;
        if rel.segments().next() == Some(DATA) && rel.name().is_some_and(schema::is_json) {
            schema::parse_json(&bytes).map_err(|e| match e {
                crate::store::Rejection::InvalidJson { offset } => RpcError::invalid_json(offset),
                _ => RpcError::invalid_json(0),
            })?;
        }
        made.file(rel, bytes, at("file"))?;
    }
    // A page becomes the entry, after the caller's files: an `app.html`
    // among them, or the one `arti_create_app` makes of `html`, is refused
    // at `from` as a second file of the name.
    if let Some(from) = &params.from {
        let entry = Rel::parse(DEFAULT_ENTRY).map_err(|_| call.internal("the entry"))?;
        made.file(entry, page_of(call, from)?, "/from".to_owned())?;
    }
    made.within_caps()?;
    let parent = folder_or_new(call, root, &apps)?;
    let capability = call.capability;
    let may = |r: &Ref| policy::check_create(capability, r, Makes::Folders).is_ok();
    let created = made.publish(call, &parent, path, &slug, &may)?;
    // The app is made, so the request's context no longer stops it: the app
    // joins its maker's grants, its issues are read, and the request is
    // answered. A stop here would say that nothing was made, and its caller,
    // asking again, would make a second app. What is left reads the new
    // folder, at most `CreateAppMaxFiles` files, and the consent records.
    let finishing = call.ctx.finishing();
    let call = &Call {
        ctx: &finishing,
        ..*call
    };
    call.dispatcher
        .join_created(call.ctx, call.principal, &created);
    let issues = issues_of(call, root, &created)?;
    reply(&AppCreateResult {
        issues,
        r#ref: created.to_string(),
    })
}

/// The `check` issues of the app at `app`.
pub(super) fn issues_of(call: &Call<'_>, root: &Arc<Root>, app: &Ref) -> Result<Vec<Issue>> {
    let folder = catalog::folder(call.ctx, root, app.rel())
        .map_err(|e| fs_error(call, e, Some(app), Op::Read))?;
    if !folder.is_app() {
        let issues = report::folder_issues(call.ctx, root, app.rel(), &folder)
            .map_err(|e| fs_error(call, e, Some(app), Op::Read))?;
        return Ok(issues.iter().map(super::catalog::issue).collect());
    }
    let contract = app_contract(call, root, &folder, app)?;
    let holds = app_holds(call, root, &folder, app)?;
    let issues = report::app_issues(call.ctx, root, &folder, &contract, &holds)
        .map_err(|e| fs_error(call, e, Some(app), Op::Read))?;
    Ok(issues.iter().map(super::catalog::issue).collect())
}
