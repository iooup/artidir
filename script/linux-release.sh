#!/usr/bin/env bash
# Makes the release for Linux from the tree of HEAD, and tries it
# (docs/releases.md § A release for Linux). It publishes nothing.
#
#   script/linux-release.sh     target/releases/, laid out as the public
#                               address serves it: install.sh, and in linux/
#                               an archive for x86_64, one for aarch64, and
#                               SHA256SUMS, which names both
#
# Any argument is refused, and nothing runs.
#
# Each archive holds artidir, artidir-keys, artidir-query, and artidir-run,
# linked whole with musl, so one build runs on any distribution, and the
# licenses and notices of what is in them. Both are built in one container,
# on the Rust image rust-toolchain.toml pins, by clang and Rust's own linker,
# so neither needs a machine of its kind.
#
# Then the release is installed from that folder as a user would, by
# script/install.sh in containers that have never seen artidir: on Alpine for
# each machine, with wget, and on Ubuntu 22.04, whose glibc is older than the
# build image's, with curl. A release that fails there is not kept.
#
# It needs Docker. On a Mac it uses colima's profile `artidir` (or the one
# $ARTIDIR_LINUX_PROFILE names), as script/linux.sh does: made when it is not
# there, started when it is stopped, and stopped again after.
set -euo pipefail
cd "$(dirname "$0")/.."

fail() { echo "linux-release: $*" >&2; exit 1; }
[ "$#" -eq 0 ] || fail "takes no argument (see the top of script/linux-release.sh)"

