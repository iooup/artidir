//! The agent's card, `arti.json` (`spec/format.md` §3.1), as the companion
//! reads it and keeps it true (`run/README.md`): `enable` writes its `runner`,
//! `disable` writes it back, and an agent with no schedule claims no
//! `expect`. Each is one replace of the card as the companion read it, a
//! card that changed meanwhile read again, setting only those members and
//! keeping every other byte. The card is read and replaced in the agent's
//! folder held open (`artidir-fs`'s `folder`), never through a link.

use artidir_base::card::{self, Agent, RUNNER_MAX_CHARS};
use artidir_base::jsontext::{
    MemberAt, Members, items_of, members_of, with_member, with_value, without_member,
};
use artidir_base::limits::MANIFEST_MAX_BYTES;
use artidir_base::text::clip;
use artidir_fs::folder::{Folder, Kind};
use serde_json::Value;
use std::ffi::OsStr;
use std::io::Write;

/// The card's name in the agent's folder.
const CARD: &str = "arti.json";

/// The runner of an agent that runs by hand, as the templates write it.
pub const BY_HAND: &str = "by hand: sh run/run.sh";
/// The first words of the runner the companion writes.
pub const BY_COMPANION: &str = "artidir-run: run/run.sh";
/// The times a replace reads the card again when it changed meanwhile.
const TRIES: usize = 4;

/// Why the card could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardError(pub String);

/// The card as it was read: its text and what it holds.
#[derive(Debug, Clone)]
pub struct Card {
    pub text: String,
    pub value: Value,
}

impl Card {
    pub fn agent(&self) -> &Value {
        &self.value["agent"]
    }

    /// The card as the core reads it (`base/card`), from its text, when
    /// it holds no problem; none for a card `artidir check` would not find
    /// valid, a member named twice among them.
    pub fn parsed(&self) -> Option<Agent> {
        let Ok(Members(Some(top))) = serde_json::from_str::<Members>(&self.text) else {
            return None;
        };
        let (_, raw) = top.iter().find(|(name, _)| name == "agent")?;
        match card::parse(raw) {
            (Some(agent), problems) if problems.is_empty() => Some(agent),
            _ => None,
        }
    }

    /// The fills as one JSON text, to tell whether they changed.
    pub fn fills_text(&self) -> String {
        self.agent()["fills"].to_string()
    }
}

/// The largest card read: `ManifestMaxBytes` (`spec/limits.md`).
const CARD_MAX: u64 = MANIFEST_MAX_BYTES;

/// Reads the card of the agent held at `folder`: a file, not a link,
/// holding a JSON object whose `agent` is an object.
pub fn read(folder: &Folder) -> Result<Card, CardError> {
    let stat = folder
        .stat(OsStr::new(CARD))
        .map_err(|e| CardError(format!("it has no card, arti.json: {e}")))?;
    if stat.kind != Kind::File {
        return Err(CardError("its arti.json is not a file".to_owned()));
    }
    let bytes = folder
        .read(OsStr::new(CARD), CARD_MAX)
        .map_err(|e| CardError(format!("arti.json: {e}")))?;
    let text =
        String::from_utf8(bytes).map_err(|_| CardError("arti.json is not UTF-8".to_owned()))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| CardError(format!("arti.json is not JSON: {e}")))?;
    if !value["agent"].is_object() {
        return Err(CardError(
            "its arti.json holds no agent card (an \"agent\" object)".to_owned(),
        ));
    }
    Ok(Card { text, value })
}

/// The runner `enable` writes: what runs the agent and when, and what
/// followed the templates' runner, such as the agent's CLI.
pub fn runner_text(every: Option<&str>, watches: bool, tail: &str) -> String {
    let when = match (every, watches) {
        (Some(every), true) => format!("every {every} and when its outbox changes"),
        (Some(every), false) => format!("every {every}"),
        (None, true) => "when its outbox changes".to_owned(),
        (None, false) => "when started with artidir-run start".to_owned(),
    };
    let with_tail = format!("{BY_COMPANION} {when}{tail}");
    if with_tail.chars().count() <= RUNNER_MAX_CHARS {
        with_tail
    } else {
        clip(&format!("{BY_COMPANION} {when}"), RUNNER_MAX_CHARS)
    }
}

/// What followed the templates' runner in `runner`, such as `, claude -p`,
/// kept when the companion writes its own and when it writes it back.
pub fn tail_of(runner: Option<&str>) -> String {
    runner
        .and_then(|r| r.strip_prefix(BY_HAND))
        .filter(|rest| rest.starts_with(", "))
        .map(str::to_owned)
        .unwrap_or_default()
}

/// Whether the keys of `members` are each named once.
fn unique(members: &[MemberAt]) -> bool {
    let mut names: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
    names.sort_unstable();
    names.windows(2).all(|w| w[0] != w[1])
}

