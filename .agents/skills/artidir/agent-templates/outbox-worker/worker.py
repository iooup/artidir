#!/usr/bin/env python3
"""{{NAME}}: carries out what the user asks of the app at {{APP_REF}}
through its outbox — made from artidir's outbox-worker template. TASK.md
says what it does; KINDS below is all it may do.

Run by run/run.sh: by hand to try it, or by artidir-run or launchd once
the user agrees, at its interval and whenever a file lands in the outbox.
This script, with
no model, first ends what a stopped run left: run/run.sh holds this
agent's one lock, so nothing of its own is running, and each receipt still
pending is settled unknown — begun, and never tried again. Then it loops:
`artidir take` gives the oldest outbox file no one has taken and marks it
pending; KINDS says what its kind makes the worker do; `artidir settle`
says what became of it. A kind KINDS does not hold is refused. The run is
recorded in runs/; a run with nothing to take or end records nothing.
"""
import base64
import datetime
import json
import os
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from record import ARTIDIR, Run, clip, now, reason  # noqa: E402

APP = "{{APP_REF}}"  # the app whose outbox it carries out, by Ref

# What each kind of outbox file makes this worker do. Only this table, in
# the agent's own folder, decides: nothing an outbox file holds changes it,
# and a kind it does not hold is refused. Each action gets the file on its
# standard input, as data; no part of the file reaches a command line.
#
#   "<kind>": {"command": ["<program>", "<argument>", ...]}
#       one fixed command, run in this folder: its last line that begins
#       "RESULT:" decides, "RESULT: done: <note>", "RESULT: failed: <why>",
#       or "RESULT: refused: <why>"; without one, its exit code does.
#       An answer goes to what waits for it this way.
#   "<kind>": {"agent": "PROMPT.md"}
#       the coding agent's CLI, AGENT below, on that prompt in this folder,
#       with no tools at all: its RESULT line is the receipt's note.
#
# Work that takes long also says when it ended, in the app's language:
#   "tell": {"done": "<a line>", "failed": "<a line>"}
#       beside its command or agent: an item to see in the app's waiting
#       file, which artidir shows among what waits for the user, and posts
#       a notice of where they turned notices on.
KINDS = {
    {{KINDS}}
}

# The coding agent, headless and with no tools: no file, no shell, no web,
# no MCP server. It reads the outbox file on its standard input and answers
# in its output, nothing more. --max-budget-usd caps what one file may
# spend.
AGENT = [
    os.environ.get("CLAUDE", "claude"), "-p", "{prompt}",
    "--tools", "",
    "--strict-mcp-config",
    "--permission-mode", "dontAsk",
    "--max-budget-usd", "1",
]
TIMEOUT = 10 * 60  # seconds one action may take; past it, its file is unknown
BATCH = 20  # files one run takes; the rest wait for the next
MAX_AGE = "P1D"  # a file older than this when taken expires, as a card's expect is written
STATUSES = ("done", "failed", "refused")
TRIES = 5  # times a verb is asked while other writers keep the receipts busy
PAUSE = 2  # seconds between them


def artidir(verb, *options, operands=(), data=b""):
    """Runs `artidir <verb>` with --json: its exit code and report. What
    comes from a file — an id, a Ref — goes after `--`, so none is read as
    an option, and what `put` writes is its standard input. While other
    writers keep the receipts busy, it is asked again after a pause, TRIES
    times in all."""
    for attempt in range(TRIES):
        done = subprocess.run([ARTIDIR, verb, *options, "--json", "--", *operands], input=data, capture_output=True)
        try:
            got = json.loads(done.stdout or b"{}")
        except ValueError:
            got = {}
        if done.returncode == 0 or reason(got) != "busy" or attempt == TRIES - 1:
            return done.returncode, got
        time.sleep(PAUSE)


def refusal(got):
    """What a refusal of artidir's says: its reason, the bound it carries,
    and its next step."""
    error = got.get("error") or {}
    words = error.get("reason", "unknown")
    if "limit" in error:
        words += " (limit %s)" % error["limit"]
    if error.get("hint"):
        words += ": " + error["hint"]
    return words


def read(ref):
    """The JSON file at `ref`, and its revision; None for each when it is
    not there."""
    code, got = artidir("get", operands=[ref])
    if code != 0:
        if reason(got) == "not_found":
            return None, None
        raise RuntimeError("artidir get refused %s: %s" % (ref, refusal(got)))
    content = got["content"]
    if got.get("encoding") == "base64":
        content = base64.b64decode(content).decode()
    return json.loads(content), got["revision"]


def named(member, key):
    """The file of the app's data/ that `member` of its arti.json names as
    `key`, by Ref."""
    file = ((read(APP + "/arti.json")[0] or {}).get(member) or {}).get(key)
    if not isinstance(file, str):
        raise RuntimeError("the app's arti.json names no %s with its %s" % (member, key))
    return APP + "/data/" + file


def pending(ref):
    """The ids whose receipts are still pending."""
    items = (read(ref)[0] or {}).get("items") or []
    return [item["id"] for item in items if item.get("status") == "pending"]


