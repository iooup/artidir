#!/usr/bin/env bash
# The gate on Linux, run on this machine: `script/verify.sh checks` in a
# container built on the Rust image rust-toolchain.toml pins, as a user the
# system can refuse, on the tree of HEAD alone. Nothing runs on
# the Git host; this is what checks the Linux paths (inotify, renameat2) and
# the crates' advisories (cargo deny). AGENTS.md § Verification says when it
# runs.
#
#   script/linux.sh     the gate, cargo deny included, at HEAD
#
# Any argument is refused, and nothing runs.
#
# It needs Docker. On a Mac it uses colima's profile `artidir` (or the one
# $ARTIDIR_LINUX_PROFILE names), which it makes on its first run (4 CPUs,
# 8 GiB, a 60 GiB disk), starts when it is stopped and stops again after. It
# gives each docker command that profile's context and puts back the context
# the user had, and it touches no other profile. The first run pulls the two
# images below and builds one of its own; later runs keep the crates and the
# build in two volumes of the profile. The exit code is the gate's.
set -u
cd "$(dirname "$0")/.."

if [ "$#" -ne 0 ]; then
  echo "linux: takes no argument (see the top of script/linux.sh)" >&2
  exit 2
fi

# The image: the Rust release rust-toolchain.toml pins (cargo xtask check
# holds the two alike), Node.js for the kit, Python with jsonschema for
# docs_check, and cargo-deny at a pinned version. The gate runs as `gate`.
read -r -d '' image <<'EOF' || true
FROM node:24-bookworm-slim AS node
FROM rust:1.97.1-bookworm
RUN apt-get update \
 && apt-get install -y --no-install-recommends python3 python3-jsonschema \
 && rm -rf /var/lib/apt/lists/*
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
 && ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx
RUN rustup component add rustfmt clippy
RUN cargo install cargo-deny --locked --version 0.22.3 \
 && rm -rf /usr/local/cargo/registry
RUN useradd --create-home gate && chown -R gate /usr/local/cargo
EOF

# As root in the container: the two volumes become the gate's, then the
# gate's part runs as that user, with the tree on standard input.
read -r -d '' as_root <<'EOF' || true
set -eu
for dir in "$CARGO_TARGET_DIR" "$CARGO_HOME/registry"; do
  find "$dir" ! -user gate -exec chown gate {} +
done
exec runuser -u gate -- bash -c "$AS_GATE"
EOF

# As `gate`: the tree of HEAD made a repository of one commit, which the
# gate's whitespace check reads whole with CI set, then
# `script/verify.sh checks`.
read -r -d '' as_gate <<'EOF' || true
set -eu
mkdir "$HOME/work"
cd "$HOME/work"
tar -x
git init -q
git add -A
git -c user.name=gate -c user.email=gate@localhost commit -q -m "$ARTIDIR_REV"
echo "linux  $(uname -m), $(rustc --version | cut -d' ' -f1-2), node $(node --version), $(cargo deny --version)"
exec script/verify.sh checks
EOF

context=""
profile="${ARTIDIR_LINUX_PROFILE:-artidir}"
started=""
previous=""

dock() {
  if [ -n "$context" ]; then
    docker --context "$context" "$@"
  else
    docker "$@"
  fi
}

finish() {
  # Another run that started in the profile meanwhile keeps it up.
  if [ -n "$started" ] && [ -n "$(dock ps -q 2>/dev/null)" ]; then
    echo "linux  colima's profile $profile stays up: another container runs in it"
  elif [ -n "$started" ]; then
    colima stop --profile "$profile" >/dev/null 2>&1 \
      || echo "linux: colima's profile $profile is still running; stop it with colima stop --profile $profile" >&2
  fi
  if [ -n "$previous" ] && [ "$(docker context show 2>/dev/null)" != "$previous" ]; then
    docker context use "$previous" >/dev/null 2>&1 || true
  fi
}
trap finish EXIT

command -v docker >/dev/null 2>&1 || {
  echo "linux: needs Docker (on a Mac: brew install colima docker)" >&2
  exit 1
}
if [ "$(uname -s)" = "Darwin" ]; then
  command -v colima >/dev/null 2>&1 || {
    echo "linux: needs colima (brew install colima)" >&2
    exit 1
  }
  context="colima-$profile"
  previous="$(docker context show 2>/dev/null || true)"
  if ! colima status --profile "$profile" >/dev/null 2>&1; then
    if colima list 2>/dev/null | awk 'NR > 1 { print $1 }' | grep -qx "$profile"; then
      echo "linux  starting colima's profile $profile"
      colima start --profile "$profile" >/dev/null 2>&1
    else
      echo "linux  making colima's profile $profile (4 CPUs, 8 GiB, a 60 GiB disk)"
      colima start --profile "$profile" --cpu 4 --memory 8 --disk 60 >/dev/null 2>&1
    fi || {
      echo "linux: colima could not start the profile $profile; try colima start --profile $profile" >&2
      exit 1
    }
    started=1
  fi
fi

tag="artidir-linux:$(printf '%s\n' "$image" | git hash-object --stdin | cut -c1-12)"
if ! dock image inspect "$tag" >/dev/null 2>&1; then
  echo "linux  building $tag: pulls $(printf '%s\n' "$image" | awk '$1 == "FROM" { printf "%s ", $2 }')and builds cargo-deny"
  printf '%s\n' "$image" | dock build --quiet --tag "$tag" - >/dev/null || {
    echo "linux: the image did not build" >&2
    exit 1
  }
fi

rev="$(git rev-parse HEAD)"
echo "linux  checks $(git rev-parse --short HEAD) in $tag"
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  echo "linux  what this checkout changed since HEAD is not in it"
fi
# --init: a process whose parent ended is cleared, as on any Linux system.
git archive --format=tar "$rev" | dock run --rm -i --init \
  -e CI=1 -e TZ=UTC -e CARGO_TERM_COLOR=never \
  -e CARGO_TARGET_DIR=/target -e CARGO_INCREMENTAL=0 \
  -e CARGO_PROFILE_DEV_DEBUG=0 -e CARGO_PROFILE_TEST_DEBUG=0 \
  -e ARTIDIR_REV="$rev" -e AS_GATE="$as_gate" \
  -v artidir-linux-target:/target \
  -v artidir-linux-cargo:/usr/local/cargo/registry \
  "$tag" bash -c "$as_root"
code=$?
echo "linux  the gate on Linux → $code"
exit "$code"
