#!/usr/bin/env python3
"""Budget sorter: suggests what the user may want changed in the app at
main:apps/budget, and never changes it — made from artidir's suggester template.
TASK.md says what it does.

Run by run/run.sh: by hand to try it, or by artidir-run or launchd once
the user agrees.
This script reads the app's data through artidir and finds what waits for
the user's judgment (`pending`). It asks the coding agent's CLI, with no
tools at all, for a suggestion about each thing no suggestion covers yet;
the agent reads them in its prompt and answers in its output, nothing more.
The script keeps the suggestions that pass `valid` and writes them, with
the ones still open and the ones the user dismissed, to a suggestions file
in the app's data/suggestions/ — the only files it writes. The app shows
each with Accept and Dismiss; Accept is the user's own edit. A run with
nothing new to suggest records nothing.

Only `pending` and `valid` are this agent's own; the rest is the template's.
"""
import base64
import datetime
import json
import os
import re
import subprocess
import sys
import unicodedata
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from record import Run, artidir, clip, reason  # noqa: E402

APP = "main:apps/budget"  # the app it suggests for, by Ref; it must be in the workspace, main:
SUGGESTIONS = APP + "/data/suggestions"  # the only folder it writes, as the card's `fills` names it
# This folder is agents/<name>/ in the workspace. artidir-run runs a copy
# it keeps of it, and names this folder, as it checked it, in
# ARTIDIR_RUN_FOLDER, which it alone sets; run by hand, the folder is where
# this script is. No link is read to find it: a writer of the workspace
# could plant one.
FOLDER = Path(os.environ.get("ARTIDIR_RUN_FOLDER") or HERE)
WORKSPACE = FOLDER.parent.parent
# The coding agent, headless and with no tools: no file, no shell, no web,
# no MCP server. It reads what it is shown in its prompt and answers in its
# output. Add "--model", "<name>" for a lighter model; --max-budget-usd caps
# what one run may spend.
AGENT = [
    os.environ.get("CLAUDE", "claude"), "-p", "{prompt}",
    "--tools", "",
    "--strict-mcp-config",
    "--permission-mode", "dontAsk",
    "--max-budget-usd", "1",
]
TIMEOUT = 10 * 60  # seconds one run's question may take
ASKED = 40  # things one run asks about; the rest wait for the next


# How many months, the newest first, it looks at each run.
LOOK_BACK = 3


def fold(text):
    """Text as a rule matches it: no case, no accents."""
    return "".join(c for c in unicodedata.normalize("NFD", str(text)) if not unicodedata.combining(c)).casefold()


def pending(read):
    """The spending To sort in the newest months, one suggestions file a
    month, and what the agent needs to file it as the user would: the
    categories, the rules, and the payees the user has filed."""
    plan = read(APP + "/data/budget.json") or {}
    categories = [c for c in plan.get("categories", []) if isinstance(c, dict) and isinstance(c.get("id"), str)]
    known = {c["id"] for c in categories}
    filed = {}
    batches = []
    months = [n[:-5] for n in names("data/months") if re.match(r"^\d{4}-\d{2}\.json$", n)]
    for month in months[-LOOK_BACK:]:
        data = read("%s/data/months/%s.json" % (APP, month)) or {}
        items = []
        for entry in data.get("entries", []):
            if not isinstance(entry, dict) or not isinstance(entry.get("id"), str) or entry.get("kind") == "income":
                continue
            if entry.get("category") in known:
                filed.setdefault(str(entry.get("payee", "")), entry["category"])
                continue
            item = {"id": entry["id"], "payee": str(entry.get("payee", "")), "amount": entry.get("amount"), "date": entry.get("date")}
            if entry.get("note"):
                item["note"] = entry["note"]
            items.append(item)
        batches.append({"file": month + ".json", "head": {"month": month}, "items": items})
    context = {
        "categories": [{"id": c["id"], "name": c.get("name", c["id"])} for c in categories],
        "rules": [r for r in plan.get("rules", []) if isinstance(r, dict)],
        "filed": [{"payee": payee, "category": category} for payee, category in list(filed.items())[:80]],
    }
    return context, batches


