//! `catalog.list`, `catalog.apps`, and `catalog.search` (`spec/api.md` §3).
//! Every entry shown is one the caller may list, both as listed and as the
//! object it reaches. `catalog.apps` alone gives an app's tile
//! (`spec/format.md` §3.4), and only what the caller may read, and its
//! inbox (§3.8).

use super::{Result, fs_error, open_source};
use crate::catalog::{self, ArtifactKind, FileKind as ItemFileKind, Item};
use crate::drawing::Light;
use crate::fsroot::{EntryKind, FsError, Listed, Root};
use crate::limits::as_usize;
use crate::limits::{LIST_PAGE_MAX, SEARCH_RESULTS_MAX};
use crate::manifest::{DATA, Issue as ManifestIssue, Severity, State};
use crate::policy::{self, Op};
use crate::refs::{Ref, Rel, SourceId};
use crate::rpc::api::{
    CatalogAppsResult, CatalogListParams, CatalogListResult, CatalogSearchParams,
    CatalogSearchResult, CatalogSearchResultResult, CatalogSearchResultResultManifest,
    CatalogSearchResultResultMatch, DrawnLight, DrawnPart, Entry, EntryManifest, EntryTile,
    FileKind, Issue, IssueSeverity, Kind, ManifestState, TileValue,
};
use crate::rpc::codec::rfc3339;
use crate::rpc::dispatch::{Call, reply};
use crate::rpc::error::RpcError;
use crate::search::{self, Caller, Match};
use crate::store::{self, StoreError};
use crate::tile::Mark;
use serde_json::value::RawValue;
use std::sync::Arc;

/// Where `catalog.apps` looks: the one folder `main:apps`.
pub(super) const APPS: &str = "apps";

/// `catalog.list`: one folder's entries in name order, a page at a time;
/// folders that hold their entry are apps.
pub(super) fn catalog_list(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: CatalogListParams = call.params()?;
    let target = call.parse_ref(&params.r#ref)?;
    let (root, _) = open_source(call, &target)?;
    let max = as_usize::SCAN_MAX_ENTRIES;
    let mut listing = root
        .list(call.ctx, target.rel(), max)
        .map_err(|e| fs_error(call, e, Some(&target), Op::List))?;
    policy::check(call.capability, Op::List, &listing.resolved)
        .map_err(|_| RpcError::forbidden(Some(&target), Some(Op::List)))?;
    let resolved = listing.resolved.clone();
    let overlay = super::propose::overlay_listing(call, &resolved, &mut listing)?;
    let made = |name: &str| overlay.as_ref().is_some_and(|o| o.made.contains(name));
    let page = usize::try_from(params.limit.unwrap_or(LIST_PAGE_MAX).min(LIST_PAGE_MAX))
        .unwrap_or(usize::MAX);
    let (entries, cursor) = paged(&listing.entries, params.cursor.as_deref(), page, |listed| {
        let Ok(named) = target.join(&listed.name) else {
            return Ok(None);
        };
        if !may_list(call, &named) {
            return Ok(None);
        }
        if made(&listed.name) && listed.kind == EntryKind::Folder {
            // A folder a proposed create would make: the disk has none.
            let Ok(resolved) = resolved.join(&listed.name) else {
                return Ok(None);
            };
            return Ok(Some(entry(&Item {
                target: named,
                resolved,
                name: listed.name.clone(),
                kind: ArtifactKind::Folder,
                file_kind: None,
                size: None,
                modified: listed.modified,
                manifest: None,
            })));
        }
        let item = catalog::describe(call.ctx, root, &target, listing.resolved.rel(), listed)
            .map_err(|e| fs_error(call, e, Some(&target), Op::List))?;
        Ok(item
            .filter(|item| may_list(call, &item.resolved))
            .map(|item| entry(&item)))
    })?;
    // `truncated` says the folder held more than the listing took
    // (`ScanMaxEntries`); another page is the cursor's to say.
    reply(&CatalogListResult {
        cursor,
        entries,
        truncated: listing.truncated,
    })
}

/// One page of a listing's entries in name order: those after the name
/// `after` that `take` keeps, as it gives them, at most `page`. The
/// cursor is the name of a page's last entry when another follows it, so
/// the next page begins after it; none on the last page.
pub(super) fn paged<T>(
    entries: &[Listed],
    after: Option<&str>,
    page: usize,
    mut take: impl FnMut(&Listed) -> Result<Option<T>>,
) -> Result<(Vec<T>, Option<String>)> {
    let mut kept = Vec::new();
    let mut last: Option<&str> = None;
    for listed in entries {
        if after.is_some_and(|after| listed.name.as_str() <= after) {
            continue;
        }
        let Some(item) = take(listed)? else {
            continue;
        };
        if kept.len() == page {
            return Ok((kept, last.map(str::to_owned)));
        }
        last = Some(&listed.name);
        kept.push(item);
    }
    Ok((kept, None))
}

/// `catalog.apps`: the apps directly inside `main:apps/`.
pub(super) fn catalog_apps(call: &Call<'_>) -> Result<Box<RawValue>> {
    let (root, apps, truncated) = main_apps(call)?;
    let mut entries = Vec::new();
    for item in &apps {
        let mut entry = entry(item);
        let (tile, values) = tile(call, root, item)?;
        entry.tile = tile;
        entry.drawing = drawing(item, values.as_deref());
        entry.inbox = super::inbox::entry_inbox(call, root, item)?;
        entries.push(entry);
    }
    reply(&CatalogAppsResult { entries, truncated })
}

/// The apps directly inside `main:apps/` that the caller may list, as
/// listed and as each resolves, in name order, at most `ListPageMax`, with
/// the open root of `main` and whether there were more: what
/// `catalog.apps` lists, and `catalog.waiting` gathers from.
pub(super) fn main_apps<'d>(call: &Call<'d>) -> Result<(&'d Arc<Root>, Vec<Item>, bool)> {
    let apps = Ref::new(
        SourceId::main(),
        Rel::parse(APPS).map_err(|_| call.internal("the apps folder's rel"))?,
    );
    let (root, _) = open_source(call, &apps)?;
    let max = as_usize::SCAN_MAX_ENTRIES;
    let listing = match root.list(call.ctx, apps.rel(), max) {
        Ok(listing) => listing,
        Err(FsError::NotFound | FsError::NotAFolder) => return Ok((root, Vec::new(), false)),
        Err(error) => return Err(fs_error(call, error, Some(&apps), Op::List)),
    };
    let cap = as_usize::LIST_PAGE_MAX;
    let mut items = Vec::new();
    let mut truncated = listing.truncated;
    for listed in &listing.entries {
        let item = catalog::describe(call.ctx, root, &apps, listing.resolved.rel(), listed)
            .map_err(|e| fs_error(call, e, Some(&apps), Op::List))?;
        let Some(item) = item.filter(|i| i.kind == ArtifactKind::App) else {
            continue;
        };
        if !may_list(call, &item.target) || !may_list(call, &item.resolved) {
            continue;
        }
        if items.len() == cap {
            truncated = true;
            break;
        }
        items.push(item);
    }
    Ok((root, items, truncated))
}

