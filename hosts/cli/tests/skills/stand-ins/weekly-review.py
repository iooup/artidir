#!/usr/bin/env python3
import json, os, re, subprocess, sys
args = sys.argv[1:]
assert args[0] == "-p" and args[1].startswith("You are Weekly review,"), args[:2]
assert "{{" not in args[1]
assert args[args.index("--tools") + 1] == "Bash,Write", args
assert args[args.index("--permission-mode") + 1] == "dontAsk", args
assert "--strict-mcp-config" in args, args
work = re.search(r"\nYour work folder, state/work/, is (/.+)\.$", args[1]).group(1)
# From the copy artidir-run keeps, told the agent's folder: the rule names
# it by its own path. By hand, in the folder itself: the rule is relative
# to it.
folder = os.environ.get("ARTIDIR_RUN_FOLDER") or os.getcwd()
assert work == folder + "/state/work", (work, folder)
if os.environ.get("ARTIDIR_RUN_FOLDER"):
    rule = "Edit(/%s/**)" % work
else:
    rule = "Edit(./state/work/**)"
tools = args[args.index("--allowedTools") + 1 :]
assert tools == [
    "Bash(artidir get *)",
    rule,
    "Bash(artidir put main:apps/notebook/data/reviews/*)",
    "Bash(artidir put main:apps/tasks/data/inbox/*)",
], args

def allowed(path, rules):
    """As Claude Code allows a write: one Edit rule holds both the path
    asked for and the file it leads to."""
    real = os.path.realpath(path)
    for rule in rules:
        if not (rule.startswith("Edit(") and rule.endswith("/**)")):
            continue
        root = rule[len("Edit("):-len("/**)")]
        if root.startswith("//"):
            root = root[1:]
        elif root.startswith("./"):
            root = os.path.join(os.getcwd(), root[2:])
        else:
            continue
        if all(p.startswith(root + "/") for p in (path, real)):
            return True
    return False
artidir = os.environ["ARTIDIR"]
def get(ref):
    out = json.loads(subprocess.run([artidir, "get", ref, "--json"], capture_output=True, check=True).stdout)
    return json.loads(out["content"])
def create(ref, text):
    # As the task says: the content into state/work/, by the path its last
    # line gives, then put --from it.
    os.makedirs("state/work", exist_ok=True)
    name = "state/work/" + ref.rsplit("/", 1)[1]
    path = os.path.join(work, ref.rsplit("/", 1)[1])
    assert allowed(path, tools), path
    open(path, "w").write(text)
    done = subprocess.run([artidir, "put", ref, "--create", "--from", name, "--json"], capture_output=True)
    if done.returncode != 0:
        assert json.loads(done.stdout)["error"]["reason"] == "exists", done.stdout
board = get("main:apps/tasks/data/board.json")
month = get("main:apps/budget/data/months/2026-09.json")
day = os.environ["FAKE_TODAY"]
done = "".join("<li dir=\"auto\">%s</li>" % t["title"] for t in board["tasks"] if t["column"] == "done")
waiting = sum(1 for e in month["entries"] if "category" not in e and e.get("kind") != "income")
create("main:apps/notebook/data/reviews/%s-weekly-review.html" % day,
       "<!doctype html>\n<title>Week 40 review</title>\n<h1>Week 40 review</h1>\n<ul>%s</ul>\n<p>%d entries wait To sort</p>\n" % (done, waiting))
create("main:apps/tasks/data/inbox/%s-weekly-review.txt" % day, "File the %d entries To sort in Budget\n" % waiting)
print("Wrote the review.\nRESULT: ok")