def tell(item=None):
    """Puts `item`, to see, in the app's waiting file in place of the last of
    its kind of work, and takes out each a day old: the worker's own items
    alone, whose ids begin "ended-"."""
    ref = named("waiting", "file")
    old = now() - datetime.timedelta(days=1)

    def over(one):
        if not one["id"].startswith("ended-"):
            return False
        same = item is not None and one["id"] == item["id"]
        return same or datetime.datetime.fromisoformat(one["since"]) < old

    for _ in range(TRIES):
        held, revision = read(ref)
        items = (held or {}).get("items") or []
        kept = ([item] if item else []) + [one for one in items if not over(one)]
        if kept == items:
            return
        guard = "--base=" + revision if revision else "--create"
        body = json.dumps({"version": 1, "items": kept}, ensure_ascii=False, indent=2) + "\n"
        code, got = artidir("put", guard, operands=[ref], data=body.encode())
        if code == 0:
            return
        if reason(got) not in ("conflict", "exists"):
            break
    raise RuntimeError("artidir put refused the waiting file: " + refusal(got))


def told(run, item=None):
    """`tell`, which stops no request: what was asked is done, told or not.
    The run says when it could not."""
    try:
        tell(item)
    except Exception as error:
        run.step("tell the user", ok=False, note="%s: %s" % (type(error).__name__, error))


def line(note):
    """A note as one line within a receipt's bound."""
    return clip(note.replace("\0", " "), 500)


def settle(run, counts, id, status, note):
    """Says what became of `id`. A receipt that is no longer pending was
    settled elsewhere: the step says so, and the run goes on. Receipts
    still busy after TRIES stop the run, and the next start ends the
    receipt unknown."""
    options = ["--note=" + line(note)] if note else []
    code, got = artidir("settle", *options, operands=[APP, id, status])
    if code == 0:
        run.step("%s: %s" % (id, status), ok=status in ("done", "refused"), note=note)
        counts[status] = counts.get(status, 0) + 1
        return
    if reason(got) == "conflict":
        run.step("%s: settled elsewhere" % id, ok=False, note="Its receipt was no longer pending")
        return
    raise RuntimeError("artidir settle refused: " + refusal(got))


def outcome(output, code, result):
    """The status and note an action's output and exit code give."""
    lines = [line for line in output.splitlines() if line.startswith("RESULT:")]
    if lines:
        word, _, words = lines[-1][len("RESULT:"):].strip().partition(":")
        word, words = word.strip(), words.strip()
        if word in STATUSES:
            return word, words or None
        return "failed", "It said " + clip(word, 64)
    if result:
        return "failed", "It ended without a result (exit %d)" % code
    said = [line.strip() for line in output.splitlines() if line.strip()]
    if code == 0:
        return "done", said[-1] if said else None
    return "failed", "Exited with %d" % code + (": " + said[-1] if said else "")


def act(action, content):
    """Does what `action` says with the outbox file `content` on standard
    input; its status and note. Past TIMEOUT it is stopped, and whether it
    finished cannot be told: unknown. Any other way it fails — it cannot
    start, its entry in KINDS is not one, its prompt cannot be read — is
    failed, so its file is never left pending and the run goes on."""
    try:
        if "command" in action:
            command, result = [str(part) for part in action["command"]], False
        elif "agent" in action:
            try:
                prompt = (HERE / action["agent"]).read_text(encoding="utf-8")
            except (OSError, ValueError):
                return "failed", "Its prompt could not be read: " + clip(action["agent"], 200)
            command, result = [prompt if part == "{prompt}" else part for part in AGENT], True
        else:
            return "failed", "Its entry in KINDS names neither a command nor an agent"
        done = subprocess.run(
            command, cwd=HERE, input=content, capture_output=True, timeout=TIMEOUT,
            text=True, encoding="utf-8", errors="replace",
        )
    except FileNotFoundError:
        return "failed", "Its command was not found: " + clip(command[0], 200)
    except subprocess.TimeoutExpired:
        return "unknown", "Stopped after %d minutes; whether it finished cannot be told" % (TIMEOUT // 60)
    except OSError as error:
        return "failed", "Its command could not start: " + clip(error.strerror or error, 200)
    except Exception as error:
        return "failed", "It could not be carried out: %s: %s" % (type(error).__name__, clip(error, 200))
    return outcome(done.stdout, done.returncode, result)


def work(run, counts):
    """Ends what a stopped run left, then takes and carries out up to
    BATCH files; whether it did anything."""
    did = False
    if any("tell" in action for action in KINDS.values()):
        told(run)
    for id in pending(named("outbox", "receipts")):
        settle(run, counts, id, "unknown", "Its run stopped before it finished; it is not tried again")
        did = True
    for _ in range(BATCH):
        code, got = artidir("take", "--max-age", MAX_AGE, operands=[APP])
        if code != 0:
            if reason(got) == "not_found":
                break
            if reason(got) == "too_large":
                run.outcome = "failed"
                run.note = "artidir take refused: " + refusal(got)
                return True
            raise RuntimeError("artidir take refused: " + refusal(got))
        did = True
        id, content = got["id"], got["content"]
        kind = json.loads(content).get("kind")
        action = KINDS.get(kind)
        if action is None:
            settle(run, counts, id, "refused", "This agent does nothing for a request of kind %s" % kind)
            continue
        status, note = act(action, content)
        settle(run, counts, id, status, note)
        if "tell" in action:
            title = action["tell"]["done" if status == "done" else "failed"]
            item = {"id": "ended-" + kind, "digest": id, "since": now().isoformat(timespec="seconds"),
                    "title": title, "kind": "see"}
            told(run, {**item, "detail": line(note)} if note else item)
    return did


def main():
    run = Run(job="outbox")
    counts = {}
    try:
        did = work(run, counts)
    except Exception as error:
        run.outcome = "failed"
        run.note = run.note or "%s: %s" % (type(error).__name__, error)
        run.write()
        raise
    if did:
        if run.outcome is None:
            run.note = ", ".join("%d %s" % (n, status) for status, n in sorted(counts.items())) or None
        run.write()


if __name__ == "__main__":
    main()
