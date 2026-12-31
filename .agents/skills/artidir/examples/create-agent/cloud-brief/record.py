#!/usr/bin/env python3
"""Records each run of this agent for artidir: one new file in runs/ beside
the agent's card, which artidir's Agents section shows. The record is in
`artidir contract an-agent-that-fills-an-app`.

As a library, in a script that runs on its own:

    from record import Run
    with Run(job="import") as run:
        run.step("Read the export", ok=True, note="3 rows")
        run.wrote("main:apps/budget/data/2026-10.json", revision)  # from put --json
        run.note = "3 new entries"
    # written when the block ends: outcome "ok", or "failed" when the block
    # raised, which is raised again once the record is written

The scripts made from artidir's templates also run the artidir command
through it:

    from record import artidir, reason
    code, put = artidir("put", ref, "--base", revision, data=text)
    # its exit code and its --json report; reason(put) is why it refused,
    # such as "conflict". A put passes no --by: run/run.sh sets ARTIDIR_BY
    # to the agent's folder, which history keeps as the writer

As a wrapper, around a command such as a coding agent's CLI:

    python3 record.py --job produce --result --timeout 1800 -- claude -p "..."
    # the command's last line that begins "RESULT:" decides the outcome —
    # "RESULT: ok", "RESULT: failed: why", "RESULT: interrupted: why". With
    # --result a run without one failed, its last words the note: an agent
    # that stops short of its task did not do it. Without --result, the
    # exit code decides: 0 is ok, anything else failed. With --timeout, a
    # command still running after that many seconds is stopped, and its run
    # failed: a hung agent neither holds the agent's lock for hours nor goes
    # unrecorded

Each record is named by its start in UTC (20261007T060000Z-import.json, and
20261007T060000Z-import_01.json for a second run in that second), created
once and never written over; the newest KEEP stay and older ones are
removed. A record must never hold a key, a token, or a password: say
what happened, not what was used.
"""
import datetime
import json
import os
import re
import subprocess
import sys
import threading
from pathlib import Path

HERE = Path(__file__).resolve().parent
RUNS = HERE / "runs"
KEEP = 100
OUTCOMES = ("ok", "failed", "interrupted")
NAME = re.compile(r"^\d{8}T\d{6}Z.*\.json$")
ARTIDIR = os.environ.get("ARTIDIR", "artidir")


def now():
    return datetime.datetime.now().astimezone()


def clip(text, limit):
    """One line of at most `limit` characters."""
    text = " ".join(str(text).split())
    return text if len(text) <= limit else text[: limit - 1] + "…"


def artidir(*args, data=None):
    """Runs the artidir command with --json; its exit code and report."""
    done = subprocess.run([ARTIDIR, *args, "--json"], input=data, capture_output=True)
    try:
        return done.returncode, json.loads(done.stdout or b"{}")
    except ValueError:
        return done.returncode, {}


def reason(report):
    """Why artidir refused, as its report says."""
    return (report.get("error") or {}).get("reason", "unknown")