/// What the tile of the app `item` gives now (`spec/format.md` §3.4): the
/// Ref of the file its manifest names, as listed, and the line, the count,
/// and the values of the shape that file holds; and beside it the values as
/// the file gives them, for the app's drawing. None when the app has no
/// tile, or the caller may not read the file: a line is content, so a
/// listing shows no more than a read would. A file that cannot be read, or
/// that reaches outside the app folder, gives a tile with none of them.
fn tile(
    call: &Call<'_>,
    root: &Root,
    item: &Item,
) -> Result<(Option<EntryTile>, Option<Vec<Mark>>)> {
    let Some(tile) = item.manifest.as_ref().and_then(|m| m.tile.as_ref()) else {
        return Ok((None, None));
    };
    let may_read = |target: &Ref| policy::check(call.capability, Op::Read, target).is_ok();
    let file = item
        .target
        .join(DATA)
        .and_then(|data| data.join_rel(&tile.file));
    let Some(file) = file.ok().filter(|file| may_read(file)) else {
        return Ok((None, None));
    };
    let app = &item.resolved;
    let inside = |resolved: &Ref| {
        resolved.source() == app.source()
            && resolved.rel().is_within(app.rel())
            && may_read(resolved)
    };
    let shown = match store::read(
        call.ctx,
        root,
        file.rel(),
        crate::limits::TILE_FILE,
        &inside,
    ) {
        Ok(read) => crate::tile::shown(tile, &read.bytes),
        Err(StoreError::Fs(FsError::Stopped(stop))) => return Err(RpcError::stopped(stop)),
        Err(_) => crate::tile::Shown::default(),
    };
    let (shape, values) = shown.drawn.map_or((None, None), |drawn| {
        let values = drawn.values.iter().map(|mark| TileValue {
            new: mark.new.then_some(true),
            value: mark.value,
        });
        (Some(drawn.shape.to_owned()), Some(values.collect()))
    });
    let tile = EntryTile {
        count: shown.count,
        line: shown.line,
        r#ref: file.to_string(),
        shape,
        values,
    };
    Ok((Some(tile), shown.values))
}

/// The drawing the manifest of the app `item` holds for its icon
/// (`spec/format.md` §3.10), each part lit as `values` light it now. None
/// without one.
fn drawing(item: &Item, values: Option<&[Mark]>) -> Option<Vec<DrawnPart>> {
    let parts = &item.manifest.as_ref()?.drawing;
    let drawn = parts.iter().map(|part| {
        let (light, strength) = part.lit(values);
        DrawnPart {
            d: part.path.clone(),
            light: match light {
                Light::Lit | Light::Dim => DrawnLight::Lit,
                Light::Amber => DrawnLight::Amber,
                Light::Cut => DrawnLight::Cut,
                Light::Clear => DrawnLight::Clear,
            },
            line: part.line,
            strength: (strength < 1.0).then_some(strength),
        }
    });
    (!parts.is_empty()).then(|| drawn.collect())
}

