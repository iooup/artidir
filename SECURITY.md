# Security

## Reporting a vulnerability

Report it privately, through this repository's own channel for it: the
**Security** tab, **Report a vulnerability**. Do not open a public issue
for it. Say what you found, the version or commit, and how to reproduce
it. You will get an answer, and a fix is released before the report is
made public.

Only `main` and the latest release are kept up to date.

## What artidir defends

artidir keeps the files that agents make, and runs the apps among them,
on the user's own Mac. The threat model, the trust boundaries, and the
control that answers each threat are in
[`docs/security.md`](docs/security.md). In short: an app's HTML runs in
a sandbox that reaches only its own folder and the folders and databases
the user chose for it, writes only its `data/` and the folders the user
let it write in, and has no network until the user consents; an agent reads and writes only what the user allowed;
every write is digest-guarded and atomic, and the previous bytes are
kept.

## What is outside the boundary

These are accepted, and a report of them alone is not a vulnerability:

- **A producer that writes straight to disk.** A program or an agent
  that writes into the workspace with the user's own file access, not
  through artidir, is bounded by that access, not by artidir. artidir
  keeps the previous bytes of what it saw, and shows what changed.
- **Text in a workspace that tries to instruct a model.** Filenames,
  manifests, HTML, Markdown, data, and any `AGENTS.md` in a workspace are
  untrusted data. artidir never makes them instructions, and never gives
  them to a model unless the user shows that app to agents; what a model
  does with text it is shown is the model's and its client's.
- The residual risks that [`docs/security.md`](docs/security.md#3-threats-and-controls)
  lists as accepted, such as a hard link inside a folder to a file
  outside it.
