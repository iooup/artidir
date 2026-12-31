# Control room

What this control room is for, in a sentence or two. artidir shows this
section as the app's brief, so whoever makes it writes it here.

## What it shows

Every item the agents of the apps in `main:apps` wait on, each app's
waiting file, on one page, in the order artidir's own Waiting page gives:
those that take an answer and have none, then those answered with how
each ended, then those only to see, each newest first. It counts the
first. Each names the app that asks and opens it, where the user
answers. The manifest asks for the
list, `catalog.waiting`, and the page reads it with `artidir.waiting()`
once the user gives it to this app in artidir on the Mac. Until then it
says what to give and where; in a chat or on a phone it is never given.

## Data

| File | Holds |
|---|---|
| `data/` | Nothing. The list is every app's, and `data/` is read by agents, chats, and phones that are never given it, so nothing of the list is kept there. |

## Changing it

Keep this README's first section, the brief, true to what the app is for,
and the app in one file. Every text the list gives is another app's: show
it as text, never as markup, and never show an item's `id` or `digest`.
The page answers nothing; the user answers in artidir's own list or in
the page of the app that asks. Run `artidir check --strict` on this
folder, then `artidir open` and `artidir logs` to see it run.
