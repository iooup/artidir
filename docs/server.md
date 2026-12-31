# A machine with no window

A server with a lasting disk, a workspace on it, and the user's phone as
its only window: `artidir serve` runs the device listener there, and
`artidir device` manages the devices that may reach it, at the machine's
terminal
([decision 54](decisions.md#54-cores-elsewhere)).
What each command does is owned by [`spec/cli.md` §1](../spec/cli.md#1-verbs);
this page puts them in order and carries the units to copy. Where the
desktop app runs, it is the machine's shell: Settings › Devices does what
`artidir device` does, and the app runs the listener itself.

## 1. The program and the workspace

One line puts the programs in `~/.local/bin`, for `x86_64` and `aarch64`,
and the same line updates them
([what a release for Linux is](releases.md#a-release-for-linux)):

```bash
curl -fsSL https://releases.artidir.com/install.sh | sh
```

To build them from this repository instead, on the machine, which needs a C
compiler beside Rust, put both programs in one folder on the `PATH`,
`~/.local/bin` say. `artidir` starts `artidir-query` from beside itself to
read a database for an app; without it, such an app is answered
`unsupported`.

```bash
cargo build --release -p artidir -p artidir-query
```

```bash
install -D -t ~/.local/bin target/release/artidir target/release/artidir-query
```

Every artidir process on the machine serves the same workspace: the folder
machine state names, else `~/ArtidirSpace`, unless `ARTIDIR_WORKSPACE`
names another; machine state is `$XDG_CONFIG_HOME/artidir` (`~/.config/artidir`) on Linux unless
`ARTIDIR_STATE_DIR` names another ([`spec/cli.md` §4](../spec/cli.md#4-distribution)).
Give the service the same environment as the shell you run `artidir
device` in, or both name another record.

Make the workspace folder, and `apps` in it, before the first app: no
command here makes them, and until the folder is there `artidir doctor`
says `main` is unavailable.

```bash
mkdir -p ~/ArtidirSpace/apps
```

## 2. The listener and a device

```bash
artidir device on --port 7790 --reach server.example
```

`--port` is the listener's port on loopback; `--reach` is the name or
address your phone uses for this machine (on a tailnet, what
`tailscale ip -4` prints here), which only the pairing link carries, and
`--reach-port` the port your carrier forwards, when it is not the
listener's own.

```bash
artidir device add "Kitchen phone" --app main:apps/tasks
```

It prints the device's secret once, and the link that pairs: open the
link on the phone. It also names this machine's key, so the phone sends
the secret to no other machine. Nothing keeps the secret; whoever
holds it reaches this machine as that device, so paste it into no chat
or note. `artidir device renew "Kitchen phone"` gives a new one, and the
old one reaches nothing from then on. `artidir device list` shows what
each device may write; `set`, `remove`, and `off` change the rest.

## 3. Serving

```bash
artidir serve
```

It runs in the foreground until it is stopped, and says on standard error
where it listens, or why it listens nowhere:

- **The listener is off**, or `devices.json` is absent, cannot be read,
  or breaks a rule: it serves nothing until the record says on.
- **The record names no port**: it serves nothing until it does.
- **The port is held by another program** — on a Mac, the desktop app's
  listener — on loopback or on every address: it waits, and takes the
  port once it has refused connections for three seconds, four looks in
  a row a second apart. A look connects to the port and binds nothing.
- **The record changed**: within a second it ends the listener and every
  connection, and starts it again as the record now says, once the port
  has refused connections for three seconds.

It names no device and no secret. A signal ends it, and the listener
with it; a request the listener had not finished is not saved.

It ends with exit 3, for your service manager to start it again, when
machine state cannot be opened, when its listener ended on its own and
four looks found the port free, when a look at the port failed for another
reason than a refusal or the wait, such as when the process may open no
more files, or when it cannot find its own program to start the listener
with. [`cli.md` §1](../spec/cli.md#1-verbs) has the first three, and
[§4](../spec/cli.md#4-distribution) the variables that must not be set and
blank.

artidir runs no carrier. A carrier you run — a tailnet's TCP forwarder —
carries a port of your private network to `127.0.0.1:7790`; never use one
that puts the port on the internet. With Tailscale on this machine and on
the phone:

```bash
tailscale serve --bg --tcp=7790 tcp://127.0.0.1:7790
```

Use `--tcp`, not `--tls-terminated-tcp`: the listener ends TLS itself,
with the key the pairing link names, and the phone trusts no other. Never
use `tailscale funnel`, which puts the port on the internet.

## 4. Keeping it running

The `artidir` program installs no job: your service manager keeps
`artidir serve` running. On Linux, a systemd user unit,
`~/.config/systemd/user/artidir-serve.service`:

```ini
[Unit]
Description=artidir: serve this machine's devices
After=network.target

[Service]
ExecStart=%h/.local/bin/artidir serve
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
```

```bash
systemctl --user daemon-reload
```

```bash
systemctl --user enable --now artidir-serve
```

```bash
loginctl enable-linger "$USER"
```

The last keeps it running when you are not logged in. Its lines are in
`journalctl --user -u artidir-serve`.

On a Mac, the desktop app runs the listener, so keep `serve` for a machine
with no desktop app. Where both run, at the same port, `serve` waits while
the app holds it, and takes it three seconds after the app's listener is
gone, never while the app restarts its listener. An app that opens again
then finds the port held, and does not wait for it
([`cli.md` §1](../spec/cli.md#1-verbs),
[T44](security.md#t44-devices-served-with-no-desktop-app)). Turning the
listener off, in the app or with `artidir device off`, turns off both,
since they follow the one record.

## 5. What it does not do

- Nothing listens beyond loopback, and nothing of artidir's calls out.
- Whoever can run commands as the machine's user can add a device, as
  they could write the record by hand
  ([`security.md`](security.md), T44 and T45).
- The Mac app does not open this machine's core in a window yet. What a
  window that does keeps to is in
  [`spec/api.md` §1.1](../spec/api.md#11-a-core-on-another-machine).
