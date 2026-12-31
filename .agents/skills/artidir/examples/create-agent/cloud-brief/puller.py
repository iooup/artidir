#!/usr/bin/env python3
"""Morning brief: brings what a cloud agent pushes to its repository into
main:apps/notebook/data/briefs — made from artidir's cloud-producer template. README.md says
how the two halves fit; TASK.md is the cloud agent's task.

Run by run/run.sh (by hand to try it, or from launchd once the user agrees).
It fetches the repository into a mirror of its own, outside every folder
artidir shows, and never checks it out. Each file under the repository's
data/ that the cloud changed is written to the same path under FILL through
artidir: a new file with --create, one this script wrote before with --base,
so the app's schemas check it and history keeps what it replaces. A file
the user changed here is never written over, and the app may refuse one:
the cloud's version then waits in state/ for the user. New files go before
the files they replace, so a file that names a new one never arrives first.
The cloud agent's run records under runs/ are copied into this folder's
runs/, where artidir shows them. This script records a run of its own only
when a file waits for the user or the pull failed, and once more when
nothing waits again; then the newest record is the cloud agent's.

Only REMOTE, BRANCH, and FILL are this agent's own; the rest is the
template's. No model runs here, and only git reaches the network, with the
credentials git's helper or ssh's agent keeps.
"""
import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from record import Run, artidir, clip, prune, reason  # noqa: E402

REMOTE = "https://git.example.com/me/morning-brief.git"  # the cloud agent's repository, with no password in it
BRANCH = "main"  # the branch the cloud agent pushes
FILL = "main:apps/notebook/data/briefs"  # the folder its data/ fills, by Ref: an app's data/ or a folder in it

# The mirror, outside the workspace: no .git ever enters a folder artidir shows.
MIRROR = Path.home() / "Library" / "Application Support" / "artidir-agents" / (HERE.name + ".git")
STATE = HERE / "state"
RUNS = HERE / "runs"
WAITS = {"conflict": STATE / "conflicts", "refused": STATE / "refused"}
WRITE_MAX = 10 * 1024 * 1024  # artidir's WriteMaxBytes: a larger file is refused unread
DATA_MAX = 10000  # artidir's DataMaxFiles
RECORD_MAX = 64 * 1024  # artidir's AgentRunMaxBytes
RECORD = re.compile(r"^\d{8}T\d{6}Z[A-Za-z0-9_.-]*\.json$")
KEEP = 100
RETRY = ("unavailable", "internal", "unknown")  # refusals the next run may not meet
# Git's variables that name a repository, its work tree, index, or objects
# (`git rev-parse --local-env-vars`), as git names them now; local_vars()
# adds those a later git names. Inherited from a hook or a scheduler, they
# would point git at another repository, the user's own, and make it bare;
# the rest, such as GIT_SSH_COMMAND or GIT_ASKPASS, stay.
LOCAL = ("GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_CONFIG", "GIT_CONFIG_PARAMETERS", "GIT_CONFIG_COUNT",
         "GIT_OBJECT_DIRECTORY", "GIT_DIR", "GIT_WORK_TREE", "GIT_IMPLICIT_WORK_TREE", "GIT_GRAFT_FILE",
         "GIT_INDEX_FILE", "GIT_NO_REPLACE_OBJECTS", "GIT_REPLACE_REF_BASE", "GIT_PREFIX", "GIT_SHALLOW_FILE",
         "GIT_COMMON_DIR")
LOCAL_NAMED = []  # what this git names besides, once asked


def local_vars():
    """LOCAL, and the variables this git names as a repository's own, asked
    once without LOCAL (`git rev-parse --local-env-vars` needs no
    repository), so a later git's new one is left out too."""
    if not LOCAL_NAMED:
        env = {name: value for name, value in os.environ.items() if name not in LOCAL}
        try:
            done = subprocess.run(["git", "rev-parse", "--local-env-vars"], capture_output=True, env=env, timeout=30)
            named = done.stdout.decode(errors="replace").split() if done.returncode == 0 else []
        except (OSError, subprocess.SubprocessError):
            named = []
        LOCAL_NAMED.extend(set(LOCAL).union(name for name in named if name.startswith("GIT_")))
    return LOCAL_NAMED


def git_env():
    """The environment git runs in: this one without local_vars(), never
    asking for anything: credentials come from git's helper or ssh's agent,
    or the command fails."""
    env = {name: value for name, value in os.environ.items() if name not in local_vars()}
    env["GIT_TERMINAL_PROMPT"] = "0"
    env.setdefault("GIT_SSH_COMMAND", "ssh -o BatchMode=yes")
    return env