/// `catalog.search`: names, manifest text, and tags, and contents on
/// request, in every source the caller may list.
pub(super) fn catalog_search(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: CatalogSearchParams = call.params()?;
    let roots = listable_roots(call);
    let list = |item: &Item| may_list(call, &item.target) && may_list(call, &item.resolved);
    let read = |target: &Ref| policy::check(call.capability, Op::Read, target).is_ok();
    let limit = usize::try_from(
        params
            .limit
            .unwrap_or(SEARCH_RESULTS_MAX)
            .min(SEARCH_RESULTS_MAX),
    )
    .unwrap_or(usize::MAX);
    let (hits, truncated) = search::search(
        call.ctx,
        &call.dispatcher.index,
        &roots,
        &params.query,
        limit,
        params.content.unwrap_or(false),
        &Caller {
            may_list: &list,
            may_read: &read,
        },
    )
    .map_err(|e| fs_error(call, e, None, Op::List))?;
    let results = hits
        .into_iter()
        .map(|hit| {
            let entry = entry(&hit.item);
            CatalogSearchResultResult {
                file_kind: entry.file_kind,
                kind: entry.kind,
                line: hit.line,
                manifest: entry.manifest.map(|m| CatalogSearchResultResultManifest {
                    accent: m.accent,
                    icon: m.icon,
                    issues: m.issues,
                    state: m.state,
                }),
                r#match: Some(match hit.matched {
                    Match::Name => CatalogSearchResultResultMatch::Name,
                    Match::Content => CatalogSearchResultResultMatch::Content,
                }),
                modified: entry.modified,
                name: entry.name,
                r#ref: entry.r#ref,
                score: Some(hit.score),
                size: entry.size,
                snippet: hit.snippet,
                tile: None,
                drawing: None,
                inbox: None,
            }
        })
        .collect();
    reply(&CatalogSearchResult { results, truncated })
}

pub(super) fn may_list(call: &Call<'_>, target: &Ref) -> bool {
    policy::check(call.capability, Op::List, target).is_ok()
}

/// The sources the caller may list, each followed so that its index
/// snapshot stays fresh from now on where the system has a stream; a source
/// that cannot be followed ages instead.
pub(super) fn listable_roots(call: &Call<'_>) -> Vec<Arc<crate::fsroot::Root>> {
    let roots: Vec<Arc<crate::fsroot::Root>> = call
        .sources
        .iter()
        .filter(|s| {
            call.capability
                .grants
                .iter()
                .any(|g| g.source == s.id && g.ops.contains(Op::List))
        })
        .filter_map(|s| s.root.clone())
        .collect();
    for root in &roots {
        let _ = call.dispatcher.watch.follow(root);
    }
    roots
}

/// An item as the API's `Entry`.
pub(crate) fn entry(item: &Item) -> Entry {
    Entry {
        file_kind: item.file_kind.map(file_kind),
        kind: kind(item.kind),
        manifest: item.manifest.as_ref().map(|m| EntryManifest {
            accent: m.accent.clone(),
            icon: m.icon.clone(),
            issues: Some(m.issues.iter().map(issue).collect()),
            state: Some(state(m.state)),
        }),
        modified: item.modified.map(rfc3339),
        name: item.name.clone(),
        r#ref: item.target.to_string(),
        size: item.size,
        drawing: None,
        tile: None,
        inbox: None,
    }
}

pub(crate) fn kind(kind: ArtifactKind) -> Kind {
    match kind {
        ArtifactKind::File => Kind::File,
        ArtifactKind::Folder => Kind::Folder,
        ArtifactKind::App => Kind::App,
    }
}

fn file_kind(kind: ItemFileKind) -> FileKind {
    match kind {
        ItemFileKind::Markdown => FileKind::Markdown,
        ItemFileKind::Html => FileKind::Html,
        ItemFileKind::Image => FileKind::Image,
        ItemFileKind::Json => FileKind::Json,
        ItemFileKind::Text => FileKind::Text,
        ItemFileKind::Pdf => FileKind::Pdf,
        ItemFileKind::Other => FileKind::Other,
    }
}

pub(crate) fn state(state: State) -> ManifestState {
    match state {
        State::Valid => ManifestState::Valid,
        State::Absent => ManifestState::Absent,
        State::Ignored => ManifestState::Ignored,
    }
}

pub(crate) fn issue(issue: &ManifestIssue) -> Issue {
    Issue {
        at: issue.at.clone(),
        url: issue.url.clone(),
        code: issue.code.to_owned(),
        severity: match issue.severity {
            Severity::Error => IssueSeverity::Error,
            Severity::Warning => IssueSeverity::Warning,
            Severity::Advisory => IssueSeverity::Advisory,
        },
    }
}
