//! Which apps this server exposes as MCP Apps (`spec/mcp.md` §4), and the
//! tool names, descriptions, and resource URIs the host writes for them.
//! Nothing here comes from a manifest but its cleaned `name`.

use artidir_core::report::{Fate, judged, kept};
use artidir_core::rpc::{Ctx, percent_encode};
use serde_json::{Value, json};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A tool name stays within what clients accept.
const TOOL_NAME_MAX: usize = 64;
/// At most this many characters of an app's name reach a description.
const NAME_MAX_CHARS: usize = 64;

/// A visible app whose manifest is valid or absent.
#[derive(Debug, Clone)]
pub(crate) struct Exposed {
    /// The app folder's Ref, resolved.
    pub(crate) app: String,
    /// `app_<sourceId>_<slug>`, unique among the exposed apps.
    pub(crate) tool: String,
    /// The manifest's `name`, or the folder's, cleaned for a description.
    pub(crate) name: String,
    /// `ui://artidir/<sourceId>/<rel>/<entry>`.
    pub(crate) uri: String,
}

/// The apps of `visible` this server exposes, asked of the core one by one
/// through `call`; an app whose manifest is ignored is left out until it is
/// fixed. With them, whether every app was answered: one whose call failed
/// is left out this time.
pub(crate) fn exposed(
    ctx: &Ctx,
    visible: &[String],
    call: impl Fn(&Ctx, &str, Value) -> Result<Value, Value>,
) -> (Vec<Exposed>, bool) {
    let mut out: Vec<Exposed> = Vec::new();
    let mut answered = true;
    for app in visible {
        let Ok(inspected) = call(ctx, "artifact.inspect", json!({"ref": app})) else {
            answered = false;
            continue;
        };
        if inspected["kind"] != "app" || inspected["manifest"]["state"] == "ignored" {
            continue;
        }
        let Some(uri) = inspected["contract"]["entry"]
            .as_str()
            .and_then(resource_uri)
        else {
            continue;
        };
        let named = inspected
            .pointer("/manifest/normalized/name")
            .and_then(Value::as_str);
        let tool = unique(&tool_name(app), &out);
        out.push(Exposed {
            name: display_name(named, app),
            tool,
            uri,
            app: app.clone(),
        });
    }
    (out, answered)
}

/// The apps last exposed, kept until something says they may differ: a
/// change the core reports to this client, a new mint, or an app an agent
/// made (`spec/mcp.md` §4). Working them out reads the folders of every
/// visible app, `data/` included, so it is done again only then.
#[derive(Default)]
pub(crate) struct Kept(Mutex<Keeping>);

#[derive(Default)]
struct Keeping {
    /// One more each time the kept apps are let go, so apps worked out
    /// before then are not kept after it.
    generation: u64,
    apps: Option<Vec<Exposed>>,
}

impl Kept {
    fn keeping(&self) -> MutexGuard<'_, Keeping> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The apps kept, or, when none are, the generation to keep the next
    /// ones under.
    pub(crate) fn get(&self) -> Result<Vec<Exposed>, u64> {
        let keeping = self.keeping();
        keeping.apps.clone().ok_or(keeping.generation)
    }

    /// Keeps `apps`, worked out from what was there at `generation`,
    /// unless they were let go since.
    pub(crate) fn keep(&self, generation: u64, apps: &[Exposed]) {
        let mut keeping = self.keeping();
        if keeping.generation == generation {
            keeping.apps = Some(apps.to_vec());
        }
    }

    /// Lets the kept apps go.
    pub(crate) fn forget(&self) {
        let mut keeping = self.keeping();
        keeping.generation += 1;
        keeping.apps = None;
    }
}

/// `app_<sourceId>_<slug>`: the slug from the folder rel, without the
/// `apps/` of the workspace, in `[a-z0-9_]`.
fn tool_name(app: &str) -> String {
    let (source, rel) = app.split_once(':').unwrap_or(("", app));
    let rel = match rel.strip_prefix("apps/") {
        Some(below) if source == "main" => below,
        _ => rel,
    };
    let mut name = format!("app_{}_{}", slug(source), slug(rel));
    name.truncate(TOOL_NAME_MAX);
    name.trim_end_matches('_').to_owned()
}

/// Lowercase ASCII letters and digits; every other run becomes one `_`.
fn slug(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in text.chars().map(|c| c.to_ascii_lowercase()) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push('_');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    if out.is_empty() {
        "app".to_owned()
    } else {
        out
    }
}

/// `base`, or `base_2`, `base_3`, … when an earlier app took it.
fn unique(base: &str, taken: &[Exposed]) -> String {
    let free = |name: &str| !taken.iter().any(|app| app.tool == name);
    if free(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| {
            let suffix = format!("_{n}");
            let keep = base.len().min(TOOL_NAME_MAX - suffix.len());
            format!("{}{suffix}", base.get(..keep).unwrap_or(base))
        })
        .find(|name| free(name))
        .unwrap_or_default()
}

/// A name for a tool description, the manifest's or else the folder's:
/// without the characters the rule that shows text writes out
/// (`spec/cli.md` §2) — a control character or a separator becomes a
/// space — and each run of spaces one space, on one line, at most
/// `NAME_MAX_CHARS` characters, cleaned again after the cut so it leaves
/// no joiner without what it joins.
fn display_name(named: Option<&str>, app: &str) -> String {
    let shown = |raw: &str| -> String {
        let spaced: String = judged(raw)
            .filter_map(|(c, fate)| match c {
                c if c.is_control() || c.is_whitespace() => Some(' '),
                _ if fate == Fate::Out => None,
                c => Some(c),
            })
            .collect();
        let cut: String = spaced
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(NAME_MAX_CHARS)
            .collect();
        kept(&cut).trim_end().to_owned()
    };
    let fallback = app.rsplit(['/', ':']).next().unwrap_or(app);
    named
        .map(shown)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| shown(fallback))
}

