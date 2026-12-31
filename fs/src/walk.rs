//! A bounded walk of a folder tree (`Root::walk`): breadth first, each
//! folder listed once with its entries by name, never through a symlink.
//! Every walk of a tree in the core goes through it, so each stops at the
//! same bounds (`spec/limits.md`: `ScanMaxDepth`, `ScanMaxEntries`) and
//! each listing is checked where it resolves (`spec/capabilities.md` §2).
//!
//! The walk decides what is listed and when it stops; its caller decides
//! what a folder's entries mean, what a folder that cannot be listed
//! means, and what it reports, since those differ from one walk to the
//! next. Each folder listed is given still open, so that its caller reads
//! the folder's files in it (`Root::open_file_in`) and resolves no folder
//! above them again.

use super::Check;
use super::{EntryKind, FsError, Listing, OpenDir, Root};
use artidir_base::limits::as_usize;
use artidir_base::refs::{Ref, Rel};
use std::collections::VecDeque;

/// How far a walk goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    /// The levels listed: the start is level 0, and no folder this many
    /// levels below it, or deeper, is reached.
    pub depth: usize,
    /// The entries listed in all, across every folder; hidden ones are not
    /// counted, and neither are a refused folder's, which is not listed.
    pub entries: usize,
}

impl Bounds {
    /// `ScanMaxDepth` levels and `ScanMaxEntries` entries: every walk's.
    pub fn scan() -> Bounds {
        Bounds {
            depth: as_usize::SCAN_MAX_DEPTH,
            entries: as_usize::SCAN_MAX_ENTRIES,
        }
    }
}

/// One folder a walk reached.
#[derive(Debug)]
pub struct Reached {
    /// The folder as the walk reached it: the start, or the rel of a folder
    /// reached before joined with a name listed in it.
    pub rel: Rel,
    /// Its entries, sorted by name bytes, without symlinks unless the walk
    /// keeps them; or why it was not listed, in which case nothing below
    /// it is reached.
    pub listing: Result<Listing, Unlisted>,
    /// The folder listed, still open, where the listing resolved; none
    /// when it was not listed. It closes when this value is dropped, so
    /// every caller is done with one before it asks for the next and keeps
    /// none: a walk bounds its entries, not the descriptors its caller
    /// holds.
    pub folder: Option<OpenDir>,
}

/// Why a folder a walk reached was not listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlisted {
    /// The walk's entries ran out before its turn, and the walk is
    /// truncated.
    Bound,
    /// The check refused the folder where it resolves.
    Refused,
    /// It could not be opened or listed. A stop ends the walk.
    Failed(FsError),
}

/// A breadth-first walk of the tree at a rel, from `Root::walk`.
pub struct Walk<'a> {
    root: &'a Root,
    ctx: &'a dyn Check,
    allow: &'a dyn Fn(&Ref) -> bool,
    depth: usize,
    links: bool,
    queue: VecDeque<(Rel, usize)>,
    /// The entries the walk may still list.
    left: usize,
    /// The folders the last one reached added to the queue, for `prune`.
    added: usize,
    truncated: bool,
}

impl Root {
    /// Walks the tree at `start`, breadth first, within `bounds`. The start
    /// is followed through an in-root symlink; below it, an entry that is a
    /// symlink is never entered and, unless the walk keeps links, never
    /// given. Each folder is checked where it resolves with `allow` before
    /// it is listed: one it refuses is reached and not listed.
    pub fn walk<'a>(
        &'a self,
        ctx: &'a dyn Check,
        start: &Rel,
        bounds: Bounds,
        allow: &'a dyn Fn(&Ref) -> bool,
    ) -> Walk<'a> {
        Walk {
            root: self,
            ctx,
            allow,
            depth: bounds.depth,
            links: false,
            queue: VecDeque::from([(start.clone(), 0)]),
            left: bounds.entries,
            added: 0,
            truncated: bounds.depth == 0,
        }
    }
}

impl Walk<'_> {
    /// Gives the symlinks in each listing too, never entered: for a walk
    /// that describes them, as the catalog's scan does.
    pub fn keeping_links(mut self) -> Self {
        self.links = true;
        self
    }

    /// Whether the walk left something out: a folder past its depth, a
    /// folder not listed or listed only in part when its entries ran out,
    /// or a stop. A refused folder or one that cannot be listed is not
    /// counted: the walk left out nothing it could have given.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// Leaves out the folders below the one `next` gave last.
    pub fn prune(&mut self) {
        let kept = self.queue.len().saturating_sub(self.added);
        self.queue.truncate(kept);
        self.added = 0;
    }

    /// The next folder, breadth first; none when the walk is over.
    #[expect(
        clippy::should_implement_trait,
        reason = "a caller prunes between steps, which a `for` loop over the walk would not let it do"
    )]
    pub fn next(&mut self) -> Option<Reached> {
        if self.depth == 0 {
            return None;
        }
        let (rel, depth) = self.queue.pop_front()?;
        self.added = 0;
        let (listing, folder) = match self.list(&rel, depth) {
            Ok((listing, folder)) => (Ok(listing), Some(folder)),
            Err(unlisted) => (Err(unlisted), None),
        };
        Some(Reached {
            rel,
            listing,
            folder,
        })
    }

    fn list(&mut self, rel: &Rel, depth: usize) -> Result<(Listing, OpenDir), Unlisted> {
        if self.left == 0 {
            self.truncated = true;
            return Err(Unlisted::Bound);
        }
        let open = self
            .root
            .open_dir(self.ctx, rel)
            .map_err(|e| self.failed(e))?;
        if !(self.allow)(open.resolved()) {
            return Err(Unlisted::Refused);
        }
        let mut listing = self
            .root
            .entries(self.ctx, &open, rel, self.left)
            .map_err(|e| self.failed(e))?;
        self.left = self.left.saturating_sub(listing.entries.len());
        self.truncated |= listing.truncated;
        if !self.links {
            listing.entries.retain(|entry| !entry.symlink);
        }
        for entry in &listing.entries {
            if entry.symlink || entry.kind != EntryKind::Folder {
                continue;
            }
            if depth + 1 >= self.depth {
                self.truncated = true;
                continue;
            }
            if let Ok(child) = rel.join(&entry.name) {
                self.queue.push_back((child, depth + 1));
                self.added += 1;
            }
        }
        Ok((listing, open))
    }

    /// A folder that failed: a stop ends the walk, which is then truncated.
    fn failed(&mut self, error: FsError) -> Unlisted {
        if let FsError::Stopped(_) = error {
            self.queue.clear();
            self.truncated = true;
        }
        Unlisted::Failed(error)
    }
}

#[cfg(test)]
mod tests;
