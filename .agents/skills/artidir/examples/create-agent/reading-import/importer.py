#!/usr/bin/env python3
"""Reading import: adds the books listed in state/inbox/ to the reading list — made from artidir's
script-importer template. TASK.md says what it does.

Run by run/run.sh: by hand to try it, or by artidir-run or launchd once
the user agrees.
Each file in state/inbox/ is read into rows, the rows are merged into the app's
data file through artidir — a read that returns the revision, and a write
guarded by it — and the file moves to state/done/, so nothing is merged
twice. Each run is recorded in runs/ (record.py).

Only `read_rows` and `merge` are this agent's own; the rest is the
template's. No model runs here, and nothing here reaches the network.
"""
import base64
import csv
import json
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from record import Run, artidir, reason  # noqa: E402

FILE = "main:apps/reading/data/board.json"  # the data file it fills, by Ref, as the card's `fills` names it
# Where new input lands, by hand or from another tool: inside state/, which
# artidir-run's digest of this folder leaves out, so a file put here is
# input and not a change to the agent.
INBOX = HERE / "state" / "inbox"
DONE = HERE / "state" / "done"  # inputs already merged


def read_rows(path):
    """The rows of one input file. This one reads a CSV with a header."""
    with open(path, newline="", encoding="utf-8-sig") as text:
        return list(csv.DictReader(text))


def merge(data, rows):
    """Adds each title not on the board yet as a card on the To read shelf,
    keeping every card already there; returns how many it added."""
    cards = [card for column in data["columns"] for card in column["cards"]]
    titles = {card["title"].casefold() for card in cards}
    ids = {card["id"] for card in cards}
    shelf = next(column for column in data["columns"] if column["id"] == "to-read")
    added = 0
    for row in rows:
        title = " ".join((row.get("title") or "").split())
        if not title or title.casefold() in titles:
            continue
        base = "-".join("".join(c if c.isascii() and c.isalnum() else " " for c in title.lower()).split())
        base, n = base or "book", 1
        card_id = base
        while card_id in ids:
            n += 1
            card_id = "%s-%d" % (base, n)
        shelf["cards"].append({"id": card_id, "title": title})
        titles.add(title.casefold())
        ids.add(card_id)
        added += 1
    return added


def main():
    INBOX.mkdir(parents=True, exist_ok=True)
    DONE.mkdir(parents=True, exist_ok=True)
    inputs = sorted(p for p in INBOX.iterdir() if p.is_file() and not p.name.startswith("."))
    with Run(job="import") as run:
        if not inputs:
            run.note = "Nothing new in the inbox"
            return
        rows = []
        for path in inputs:
            read = read_rows(path)
            rows += read
            run.step("Read " + path.name, note="%d rows" % len(read))
        for _ in range(3):
            code, got = artidir("get", FILE)
            if code != 0:
                raise RuntimeError("artidir get refused: " + reason(got))
            content = got["content"]
            if got.get("encoding") == "base64":
                content = base64.b64decode(content).decode()
            data = json.loads(content)
            added = merge(data, rows)
            text = (json.dumps(data, ensure_ascii=False, indent=2) + "\n").encode()
            code, put = artidir("put", FILE, "--base", got["revision"], data=text)
            if code == 0:
                break
            if reason(put) != "conflict":
                raise RuntimeError("artidir put refused: " + reason(put))
            run.step("The file changed meanwhile; read it again", ok=True)
        else:
            raise RuntimeError("the file kept changing; nothing written")
        run.step("Wrote " + FILE.rsplit("/", 1)[-1], note="%d added" % added)
        for path in inputs:
            shutil.move(str(path), str(DONE / path.name))
        run.note = "%d added from %d file%s" % (added, len(inputs), "" if len(inputs) == 1 else "s")


if __name__ == "__main__":
    main()