def valid(suggestion, item, context):
    """A category the plan names; words for a rule only when the payee
    holds them; a reason of at most 200 characters."""
    if suggestion.get("category") not in {c["id"] for c in context["categories"]}:
        return None
    fields = {"category": suggestion["category"]}
    match = suggestion.get("match")
    if isinstance(match, str) and 0 < len(match.strip()) <= 40 and fold(match.strip()) in fold(item["payee"]):
        fields["match"] = match.strip()
    if isinstance(suggestion.get("why"), str) and suggestion["why"].strip():
        fields["why"] = clip(suggestion["why"], 200)
    return fields


def now():
    return datetime.datetime.now().astimezone().isoformat(timespec="seconds")


def names(rel):
    """The files in the app's folder `rel`, such as "data/months", by name,
    sorted; none when it is not there."""
    folder = WORKSPACE / APP.split(":", 1)[1] / rel
    if not folder.is_dir():
        return []
    return sorted(p.name for p in folder.iterdir() if p.is_file() and not p.name.startswith("."))


def many(n, word):
    return "%d %s%s" % (n, word, "" if n == 1 else "s")


def get(ref):
    """A JSON file's value and revision, or (None, None) when it is gone."""
    code, got = artidir("get", ref)
    if code != 0:
        if reason(got) == "not_found":
            return None, None
        raise RuntimeError("artidir get refused: " + reason(got))
    content = got["content"]
    if got.get("encoding") == "base64":
        content = base64.b64decode(content).decode()
    try:
        return json.loads(content), got["revision"]
    except ValueError:
        return None, got["revision"]


