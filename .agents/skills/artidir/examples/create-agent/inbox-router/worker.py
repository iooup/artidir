#!/usr/bin/env python3
"""Inbox router: routes what the user drops into the Inbox at main:apps/inbox —
made from artidir's inbox-worker template. TASK.md says what it does; the
inbox's README.md is the protocol it follows.

Run by run/run.sh: by hand to try it, or by artidir-run or launchd once
the user agrees.
This script, with no model, takes the items in the inbox's data/inbox/ that
have no record yet, or whose record the user answered. An answered item goes
where the user chose. For the new ones it asks the coding agent's CLI, with
no tools at all, where each goes: the agent reads their words in its prompt
and answers in its output, nothing more. Then the script writes through
artidir: a new file in the route's folder, created and never written over,
holding the item's bytes unchanged, and the item's record in data/routed/.
A run with nothing to route records nothing.
"""
import base64
import datetime
import json
import os
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from record import ARTIDIR, Run, artidir, reason  # noqa: E402

INBOX = "main:apps/inbox"  # the Inbox app, by Ref; it must be in the workspace, main:
# This folder is agents/<name>/ in the workspace. artidir-run runs a copy
# it keeps of it, and names this folder, as it checked it, in
# ARTIDIR_RUN_FOLDER, which it alone sets; run by hand, the folder is where
# this script is. No link is read to find it: a writer of the workspace
# could plant one.
FOLDER = Path(os.environ.get("ARTIDIR_RUN_FOLDER") or HERE)
WORKSPACE = FOLDER.parent.parent
# The coding agent, headless and with no tools: no file, no shell, no web,
# no MCP server. It reads the items in its prompt and answers in its output.
# Add "--model", "<name>" for a lighter model; --max-budget-usd caps what
# one run may spend.
AGENT = [
    os.environ.get("CLAUDE", "claude"), "-p", "{prompt}",
    "--tools", "",
    "--strict-mcp-config",
    "--permission-mode", "dontAsk",
    "--max-budget-usd", "1",
]
TIMEOUT = 10 * 60  # seconds one run's question may take
BATCH = 20  # new items one run asks about; the rest wait for the next
SHOWN = 2000  # characters of an item the agent sees and its record keeps
ROUTE_ID = re.compile(r"^[a-z0-9][a-z0-9-]{0,31}$")
# A route's folder is a Ref: a source id, then `:`, then a path below it.
FOLDER_REF = re.compile(r"^[a-z0-9](?:[a-z0-9-]{0,30}[a-z0-9])?:[^/\s][^\x00-\x1f]*$")


def now():
    return datetime.datetime.now().astimezone().isoformat(timespec="seconds")


def clip(text, limit):
    return text if len(text) <= limit else text[: limit - 1] + "…"


def get(ref):
    """A file's bytes and revision, or (None, None) when it is gone."""
    code, got = artidir("get", ref)
    if code != 0:
        if reason(got) == "not_found":
            return None, None
        raise RuntimeError("artidir get refused: " + reason(got))
    content = got["content"]
    if got.get("encoding") == "base64":
        return base64.b64decode(content), got["revision"]
    return content.encode(), got["revision"]


def put(ref, data, base=None):
    """Creates `ref`, or replaces it when `base` names the revision read;
    None, or the reason artidir refused. The Ref, which a route's folder
    in the inbox's data begins, goes after `--`, so it is never read as an
    option."""
    options = ["--base", base] if base else ["--create"]
    done = subprocess.run([ARTIDIR, "put", *options, "--json", "--", ref], input=data, capture_output=True)
    if done.returncode == 0:
        return None
    try:
        return reason(json.loads(done.stdout or b"{}"))
    except ValueError:
        return "unknown"


