#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
assert args[0] == "-p" and "You are answering one request" in args[1], args[:2]
assert args[args.index("--tools") + 1] == "", args
assert args[args.index("--permission-mode") + 1] == "dontAsk", args
assert "--strict-mcp-config" in args, args
request = json.load(sys.stdin)
assert request["kind"] == "message", request
assert not any(request["text"] in arg for arg in args), "the file reached the command line"
if "weather" in request["text"]:
    print("Looking outside.")
    print("RESULT: done: Sunny, 21°C")
elif "delete" in request["text"]:
    print("RESULT: refused: I may not delete files")
else:
    print("I am not sure.")
