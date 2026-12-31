#!/usr/bin/env python3
import json, os, sys
args = sys.argv[1:]
assert args[0] == "-p" and "The items:" in args[1], args[:2]
assert args[args.index("--tools") + 1] == "", args
assert args[args.index("--permission-mode") + 1] == "dontAsk", args
assert "--strict-mcp-config" in args, args
prompt = args[1]
items = json.loads(prompt[prompt.index("The items:") + len("The items:"):])
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write(json.dumps([item["text"] for item in items], ensure_ascii=False) + "\n")
if os.environ["FAKE_AGENT"] == "fail":
    sys.exit(3)
for item in items:
    if "stamps" in item["text"]:
        print("DECISION: " + json.dumps({"n": item["n"], "route": "task"}))
    elif "عشاء" in item["text"]:
        print("DECISION: " + json.dumps({"n": item["n"], "route": "note"}))
    elif "Habits" in item["text"]:
        print("DECISION: " + json.dumps({"n": item["n"], "question": "A book: keep it as a note?"}))
print("RESULT: ok")