def routes_of():
    """The routes the inbox names, by id, each with its name, folder, ext,
    and when."""
    data, _ = get(INBOX + "/data/routes.json")
    if data is None:
        raise RuntimeError("the inbox has no data/routes.json")
    routes = {}
    for route in json.loads(data).get("routes", []):
        if not isinstance(route, dict) or not ROUTE_ID.match(str(route.get("id", ""))):
            continue
        if not all(isinstance(route.get(key), str) and route[key] for key in ("name", "folder", "ext", "when")):
            continue
        # A folder that is not a Ref is no route: what the inbox's data
        # says never becomes one of artidir's options.
        if FOLDER_REF.match(route["folder"]):
            routes[route["id"]] = route
    if not routes:
        raise RuntimeError("data/routes.json names no route")
    return routes


def items_in(folder):
    """The items waiting in the inbox, by name, oldest name first."""
    if not folder.is_dir():
        return []
    return sorted(p.name for p in folder.iterdir() if not p.name.startswith(".") and not p.is_dir())


def record_ref(item):
    return "%s/data/routed/%s.json" % (INBOX, item)


def status_on_disk(routed, item):
    """The item's record as the disk holds it, read to choose what to
    take; every write reads it again through artidir."""
    try:
        record = json.loads((routed / (item + ".json")).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return record if isinstance(record, dict) else None


def record_of(item):
    """The item's record and its revision, or (None, None)."""
    data, revision = get(record_ref(item))
    if data is None:
        return None, None
    try:
        record = json.loads(data)
    except ValueError:
        return None, None
    return (record, revision) if isinstance(record, dict) else (None, None)


def write_record(item, text, fields, keep_answer=False):
    """Writes the item's record with `fields`, reading again on a conflict.
    With `keep_answer`, a record the user wrote meanwhile is left as it is
    and False returned."""
    for _ in range(3):
        record, revision = record_of(item)
        if keep_answer and record is not None:
            return False
        next_record = {"version": 1, "item": item, "text": clip(text.strip(), SHOWN)}
        if record is not None:
            next_record["text"] = record.get("text", next_record["text"])
        next_record.update(fields)
        data = (json.dumps(next_record, ensure_ascii=False, indent=2) + "\n").encode()
        why = put(record_ref(item), data, revision)
        if why is None:
            return True
        if why not in ("conflict", "exists"):
            raise RuntimeError("artidir put refused the record of %s: %s" % (item, why))
    raise RuntimeError("the record of %s kept changing; nothing written" % item)


def deliver(item, data, route):
    """Creates the item's file in the route's folder, holding its bytes as
    they are, and returns its Ref. A file there by the same name with the
    same bytes is this item, routed before its record was written."""
    stem = item.rsplit(".", 1)[0] if "." in item else item
    for n in range(1, 10):
        ref = "%s/%s%s.%s" % (route["folder"], stem, "" if n == 1 else "-%d" % n, route["ext"])
        why = put(ref, data)
        if why is None:
            return ref
        if why != "exists":
            raise RuntimeError("artidir put refused %s: %s" % (ref, why))
        there, _ = get(ref)
        if there == data:
            return ref
    raise RuntimeError("nine files in %s already take the name of %s" % (route["folder"], item))


def decide(routes, texts):
    """Asks the coding agent where each text goes: by number, a route id
    or a question. Raises when it gives no result."""
    shown_routes = [{"id": r["id"], "name": r["name"], "when": r["when"]} for r in routes.values()]
    shown_items = [{"n": n, "text": clip(text, SHOWN)} for n, text in enumerate(texts, 1)]
    prompt = (
        (HERE / "PROMPT.md").read_text(encoding="utf-8")
        + "\nThe routes:\n\n" + json.dumps(shown_routes, ensure_ascii=False, indent=2)
        + "\n\nThe items:\n\n" + json.dumps(shown_items, ensure_ascii=False, indent=2) + "\n"
    )
    command = [prompt if part == "{prompt}" else part for part in AGENT]
    try:
        done = subprocess.run(command, cwd=HERE, capture_output=True, text=True, timeout=TIMEOUT)
    except FileNotFoundError:
        raise RuntimeError("the coding agent's command was not found")
    except subprocess.TimeoutExpired:
        raise RuntimeError("it took longer than %d minutes" % (TIMEOUT // 60))
    decisions = {}
    result = None
    for line in done.stdout.splitlines():
        if line.startswith("DECISION:"):
            try:
                decision = json.loads(line[len("DECISION:"):])
            except ValueError:
                continue
            if isinstance(decision, dict) and isinstance(decision.get("n"), int):
                decisions[decision["n"]] = decision
        elif line.startswith("RESULT:"):
            result = line[len("RESULT:"):].strip()
    if result is None:
        raise RuntimeError("the coding agent ended without a result (exit %d)" % done.returncode)
    word, _, why = result.partition(":")
    if word.strip() != "ok":
        raise RuntimeError(why.strip() or "the coding agent could not decide")
    return decisions


def main():
    name = clip(json.loads((HERE / "arti.json").read_text(encoding="utf-8")).get("name", HERE.name), 80)
    data_folder = WORKSPACE / INBOX.split(":", 1)[1] / "data"
    answered, new = [], []
    for item in items_in(data_folder / "inbox"):
        record = status_on_disk(data_folder / "routed", item)
        if record is None:
            new.append(item)
        elif record.get("status") == "answered":
            answered.append((item, record.get("route")))
    new = new[:BATCH]
    if not answered and not new:
        return

    with Run(job="route") as run:
        routes = routes_of()
        routed, asked = [], []

        def take(item):
            """The item's bytes and text: None for text when it is not
            text; (None, None) when it is gone."""
            data, _ = get("%s/data/inbox/%s" % (INBOX, item))
            if data is None:
                return None, None
            try:
                return data, data.decode("utf-8")
            except UnicodeDecodeError:
                return data, None

        def send(item, data, text, route_id):
            ref = deliver(item, data, routes[route_id])
            write_record(item, text, {"status": "routed", "at": now(), "by": name, "route": route_id, "to": ref})
            routed.append(item)

        def ask(item, text, question):
            if write_record(item, text, {"status": "asked", "at": now(), "by": name, "question": question}, keep_answer=True):
                asked.append(item)

        for item, route_id in answered:
            data, text = take(item)
            if data is None:
                continue
            if text is None:
                write_record(item, "", {"status": "asked", "at": now(), "by": name, "question": "This file is not text, so it cannot be sent anywhere. Delete it here, or move it yourself."})
                asked.append(item)
            elif route_id not in routes:
                write_record(item, text, {"status": "asked", "at": now(), "by": name, "question": "No route is named %s now. Where should this go?" % route_id})
                asked.append(item)
            else:
                send(item, data, text, route_id)
        if answered:
            run.step("Sent what you answered", note="%d of %d" % (len(routed), len(answered)))

        texts = []
        for item in new:
            data, text = take(item)
            if data is None:
                continue
            if text is None:
                ask(item, "", "This file is not text, so it cannot be sent anywhere. Delete it here, or move it yourself.")
            elif not text.strip():
                ask(item, text, "This item is empty. Delete it?")
            else:
                texts.append((item, data, text))
        if texts:
            try:
                decisions = decide(routes, [text for _, _, text in texts])
            except RuntimeError as error:
                run.step("Asked the coding agent", ok=False, note=str(error))
                run.outcome = "failed"
                run.note = "Could not decide: %s" % error
                return
            run.step("Asked the coding agent", note="%d items" % len(texts))
            for n, (item, data, text) in enumerate(texts, 1):
                decision = decisions.get(n, {})
                record, _ = record_of(item)
                if record is not None and record.get("status") == "answered" and record.get("route") in routes:
                    # The user chose while the agent was deciding: their choice wins.
                    send(item, data, text, record["route"])
                elif record is not None:
                    continue
                elif decision.get("route") in routes:
                    send(item, data, text, decision["route"])
                elif isinstance(decision.get("question"), str) and decision["question"].strip():
                    ask(item, text, clip(decision["question"].strip(), 500))
                else:
                    ask(item, text, "Where should this go?")
        run.note = "%d sent, %d asked" % (len(routed), len(asked))


if __name__ == "__main__":
    main()