/// The card's text with `runner` set to `runner`, and, when `drop_expect`,
/// no `expect` on the card or on any fill. Every other byte is kept.
pub fn edited(text: &str, runner: &str, drop_expect: bool) -> Result<String, CardError> {
    let malformed = |_| CardError("arti.json could not be read member by member".to_owned());
    let bytes = text.as_bytes();
    let start = text.len() - text.trim_start().len();
    let (top, _) = members_of(bytes, start).map_err(malformed)?;
    if !unique(&top) {
        return Err(CardError("arti.json names one member twice".to_owned()));
    }
    let agent_at = top
        .iter()
        .find(|m| m.name == "agent")
        .ok_or(CardError("arti.json holds no agent".to_owned()))?
        .value
        .start;
    let (agent, _) = members_of(bytes, agent_at).map_err(malformed)?;
    if !unique(&agent) {
        return Err(CardError(
            "the agent card names one member twice".to_owned(),
        ));
    }
    let runner_json = serde_json::to_string(runner).map_err(|e| CardError(e.to_string()))?;
    let mut out = match agent.iter().position(|m| m.name == "runner") {
        Some(i) => with_value(text, agent_at, i, &runner_json),
        None => with_member(text, agent_at, "runner", &runner_json),
    }
    .map_err(malformed)?;
    if drop_expect {
        // Each fill's own first, from the last, then the card's: each edit
        // reads the members again, so no place moves under another.
        loop {
            let (agent, _) = members_of(out.as_bytes(), agent_at).map_err(malformed)?;
            let Some(fills) = agent.iter().find(|m| m.name == "fills") else {
                break;
            };
            let Ok((items, _)) = items_of(out.as_bytes(), fills.value.start) else {
                break;
            };
            let mut cut = None;
            for item in items.iter().rev() {
                if out.as_bytes()[item.start] != b'{' {
                    continue;
                }
                let (members, _) = members_of(out.as_bytes(), item.start).map_err(malformed)?;
                if !unique(&members) {
                    return Err(CardError("a fill names one member twice".to_owned()));
                }
                if let Some(i) = members.iter().position(|m| m.name == "expect") {
                    cut = Some((item.start, i));
                    break;
                }
            }
            match cut {
                Some((object, i)) => out = without_member(&out, object, i).map_err(malformed)?,
                None => break,
            }
        }
        let (agent, _) = members_of(out.as_bytes(), agent_at).map_err(malformed)?;
        if let Some(i) = agent.iter().position(|m| m.name == "expect") {
            out = without_member(&out, agent_at, i).map_err(malformed)?;
        }
    }
    // What the edit made must be what was meant, and nothing else.
    let mut meant: Value = serde_json::from_str(text).map_err(|e| CardError(e.to_string()))?;
    meant["agent"]["runner"] = Value::String(runner.to_owned());
    if drop_expect {
        if let Some(agent) = meant["agent"].as_object_mut() {
            agent.remove("expect");
        }
        if let Some(fills) = meant["agent"]["fills"].as_array_mut() {
            for fill in fills.iter_mut().filter_map(Value::as_object_mut) {
                fill.remove("expect");
            }
        }
    }
    let made: Value = serde_json::from_str(&out).map_err(|e| CardError(e.to_string()))?;
    if made != meant {
        return Err(CardError(
            "arti.json could not be changed member by member".to_owned(),
        ));
    }
    Ok(out)
}

