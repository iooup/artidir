# {{NAME}}

A cloud agent writes {{WHAT_IT_WRITES}} {{WHEN}}, while this Mac may sleep,
and this folder brings it into artidir. Made from artidir's cloud-producer
template.

| | |
|---|---|
| In the cloud | {{CLOUD_RUNNER}}, {{WHEN}}, with `TASK.md` as its whole prompt, in a clone of `{{REMOTE_URL}}`; it pushes to `{{BRANCH}}` |
| The repository | Made for this agent alone: `data/`, what it writes, at the paths they take under `{{FILL_REF}}`; `runs/`, its run records; `schemas/`, the app's schemas copied for it to read |
| On this Mac | `run/run.sh`, every 15 minutes, runs `puller.py`: it fetches the repository into its mirror, `~/Library/Application Support/artidir-agents/{{FOLDER}}.git`, outside the workspace, and writes each file the cloud changed through `artidir put` |
| Fills | `{{FILL_REF}}` |
| Records | The cloud agent's runs, copied into `runs/`; a run of the puller's own only when a file waits for you or the pull failed |

## When a file waits for you

- **You changed a file the cloud fills.** Yours stays, and the cloud's
  waits in `state/conflicts/` at the same path. To take the cloud's, put
  it with artidir: `artidir put {{FILL_REF}}/<path> --base <revision>
  --from state/conflicts/<path>`, with the revision `artidir get
  {{FILL_REF}}/<path> --json` prints. To keep yours, delete the waiting
  copy. The cloud's next change to that file asks again.
- **The app refused the cloud's file**, for its JSON or its schema. It
  waits in `state/refused/` until the cloud sends one the app takes;
  delete it to stop being asked.
- **A file the cloud removes** stays here: remove it in the app if it
  should go.

## Rules

- The repository runs one way. What changes here never goes back to the
  cloud, and the cloud reaches nothing on this Mac but `{{FILL_REF}}`,
  through artidir, and this folder's `runs/`.
- The cloud's prompt is `TASK.md` here, pasted into the routine; keep it
  out of the repository, which the cloud agent itself can change.
- Only git reaches the network here, with the credentials git's helper or
  ssh's agent keeps. No key, token, or password is in this folder.
