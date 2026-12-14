# Lanes: several Codex agents building the roadmap at once

`run.mjs` runs one Codex agent per lane (A1, A2 and B to E in `lanes.json`), each in its own git worktree under `../gv-lanes`. Each agent does one slice at a time from its lane's queue. Agents can't write to git from Codex's sandbox, so the harness commits each agent's changes itself, then checks the slice, merges main into it, runs the full check, opens a pull request and waits for it to merge before starting the next slice.

Needs Node, git, the Codex CLI and gh, both signed in. Run once first: `tools/lanes/protect-main.sh`.

```
node tools/lanes/run.mjs --lanes A1 --once     # one slice in lane A1, to try it
node tools/lanes/run.mjs                       # all lanes until the queues or credits run out
node tools/lanes/run.mjs --dry-run             # print what each lane would do
node tools/lanes/run.mjs --status              # where each lane stands and the last log lines
node tools/lanes/run.mjs --stop B              # stop lane B after killing its agent; --resume B restarts it
node tools/lanes/run.mjs --restart B           # new agent for lane B only, keeping its work
node tools/lanes/run.mjs --fix B "..."         # new agent for lane B only, told to make this change
node tools/lanes/run.mjs --reset B             # start lane B's slice over; the old work goes to a backup/ branch
node tools/lanes/run.mjs --decide "D108"       # record a decision and release slices waiting on it
node tools/lanes/run.mjs --revert 12           # open a pull request that reverts merged PR 12
```

Safeguards: each lane may change only the files it owns plus the shared lists in lanes.json (add-only for bindings and manifests; small edits for the editor, styles and core index files); a slice that deletes more than 3 files or 1500 lines is refused; the harness refuses force pushes, pushes to main, rebases, branch deletion and tag deletion; slices that touch shared files land one at a time. State and logs live in `../gv-lanes`, outside the repo.

With `council` in lanes.json, several agents work on each slice. After the builder commits, a tester (once per slice) tries to break the slice with new tests and fixes what it finds, then reviewers without write access vote with a ballot (`council-ballot.schema.json`): only the list of blocking defects counts, so a remark never fails a slice, and a ballot that names none of the changed files is thrown away. Each seat reads `prompts/council-ballot.md` and `prompts/council-<name>.md`, runs without the user's Codex config or MCP servers, and writes no session file. The `triage` seat (low effort) passes an ordinary slice alone. When it reports a defect, or the slice touches a `protected` path or removes a test, the `reviewers` seats vote side by side and `quorum` of them must report a defect to reject. The builder fixes those, and only the seats that rejected look again, for up to `rounds` rounds; a slice still rejected waits for you, with the findings in `_state.json`. A defect too few seats reported is written into the pull request. A `fix:` reply is recorded on the slice, and every later builder and reviewer of it reads it as binding. The council multiplies the cost of a slice; delete the `council` line to run builders alone.

With `"check": true` in `council`, the full check runs before each review round. A failure goes back to the builder with the check output (up to `checkFixes` times, default 1) before any reviewer is paid to read the change, and the reviewers are told the check passes. When merging main changes nothing, the check is not run a second time before the pull request.

An agent that sends no output for `stallMinutes` is stopped; its work stays in the worktree for the next try. Every agent run appends a line to `../gv-lanes/_logs/trace.jsonl` (lane, role, minutes, cost, exit code, verdict); `node tools/lanes/run.mjs --trace` sums it per role.

A queue item `{ "slice": "...", "after": "FIX-D131a" }` starts only once a slice whose name starts with that text is done, or a commit on main starts with it. Builders see the last `recentCommits` (default 12) commit subjects on main. Local checks run with `--changed origin/main`: only the Rust or UI half the slice's own files can affect (docs and harness files need neither; an unknown place runs both). GitHub still runs everything. While a pull request waits, a move on main that touches none of the slice's files is merged in and pushed without a local check; the required GitHub check gates the merge. Before each review round the harness lists existing tests that the change removes or renames, and the reviewers must justify or reject each.

`--restart`, `--fix` and `--reset` act on one lane while the others keep running: the harness stops that lane's agent within seconds, applies the command and starts the lane again. They also wake a lane that is waiting on you, was stopped, or finished its queue and has new items. A full check already running finishes first. `--reset` closes the slice's open pull request and never deletes work.

A slice's commits survive a failed check, a rejection, a timeout or a harness restart: the next run carries on from them, and an open pull request is picked up where it was. Only a merge conflict, or a `_retry` note without `fix:`, starts the slice over from main.

Test the harness with stand-in `codex` and `gh` programs: `node tools/lanes/test.mjs`.

Each running agent prints a progress line every minute (`heartbeatMinutes` in lanes.json); the cost shows when its slice ends.

With `"review": true` in lanes.json nothing merges until someone writes `../gv-lanes/_approved/<pull request number>`. A lane that needs help waits for `../gv-lanes/_retry/<lane>`: `done` skips the slice, any other text is fed to a fresh attempt.
A `_retry/<lane>` note that starts with `fix:` keeps the slice's branch and pull request and asks the agent for just those changes. At most `maxChecks` full checks run at once.

Build files: before a slice, a lane's `target` folder over `maxTargetGB` (default 4) is replaced with a clone of `../gv-lanes/_seed-target`, which shares its disk space. Rebuild the seed after dependencies change: `CARGO_TARGET_DIR=../gv-lanes/_seed-target node tools/work.mjs check` from a checkout of main.

A worktree without `app/node_modules` gets a clone of the harness checkout's, so run `npm ci` in `app/` there once.

`node tools/lanes/watch.mjs` is a live view: each lane's queue, what its agent is doing now, what it has cost, total spend today and in the last hour, and recent events. It only reads the harness's files. Cost shows when each agent run ends.
