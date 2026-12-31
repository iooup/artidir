#!/usr/bin/env python3
import json, os, sys
args = sys.argv[1:]
assert args[0] == "-p" and "The items:" in args[1], args[:2]
assert args[args.index("--tools") + 1] == "", args
assert args[args.index("--permission-mode") + 1] == "dontAsk", args
assert "--strict-mcp-config" in args, args
prompt = args[1]
known = json.loads(prompt[prompt.index("What you need to know:") + len("What you need to know:"):prompt.index("The items:")])
assert [c["id"] for c in known["categories"]][:2] == ["home", "groceries"], known
items = json.loads(prompt[prompt.index("The items:") + len("The items:"):])
assert all("id" not in item for item in items), items
with open(os.environ["FAKE_LOG"], "a") as log:
    log.write(json.dumps([item["payee"] for item in items], ensure_ascii=False) + "\n")
if os.environ["FAKE_AGENT"] == "fail":
    sys.exit(3)
for item in items:
    if "Bookstore" in item["payee"]:
        print("SUGGESTION: " + json.dumps({"n": item["n"], "category": "kids", "match": "Bookstore", "why": "School supplies."}))
    elif "تاكسي" in item["payee"]:
        print("SUGGESTION: " + json.dumps({"n": item["n"], "category": "transport", "match": "Uber", "why": "مشوار"}, ensure_ascii=False))
    elif "POS" in item["payee"]:
        print("SUGGESTION: " + json.dumps({"n": item["n"], "category": "travel"}))
print("RESULT: ok")
