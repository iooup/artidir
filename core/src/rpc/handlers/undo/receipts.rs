//! Which files a selection wrote are an app's receipts, gathered once for
//! a call before it judges or writes any file (`spec/refs-and-storage.md`
//! §8, decision 49): a receipts file put back would have the outbox file
//! its run took wait again, and be carried out a second time.
//!
//! A record holds the Ref a write resolved to, so a receipts file is found
//! by where each app's named path resolves now, whatever links lie on the
//! way, and not by its text alone. Every app of each source the selection
//! wrote in counts, and so does each manifest as it was before the
//! selection changed it.

use super::super::{Result, fs_error, open_source};
use crate::catalog::{self, ArtifactKind, Owner};
use crate::fsroot::{Bounds, FsError, Root};
use crate::history::{History, Touched};
use crate::limits::{self, Limit};
use crate::manifest::{self, Manifest, State};
use crate::policy::Op;
use crate::refs::{Ref, Rel, SourceId};
use crate::rpc::dispatch::Call;
use crate::rpc::error::{RpcError, Why};
use crate::shape::Shape;
use std::collections::{HashMap, HashSet};

/// What an app's manifest says of the files a selection wrote.
pub(super) enum Kind {
    /// The receipts file of an app.
    Receipts,
    /// Not to be put back: why.
    Refused(RpcError),
}

/// The receipts files of the apps of the sources a selection wrote in.
pub(super) struct Receipts {
    /// Each named receipts file, as its path reads and where it resolves.
    files: HashSet<Ref>,
    /// The `data/` folders of apps whose manifest is ignored, where every
    /// write is refused as read-only, and so of a manifest the selection
    /// changed that history no longer holds.
    unread: Vec<Ref>,
    /// The sources whose apps could not all be read, and why.
    unknown: HashMap<SourceId, RpcError>,
}

impl Receipts {
    /// The receipts of the apps of each source `touched` names.
    pub(super) fn of(call: &Call<'_>, history: &History, touched: &[Touched]) -> Result<Receipts> {
        let mut receipts = Receipts {
            files: HashSet::new(),
            unread: Vec::new(),
            unknown: HashMap::new(),
        };
        let mut sources: Vec<&Ref> = Vec::new();
        for t in touched {
            if !sources.iter().any(|s| s.source() == t.target.source()) {
                sources.push(&t.target);
            }
        }
        for any in sources {
            let Ok((root, _)) = open_source(call, any) else {
                continue;
            };
            receipts.scan(call, root, any.source())?;
        }
        for t in touched {
            let Ok((root, path)) = open_source(call, &t.target) else {
                continue;
            };
            receipts.owners(call, root, &t.target)?;
            receipts.before(call, history, root, path, t)?;
        }
        Ok(receipts)
    }

    /// What the apps say of `target`: none when it is a file as any other.
    /// `named`, the user named it in `refs`: a receipts file is then put
    /// back as any file is.
    pub(super) fn judge(&self, target: &Ref, named: bool) -> Option<Kind> {
        if self
            .unread
            .iter()
            .any(|data| data.source() == target.source() && target.rel().is_within(data.rel()))
        {
            return Some(Kind::Refused(RpcError::refused(
                Why::ReadOnly,
                Some(target),
                Some(Op::Write),
            )));
        }
        if named {
            return None;
        }
        if self.files.contains(target) {
            return Some(Kind::Receipts);
        }
        self.unknown
            .get(target.source())
            .map(|error| Kind::Refused(error.clone()))
    }

