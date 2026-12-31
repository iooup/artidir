#!/bin/sh
# The one command that runs this agent — artidir-run once the user enables
# it, or launchd (run/launchd.plist) — and the one to run by hand to try it:
# from the agent's folder, one run at a time.
# The task itself is the last line; everything above is the same for every
# agent made from artidir's templates.
cd "$(dirname "$0")/.." || exit 1
# Neither gives a shell's PATH: name where artidir and a coding agent's CLI
# are put, ~/.local/bin among them.
PATH="$HOME/.local/bin:/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin:/Applications/artidir.app/Contents/MacOS:$PATH"
export PATH
# No bytecode cache beside the card: artidir shows the agent's folder.
export PYTHONDONTWRITEBYTECODE=1
# Every write it makes names the agent in history, --by or not, and the
# run it belongs to, --run or not: the id artidir-run gave it, or a new one.
ARTIDIR_BY="${PWD##*/}"
export ARTIDIR_BY
ARTIDIR_RUN="${ARTIDIR_RUN:-$(date -u +%Y%m%dt%H%M%S)-$$}"
export ARTIDIR_RUN
# The agent's own folder: the one artidir-run names, as it checked it,
# when it runs the copy it keeps, whose state, runs, and arti.json are
# links back there; or, run by hand, this one, which holds its own. No
# link is read to find it: a writer of the workspace could plant one.
if [ -n "${ARTIDIR_RUN_FOLDER:-}" ]; then
  folder=$ARTIDIR_RUN_FOLDER
else
  for name in state runs arti.json; do
    if [ -L "$name" ]; then
      echo "run.sh: $name is a link, and an agent's folder holds its own: remove it" >&2
      exit 1
    fi
  done
  folder=$(pwd -P)
fi
mkdir -p state
# The lock is a folder this script makes. One that is a link, which no run
# makes, is refused before it is read: what it leads to is not this
# agent's to remove.
for name in state/lock state/lock.take; do
  if [ -L "$name" ]; then
    echo "run.sh: $name is a link, which no run makes: remove it" >&2
    exit 1
  fi
done
# The lock holds the process id of the run that holds it. A run that was
# killed left it, and its process is gone: the next start takes it over,
# one start at a time (lock.take). A lock with no id, or whose id another
# process holds now, is taken over once it is six hours old.
if mkdir state/lock.take 2>/dev/null; then
  # Only a plain file, and only its first bytes: a pipe or a device put
  # there makes no run wait.
  held=
  if [ -f state/lock/pid ] && [ ! -L state/lock/pid ]; then
    held=$(head -c 32 state/lock/pid 2>/dev/null)
  fi
  if [ -n "$held" ] && ! kill -0 "$held" 2>/dev/null; then
    rm -f state/lock/pid
    rmdir state/lock 2>/dev/null
  fi
  rmdir state/lock.take
fi
find "$folder/state" -maxdepth 1 \( -name lock -o -name lock.take \) -type d -mmin +360 \
  -exec rm -rf {} + 2>/dev/null
if ! mkdir state/lock 2>/dev/null; then
  echo "run.sh: a run of this agent is still going" >&2
  exit 0
fi
echo $$ > state/lock/pid
trap 'rm -f state/lock/pid; rmdir state/lock 2>/dev/null' EXIT
trap 'exit 130' INT TERM
work="$folder/state/work" rule="Edit(./state/work/**)"
if [ -n "${ARTIDIR_RUN_FOLDER:-}" ]; then
  case "$work" in
    *[[:cntrl:]]*|*'"'*|*'('*|*')'*|*','*|*'*'*|*';'*|*'<'*|*'>'*|*'?'*|*'['*|*'\'*|*']'*|*'`'*|*'{'*|*'|'*|*'}'*)
      python3 record.py --job review --result -- printf 'RESULT: failed: %s\n' "Its folder's path holds a character a permission rule reads as more than a path; nothing was asked of the coding agent: move or rename the folder"
      exit 1 ;;
  esac
  rule="Edit(/$work/**)"
fi
python3 record.py --job review --result --timeout 1800 -- "${CLAUDE:-claude}" -p "$(cat TASK.md; printf '\nYour work folder, state/work/, is %s.\n' "$work")" --tools Bash,Write --strict-mcp-config --permission-mode dontAsk --max-budget-usd 1 --allowedTools "Bash(artidir get *)" "$rule" "Bash(artidir put main:apps/notebook/data/reviews/*)" "Bash(artidir put main:apps/tasks/data/inbox/*)"
