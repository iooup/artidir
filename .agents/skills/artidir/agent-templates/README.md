# Agent templates

Starting points for an agent that fills an artidir app on its own, on a
schedule: on this Mac, or in the cloud while the Mac sleeps. The [create-agent](../create-agent.md) task says when to
use one and walks through it; this file says what each part is.

| Template | For | Its own files |
|---|---|---|
| `script-importer/` | Data that arrives as files — a bank's export, a list from another tool — merged into one data file. No model runs. | `importer.py`, `TASK.md`, `arti.json` |
| `scheduled-producer/` | What a coding agent writes each time from what it reads: a brief it keeps up to date, or a new digest each week. Its tools are `artidir get`, `artidir put` into what it writes alone, and Write into its own `state/work/`. | `TASK.md`, `arti.json` |
| `suggester/` | A judgment the user should make — a category, a tag, a date — suggested by a coding agent with no tools at all, written to the app's `data/suggestions/` for the app to show with Accept and Dismiss. Never the data itself. | `worker.py`, `PROMPT.md`, `TASK.md`, `arti.json` |
| `inbox-worker/` | What the user drops into an Inbox, sent to the app it belongs to: where the user answered, or where a coding agent with no tools at all says. Each item becomes a new file in its route's folder, never written over. | `worker.py`, `PROMPT.md`, `TASK.md`, `arti.json` |
| `outbox-worker/` | What the user asks of an app through its outbox — a message, a run, an answer — each taken once with `artidir take`, done by a table in the worker from each kind to one fixed command or to a coding agent with no tools at all, and answered with `artidir settle`. Its schedule also starts it when a file lands in the outbox. | `worker.py`, `PROMPT.md`, `TASK.md`, `arti.json` |
| `cloud-producer/` | What a coding agent writes in the cloud — a routine, or a CI job — and pushes to a Git repository made for it alone. On this Mac a script with no model fetches it and writes each file through `artidir put`, never over a change the user made. | `puller.py`, `TASK.md` (the cloud agent's prompt), `README.md`, `arti.json` |

Every agent made from them also gets the shared parts:

| Part | What it is |
|---|---|
| `record.py` | Writes a run record in `runs/` after each run, and keeps the newest hundred. The scripts also take from it `artidir()`, which runs the `artidir` command and returns its exit code and `--json` report, and `reason()`, why that command refused |
| `run/run.sh` | The one command that runs the agent: from its folder, one run at a time — its lock names the run's process, and a start takes over the lock of a run that was killed — with a PATH that finds `artidir` and the agent's CLI under `artidir-run` or `launchd` (`~/.local/bin` among its folders), no bytecode cache beside the card, `ARTIDIR_BY` set to its folder's name, so every `artidir put` it makes names the agent, and `ARTIDIR_RUN` set to the id `artidir-run` gave the run, or a new one, so what one run wrote is listed as one. Its last line is the task |
| `run/launchd.plist` | The schedule where `artidir-run` is not installed, rendered into `~/Library/LaunchAgents/` only after the user's yes |
| `run/launchd-outbox.plist` | An outbox-worker's schedule: `run/launchd.plist`, and the app's outbox folder watched, so a file that lands there starts `run/run.sh` |

## Making an agent from one

1. Copy the template's own files, `record.py`, and `run/` into
   `agents/<name>/` in the workspace.
2. Fill every `{{…}}`:

   | Placeholder | Holds |
   |---|---|
   | `{{NAME}}` | The agent's name, as the user calls it |
   | `{{FOLDER}}` | In a cloud producer's `README.md`: the agent's folder name in `agents/`, such as `cloud-brief`, which names its mirror |
   | `{{FILE_REF}}` | The data file an importer fills, by Ref: `main:apps/<app>/data/<file>` |
   | `"{{FILL}}"` | What a producer writes, each in quotes by Ref, file or folder |
   | `{{EXPECT}}` | The longest it lets pass between writes, such as `P1D`, and a fill that changes more slowly its own, `{ "ref": "…", "expect": "P8D" }`. Settled now, written into the card only once its schedule is installed (step 5) |
   | `{{READS}}`, `{{WRITES}}` | In a producer's `TASK.md`: the files it reads and those it writes, by Ref, each with a few words. Name a new file by a pattern, `main:apps/notebook/data/reviews/<date>-weekly-review.html` |
   | `{{WHEN}}` | When it runs, in words: "every hour". A card names it once its schedule is installed (step 5), a cloud producer's for its routine at once |
   | `{{INPUT}}`, `{{WHAT_IT_ADDS}}`, `{{WHAT_TO_DO}}` | The task, in a sentence or a few steps |
   | `{{AGENT_CLI}}` | The coding agent's command, such as `claude -p` |
   | `{{INBOX_REF}}` | The Inbox it routes, by Ref: `main:apps/inbox` |
   | `{{APP_REF}}` | The app a suggester suggests for, or whose outbox an outbox-worker carries out, by Ref: `main:apps/budget` |
   | `{{RECEIPTS_REF}}` | In an outbox-worker: the receipts file the app's `arti.json` names in `outbox`, by Ref: `main:apps/desk/data/receipts.json` |
   | `{{KINDS}}` | In an outbox-worker's `worker.py`: one line for each kind of request the app makes and the user agreed to, `"run-tests": {"command": ["make", "test"]},` or `"message": {"agent": "PROMPT.md"},`. The app's `README.md` or its page says its kinds. Work that takes long also holds `"tell": {"done": "…", "failed": "…"}`, two lines in the app's language: `worker.py` then writes the one that is true in the app's waiting file when it ends, and the card's `fills` name that file too |
   | `{{WHAT_EACH_KIND_DOES}}` | In an outbox-worker's `TASK.md`: what each kind of `{{KINDS}}` does, in a few words |
   | `{{WHAT_IT_SUGGESTS}}` | What a suggester suggests, in a few words: "a category for each payment To sort" |
   | `{{WHAT_TO_SUGGEST}}` | In a suggester's `PROMPT.md`: what each item is, and the fields of a suggestion the app's schema takes |
   | `"{{ROUTE_FOLDER}}"` | One Ref for each route's `folder` in the inbox's `data/routes.json`, each in quotes: `"main:apps/tasks/data/inbox", "main:apps/notebook/data/notes"` |
   | `{{FILL_REF}}` | The folder a cloud producer's repository `data/` fills, by Ref: an app's `data/` or a folder in it, `main:apps/notebook/data/briefs` |
   | `{{REMOTE_URL}}`, `{{BRANCH}}` | The cloud producer's repository, as git fetches it — `https://…` or `git@…:…`, never with a password in it — and the branch its agent pushes |
   | `{{JOB}}` | The name a cloud producer's records give its job, such as `brief`; never `pull`, the puller's own |
   | `{{CLOUD_RUNNER}}`, `{{GIT_HOST}}` | What runs the cloud agent, "a Claude Code routine" or "a CI job", and the Git host its repository is on |
   | `{{WHAT_IT_WRITES}}` | In a cloud producer's `README.md`: what it writes, in a few words |
   | `{{COMMAND}}` | `run/run.sh`'s last line, or lines, below |

   `run/run.sh`'s last line — never with `exec`, which would skip the
   line that frees the lock — is, for a script-importer:

   ```sh
   python3 importer.py
   ```

   and for a scheduled producer on Claude Code, whose tools stay narrow —
   `Bash` and Write alone, no MCP server, a cost cap a run, `artidir get`
   anywhere, Write only into its own `state/work/`, and `artidir put` only
   into what it writes, one rule for each Ref of `{{WRITES}}`. It writes a
   file's content into `state/work/` and saves it with `--from`, since
   Claude Code refuses a command that carries a long content itself. The
   task's last line names `state/work/` by the folder's own path, which
   `run.sh` holds in `$folder`: the one artidir-run names, or, run by
   hand, its own, never read from a link. Claude Code allows a write only
   where one rule holds both the path asked for and the file it leads
   to. Run by hand, nothing on the way is a link, and a rule relative to
   the folder holds both; in the copy artidir-run runs, `state` is the
   link it made to the folder's own, and only a rule by the folder's path
   does. A path such a rule would read as more than a path, a pattern or
   more than one rule, is never written into one: the run records why
   and asks nothing of the coding agent. The lines:

   ```sh
   work="$folder/state/work" rule="Edit(./state/work/**)"
   if [ -n "${ARTIDIR_RUN_FOLDER:-}" ]; then
     case "$work" in
       *[[:cntrl:]]*|*'"'*|*'('*|*')'*|*','*|*'*'*|*';'*|*'<'*|*'>'*|*'?'*|*'['*|*'\'*|*']'*|*'`'*|*'{'*|*'|'*|*'}'*)
         python3 record.py --job produce --result -- printf 'RESULT: failed: %s\n' "Its folder's path holds a character a permission rule reads as more than a path; nothing was asked of the coding agent: move or rename the folder"
         exit 1 ;;
     esac
     rule="Edit(/$work/**)"
   fi
   python3 record.py --job produce --result --timeout 1800 -- "${CLAUDE:-claude}" -p "$(cat TASK.md; printf '\nYour work folder, state/work/, is %s.\n' "$work")" --tools Bash,Write --strict-mcp-config --permission-mode dontAsk --max-budget-usd 1 --allowedTools "Bash(artidir get *)" "$rule" "Bash(artidir put main:apps/<app>/data/<file> *)" "Bash(artidir put main:apps/<app>/data/<folder>/*)"
   ```

   `--result` records a run that ends without a `RESULT:` line as failed,
   with the agent's last words: an agent that stops short of its task did
   not do it. `--timeout` stops a run still going after that many seconds
   and records it as failed, so a hung agent does not hold its lock for
   hours. A file's rule has a space before its `*`, since the arguments follow
   the Ref; a folder's has none, since the file's name follows its `/`.
   Claude Code reads a space before a trailing `*`, and the `:*` suffix,
   as a space the command must have there.

   and for an inbox-worker, a suggester, or an outbox-worker:

   ```sh
   python3 worker.py
   ```

   and for a cloud producer, whose runner on this Mac is its puller:

   ```sh
   python3 puller.py
   ```

3. For an importer, write `read_rows` and `merge` in `importer.py`; leave
   the rest as it is. For a suggester, write `pending` and `valid` in
   `worker.py` the same way. An inbox-worker needs nothing more; its tools
   are in `worker.py`'s `AGENT`, and, like a suggester's, are none. An
   outbox-worker needs only `KINDS`: each action reads the outbox file on
   its standard input, a command named there by fixed words alone, never
   with anything the file holds. Where an action runs the coding agent,
   the card's `runner` names its CLI, `by hand: sh run/run.sh, claude -p`,
   and its `uses` it, as an inbox-worker's card does.
4. Run it once as its runner will, with nothing of your shell's
   environment, `env -i HOME="$HOME" /bin/sh agents/<name>/run/run.sh`,
   then read the newest file in `runs/`.
5. Start it on its own, after the user's yes. An agent has one runner:
   `artidir-run` where it is installed, the system's own schedule where it
   is not.

   **Where `artidir-run` is installed** — `artidir-run status` answers,
   and says its service is installed — show the user the line that
   enables the agent, with its interval written as a card's `expect` is:

   ```sh
   artidir-run enable agents/<name> --every PT1H
   ```

   It takes the agent's folder as it is now and runs only that, from a
   copy it keeps, whose `state`, `runs`, and `arti.json` lead to the
   agent's own: a change to its files starts nothing until the user
   enables it again, unless they enabled it with `--follow`
   ([create-agent](../create-agent.md#from-a-template) says when to offer
   it). Without
   `--every` it starts only when the user says `artidir-run start <name>`,
   or, for an outbox-worker, when a file lands in the outbox its card's
   receipts name, never sooner than ten seconds after its last start;
   give an outbox-worker an `--every` too, since a start that a run by
   hand turned away waits for the next. It writes the card's `runner`
   itself; with `--every`, give the card
   `{{EXPECT}}` in the same step. `artidir-run disable <name>` pauses or
   removes it, and writes the card back to run by hand with no `expect`.
   An agent whose schedule `launchd` runs leaves it in the step that
   enables it: show its `launchctl bootout` and `rm` lines, below, with
   the `enable` line.

   **Where it is not installed**, show the user the schedule before
   installing it: `{{LABEL}}` is `com.artidir.agent.<name>`, `{{AGENT_DIR}}`
   the folder's full path, `{{SECONDS}}` the interval. An outbox-worker's
   schedule is `run/launchd-outbox.plist`, and `{{OUTBOX_DIR}}` the full
   path of the app's outbox folder: the app's `data/` and the folder its
   `arti.json` names in `outbox`. `launchd` starts it when a file lands
   there, and at its interval besides: a start can be missed, and a run
   still going turns a second away, so the next interval takes what either
   left. Installing is the user's to approve:

   ```sh
   launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.artidir.agent.<name>.plist
   ```

   and removing it:

   ```sh
   launchctl bootout gui/$(id -u)/com.artidir.agent.<name>
   rm ~/Library/LaunchAgents/com.artidir.agent.<name>.plist
   ```

   Until it is installed the card says the agent runs by hand and holds no
   `expect`, so the Agents section shows it on request rather than late for
   a schedule that does not run. Once it is installed, make the card say so
   in the same step: its `runner` names the schedule, `launchd: run/run.sh
   {{WHEN}}`, with the agent's CLI as the template's runner names it, and
   it gains `{{EXPECT}}`. Removing the schedule sets both back.

## A cloud producer

Its agent runs where the user's cloud runs it, so the Mac may sleep. Its
one door into artidir is the repository: `data/` holds what it writes, at
the paths they take under `{{FILL_REF}}`, and `runs/` its records. On this
Mac, `puller.py` fetches the repository into a mirror outside the
workspace, `~/Library/Application Support/artidir-agents/<name>.git`, and
never checks it out. It writes each file the cloud changed through
`artidir put` — new files first, `--create` for a file that is not there,
`--base` with the revision it wrote last for one it wrote before — and
copies the cloud's new records into `runs/`. A file the user changed here
is never written over, and one the app refuses is not taken: the cloud's
version waits in `state/conflicts/` or `state/refused/`, and a record of
the puller's own says so. A file the cloud removes is never removed here.
Nothing else in the repository reaches the Mac. Before the first run:

1. The user makes a private repository for this agent alone on their Git
   host, with its own tools, and gives the routine access to it alone. On
   this Mac, git reads it with its own credentials: the Keychain's helper
   for `https`, or an ssh key. No token goes in the folder or the URL.
2. Copy the schemas of what it writes into the repository's `schemas/`
   for the cloud agent to read, and push them, after the user's yes.
3. The user makes the routine with their cloud's own tools: its repository,
   `TASK.md` as its whole prompt, and its schedule. In CI, a scheduled job
   runs the coding agent's CLI with `TASK.md` kept in the CI's settings,
   with a token that may push to this repository alone. The prompt stays
   out of the repository, which the cloud agent itself can change.
4. Fill `REMOTE`, `BRANCH`, and `FILL` in `puller.py`. Run the routine
   once, then `sh agents/<name>/run/run.sh`, and read `runs/`: the
   routine's record arrives there, and the data in the app.
5. The puller's schedule is every 15 minutes: `{{SECONDS}}` is `900`.
   It is `launchd`'s even where `artidir-run` is installed, which starts
   no agent whose card says it runs in the cloud. Once both run — the
   routine and the puller — the card's `runner` says `pulled by launchd:
   run/run.sh every 15 minutes`, and it gains `{{EXPECT}}`.

## Another coding agent

The templates call Claude Code (`claude -p`). Another coding agent's CLI
fits where it can hold the same tools.

- **A suggester, an inbox-worker, and an outbox-worker** give their
  agent no tools at all.
  Any CLI fits that answers one prompt in text with every tool off (files,
  shell, MCP servers, and whatever its own plugins add) and reads no
  instructions but the prompt. Put its command in `AGENT` in `worker.py`,
  and name it in the card's `runner` and `uses`.
- **A scheduled producer** depends on rules its card promises: `artidir
  put` only into what it writes, and edits only in its `state/work/`.
  Claude Code's `--allowedTools` states them. A CLI that allows tools by
  name alone, never by command or path, would give it more than its card
  says, so keep it on one that states those rules.

## What stays out

No key, token, or password goes in the folder, not even in a hidden file.
Where a script needs a service that takes a key, it asks through
`artidir-keys`, which keeps the key in the system's keychain, bound to one
host, and sends one request there with it:

```python
done = subprocess.run(
    ["artidir-keys", "send", "weather", "GET", "/v1/forecast?city=Riyadh",
     "--host", "api.example.com", "--json"],
    input="", capture_output=True, text=True, timeout=150,
)
answer = json.loads(done.stdout)  # {"status", "type", "body"}, or {"error": {"code", "message"}}
```

The timeout is longer than its own bounds: up to a minute for the
keychain, then `KeysSendMaxSeconds` for the request. It exits 0 when the
service answers 2xx and 4 when it answers with another status, the body
passed on in both. Any other exit passes no answer on, and `--json` says
why in `error.code`. A refusal, or a store that gives no key, sends
nothing; `timed_out`, `too_large`, `answer_held_key`, and `curl_failed`
may follow a request that reached the service, so a script does not
send it again unasked. The user binds the key once, at their terminal,
with the line you show them, `artidir-keys add weather --host
api.example.com`, which asks for the key itself; never ask them for it.
In an outbox-worker a kind can be the request itself, with the outbox
file as its body:
`"notify": {"command": ["artidir-keys", "send", "notify", "POST", "/v1/messages", "--host", "api.example.com", "--header", "Content-Type: application/json", "--json"]},`.
With `--json` its exit code decides, done when the service answers 2xx,
and the receipt's note is the report's line; without it, a `RESULT:` line
in the service's own answer would. An agent in the cloud keeps its keys
in its runner's own store. artidir's `check` warns of text that looks
like a key, though it never reads a hidden file such as `.env`.
