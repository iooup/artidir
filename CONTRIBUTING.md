# Contributing

The short way in for a person with a change to bring.
[`AGENTS.md`](AGENTS.md) holds the rules themselves, for people and agents
alike, and wins where this page differs.

1. **Open an issue first.** Say what you want to do and what is in the way.
   A new capability is sorted before anything is built: the core, an app, an
   outside tool, an item that waits for evidence, or a refusal that stands
   ([how it is sorted](AGENTS.md#sort-a-capability-before-building-it)).
   A vulnerability is never an issue: [`SECURITY.md`](SECURITY.md) says how
   to report one.
2. **Set up a machine.** macOS and Linux are both enough. The tools are in
   [`AGENTS.md` § Environment](AGENTS.md#environment), and
   `script/verify.sh` runs every check the machine can run.
3. **Make the smallest change that does it.** Read the part of
   [`spec/`](spec/README.md) it touches, which wins over every other
   document, and the README of the area. A new production dependency needs an
   entry in [`docs/decisions.md`](docs/decisions.md).
4. **Check it by its size.** A small fix runs the tests that cover it. What
   could lose a user's data, or widen what anything may reach, starts from a
   failing test ([how much to check](AGENTS.md#how-much-to-check)).
5. **Commit in small steps**, each with a message such as
   `core/store: refuse writes above 10 MiB`.
6. **Open a pull request against `main`.** Say what changed, which checks you
   ran and their exit codes, and what is left. The Git host runs no checks:
   the maintainer runs them, on macOS and Linux, before a merge.
   [`REVIEW.md`](REVIEW.md) says what holds a change back, and what does not.

A contribution is taken under the project's two licenses, with no other terms
([`README.md` § License](README.md#license)).
