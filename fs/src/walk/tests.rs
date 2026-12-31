//! The bounded walk against real folders. Which entries a listing cut at
//! its bound keeps depends on the order the system returns them in, so
//! those tests count; every other order here is the walk's own.

use super::{Bounds, Reached, Unlisted};
use crate::testing::{Cancelled, Scratch, ctx, main_ref, rel};
use crate::{FsError, Root, Stop};
use artidir_base::refs::Ref;

const WIDE: Bounds = Bounds {
    depth: 16,
    entries: 1000,
};

/// Each folder reached: its rel, and its entries' names or why it was not
/// listed.
fn walked(root: &Root, start: &str, bounds: Bounds, allow: &dyn Fn(&Ref) -> bool) -> Vec<String> {
    let ctx = ctx();
    let mut walk = root.walk(&ctx, &rel(start), bounds, allow);
    let mut seen = Vec::new();
    while let Some(reached) = walk.next() {
        seen.push(shown(&reached));
    }
    seen
}

fn shown(reached: &Reached) -> String {
    let what = match &reached.listing {
        Ok(listing) => listing
            .entries
            .iter()
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>()
            .join(","),
        Err(unlisted) => format!("{unlisted:?}"),
    };
    format!("{}: {what}", reached.rel)
}

#[test]
fn a_walk_lists_each_folder_once_breadth_first_and_never_enters_a_link() {
    let s = Scratch::new();
    s.file("root/top/a.md", "a");
    s.file("root/top/b/c.md", "c");
    s.file("root/top/b/d/e.md", "e");
    s.file("root/top/f/g.md", "g");
    s.file("root/top/.hidden/h.md", "h");
    s.symlink("root/top/link", "b");
    s.symlink("root/top/l.md", "a.md");
    let root = s.root();
    let all = |_: &Ref| true;
    assert_eq!(
        walked(&root, "top", WIDE, &all),
        [
            "top: a.md,b,f",
            "top/b: c.md,d",
            "top/f: g.md",
            "top/b/d: e.md",
        ]
    );
    let ctx = ctx();
    let mut walk = root.walk(&ctx, &rel("top"), WIDE, &all).keeping_links();
    let mut seen = Vec::new();
    while let Some(reached) = walk.next() {
        seen.push(shown(&reached));
    }
    assert_eq!(seen[0], "top: a.md,b,f,l.md,link");
    assert_eq!(seen.len(), 4, "a link is given, never entered: {seen:?}");
    assert!(!walk.truncated());
}

#[test]
fn the_start_is_followed_and_each_folder_is_checked_where_it_resolves() {
    let s = Scratch::new();
    s.file("root/real/x/y.md", "y");
    s.file("root/real/z.md", "z");
    s.symlink("root/linked", "real");
    let root = s.root();
    let resolved = std::cell::RefCell::new(Vec::new());
    let outside_x = |r: &Ref| {
        resolved.borrow_mut().push(r.to_string());
        !r.rel().is_within(&rel("real/x"))
    };
    assert_eq!(
        walked(&root, "linked", WIDE, &outside_x),
        ["linked: x,z.md", "linked/x: Refused"]
    );
    assert_eq!(*resolved.borrow(), ["main:real", "main:real/x"]);
    let none = |_: &Ref| false;
    assert_eq!(walked(&root, "linked", WIDE, &none), ["linked: Refused"]);
    let ctx = ctx();
    let mut walk = root.walk(&ctx, &rel("linked"), WIDE, &none);
    walk.next();
    assert!(!walk.truncated(), "a refused folder is not left out");
    let mut walk = root.walk(&ctx, &rel("linked"), WIDE, &outside_x);
    let start = walk.next().unwrap();
    // The folder listed comes still open, where its listing resolved; a
    // refused one comes with none.
    let open = start
        .folder
        .as_ref()
        .map(|folder| folder.resolved().clone());
    assert_eq!(open, Some(main_ref("real")));
    assert_eq!(start.listing.unwrap().resolved, main_ref("real"));
    let refused = walk.next().unwrap();
    assert!(refused.listing.is_err() && refused.folder.is_none());
}