    /// Every app of the source at `root`, within the scan's bounds: when
    /// they stop it, no file of the source is known not to be receipts.
    fn scan(&mut self, call: &Call<'_>, root: &Root, source: &SourceId) -> Result<()> {
        let scan = catalog::scan(call.ctx, root, Bounds::scan())
            .map_err(|e| fs_error(call, e, None, Op::Read))?;
        if scan.truncated {
            let cap = Limit::new("ScanMaxEntries", limits::SCAN_MAX_ENTRIES);
            self.unknown.insert(
                source.clone(),
                RpcError::too_large(cap, limits::SCAN_MAX_ENTRIES),
            );
        }
        // Each folder is read again as it is now: one that became an app
        // since the walk is one, and one whose manifest is not downloaded,
        // which the walk lists as a plain folder, or that cannot be read,
        // is an app no file of the source is known not to be receipts of.
        let folders =
            |i: &&catalog::Item| matches!(i.kind, ArtifactKind::App | ArtifactKind::Folder);
        for item in scan.items.iter().filter(folders) {
            match catalog::folder(call.ctx, root, item.resolved.rel()) {
                Ok(folder) if folder.is_app() => {
                    self.app(call, root, folder.resolved().rel(), folder.manifest())?;
                }
                // Gone since the walk, or a plain folder.
                Ok(_) | Err(FsError::NotFound) => {}
                Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
                Err(FsError::NotDownloaded) => {
                    let error = RpcError::not_downloaded(&item.target);
                    self.unknown.entry(source.clone()).or_insert(error);
                }
                Err(error) => {
                    let error = fs_error(call, error, Some(&item.target), Op::Read);
                    self.unknown.entry(source.clone()).or_insert(error);
                }
            }
        }
        Ok(())
    }

    /// The apps whose `data/` holds `target` by its path.
    fn owners(&mut self, call: &Call<'_>, root: &Root, target: &Ref) -> Result<()> {
        let owners = catalog::data_owners(call.ctx, root, target.rel())
            .map_err(|e| fs_error(call, e, Some(target), Op::Read))?;
        for Owner { app, folder, below } in owners {
            let manifest = folder.manifest();
            if manifest.shape_for(below.as_str()) == Some(Shape::Receipts) {
                self.files.insert(target.clone());
            }
            self.app(call, root, &app, manifest)?;
        }
        Ok(())
    }

    /// The manifest the selection changed, as it was before: the receipts
    /// it named stay receipts while the undo puts it back.
    fn before(
        &mut self,
        call: &Call<'_>,
        history: &History,
        root: &Root,
        path: &std::path::Path,
        t: &Touched,
    ) -> Result<()> {
        if t.target.rel().name() != Some(manifest::FILE) {
            return Ok(());
        }
        let (Some(before), Some(app)) = (&t.before, t.target.rel().parent()) else {
            return Ok(());
        };
        match history.read(call.ctx, path, &t.target, before) {
            Ok(bytes) => self.app(call, root, &app, &Manifest::parse(&bytes)),
            // What it named is not known: its app's data is not put back.
            Err(_) => self.data(call, root, &app),
        }
    }

    /// What the app at `app`, with `manifest`, names.
    fn app(&mut self, call: &Call<'_>, root: &Root, app: &Rel, manifest: &Manifest) -> Result<()> {
        if manifest.state == State::Ignored {
            return self.data(call, root, app);
        }
        let named = manifest
            .outbox
            .as_ref()
            .and_then(|outbox| outbox.receipts.as_ref());
        let Some(named) = named else {
            return Ok(());
        };
        let Ok(path) = app
            .join(manifest::DATA)
            .and_then(|data| data.join_rel(named))
        else {
            return Ok(());
        };
        self.files
            .insert(Ref::new(root.source().clone(), path.clone()));
        if let Some(resolved) = resolve(call, root, &path)? {
            self.files.insert(resolved);
        }
        Ok(())
    }

    /// The `data/` of the app at `app`, as its path reads and where it
    /// resolves: none of it is put back.
    fn data(&mut self, call: &Call<'_>, root: &Root, app: &Rel) -> Result<()> {
        let Ok(data) = app.join(manifest::DATA) else {
            return Ok(());
        };
        self.unread
            .push(Ref::new(root.source().clone(), data.clone()));
        if let Some(resolved) = resolve(call, root, &data)? {
            self.unread.push(resolved);
        }
        Ok(())
    }
}

/// Where `path` resolves now; for a file that is not there, where its
/// folder resolves, with its name. None when neither can be read.
fn resolve(call: &Call<'_>, root: &Root, path: &Rel) -> Result<Option<Ref>> {
    match root.stat(call.ctx, path) {
        Ok(meta) => return Ok(Some(meta.resolved)),
        Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
        Err(_) => {}
    }
    let (Some(folder), Some(name)) = (path.parent(), path.name()) else {
        return Ok(None);
    };
    match root.stat(call.ctx, &folder) {
        Ok(meta) => Ok(meta.resolved.join(name).ok()),
        Err(FsError::Stopped(stop)) => Err(RpcError::stopped(stop)),
        Err(_) => Ok(None),
    }
}