def ask(context, items):
    """Asks the coding agent about each item: by number, the suggestion it
    printed. Raises when it gives no result."""
    shown = [dict({key: value for key, value in item.items() if key != "id"}, n=n) for n, item in enumerate(items, 1)]
    prompt = (
        (HERE / "PROMPT.md").read_text(encoding="utf-8")
        + "\nWhat you need to know:\n\n" + json.dumps(context, ensure_ascii=False, indent=2)
        + "\n\nThe items:\n\n" + json.dumps(shown, ensure_ascii=False, indent=2) + "\n"
    )
    command = [prompt if part == "{prompt}" else part for part in AGENT]
    try:
        done = subprocess.run(command, cwd=HERE, capture_output=True, text=True, timeout=TIMEOUT)
    except FileNotFoundError:
        raise RuntimeError("the coding agent's command was not found")
    except subprocess.TimeoutExpired:
        raise RuntimeError("it took longer than %d minutes" % (TIMEOUT // 60))
    said = {}
    result = None
    for line in done.stdout.splitlines():
        if line.startswith("SUGGESTION:"):
            try:
                suggestion = json.loads(line[len("SUGGESTION:"):])
            except ValueError:
                continue
            if isinstance(suggestion, dict) and isinstance(suggestion.get("n"), int):
                said[suggestion.pop("n")] = suggestion
        elif line.startswith("RESULT:"):
            result = line[len("RESULT:"):].strip()
    if result is None:
        raise RuntimeError("the coding agent ended without a result (exit %d)" % done.returncode)
    word, _, why = result.partition(":")
    if word.strip() != "ok":
        raise RuntimeError(why.strip() or "the coding agent could not suggest")
    return said


def merged(existing, batch, new, passed, name, context):
    """The suggestions file `batch` should hold, for the items still
    waiting: what the user dismissed and what is still open, then what is
    new for items nothing covers, and in `passed` the items the agent looked
    at and had nothing to suggest for, so it is not asked again. None when
    that is what it holds already."""
    items = {item["id"]: item for item in batch["items"]}
    old = existing.get("suggestions", []) if isinstance(existing, dict) else []
    old_passed = existing.get("passed", []) if isinstance(existing, dict) else []
    kept, covered = [], set()
    for suggestion in old if isinstance(old, list) else []:
        if not isinstance(suggestion, dict) or suggestion.get("for") not in items or suggestion["for"] in covered:
            continue
        # An open suggestion that no longer holds — its choice is gone from
        # the app, say — is dropped; one the user dismissed stays, so it is
        # never suggested again.
        if suggestion.get("status") != "dismissed":
            fields = {k: v for k, v in suggestion.items() if k not in ("for", "status")}
            if valid(fields, items[suggestion["for"]], context) is None:
                continue
        kept.append(suggestion)
        covered.add(suggestion["for"])
    added = [dict({"for": key}, **fields) for key, fields in new.items() if key in items and key not in covered]
    covered |= {s["for"] for s in added}
    looked = set(old_passed if isinstance(old_passed, list) else []) | set(passed)
    order = list(items)
    passed_now = [key for key in order if key in looked and key not in covered]
    if not added and kept == old and passed_now == old_passed:
        return None
    head = {"version": 1}
    if isinstance(existing, dict):
        head.update(existing)
    head.update(batch.get("head", {}))
    head.update({
        "by": name,
        "at": now(),
        "suggestions": sorted(kept + added, key=lambda s: order.index(s["for"])),
        "passed": passed_now,
    })
    return head


def write(batch, new, passed, name, context):
    """Writes the batch's suggestions file, reading it again on a conflict,
    so what the user dismissed meanwhile is kept. Returns how many new
    suggestions it holds, or None when nothing changed."""
    ref = "%s/%s" % (SUGGESTIONS, batch["file"])
    for _ in range(3):
        existing, revision = get(ref)
        value = merged(existing, batch, new, passed, name, context)
        if value is None:
            return None
        data = (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode()
        code, out = artidir("put", ref, *(["--base", revision] if revision else ["--create"]), data=data)
        if code == 0:
            old = {s.get("for") for s in (existing or {}).get("suggestions", []) if isinstance(s, dict)}
            return sum(1 for s in value["suggestions"] if s["for"] not in old)
        if reason(out) not in ("conflict", "exists"):
            raise RuntimeError("artidir put refused %s: %s" % (ref, reason(out)))
    raise RuntimeError("%s kept changing; nothing written" % ref)


def main():
    name = clip(json.loads((HERE / "arti.json").read_text(encoding="utf-8")).get("name", HERE.name), 80)
    context, batches = pending(lambda ref: get(ref)[0])
    # What nothing covers yet: the items no suggestion in their file names,
    # and that the agent has not looked at before.
    uncovered, changed = [], []
    for batch in batches:
        existing, _ = get("%s/%s" % (SUGGESTIONS, batch["file"]))
        old = existing.get("suggestions", []) if isinstance(existing, dict) else []
        old_passed = existing.get("passed", []) if isinstance(existing, dict) else []
        named = {s.get("for") for s in old if isinstance(s, dict)} | set(old_passed if isinstance(old_passed, list) else [])
        ids = {item["id"] for item in batch["items"]}
        uncovered += [(batch, item) for item in batch["items"] if item["id"] not in named]
        if any(key not in ids for key in named):
            changed.append(batch)  # it names what no longer waits
    uncovered = uncovered[:ASKED]
    if not uncovered and not changed:
        return

    with Run(job="suggest") as run:
        new, passed = {}, {}
        if uncovered:
            try:
                said = ask(context, [item for _, item in uncovered])
            except RuntimeError as error:
                run.step("Asked the coding agent", ok=False, note=str(error))
                run.outcome = "failed"
                run.note = "Could not suggest: %s" % error
                return
            for n, (batch, item) in enumerate(uncovered, 1):
                fields = valid(said[n], item, context) if n in said else None
                if fields is not None:
                    new.setdefault(batch["file"], {})[item["id"]] = fields
                else:
                    passed.setdefault(batch["file"], []).append(item["id"])
            run.step("Asked the coding agent", note="%s, %s" % (many(len(uncovered), "item"), many(sum(map(len, new.values())), "suggestion")))
        total = 0
        for batch in batches:
            written = write(batch, new.get(batch["file"], {}), passed.get(batch["file"], []), name, context)
            if written is not None:
                run.step("Wrote " + batch["file"], note="%d new" % written)
                total += written
        run.note = many(total, "new suggestion")


if __name__ == "__main__":
    main()