read -r -d '' image <<'EOF' || true
FROM rust:PINNED-bookworm
RUN dpkg --add-architecture amd64 && dpkg --add-architecture arm64 \
 && apt-get update \
 && apt-get install -y --no-install-recommends clang llvm musl-dev:amd64 musl-dev:arm64 \
 && rm -rf /var/lib/apt/lists/*
RUN rustup component add rustfmt clippy \
 && rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
EOF

# In the container: the tree on standard input, the archives in /out.
read -r -d '' build <<'EOF' || true
set -euo pipefail
mkdir /work && cd /work && tar -x
targets=()
for machine in x86_64 aarch64; do
  target="$machine-unknown-linux-musl"
  triplet="$machine-linux-musl"
  # C (SQLite, and ring's) needs musl's headers alone: Rust carries the
  # libc it links.
  export "CC_${target//-/_}=clang" "AR_${target//-/_}=llvm-ar" \
    "CFLAGS_${target//-/_}=--target=$triplet -nostdlibinc -isystem /usr/include/$triplet" \
    "CARGO_TARGET_$(tr 'a-z-' 'A-Z_' <<<"$target")_LINKER=rust-lld"
  targets+=(--target "$target")
done
CARGO_PROFILE_RELEASE_STRIP=symbols cargo build --locked --release "${targets[@]}" \
  -p artidir -p artidir-keys -p artidir-query -p artidir-run
for machine in x86_64 aarch64; do
  name="artidir-$ARTIDIR_VERSION-linux-$machine"
  mkdir "/tmp/$name"
  for program in artidir artidir-keys artidir-query artidir-run; do
    built="$CARGO_TARGET_DIR/$machine-unknown-linux-musl/release/$program"
    if llvm-readelf --program-headers "$built" | grep -q INTERP; then
      echo "linux-release: $program for $machine needs a library of the system's" >&2
      exit 1
    fi
    install -m 755 "$built" "/tmp/$name/$program"
  done
  install -m 644 LICENSE-APACHE LICENSE-MIT hosts/cli/ThirdPartyNotices.txt "/tmp/$name/"
  install -m 644 "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" \
    "/tmp/$name/RustStandardLibraryNotices.html"
  install -m 644 "/usr/share/doc/musl-dev/copyright" "/tmp/$name/MuslNotices.txt"
  tar -C /tmp --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$COMMIT_TIME" \
    -c "$name" | gzip -n -9 >"/out/$name.tar.gz"
done
cd /out && sha256sum artidir-*.tar.gz >SHA256SUMS
EOF

# In a container that has never seen artidir, as a user of its own: a new
# install, the same line again, and an archive that is not the published one.
read -r -d '' try <<'EOF' || true
set -eu
cd "$HOME"
install() { { wget -qO- "$1/install.sh" 2>/dev/null || curl -fsSL "$1/install.sh"; } | ARTIDIR_RELEASES="$1" sh; }
install http://releases:8000/good
test "$(.local/bin/artidir version)" = "$EXPECTED"
.local/bin/artidir-keys version >/dev/null
.local/bin/artidir-run version >/dev/null
# It has no command to ask: it runs when it says that nothing is no request.
.local/bin/artidir-query </dev/null 2>&1 | grep -q "not a request"
mkdir -p ArtidirSpace/apps
(cd ArtidirSpace/apps && "$HOME/.local/bin/artidir" scaffold list groceries >/dev/null \
  && "$HOME/.local/bin/artidir" check groceries >/dev/null)
# Read whole: a reader that stops early would end the installer midway.
install http://releases:8000/good | grep again >/dev/null
before="$(sha256sum .local/bin/artidir*)"
if install http://releases:8000/changed; then echo "an archive that was changed was installed" >&2; exit 1; fi
test "$before" = "$(sha256sum .local/bin/artidir*)"
test "$(ls -A .local/bin | wc -l)" -eq 4
EOF

for tool in docker git; do
  command -v "$tool" >/dev/null 2>&1 || fail "needs $tool"
done
context=()
started=""
releases=""
scratch="$(mktemp -d)"
profile="${ARTIDIR_LINUX_PROFILE:-artidir}"
dock() { docker ${context[@]+"${context[@]}"} "$@"; }
finish() {
  if [ -n "$releases" ]; then
    dock rm -f "$releases" >/dev/null 2>&1 || true
    dock network rm "$releases" >/dev/null 2>&1 || true
  fi
  rm -rf "$scratch"
  if [ -n "$started" ] && [ -z "$(dock ps -q 2>/dev/null)" ]; then
    colima stop --profile "$profile" >/dev/null 2>&1 || true
  fi
}
trap finish EXIT
if [ "$(uname -s)" = Darwin ]; then
  command -v colima >/dev/null 2>&1 || fail "needs colima (brew install colima docker)"
  context=(--context "colima-$profile")
  if ! colima status --profile "$profile" >/dev/null 2>&1; then
    # --activate=false: the user's own Docker context stays as it is.
    size=()
    colima list 2>/dev/null | awk 'NR > 1 { print $1 }' | grep -qx "$profile" \
      || size=(--cpu 4 --memory 8 --disk 60)
    echo "linux-release: starting colima's profile $profile"
    colima start --profile "$profile" --activate=false ${size[@]+"${size[@]}"} >"$scratch/colima.log" 2>&1 \
      || { cat "$scratch/colima.log" >&2; fail "colima could not start the profile $profile"; }
    started=1
  fi
fi

image="${image/PINNED/$(git show HEAD:rust-toolchain.toml | sed -n 's/^channel = "\(.*\)"/\1/p')}"
tag="artidir-linux-release:$(git hash-object --stdin <<<"$image" | cut -c1-12)"
if ! dock image inspect "$tag" >/dev/null 2>&1; then
  echo "linux-release: building $tag"
  dock build --quiet --tag "$tag" - <<<"$image" >/dev/null || fail "the image did not build"
fi

# So a failure leaves no earlier release that could pass for this one.
rm -rf target/releases
version="$(git show HEAD:Cargo.toml | sed -n 's/^version = "\(.*\)"/\1/p' | head -n 1)"
commit="$(git rev-parse --short=12 HEAD)"
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  echo "linux-release: what this checkout changed since HEAD is not in it"
fi
echo "linux-release: artidir $version at $commit, for x86_64 and aarch64"
# Out through standard output, not a mount: colima shares only the home
# folder, and a mount would keep the container's owner on the files.
mkdir -p "$scratch/good/linux"
git archive --format=tar HEAD | dock run --rm -i \
  -e CARGO_TERM_COLOR=never -e CARGO_TARGET_DIR=/target \
  -e ARTIDIR_VERSION="$version" -e ARTIDIR_COMMIT="$commit" \
  -e COMMIT_TIME="$(git show -s --format=%ct HEAD)" \
  -v artidir-linux-release-target:/target \
  -v artidir-linux-cargo:/usr/local/cargo/registry \
  "$tag" bash -c "mkdir /out; { $build
} >&2; tar -C /out -c ." >"$scratch/out.tar" || fail "the build failed"
tar -x -C "$scratch/good/linux" -f "$scratch/out.tar"
git show HEAD:script/install.sh >"$scratch/good/install.sh"

echo "linux-release: installing it as a user would"
cp -R "$scratch/good" "$scratch/changed"
for archive in "$scratch"/changed/linux/*.tar.gz; do printf x >>"$archive"; done
releases="artidir-releases-$$"
dock network create "$releases" >/dev/null
dock create --name "$releases" --network "$releases" --network-alias releases "$tag" \
  sh -c 'cd /srv && exec python3 -m http.server 8000' >/dev/null
# Without what macOS notes on a file, which Docker takes no archive with.
COPYFILE_DISABLE=1 tar --no-xattrs -C "$scratch" -c good changed | dock cp - "$releases:/srv" >/dev/null
dock start "$releases" >/dev/null
dock exec "$releases" curl -fsS -o /dev/null --retry 20 --retry-delay 1 --retry-connrefused \
  http://127.0.0.1:8000/good/install.sh || fail "the folder to install from is not served"
new_user='{ adduser -D person || { useradd --create-home person && apt-get update \
  && apt-get install -y --no-install-recommends curl; }; } >/dev/null 2>&1'
tries=()
for on in amd64:alpine:3.21 arm64:alpine:3.21 arm64:ubuntu:22.04; do
  dock run --rm --platform "linux/${on%%:*}" --network "$releases" \
    -e EXPECTED="artidir $version (commit $commit)" -e TRY="$try" "${on#*:}" \
    sh -c "$new_user"'; exec su person -c "$TRY"' >"$scratch/try-${#tries[@]}.log" 2>&1 &
  tries+=("$!:$on")
done
failed=0
for i in "${!tries[@]}"; do
  if wait "${tries[$i]%%:*}"; then
    echo "linux-release: installs on ${tries[$i]#*:}"
  else
    echo "linux-release: does not install on ${tries[$i]#*:}:" >&2
    cat "$scratch/try-$i.log" >&2
    failed=1
  fi
done
[ "$failed" = 0 ] || fail "the release is not kept"

mkdir -p target
cp -R "$scratch/good" target/releases
(cd target/releases && find . -type f | LC_ALL=C sort)
echo "linux-release: target/releases holds the release. Nothing was published."