class Run:
    def __init__(self, job=None, runs=RUNS):
        self.job = job
        self.runs = Path(runs)
        self.start = now()
        self.steps = []
        self.written = []
        self.note = None
        self.outcome = None

    def __enter__(self):
        self.start = now()
        return self

    def step(self, step, ok=True, note=None):
        if len(self.steps) < 64:
            item = {"step": clip(step, 200), "ok": bool(ok)}
            if note:
                item["note"] = clip(note, 500)
            self.steps.append(item)

    def wrote(self, ref, revision):
        """Says the run left `revision` at `ref`, as `put --json` answers it."""
        if len(self.written) < 32:
            self.written.append({"ref": str(ref), "revision": str(revision)})

    def __exit__(self, kind, error, trace):
        if kind is not None:
            self.outcome = "interrupted" if issubclass(kind, KeyboardInterrupt) else "failed"
            self.note = self.note or "{}: {}".format(kind.__name__, error)
        self.write()
        return False

    def write(self):
        """Creates the record and prunes old ones; returns its name."""
        record = {
            "version": 1,
            "start": self.start.isoformat(timespec="seconds"),
            "end": max(now(), self.start).isoformat(timespec="seconds"),
            "outcome": self.outcome if self.outcome in OUTCOMES else "ok",
        }
        if self.job:
            record["job"] = self.job[:64]
        if self.note:
            record["note"] = clip(self.note, 500)
        if self.steps:
            record["steps"] = self.steps
        if self.written:
            record["wrote"] = self.written
        self.runs.mkdir(parents=True, exist_ok=True)
        stamp = self.start.astimezone(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
        words = re.sub(r"[^A-Za-z0-9_-]+", "-", self.job or "").strip("-")[:40]
        data = (json.dumps(record, ensure_ascii=False, indent=2) + "\n").encode()
        for n in range(100):
            # A later run in the same second takes "_01": "_" sorts after
            # ".", so the names keep the order the runs started in.
            name = stamp + ("-" + words if words else "") + ("_%02d" % n if n else "") + ".json"
            try:
                with open(self.runs / name, "xb") as out:
                    out.write(data)
                break
            except FileExistsError:
                continue
        prune(self.runs)
        return name


def prune(runs, keep=KEEP):
    """Removes all but the newest `keep` records, by name."""
    names = sorted(p.name for p in Path(runs).iterdir() if p.is_file() and NAME.match(p.name))
    for name in names[: max(0, len(names) - keep)]:
        (Path(runs) / name).unlink()


def wrap(job, command, result=False, timeout=None):
    """Runs `command`, passing its output through, and records it. With
    `result`, the command must end with a RESULT line; with `timeout`, it is
    stopped after that many seconds, and its run failed."""
    run = Run(job=job)
    said = {"last": None, "line": None}
    try:
        process = subprocess.Popen(command, stdout=subprocess.PIPE, text=True)
    except OSError as error:
        run.outcome, run.note = "failed", "Could not start: {}".format(error)
        run.write()
        return 127

    def pump():
        for line in process.stdout:
            sys.stdout.write(line)
            if line.startswith("RESULT:"):
                said["last"] = line[len("RESULT:"):].strip()
            elif line.strip():
                said["line"] = line.strip()

    reader = threading.Thread(target=pump, daemon=True)
    reader.start()
    try:
        code = process.wait(timeout=timeout)
        reader.join()
    except subprocess.TimeoutExpired:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
        seconds = "{:g} second{}".format(timeout, "" if timeout == 1 else "s")
        run.outcome, run.note = "failed", "Stopped after {} without finishing".format(seconds)
        run.write()
        return 124
    except KeyboardInterrupt:
        run.outcome, run.note = "interrupted", "Stopped before it finished"
        run.write()
        return 130
    last, said = said["last"], said["line"]
    if last:
        word, _, why = last.partition(":")
        run.outcome = word.strip() if word.strip() in OUTCOMES else "failed"
        run.note = why.strip() or None
    elif result:
        run.outcome = "failed"
        run.note = "Ended without a result" + (": " + said if said else "")
    else:
        run.outcome = "ok" if code == 0 else "failed"
        run.note = None if code == 0 else "Exited with {}".format(code)
    run.write()
    return code


def main(argv):
    args = list(argv[1:])
    job, result, timeout = None, False, None
    try:
        while args and args[0] != "--":
            flag = args.pop(0)
            if flag == "--job" and args:
                job = args.pop(0)
            elif flag == "--result":
                result = True
            elif flag == "--timeout" and args:
                timeout = float(args.pop(0))
                if timeout <= 0:
                    raise ValueError(timeout)
            else:
                raise ValueError(flag)
    except ValueError:
        job = None
    if not job or len(args) < 2:
        print("usage: record.py --job NAME [--result] [--timeout SECONDS] -- COMMAND [ARGS...]", file=sys.stderr)
        return 2
    return wrap(job, args[1:], result, timeout)


if __name__ == "__main__":
    sys.exit(main(sys.argv))
