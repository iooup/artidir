#!/bin/sh
# Installs artidir on Linux, and updates it: the same line does both
# (docs/releases.md § A release for Linux).
#
#   curl -fsSL https://releases.artidir.com/install.sh | sh
#
# It puts artidir and the three programs beside it in ~/.local/bin, once
# the archive matches its published digest. It asks for no password, and
# makes no workspace, starts nothing, and changes no file of the shell's:
# it says what is left to do.
#
# ARTIDIR_RELEASES names another address to take the release from, which
# script/linux-release.sh does to try one before it is published.
set -eu

releases="${ARTIDIR_RELEASES:-https://releases.artidir.com}"

say() { printf 'artidir: %s\n' "$*"; }
fail() {
  printf 'artidir: %s\n' "$*" >&2
  exit 1
}

fetch() {
  if command -v curl >/dev/null 2>&1; then
    # A redirect keeps to the scheme the address has.
    curl -fsSL --proto "=${releases%%:*}" -o "$2" "$1"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$2" "$1"
  else
    fail "needs curl or wget"
  fi || fail "could not fetch $1; nothing was installed"
}

main() {
  [ "$(uname -s)" = Linux ] || fail "this is for Linux. The Mac app is at https://artidir.com/mac"
  machine="$(uname -m)"
  case "$machine" in
    x86_64 | aarch64) ;;
    *) fail "there is no build for $machine, only for x86_64 and aarch64" ;;
  esac
  [ -n "${HOME:-}" ] || fail "HOME is not set"

  # Beside where the programs go: each then takes its place in one step,
  # and can be run first where the system lets nothing run in /tmp.
  bin="$HOME/.local/bin"
  mkdir -p "$bin"
  work="$(mktemp -d "$bin/.artidir-install.XXXXXX")"
  trap 'rm -rf "$work"' EXIT
  trap 'exit 1' HUP INT TERM

  fetch "$releases/linux/SHA256SUMS" "$work/SHA256SUMS"
  grep -E "^[0-9a-f]{64}  artidir-[0-9.]+-linux-$machine\.tar\.gz\$" "$work/SHA256SUMS" >"$work/digest" \
    || fail "the release names no archive for $machine; nothing was installed"
  archive="$(sed -n '1s/.*  //p' "$work/digest")"
  fetch "$releases/linux/$archive" "$work/$archive"
  (cd "$work" && sha256sum -c digest >/dev/null 2>&1) \
    || fail "$archive does not match its digest; nothing was installed"
  tar -xzf "$work/$archive" -C "$work"
  new="$work/${archive%.tar.gz}"
  now="$("$new/artidir" version)" || fail "the program does not run here; nothing was installed"
  before="$("$bin/artidir" version 2>/dev/null)" || before=""

  # artidir last: it starts artidir-query from beside itself.
  for program in artidir-keys artidir-query artidir-run artidir; do
    mv -f "$new/$program" "$bin/$program"
  done

  if [ -z "$before" ]; then
    say "installed $now, in $bin"
  elif [ "$before" = "$now" ]; then
    say "installed $now again, in $bin"
  else
    say "$before is now $now, in $bin"
  fi
  case ":$PATH:" in
    *":$bin:"*) ;;
    *) say "$bin is not on your PATH: add it in your shell's profile" ;;
  esac
  for service in artidir-serve artidir-run; do
    if systemctl --user --quiet is-active "$service" 2>/dev/null; then
      say "$service still runs what was here before: systemctl --user restart $service"
    fi
  done
  [ -n "$before" ] || say "next, your workspace and your phone: https://artidir.com/server"
}

# Last, so a script cut short on the way runs nothing.
main