def git(*args, binary=False):
    """Runs git on the mirror, in git_env()."""
    done = subprocess.run(["git", "--git-dir", str(MIRROR), *args], capture_output=True, env=git_env(), timeout=300)
    if done.returncode != 0:
        verb = args[2] if args[0] == "-c" else args[0]
        raise RuntimeError("git %s failed: %s" % (verb, clip(done.stderr.decode(errors="replace"), 300)))
    return done.stdout if binary else done.stdout.decode(errors="replace")


def revision(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def load(name, empty):
    try:
        return json.loads((STATE / name).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return empty


def save(name, value):
    """Replaces a state file whole, so a run stopped part way leaves the
    last one."""
    STATE.mkdir(parents=True, exist_ok=True)
    temp = STATE / (name + ".tmp")
    temp.write_text(json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(temp, STATE / name)


def fetch():
    """The commit the cloud agent last pushed to BRANCH, or None before its
    first push."""
    if "{" in REMOTE + BRANCH + FILL:
        raise RuntimeError("puller.py is not filled in")
    if re.search(r"://[^/@]*:[^/@]*@", REMOTE):
        raise RuntimeError("REMOTE holds a password; keep it in git's credential helper")
    if HERE.parent.parent in MIRROR.parents:
        raise RuntimeError("the mirror must be outside the workspace")
    if not (MIRROR / "HEAD").is_file():
        MIRROR.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["git", "init", "--bare", "--quiet", str(MIRROR)],
                       check=True, capture_output=True, env=git_env())
    git("-c", "transfer.fsckObjects=true", "fetch", "--quiet", "--no-tags", "--prune",
        REMOTE, "+refs/heads/*:refs/remotes/producer/*")
    try:
        return git("rev-parse", "--verify", "--quiet", "refs/remotes/producer/%s^{commit}" % BRANCH).strip()
    except RuntimeError:
        return None


def tree(commit, folder):
    """The files under `folder` in `commit`, by their path below it:
    {path: (object, size)}. Links and submodules are left out."""
    files = {}
    for entry in git("ls-tree", "-r", "-l", "-z", commit, "--", folder + "/").split("\0"):
        meta, _, path = entry.partition("\t")
        if not path:
            continue
        mode, kind, obj, size = meta.split()
        if kind == "blob" and mode in ("100644", "100755"):
            files[path[len(folder) + 1:]] = (obj, int(size))
    return files


def unsafe(path):
    """Why `path` must not be written, or None: artidir reads no hidden name."""
    parts = path.split("/")
    if "\ufffd" in path or any(not part or part.startswith(".") for part in parts):
        return "a hidden or unreadable name"
    return None


def hold(held, path, obj, why, data):
    """Keeps the cloud's version of `path` in state/ for the user. True when
    it waits for the first time. A name that is not safe gets no copy."""
    copy = data is not None and not unsafe(path)
    if not unsafe(path):
        for folder in WAITS.values():
            (folder / path).unlink(missing_ok=True)
    if copy:
        target = WAITS["conflict" if why == "conflict" else "refused"] / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    news = held.get(path, {}).get("object") != obj
    held[path] = {"object": obj, "why": why, "copy": copy}
    return news


def release(held, path):
    held.pop(path, None)
    if not unsafe(path):
        for folder in WAITS.values():
            (folder / path).unlink(missing_ok=True)


def settle(held, applied, files):
    """Lets go of what no longer waits: a file the cloud removed, and one
    whose waiting copy the user deleted — to keep their own, or to stop
    being asked about a file the app refused. The cloud's next change to
    that file asks again."""
    for path, entry in list(held.items()):
        if path not in files:
            release(held, path)
        elif entry.get("copy") and not (WAITS["conflict" if entry["why"] == "conflict" else "refused"] / path).exists():
            applied[path] = {"object": entry["object"], "revision": applied.get(path, {}).get("revision")}
            held.pop(path)


def pull(files, applied, held, run):
    """Writes what the cloud changed through artidir. True when a file
    waits for the user for the first time."""
    news = False
    creates, replaces = [], []
    for path in sorted(files):
        obj, size = files[path]
        if applied.get(path, {}).get("object") == obj:
            continue
        why = unsafe(path) or ("too_large" if size > WRITE_MAX else None)
        if why:
            news |= hold(held, path, obj, why, None)
            continue
        data = git("cat-file", "blob", obj, binary=True)
        ref = FILL + "/" + path
        code, got = artidir("get", ref)
        if code != 0 and reason(got) == "not_found":
            creates.append((path, obj, data, None))
        elif code != 0:
            raise RuntimeError("artidir get refused: " + reason(got))
        elif got["revision"] == revision(data):
            applied[path] = {"object": obj, "revision": got["revision"]}
            release(held, path)
        elif got["revision"] == applied.get(path, {}).get("revision"):
            replaces.append((path, obj, data, got["revision"]))
        else:
            news |= hold(held, path, obj, "conflict", data)
    for path, obj, data, base in creates + replaces:
        code, put = artidir("put", FILL + "/" + path, *(("--base", base) if base else ("--create",)), data=data)
        if code == 0:
            applied[path] = {"object": obj, "revision": put["revision"]}
            release(held, path)
            save("applied.json", applied)
            run.step(("Replaced " if base else "Added ") + path)
        elif reason(put) in ("conflict", "exists"):
            news |= hold(held, path, obj, "conflict", data)
        elif reason(put) in RETRY:
            raise RuntimeError("artidir put refused: " + reason(put))
        else:
            news |= hold(held, path, obj, reason(put), data)
    save("applied.json", applied)
    save("held.json", held)
    return news


def copy_records(commit):
    """Copies the cloud agent's new run records into runs/, each created
    once and never written over; the newest KEEP stay."""
    last = load("records.json", {}).get("last", "")
    records = tree(commit, "runs")
    names = sorted(name for name, (_, size) in records.items()
                   if RECORD.match(name) and name > last and size <= RECORD_MAX)
    RUNS.mkdir(exist_ok=True)
    for name in names[-KEEP:]:
        try:
            with open(RUNS / name, "xb") as out:
                out.write(git("cat-file", "blob", records[name][0], binary=True))
        except FileExistsError:
            continue
    if names:
        save("records.json", {"last": names[-1]})
    prune(RUNS, KEEP)


def mine_waits():
    """The newest record when it is this script's own and asks for the
    user's attention, or None."""
    names = sorted(p.name for p in RUNS.iterdir() if RECORD.match(p.name)) if RUNS.is_dir() else []
    try:
        newest = json.loads((RUNS / names[-1]).read_text(encoding="utf-8")) if names else {}
    except (OSError, ValueError):
        return None
    mine = isinstance(newest, dict) and newest.get("job") == "pull" and newest.get("outcome") != "ok"
    return newest if mine else None


def tell(run, held):
    """Says in the run's record what waits for the user."""
    for path, entry in sorted(held.items()):
        if entry["why"] == "conflict":
            run.step("Kept yours: " + path, ok=False,
                     note="You changed it here; the cloud's version waits in state/conflicts/%s. "
                          "Put it with artidir to take it, or delete it to keep yours" % path)
        elif entry.get("copy"):
            run.step("Refused: " + path, ok=False,
                     note="The app refused it (%s); the cloud's version waits in state/refused/%s until the "
                          "cloud sends one the app takes. Delete it to stop asking" % (entry["why"], path))
        else:
            run.step("Not taken: " + path, ok=False,
                     note="%s; it stays in the repository until the cloud changes it" % entry["why"])
    refused = sum(1 for entry in held.values() if entry["why"] != "conflict")
    run.outcome = "failed" if refused else "interrupted"
    run.note = "%d file%s wait%s for you: %s" % (
        len(held), "" if len(held) == 1 else "s", "s" if len(held) == 1 else "",
        ", ".join(sorted(held)))


def main():
    run = Run(job="pull")
    try:
        commit = fetch()
        pulled = load("pulled.json", {}).get("commit")
        applied = load("applied.json", {})
        held = load("held.json", {})
        news = False
        if commit:
            files = tree(commit, "data")
            if len(files) > DATA_MAX:
                raise RuntimeError("the repository's data/ holds more than %d files" % DATA_MAX)
            settle(held, applied, files)
            save("applied.json", applied)
            save("held.json", held)
            if commit != pulled or held:
                news = pull(files, applied, held, run)
                copy_records(commit)
                save("pulled.json", {"commit": commit})
        if held and (news or commit != pulled):
            tell(run, held)
            run.write()
        elif not held and mine_waits():
            run.note = "Nothing waits now"
            run.write()
    except Exception as error:
        run.outcome, run.note = "failed", clip("{}: {}".format(type(error).__name__, error), 500)
        # One record for a failure that lasts, such as a Mac offline for a day.
        if (mine_waits() or {}).get("note") != run.note:
            run.write()
        raise


if __name__ == "__main__":
    main()