#[test]
fn a_walk_reaches_no_folder_past_its_depth() {
    let s = Scratch::new();
    s.file("root/t/1/2/3/f.md", "f");
    let root = s.root();
    let all = |_: &Ref| true;
    let ctx = ctx();
    let three = Bounds { depth: 3, ..WIDE };
    let mut walk = root.walk(&ctx, &rel("t"), three, &all);
    let mut seen = Vec::new();
    while let Some(reached) = walk.next() {
        seen.push(shown(&reached));
    }
    assert_eq!(seen, ["t: 1", "t/1: 2", "t/1/2: 3"]);
    assert!(walk.truncated());
    let four = Bounds { depth: 4, ..WIDE };
    let mut walk = root.walk(&ctx, &rel("t"), four, &all);
    let mut last = None;
    while let Some(reached) = walk.next() {
        last = Some(shown(&reached));
    }
    assert_eq!(last.as_deref(), Some("t/1/2/3: f.md"));
    assert!(!walk.truncated());
    let none = Bounds { depth: 0, ..WIDE };
    let mut walk = root.walk(&ctx, &rel("t"), none, &all);
    assert!(walk.next().is_none());
    assert!(walk.truncated());
}

#[test]
fn a_walk_lists_no_more_entries_than_its_bound() {
    let s = Scratch::new();
    for name in ["a.md", "b.md", "c/d.md", "e/f.md"] {
        s.file(&format!("root/t/{name}"), "x");
    }
    let root = s.root();
    let all = |_: &Ref| true;
    let ctx = ctx();
    // Six entries: four in t, one in each of its folders.
    let count = |entries: usize| {
        let bounds = Bounds { entries, ..WIDE };
        let mut walk = root.walk(&ctx, &rel("t"), bounds, &all);
        let (mut listed, mut bound) = (0, 0);
        while let Some(reached) = walk.next() {
            match reached.listing {
                Ok(listing) => listed += listing.entries.len(),
                Err(Unlisted::Bound) => bound += 1,
                Err(other) => panic!("{other:?}"),
            }
        }
        (listed, bound, walk.truncated())
    };
    assert_eq!(count(6), (6, 0, false));
    assert_eq!(count(5), (5, 1, true));
    let (listed, _, truncated) = count(3);
    assert_eq!((listed, truncated), (3, true));
}

#[test]
fn prune_leaves_out_what_is_below_the_folder_given_last() {
    let s = Scratch::new();
    s.file("root/t/a/x/y.md", "y");
    s.file("root/t/b/z.md", "z");
    let root = s.root();
    let all = |_: &Ref| true;
    let ctx = ctx();
    let mut walk = root.walk(&ctx, &rel("t"), WIDE, &all);
    let mut seen = Vec::new();
    while let Some(reached) = walk.next() {
        if reached.rel == rel("t/a") {
            walk.prune();
        }
        seen.push(reached.rel.to_string());
    }
    assert_eq!(seen, ["t", "t/a", "t/b"]);
    assert!(
        !walk.truncated(),
        "what a caller prunes is not left out by the walk"
    );
}

#[test]
fn a_folder_that_cannot_be_listed_fails_and_a_stop_ends_the_walk() {
    let s = Scratch::new();
    s.file("root/t/a.md", "a");
    s.file("root/t/b/c.md", "c");
    let root = s.root();
    let all = |_: &Ref| true;
    assert_eq!(
        walked(&root, "gone", WIDE, &all),
        ["gone: Failed(NotFound)"]
    );
    assert_eq!(
        walked(&root, "t/a.md", WIDE, &all),
        ["t/a.md: Failed(NotAFolder)"]
    );
    let stopped = Cancelled;
    let mut walk = root.walk(&stopped, &rel("t"), WIDE, &all);
    let first = walk.next().unwrap();
    assert_eq!(
        first.listing.unwrap_err(),
        Unlisted::Failed(FsError::Stopped(Stop::Cancelled))
    );
    assert!(walk.next().is_none());
    assert!(walk.truncated());
}
