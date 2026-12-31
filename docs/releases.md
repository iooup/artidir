# Releases and updates

What binds a release and each update of it: the Mac app's, and the
programs' for Linux ([below](#a-release-for-linux)). What the Mac app
asks, when, and what installs is in
[`spec/cli.md` §4](../spec/cli.md#4-distribution); the threats are T78 and
T79 of [`security.md`](security.md#3-threats-and-controls); the reasons are
[decision 43](decisions.md#43-releases) and [decision 59](decisions.md#59-mac-app-updates).

## Where a release is public

At `https://releases.artidir.com`, and nowhere else. The address belongs to
the project, so what serves it can change while every installed copy keeps
asking the same one. It holds:

| Path | What it is |
|---|---|
| `mac/artidir.xml` | The feed installed copies ask: its address never changes after the first release |
| `mac/artidir-<version>.zip` | The app, for the updater |
| `mac/artidir-<version>.dmg` | The app, for the cask |
| `mac/artidir.dmg` | The newest disk image, which the site's button downloads |
| `linux/artidir-<version>-linux-<machine>.tar.gz` | The programs for Linux, `x86_64` and `aarch64` |
| `linux/SHA256SUMS` | The newest archive for each machine, with its digest |
| `install.sh` | What installs and updates them |

A file whose name holds a version never changes once it is public. The
others are replaced by each release, after the files they name, and are
served with `Cache-Control: no-cache`, so no cache in between offers an old
one.

## What a release needs

1. A tag of this core, which the app is built from.
2. The maintainer's Developer ID signature, notarized and stapled, on the
   bundle identifier `com.artidir.app`, which stays after the first release.
3. A build number above the last release's. Sparkle compares nothing else,
   so a repeated number is offered to nobody.
4. The feed's address and the project's public key in its bundle, from the
   first release on, the copies sent to people who try it among them. No
   other build holds them.
5. The feed, signed, naming the app and the archive, with the release notes
   inside it as text: the app loads no web page for them.
6. A disk image of the app and a link to the Applications folder, signed,
   notarized, and stapled as the app is: what a person downloads. The site
   says beside its button which macOS and which Macs the app runs on.
7. The cask, [`Casks/artidir.rb`](../Casks/artidir.rb), with the new version
   and checksum, in a commit on `main` once the disk image is public: this
   repository is the tap Homebrew reads. It declares `auto_updates`;
   `brew upgrade` still replaces an app older than it names.
8. `artidir-run` and `artidir-keys` beside `artidir` in the bundle. The
   click that links the command links the companion too. The app never
   starts the companion or its service, and the service names the link,
   never a path in the bundle. `artidir-query` is there too, where
   `artidir` looks for it: beside itself.

## What a request carries

- Each request, for the feed or the archive, carries the same two fixed
  headers, which say `artidir` and one language.
- The app accepts no cookie from any answer, and the feed's host sets none.
- Sparkle's system profile stays off, and the question does not offer it.
- The project counts nothing from the requests.

## How an update installs

- After the user's click, the app opens again. An update installed at quit
  opens nothing.
- Only macOS asks for a password, and artidir sees none.
- The updater starts with the app and waits for neither the core's helper
  nor the guests' self-check: the copy that most needs an update is the one
  where they fail.

## What an update leaves behind

The window says when artidir's skill, where agents read it, is not this
version's. The notice says "from another version", never "older": the skill
may come from a later artidir.

## A release for Linux

`script/linux-release.sh` makes it from the tree of `HEAD`, installs it from
its own folder in containers that never saw artidir, and publishes nothing.

- An archive holds `artidir`, `artidir-keys`, `artidir-query`, and
  `artidir-run`, linked whole with musl, so one build runs on any
  distribution, with the licenses and notices of what is in them.
- `install.sh` puts the four in `~/.local/bin`, once the archive matches
  its digest in `SHA256SUMS`; before that it changes nothing there. It asks
  for no password, and makes no workspace, service, or change to the
  shell's files.
- The digest finds a download that broke. It is no signature: it comes from
  the address the archive comes from
  ([T86](security.md#3-threats-and-controls)).
- The same line updates. No program of artidir's asks whether there is a
  newer one, and a service that runs is restarted by its user, whom
  `install.sh` tells.
- The site's steps begin with the line
  ([what to make again](site/README.md#copies-that-nothing-checks)), and so
  do the steps in
  [`server.md`](server.md#1-the-program-and-the-workspace).
- The agent skill is in no archive, so an agent on a server has none unless
  the user puts it there.
