# Reviewing a change

A feature and a strict change get one review before they land, by a reader
who did not write them ([`AGENTS.md` § How much to check](AGENTS.md#how-much-to-check)).
A small change gets none.

## What holds a landing back

Only these, each with its file and line and the steps that reach it:

- everyday use breaks, or something that works on `main` stops working;
- a user's data is lost or damaged;
- an app, a page, a file, or an agent can reach what it was not given
  ([`docs/security.md`](docs/security.md));
- `main` would hold a contract that its spec contradicts.

## What does not

Everything else is a list, one line each, with at most five remarks on
style or wording. It covers what needs odd timing or an unlikely machine
and loses nothing, a missing test for a case no one would notice, and a
better name or shape. The list goes in the handoff. It asks for no fix, no
test, and no round of its own.

Leave out what the gate already checks, and generated files.

## One round

The author fixes what holds the landing back and runs its test. The
reviewer reads those fixes alone, not the change again, and says only
whether each finding is closed. Then it lands.
