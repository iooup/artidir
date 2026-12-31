#!/usr/bin/env bash
# The artidir gate: the checks of this repository (docs, core, CLI, MCP
# host, kit), which run on any system; a window runs its own gate in its
# own repository. Each check's
# result is its own exit code, captured separately; never judge a check by
# the tail of its output.
#
#   script/verify.sh          all checks available on this machine
#   script/verify.sh checks   the same
#   script/verify.sh docs     documentation and corpus only
#
# Any other argument is refused, and nothing runs: a mistyped mode never
# runs the whole gate in its place.
set -u
cd "$(dirname "$0")/.."

# Homebrew's rustup is keg-only: use its proxies when cargo is not on PATH.
if ! command -v cargo >/dev/null 2>&1 && [ -x /opt/homebrew/opt/rustup/bin/cargo ]; then
  PATH="/opt/homebrew/opt/rustup/bin:$PATH"
fi

case "$#:${1-}" in
  0: | 1:all | 1:checks | 1:docs) ;;
  *)
    echo "verify: unknown mode '$*' (see the top of script/verify.sh)" >&2
    exit 2
    ;;
esac
mode="${1:-all}"
failed=0

run() {
  local name="$1"; shift
  local log
  log="$(mktemp)"
  "$@" >"$log" 2>&1
  local code=$?
  if [ "$code" -ne 0 ]; then
    echo "FAIL  $name (exit $code)"
    sed -n '1,200p' "$log"
    # Past the first 200 lines (a build's), the lines that say what failed,
    # then each panic with the message under it: where a test failed is not
    # yet why, and nothing else of the log is kept.
    tail -n +201 "$log" | grep -E "✘|recorded an issue|↳|error(\[|:)|panicked|FAILED" | head -60
    tail -n +201 "$log" | grep -A 12 -E "panicked at" | head -240
    failed=1
  else
    echo "ok    $name"
  fi
  rm -f "$log"
}

# Whitespace: what this checkout changed since its last commit, staged or
# not; with CI set, as script/linux.sh sets it on a tree of HEAD alone,
# every committed file.
if [ -n "${CI:-}" ]; then
  run "git diff --check" git diff --check "$(git hash-object -t tree /dev/null)" HEAD
else
  run "git diff --check" git diff --check HEAD
fi
# docs_check validates spec/examples and the cases against their schemas
# with jsonschema, which AGENTS.md keeps in a local .venv; ARTIDIR_PYTHON
# names another interpreter, as a run in a scratch worktree needs. Without
# jsonschema the check runs, and this says what it left out.
py="${ARTIDIR_PYTHON:-}"
if [ -z "$py" ]; then
  if [ -x .venv/bin/python ]; then py=".venv/bin/python"; else py="python3"; fi
fi
run "docs_check" "$py" script/docs_check.py
if ! "$py" -c "import jsonschema" 2>/dev/null; then
  echo "skip  docs_check: the schemas of spec/examples and the cases (no jsonschema for $py; AGENTS.md § Environment)"
fi

if [ "$mode" = "docs" ]; then
  exit "$failed"
fi

# `--locked`: a stale Cargo.lock fails the gate instead of being rewritten,
# so what is built is what the lock and the bundle's notices name.
run "cargo fmt" cargo fmt --all --check
run "cargo clippy" cargo clippy --locked --workspace --all-targets -- -D warnings
# The iOS host builds this core in its own repository; its platform code,
# artidir-fs's sys above all, is linted for that target here when the
# toolchain has it.
if command -v rustup >/dev/null 2>&1 && rustup target list --installed 2>/dev/null | grep -qx aarch64-apple-ios; then
  run "cargo clippy (iOS core)" cargo clippy --locked -p artidir-core -p artidir-fs --target aarch64-apple-ios -- -D warnings
else
  echo "skip  cargo clippy (iOS core) (add the target with rustup target add aarch64-apple-ios)"
fi
# Every test binary runs, so one failure does not hide the next.
run "cargo test" env TZ=UTC cargo test --locked --workspace --no-fail-fast
run "cargo xtask check" cargo xtask check
# The Swift client and the text rule's tables beside it: cargo xtask check
# holds them to what the generator writes, and nothing else here compiles
# them. Typecheck them with the one file they need, where swiftc is on the
# path.
if command -v swiftc >/dev/null 2>&1; then
  run "swift client typechecks" swiftc -typecheck clients/swift/API.swift clients/swift/JSONValue.swift clients/swift/TextTables.swift
else
  echo "skip  swift client typechecks (needs swiftc, from Xcode or a Swift toolchain)"
fi
# The crates' licenses, advisories, and sources (deny.toml); the image of
# script/linux.sh carries cargo-deny.
if command -v cargo-deny >/dev/null 2>&1; then
  run "cargo deny" cargo deny --locked check
else
  echo "skip  cargo deny (install it with cargo install cargo-deny --locked)"
fi
# The fuzz targets run on nightly under `cargo fuzz`; that they still
# compile is checked here, in a build folder of their own.
run "fuzz targets compile" env RUSTFLAGS="--cfg fuzzing" cargo check --locked \
  --manifest-path core/fuzz/Cargo.toml --target-dir target/fuzz

# The core embeds kit/dist, and only the kit's tests hold it to its source:
# with CI set a missing Node.js fails the gate rather than skipping them.
if command -v node >/dev/null 2>&1 && command -v npm >/dev/null 2>&1; then
  # npm records the tree it installed in node_modules/.package-lock.json;
  # a lock or a manifest newer than that record, or none, installs again.
  if [ kit/package-lock.json -nt kit/node_modules/.package-lock.json ] \
    || [ kit/package.json -nt kit/node_modules/.package-lock.json ]; then
    run "kit install" npm ci --prefix kit --ignore-scripts --no-audit --no-fund
  fi
  run "kit test" npm test --prefix kit
elif [ -n "${CI:-}" ]; then
  echo "FAIL  kit tests (CI needs Node.js and npm)"
  failed=1
else
  echo "skip  kit tests (needs Node.js and npm)"
fi

exit "$failed"