/// Replaces the card of the agent held at `folder` with `change` of the
/// card as it is: one replace of the text that was read, read again when
/// it changed before the replace. A card that is not a file, or a link,
/// is not written.
pub fn replace(
    folder: &Folder,
    change: impl Fn(&Card) -> Result<String, CardError>,
) -> Result<(), CardError> {
    let card_name = OsStr::new(CARD);
    for _ in 0..TRIES {
        let card = read(folder)?;
        let next = change(&card)?;
        if next == card.text {
            return Ok(());
        }
        let temp_name = format!(".artidir-tmp-run-{}", std::process::id());
        let temp = OsStr::new(&temp_name);
        let write = || -> std::io::Result<()> {
            let mut file = folder.create_new(temp, 0o666)?;
            file.write_all(next.as_bytes())?;
            file.sync_all()
        };
        if let Err(e) = write() {
            let _ = folder.remove_file(temp);
            return Err(CardError(format!("arti.json could not be written: {e}")));
        }
        // Read again just before the rename: a card that changed meanwhile
        // is read again and changed anew.
        let now = folder.read(card_name, CARD_MAX).ok();
        if now.as_deref() != Some(card.text.as_bytes()) {
            let _ = folder.remove_file(temp);
            continue;
        }
        if let Err(e) = folder.rename(temp, card_name) {
            let _ = folder.remove_file(temp);
            return Err(CardError(format!("arti.json could not be replaced: {e}")));
        }
        return Ok(());
    }
    Err(CardError(
        "arti.json kept changing while it was written; nothing was written".to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPLATE: &str = "{\n  \"arti\": 2,\n  \"name\": \"Desk\",\n  \"icon\": \"inbox\",\n  \"agent\": {\n    \"fills\": [\"main:apps/desk/data/receipts.json\", { \"ref\": \"main:apps/desk/data/weekly\", \"expect\": \"P8D\", \"x-own\": 1 }],\n    \"expect\": \"P1D\",\n    \"where\": \"this-mac\",\n    \"runner\": \"by hand: sh run/run.sh, claude -p\",\n    \"x-unknown\": {\"keep\": [1, 2.50]}\n  },\n  \"x-top\": 12345678901234567890\n}\n";

    #[test]
    fn enabling_sets_the_runner_and_keeps_every_other_member_and_its_order() {
        let runner = runner_text(Some("1 hour"), true, &tail_of(Some(BY_HAND)));
        let out = edited(TEMPLATE, &runner, false).unwrap();
        assert_eq!(
            out,
            TEMPLATE.replace(
                "\"by hand: sh run/run.sh, claude -p\"",
                "\"artidir-run: run/run.sh every 1 hour and when its outbox changes\""
            )
        );
        // The big number and the decimal keep their text.
        assert!(out.contains("12345678901234567890") && out.contains("2.50"));
    }

    #[test]
    fn an_agent_with_no_schedule_claims_no_expect_on_the_card_or_a_fill() {
        let tail = tail_of(Some("by hand: sh run/run.sh, claude -p"));
        assert_eq!(tail, ", claude -p");
        let out = edited(TEMPLATE, &format!("{BY_HAND}{tail}"), true).unwrap();
        let expected = TEMPLATE
            .replace(", \"expect\": \"P8D\"", "")
            .replace("    \"expect\": \"P1D\",\n", "");
        assert_eq!(out, expected);
        let value: Value = serde_json::from_str(&out).unwrap();
        assert!(value["agent"].get("expect").is_none());
        assert_eq!(value["agent"]["fills"][1]["x-own"], 1);
    }

    #[test]
    fn a_card_without_a_runner_gains_one_set_out_as_its_members_are() {
        let card = "{\"arti\":2,\"agent\":{\"fills\":[\"main:a\"]}}";
        let out = edited(card, "artidir-run: run/run.sh every 1 hour", false).unwrap();
        assert_eq!(
            out,
            "{\"arti\":2,\"agent\":{\"fills\":[\"main:a\"],\"runner\":\"artidir-run: run/run.sh every 1 hour\"}}"
        );
    }

    #[test]
    fn a_member_named_twice_is_not_guessed_at() {
        for card in [
            "{\"agent\":{\"fills\":[\"main:a\"]},\"agent\":{\"fills\":[\"main:b\"]}}",
            "{\"agent\":{\"fills\":[\"main:a\"],\"runner\":\"a\",\"runner\":\"b\"}}",
            "{\"agent\":{\"fills\":[{\"ref\":\"main:a\",\"expect\":\"P1D\",\"expect\":\"P2D\"}]}}",
        ] {
            assert!(edited(card, "r", true).is_err(), "{card}");
        }
    }

    #[test]
    fn the_card_reads_as_the_core_reads_it_or_not_at_all() {
        let card = |text: &str| Card {
            text: text.to_owned(),
            value: serde_json::from_str(text).unwrap(),
        };
        let agent = card(TEMPLATE).parsed().expect("the template's card");
        assert_eq!(agent.place, Some(artidir_base::card::Place::ThisMac));
        let targets: Vec<String> = agent.fills.iter().map(|f| f.target.to_string()).collect();
        assert_eq!(
            targets,
            [
                "main:apps/desk/data/receipts.json",
                "main:apps/desk/data/weekly"
            ]
        );
        assert_eq!(
            agent.runner.as_deref(),
            Some("by hand: sh run/run.sh, claude -p")
        );
        // A problem anywhere, even where a card would still be read, is no card.
        for wrong in [
            TEMPLATE.replace("this-mac", "moon"),
            TEMPLATE.replace("\"P1D\"", "\"1 day\""),
            TEMPLATE.replace("main:apps/desk/data/weekly", "apps/desk/data/weekly"),
            TEMPLATE.replace(
                "\"where\": \"this-mac\",",
                "\"where\": \"cloud\", \"where\": \"this-mac\",",
            ),
            TEMPLATE.replace(
                "\"name\": \"Desk\",",
                "\"name\": \"Desk\", \"name\": \"Desk\",",
            ),
        ] {
            assert_ne!(wrong, TEMPLATE);
            assert!(card(&wrong).parsed().is_none(), "{wrong}");
        }
    }

    #[test]
    fn a_runner_stays_within_what_a_card_holds() {
        let long = format!(", {}", "x".repeat(300));
        let runner = runner_text(Some("1 hour"), true, &long);
        assert_eq!(
            runner,
            "artidir-run: run/run.sh every 1 hour and when its outbox changes"
        );
        assert!(runner_text(None, false, "").chars().count() <= RUNNER_MAX_CHARS);
    }
}