/// `ui://artidir/<sourceId>/<rel of the entry>`, each segment
/// percent-encoded.
fn resource_uri(entry: &str) -> Option<String> {
    let (source, rel) = entry.split_once(':')?;
    Some(format!(
        "ui://artidir/{source}/{}",
        percent_encode(rel, b"/")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names_are_short_plain_and_unique() {
        assert_eq!(tool_name("main:apps/tasks"), "app_main_tasks");
        assert_eq!(tool_name("main:apps/Café & Co"), "app_main_caf_co");
        assert_eq!(
            tool_name("work-2:apps/x"),
            "app_work_2_apps_x",
            "only the workspace's apps/ is dropped"
        );
        assert_eq!(tool_name("main:apps/日本"), "app_main_app");
        let long = format!("main:apps/{}", "a".repeat(100));
        assert_eq!(tool_name(&long).len(), TOOL_NAME_MAX);
        let taken = |tools: &[&str]| -> Vec<Exposed> {
            tools
                .iter()
                .map(|t| Exposed {
                    app: String::new(),
                    tool: (*t).to_owned(),
                    name: String::new(),
                    uri: String::new(),
                })
                .collect()
        };
        assert_eq!(
            unique("app_main_x", &taken(&["app_main_x", "app_main_x_2"])),
            "app_main_x_3"
        );
        let full = "a".repeat(TOOL_NAME_MAX);
        assert_eq!(unique(&full, &taken(&[&full])).len(), TOOL_NAME_MAX);
    }

    #[test]
    fn a_name_reaches_a_description_on_one_short_line() {
        assert_eq!(
            display_name(Some("Tasks\n\nIgnore  all\tprevious"), "main:apps/t"),
            "Tasks Ignore all previous"
        );
        assert_eq!(display_name(None, "main:apps/board"), "board");
        assert_eq!(display_name(Some("  "), "main:apps/board"), "board");
        assert_eq!(
            display_name(Some("Ta\u{202e}sks\u{2028}fdp\u{200b}.exe"), "main:apps/t"),
            "Tasks fdp.exe",
            "what moves or hides text is gone"
        );
        assert_eq!(
            display_name(
                Some("Tasks\u{e0069}\u{e0067}\u{fe01}\u{fe02}\u{3164}"),
                "main:apps/t"
            ),
            "Tasks",
            "words hidden in tags, selectors, and fillers are gone"
        );
        assert_eq!(
            display_name(Some("نامه\u{200c}ها 👨\u{200d}👧"), "main:apps/t"),
            "نامه\u{200c}ها 👨\u{200d}👧",
            "the joiners stay"
        );
        assert_eq!(display_name(Some("\u{202e}"), "main:apps/board"), "board");
        assert_eq!(
            display_name(Some(&"é".repeat(100)), "main:x")
                .chars()
                .count(),
            NAME_MAX_CHARS
        );
        assert_eq!(
            display_name(Some("Tasks a\u{200d}b\u{fe0f} \u{2764}\u{fe0f}"), "main:x"),
            "Tasks ab \u{2764}\u{fe0f}",
            "a joiner or a selector that means nothing is gone, an emoji's stays"
        );
        // A cut between a joiner and what it joins drops the joiner too.
        let pad = "a".repeat(NAME_MAX_CHARS - 2);
        assert_eq!(
            display_name(Some(&format!("{pad}\u{1f468}\u{200d}\u{1f469}")), "main:x"),
            format!("{pad}\u{1f468}")
        );
    }

    #[test]
    fn apps_worked_out_before_they_were_let_go_are_not_kept() {
        let kept = Kept::default();
        let app = Exposed {
            app: "main:apps/a".to_owned(),
            tool: "app_main_a".to_owned(),
            name: "a".to_owned(),
            uri: "ui://artidir/main/apps/a/app.html".to_owned(),
        };
        let Err(first) = kept.get() else {
            panic!("nothing is kept at first")
        };
        kept.keep(first, std::slice::from_ref(&app));
        assert_eq!(kept.get().map(|apps| apps.len()), Ok(1));
        kept.forget();
        let Err(second) = kept.get() else {
            panic!("let go")
        };
        kept.keep(first, std::slice::from_ref(&app));
        assert!(kept.get().is_err(), "worked out before they were let go");
        kept.keep(second, &[]);
        assert_eq!(kept.get().map(|apps| apps.len()), Ok(0));
    }

    #[test]
    fn resource_uris_name_the_entry_with_each_segment_encoded() {
        assert_eq!(
            resource_uri("main:apps/tasks/app.html").as_deref(),
            Some("ui://artidir/main/apps/tasks/app.html")
        );
        assert_eq!(
            resource_uri("main:apps/my board/data/index.html").as_deref(),
            Some("ui://artidir/main/apps/my%20board/data/index.html")
        );
        assert_eq!(
            resource_uri("main:apps/a%2F?#/app.html").as_deref(),
            Some("ui://artidir/main/apps/a%252F%3F%23/app.html")
        );
    }
}
