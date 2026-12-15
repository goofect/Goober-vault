#!/usr/bin/env node
// Runs several Codex agents at once, one per lane, each in its own git worktree.
// Usage (from the repo root): node tools/lanes/run.mjs [--lanes A1,B,C] [--dry-run] [--once]
//                            node tools/lanes/run.mjs --status   (where each lane stands; paste this when asking for help)
//                            node tools/lanes/run.mjs --decide "D108"
//                            node tools/lanes/run.mjs --stop A      (stop one lane, others keep going)
//                            node tools/lanes/run.mjs --resume A    (let a stopped lane run again)
//                            node tools/lanes/run.mjs --restart A   (new agent for lane A, keeping its work)
//                            node tools/lanes/run.mjs --fix A "..." (new agent for lane A, told to make this change)
//                            node tools/lanes/run.mjs --reset A     (start lane A's slice over; old work kept on a backup branch)
//                            node tools/lanes/run.mjs --revert 123  (undo merged pull request #123 with a new one)
// Needs: the codex CLI signed in, gh signed in.
// Nothing is written inside the repo: worktrees, logs and state live in lanes.json "worktrees".
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = process.cwd();
const cfg = JSON.parse(fs.readFileSync(path.join(here, 'lanes.json'), 'utf8'));
const args = process.argv.slice(2);
const flag = (n) => args.includes(n);
const opt = (n) => (args.includes(n) ? args[args.indexOf(n) + 1] : null);
const dry = flag('--dry-run');
const once = flag('--once');
const pick = (opt('--lanes') || Object.keys(cfg.lanes).join(',')).split(',');

const root = path.resolve(repo, cfg.worktrees);
const logs = path.join(root, '_logs');
const stateFile = path.join(root, '_state.json');
fs.mkdirSync(logs, { recursive: true });
const state = fs.existsSync(stateFile) ? JSON.parse(fs.readFileSync(stateFile, 'utf8')) : { spent: 0, slices: {} };
state.decisions ||= {};
// A slice whose agent never started was never tried: forget those attempts.
for (const [k, v] of Object.entries(state.slices)) if (/codex exited -1/.test(v.lastFailure || '') && v.status !== 'done') delete state.slices[k];
// An attempt that was interrupted (Ctrl+C) never finished, so it doesn't count toward the retry limit.
for (const v of Object.values(state.slices)) if (!v.status && !v.lastFailure) v.tries = 0;
// Before the harness made the commit itself, Codex's sandbox could not write to git (a worktree's git
// folder sits outside the worktree), so slices ended "no commit made". Those were not real failures:
// let them run again, and reuse the work the last attempt left in its worktree (see salvage below).
for (const v of Object.values(state.slices)) {
  if (v.status !== 'done' && v.status !== 'pushed' && v.lastFailure === 'no commit made') {
    v.status = undefined; v.reason = undefined; v.tries = 0; v.lastFailure = undefined; v.salvage = true;
  }
}
// Written whole or not at all: a kill mid-write, or a reader, never sees half a file.
const save = () => { fs.writeFileSync(`${stateFile}.tmp`, JSON.stringify(state, null, 2)); fs.renameSync(`${stateFile}.tmp`, stateFile); };
// --status: one line per lane with where it stands, then the last harness lines. Paste this when asking for help.
if (flag('--status')) {
  const lines = fs.existsSync(path.join(logs, 'harness.log')) ? fs.readFileSync(path.join(logs, 'harness.log'), 'utf8').trim().split('\n') : [];
  console.log(`spent so far: $${(state.spent * cfg.dollarsPerCredit).toFixed(2)}`);
  for (const [id, l] of Object.entries(cfg.lanes)) {
    const names = l.queue.map((q) => (typeof q === 'string' ? q : q.slice));
    const done = names.filter((n) => ['done', 'pushed'].includes(state.slices[`${id}:${n}`]?.status)).length;
    const cur = names.find((n) => !['done', 'pushed'].includes(state.slices[`${id}:${n}`]?.status));
    const st = cur ? state.slices[`${id}:${cur}`] || {} : {};
    const where = !cur ? 'queue finished' : st.status === 'needs-you' ? `waiting on you: ${st.reason}` : st.lastFailure ? `last try failed: ${st.lastFailure}` : st.tries ? 'running or interrupted' : 'not started';
    console.log(`${id}: ${done}/${names.length} done; ${cur ? `now: ${cur.slice(0, 60)}; ` : ''}${where}`);
  }
  console.log('--- last harness lines ---');
  for (const line of lines.slice(-15)) console.log(line);
  process.exit(0);
}
// --trace: per role, how many agent runs, how long they took, what they cost and how reviewers voted.
if (flag('--trace')) {
  const file = path.join(logs, 'trace.jsonl');
  const runs = fs.existsSync(file) ? fs.readFileSync(file, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)) : [];
  const by = {};
  for (const r of runs) {
    const role = r.role.replace(/\d+$/, '');
    const s = (by[role] ||= { runs: 0, minutes: 0, dollars: 0, failed: 0, pass: 0, fail: 0 });
    s.runs += 1; s.minutes += r.minutes; s.dollars += r.dollars; s.failed += r.code !== 0;
    if (r.verdict) s[r.verdict.toLowerCase()] += 1;
  }
  for (const [role, s] of Object.entries(by)) console.log(`${role}: ${s.runs} runs, ${(s.minutes / s.runs).toFixed(1)} min each, $${s.dollars.toFixed(2)}, ${s.failed} exited non-zero${s.pass + s.fail ? `, verdicts ${s.pass} pass / ${s.fail} fail` : ''}`);
  process.exit(0);
}
// --stop A (from a second terminal) stops lane A's current slice and that lane only.
const stopDir = path.join(root, '_stop');
if (opt('--stop')) {
  fs.mkdirSync(stopDir, { recursive: true });
  for (const id of opt('--stop').split(',')) fs.writeFileSync(path.join(stopDir, id), new Date().toISOString());
  console.log(`asked lane ${opt('--stop')} to stop; the others keep running`);
  process.exit(0);
}
if (opt('--resume')) {
  for (const id of opt('--resume').split(',')) fs.rmSync(path.join(stopDir, id), { force: true });
  console.log(`lane ${opt('--resume')} may run again; start the harness for it`);
  process.exit(0);
}
// --restart, --fix and --reset leave a file in _control/ for the running harness, which stops that one
// lane, applies it and starts the lane again. Only the harness writes the state, so nothing is lost.
const controlDir = path.join(root, '_control');
for (const action of ['restart', 'fix', 'reset']) {
  if (!flag(`--${action}`)) continue;
  const id = opt(`--${action}`), text = action === 'fix' ? args[args.indexOf('--fix') + 2] : undefined;
  if (!cfg.lanes[id] || (action === 'fix' && !text?.trim())) { console.log(cfg.lanes[id] ? '--fix needs the change in quotes after the lane' : `no such lane: ${id}`); process.exit(1); }
  fs.mkdirSync(controlDir, { recursive: true });
  const file = path.join(controlDir, id);
  fs.writeFileSync(`${file}.tmp`, JSON.stringify({ action, text }));
  fs.renameSync(`${file}.tmp`, file);
  console.log(`asked lane ${id} to ${action}; a running harness does it within seconds, otherwise the next start does`);
  process.exit(0);
}
// --revert 123 undoes merged pull request #123 with a new pull request; it never rewrites main.
if (opt('--revert')) {
  const n = opt('--revert');
  const sha = sh('gh', ['pr', 'view', n, '--json', 'mergeCommit', '--jq', '.mergeCommit.oid']).out.trim();
  if (!sha) { console.log(`pull request ${n} is not merged`); process.exit(1); }
  const dir = path.join(root, `revert-${n}`);
  sh('git', ['fetch', '-q', 'origin', cfg.base]);
  sh('git', ['worktree', 'add', '-q', '-b', `revert/${n}`, dir, `origin/${cfg.base}`]);
  sh('git', ['config', 'user.name', cfg.identity.name], dir);
  sh('git', ['config', 'user.email', cfg.identity.email], dir);
  sh('git', ['revert', '--no-edit', sha], dir);
  sh('git', ['push', '-q', '-u', 'origin', `HEAD:refs/heads/revert/${n}`], dir);
  console.log(sh('gh', ['pr', 'create', '--base', cfg.base, '--head', `revert/${n}`, '--title', `Revert #${n}`, '--body', `Reverts #${n}.`], dir).out.trim());
  process.exit(0);
}
// A waiting command stops the lane the same way, until the harness has applied it.
const stopAsked = (id) => fs.existsSync(path.join(stopDir, id)) || fs.existsSync(path.join(controlDir, id));

// Shared files (Host bindings, core session.rs, Cargo files...) go to main one pull request at a time.
// The lock is a folder, so it also holds across several harness processes. It is held from the
// rebase through the merge, so two lanes never land changes to shared files at once.
const lockDir = path.join(root, '_locks', 'shared');
const pause = (seconds) => new Promise((r) => setTimeout(r, (cfg.pollSeconds ?? seconds) * 1000));
const children = new Set();
// The lock's owner file ends with the harness's process id. A lock whose process is gone (killed,
// crashed, machine restarted) is removed instead of blocking every lane.
function dropDeadLock() {
  let pid;
  try { pid = Number(fs.readFileSync(path.join(lockDir, 'owner'), 'utf8').split(' ')[2]); } catch { return; }
  if (!pid) return;
  try { process.kill(pid, 0); } catch (e) { if (e.code === 'ESRCH') fs.rmSync(lockDir, { recursive: true, force: true }); }
}
async function takeSharedLock(id) {
  fs.mkdirSync(path.dirname(lockDir), { recursive: true });
  let said = false;
  for (;;) {
    dropDeadLock();
    try { fs.mkdirSync(lockDir); fs.writeFileSync(path.join(lockDir, 'owner'), `${id} ${new Date().toISOString()} ${process.pid}`); holdingLock = true; return; } catch {}
    if (!said) { log(id, `waiting for shared files: ${fs.readFileSync(path.join(lockDir, 'owner'), 'utf8').split(' ')[0]} is landing a change to them`); said = true; }
    if (stopAll || stopAsked(id)) throw new Error('stopped while waiting for shared files');
    await pause(30);
  }
}
let holdingLock = false;
const dropSharedLock = () => { if (holdingLock) fs.rmSync(lockDir, { recursive: true, force: true }); holdingLock = false; };

// A lane with "exclusive": true (a refactor that moves files) holds the other lanes: while it works on
// a slice, no other lane starts a new one, so nobody builds on files that are about to move. Lanes
// already in the middle of a slice finish it. The hold is a folder like the shared lock, with the
// same owner file, and a hold whose process is gone is removed.
const holdDir = path.join(root, '_locks', 'hold');
const holder = () => { try { return fs.readFileSync(path.join(holdDir, 'owner'), 'utf8').split(' ')[0]; } catch { return null; } };
function dropDeadHold() {
  let pid;
  try { pid = Number(fs.readFileSync(path.join(holdDir, 'owner'), 'utf8').split(' ')[2]); } catch { return; }
  if (!pid) return;
  try { process.kill(pid, 0); } catch (e) { if (e.code === 'ESRCH') fs.rmSync(holdDir, { recursive: true, force: true }); }
}
const holding = new Set();
async function waitForHold(id, take) {
  fs.mkdirSync(path.dirname(holdDir), { recursive: true });
  let said = false;
  for (;;) {
    dropDeadHold();
    const by = holder();
    if (by === id) { if (take) holding.add(id); return; }
    if (!by) {
      if (!take) return;
      try { fs.mkdirSync(holdDir); fs.writeFileSync(path.join(holdDir, 'owner'), `${id} ${new Date().toISOString()} ${process.pid}`); holding.add(id); log(id, 'holding the other lanes until this slice lands'); return; } catch { continue; }
    }
    if (!said) { log(id, `waiting: lane ${by} is refactoring and holds the other lanes`); said = true; }
    if (stopAll || stopAsked(id)) throw new Error('stopped while another lane held the others');
    await pause(30);
  }
}
const dropHold = (id) => { if (holding.has(id) && holder() === id) fs.rmSync(holdDir, { recursive: true, force: true }); holding.delete(id); };
// Ctrl+C or kill: stop the agents and let go of the shared-files lock.
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => { for (const c of children) c.kill('SIGTERM'); dropSharedLock(); for (const id of [...holding]) dropHold(id); log('all', `stopped with ${signal}`); process.exit(130); });

// Bring the newest main into the lane's branch with a merge (no history rewrite, no force push)
// and run the full check again. Pull requests are squash-merged, so main stays one commit per slice.
// Returns null when it worked, or the reason it did not.
let checksRunning = 0;
async function fullCheck(dir) {
  while (checksRunning >= (cfg.maxChecks || 2)) await new Promise((r) => setTimeout(r, 15e3));
  checksRunning += 1;
  try {
    return await new Promise((resolve) => {
      // Only the halves (Rust, UI) the slice's own changes can affect; GitHub runs everything.
      const child = spawn('node', ['tools/work.mjs', 'check', ...(cfg.localCheck === 'quick' ? ['--quick'] : []), '--changed', `origin/${cfg.base}`], { cwd: dir, stdio: ['ignore', 'pipe', 'pipe'] });
      let out = '';
      child.stdout.on('data', (d) => { out += d; });
      child.stderr.on('data', (d) => { out += d; });
      child.on('close', (code) => resolve({ ok: code === 0, out }));
      child.on('error', (e) => resolve({ ok: false, out: e.message }));
    });
  } finally { checksRunning -= 1; }
}
// passed: a commit the full check already passed on; when merging main changes nothing, it is not run again.
// optimistic: when main's new commits touch none of the slice's files, merge without a local check and
// let the required GitHub check gate the merge, so a waiting pull request does not tie up this machine.
async function mergeMainAndCheck(id, dir, passed, optimistic = false) {
  sh('git', ['fetch', '-q', 'origin', cfg.base], dir);
  const names = (range) => new Set(sh('git', ['diff', '--name-only', range], dir, true).out.split('\n').filter(Boolean));
  const mine = names(`origin/${cfg.base}...HEAD`);
  const disjoint = optimistic && ![...names(`HEAD...origin/${cfg.base}`)].some((f) => mine.has(f));
  const r = sh('git', ['merge', '-q', '--no-edit', `origin/${cfg.base}`], dir, true);
  if (!r.ok) {
    const conflicted = sh('git', ['diff', '--name-only', '--diff-filter=U'], dir, true).out.trim().split('\n').filter(Boolean);
    sh('git', ['merge', '--abort'], dir, true);
    return `main changed under this slice and these files conflict: ${conflicted.join(', ') || 'unknown'}; start again from the newest main`;
  }
  if (disjoint) return null;
  if (passed && sh('git', ['rev-parse', 'HEAD'], dir).out.trim() === passed) return null;
  const check = await fullCheck(dir);
  return check.ok ? null : `check failed after updating to the newest main: ${check.out.trim().split('\n').slice(-3).join(' | ')}`;
}
// --decide "<name>" records that you made a decision a gate waits on, and lets the lane go on.
if (opt('--decide')) {
  const name = opt('--decide');
  state.decisions[name] = new Date().toISOString();
  for (const st of Object.values(state.slices)) if (st.reason === `decision needed: ${name}`) { st.status = undefined; st.reason = undefined; }
  save();
  console.log(`recorded decision: ${name}`);
  process.exit(0);
}
const log = (lane, msg) => {
  const line = `${new Date().toISOString()} [${lane}] ${msg}`;
  console.log(line);
  fs.appendFileSync(path.join(logs, 'harness.log'), line + '\n');
};

// The harness itself never pushes to main, never force-pushes, never deletes a remote branch and
// never rewrites history that has been pushed. This refuses any such command before it runs.
function refuseDangerous(cmd, a) {
  if (cmd !== 'git') return;
  const line = a.join(' ');
  if (a[0] === 'push' && (/(^|\s)(-f|--force|--force-with-lease|--delete|-d|--mirror)(\s|=|$)/.test(line) || /(:|\s)(refs\/heads\/)?(main|master)(\s|$)/.test(line) || /\s:/.test(line))) throw new Error(`refused: git ${line}`);
  if (a[0] === 'rebase' || a[0] === 'filter-branch' || (a[0] === 'branch' && /-D|--delete/.test(line)) || (a[0] === 'tag' && /-d|--delete|-f/.test(line))) throw new Error(`refused: git ${line}`);
}

function sh(cmd, a, cwd = repo, quiet = false) {
  refuseDangerous(cmd, a);
  const r = spawnSync(cmd, a, { cwd, encoding: 'utf8', maxBuffer: 1 << 28 });
  if (!quiet && r.status !== 0) throw new Error(`${cmd} ${a.join(' ')}: ${(r.stderr || r.stdout || '').trim().split('\n').slice(-3).join(' | ')}`);
  return { ok: r.status === 0, out: (r.stdout || '') + (r.stderr || '') };
}

// Glob match for the owns and shared lists: ** = any depth, * = within one folder.
const toRe = (g) => new RegExp('^' + g.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*\*/g, '\u0000').replace(/\*/g, '[^/]*').replace(/\u0000/g, '.*') + '$');
const allowed = (lane) => [...lane.owns, ...cfg.shared, ...(cfg.sharedEdit || [])].map(toRe);
const slug = (s) => s.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '').slice(0, 40);
const credits = (u) => {
  const cached = u.cached_input_tokens || 0;
  return ((u.input_tokens - cached) * cfg.creditsPerMillion.input
    + cached * cfg.creditsPerMillion.cachedInput
    + (u.output_tokens || 0) * cfg.creditsPerMillion.output) / 1e6;
};
const dollars = (c) => c * cfg.dollarsPerCredit;
const sliceName = (item) => (typeof item === 'string' ? item : item.slice);
// A slice is a "feature" unless it or its lane says "kind": "refactor". Refactor slices move code
// without changing behaviour, so they get move-aware size limits, a refactor reviewer and their own prompt.
const itemOf = (l, slice) => l.queue.find((q) => sliceName(q) === slice);
const kindOf = (l, slice) => (typeof itemOf(l, slice) === 'object' && itemOf(l, slice).kind) || l.kind || 'feature';
const refactorCfg = () => ({ maxDeletedFiles: 40, maxRemovedLines: 25000, minKeptRatio: 0.9, reviewers: ['refactor', 'contract'], quorum: 1, ...(cfg.refactor || {}) });

// Extra Codex settings from lanes.json "codex": "builders" for the agents that write (builder, tester,
// fixes), "reviewers" for the read-only seats. Nested objects become dotted keys, so
// { "mcp_servers": { "x": { "command": "x" } } } is passed as -c mcp_servers.x.command="x".
// An MCP server whose command is not installed is left out with a warning, so a missing tool never
// stops a slice; "enabled": false leaves it out too.
const toml = (v) => (Array.isArray(v) ? `[${v.map(toml).join(', ')}]` : typeof v === 'string' ? JSON.stringify(v) : String(v));
function codexArgs(settings = {}) {
  const out = [];
  const walk = (prefix, v) => {
    if (v && typeof v === 'object' && !Array.isArray(v)) { for (const [k, x] of Object.entries(v)) walk(prefix ? `${prefix}.${k}` : k, x); return; }
    if (!/^[A-Za-z0-9_.-]+$/.test(prefix)) return log('all', `codex setting ${prefix} skipped: only letters, digits, _ - and . are allowed in a key`);
    out.push('-c', `${prefix}=${toml(v)}`);
  };
  for (const [k, v] of Object.entries(settings)) {
    if (k !== 'mcp_servers') { walk(k, v); continue; }
    for (const [name, server] of Object.entries(v || {})) {
      if (server.enabled === false) continue;
      if (!onPath(server.command)) { warnOnce(`MCP server ${name} left out: ${server.command} is not installed`); continue; }
      walk(`mcp_servers.${name}`, server);
    }
  }
  return out;
}
const found = new Map();
function onPath(command) {
  if (!command) return false;
  if (!found.has(command)) found.set(command, command.includes('/') ? fs.existsSync(command) : spawnSync(process.platform === 'win32' ? 'where' : 'which', [command], { encoding: 'utf8' }).status === 0);
  return found.get(command);
}
const warned = new Set();
const warnOnce = (msg) => { if (!warned.has(msg)) { warned.add(msg); log('all', msg); } };
let stopAll = false;
let creditsGone = false;
// Codex reports an empty balance or a spent usage limit as an error. Words vary, so match broadly.
const OUT_OF_CREDITS = /insufficient[_ ]credits|out of credits|run out of credits|no credits left|usage limit (reached|exceeded)|exceeded your (current )?quota|quota exceeded|purchase more credits/i;
function outOfCredits(id) {
  if (creditsGone) return;
  creditsGone = true;
  stopAll = true;
  log(id, 'credits used up: no new slices will start; finished work is still pushed');
}

// The conductor's replies on a slice, for every agent that works on or judges it afterwards.
const decisions = (st) => (st?.notes?.length ? `Conductor decisions for this slice. They are binding, and a later one overrides an earlier one:\n${st.notes.join('\n\n')}` : '');

// Tests that exist at the branch point and are gone from the slice's files: a later slice must not
// weaken an earlier one's tests to pass. Renamed tests show up too; the reviewers judge them.
const TEST_NAMES = [/#\[test\]\s*(?:#\[[^\]]*\]\s*)*(?:async\s+)?fn\s+(\w+)/g, /\b(?:it|test)\(\s*(["'`])(.+?)\1/g];
function removedTests(dir) {
  const base = sh('git', ['merge-base', `origin/${cfg.base}`, 'HEAD'], dir, true).out.trim();
  const files = sh('git', ['diff', '--name-only', `${base}...HEAD`], dir, true).out.trim().split('\n').filter((f) => /\.(rs|tsx?)$/.test(f));
  const names = (text) => new Set(TEST_NAMES.flatMap((re) => [...text.matchAll(re)].map((m) => m.at(-1))));
  const before = new Set(), after = new Set();
  for (const f of files) {
    for (const n of names(sh('git', ['show', `${base}:${f}`], dir, true).out)) before.add(n);
    for (const n of names(fs.existsSync(path.join(dir, f)) ? fs.readFileSync(path.join(dir, f), 'utf8') : '')) after.add(n);
  }
  return [...before].filter((n) => !after.has(n));
}

// What landed on main lately, so a builder reuses it instead of writing it again.
const recentMain = () => {
  const lines = sh('git', ['log', '-n', String(cfg.recentCommits ?? 12), '--format=- %s', `origin/${cfg.base}`], repo, true).out.trim();
  return lines ? `Recently merged on main, newest first. Reuse what they added; do not write it again:\n${lines}` : '';
};

function prompt(id, lane, slice) {
  const common = fs.readFileSync(path.join(here, 'prompts', 'common.md'), 'utf8').replace('{{SHARED}}', cfg.shared.join(', ')).replace('{{SHARED_EDIT}}', (cfg.sharedEdit || []).join(', '));
  const laneFile = path.join(here, 'prompts', `${id}.md`);
  const refactorFile = path.join(here, 'prompts', 'refactor.md');
  const extra = [kindOf(lane, slice) === 'refactor' && fs.existsSync(refactorFile) ? fs.readFileSync(refactorFile, 'utf8') : '',
    fs.existsSync(laneFile) ? fs.readFileSync(laneFile, 'utf8') : ''].filter(Boolean).join('\n\n');
  const retry = state.slices[`${id}:${slice}`]?.lastFailure;
  const settled = decisions(state.slices[`${id}:${slice}`]);
  return [common, `Your lane: ${id}, ${lane.about}.`, `Files your lane owns: ${lane.owns.join(', ')}.`, extra, recentMain(), settled,
    retry ? `A previous attempt failed: ${retry}. Fix that first.` : '', `Your slice: ${slice}`].filter(Boolean).join('\n\n');
}

// A review seat answers with a ballot (council-ballot.schema.json). Only the list of blocking defects
// decides: no verdict word from the model, so a remark can never fail a slice by itself.
function readBallot(file) {
  try {
    const b = JSON.parse(fs.readFileSync(file, 'utf8'));
    return Array.isArray(b.blocking_defects) && Array.isArray(b.advisory_notes) ? b : null;
  } catch { return null; }
}

// ballot: { effort, model } for a review seat. It runs without the user's Codex config and MCP servers,
// leaves no session file, and must answer in the ballot schema.
function runCodex(id, dir, text, logBase, sandbox = 'workspace-write', role = '', ballot = null) {
  fs.rmSync(`${logBase}.md`, { force: true }); // an older run's last message must never be read as this one's
  const tag = role ? `${role}: ` : '';
  return new Promise((resolve) => {
    const a = ['exec', '-C', dir, '--sandbox', sandbox, '--json', '--output-last-message', `${logBase}.md`];
    const model = ballot?.model || cfg.model, effort = ballot?.effort || cfg.reasoningEffort;
    if (model) a.push('-c', `model=${JSON.stringify(model)}`);
    if (effort) a.push('-c', `model_reasoning_effort=${JSON.stringify(effort)}`);
    if (ballot) a.push('--ephemeral', '--ignore-user-config', '--output-schema', path.join(here, 'council-ballot.schema.json'));
    a.push(...codexArgs(ballot ? cfg.codex?.reviewers : cfg.codex?.builders));
    a.push(text);
    // stdin must be closed: with an open pipe, codex exec waits forever for extra prompt text.
    const child = spawn('codex', a, { cwd: dir, stdio: ['ignore', 'pipe', 'pipe'] });
    children.add(child);
    child.on('close', () => children.delete(child));
    const out = fs.createWriteStream(`${logBase}.jsonl`);
    let spent = 0;
    let buf = '';
    let steps = 0;
    let last = 'starting up';
    const started = Date.now();
    let heard = started;
    const mins = () => Math.round((Date.now() - started) / 60e3);
    const timer = cfg.sliceTimeoutMinutes ? setTimeout(() => { log(id, 'slice timed out'); child.kill('SIGTERM'); }, cfg.sliceTimeoutMinutes * 60e3) : null;
    // Every heartbeatMinutes: how long this slice has run and what it is doing, so a stuck lane is easy to see.
    const every = cfg.heartbeatMinutes || 1;
    const beat = setInterval(() => {
      // A hung agent sends nothing at all; a slow one still reports its steps. Its work stays in the worktree.
      if (cfg.stallMinutes && Date.now() - heard > cfg.stallMinutes * 60e3) { log(id, `${tag}no output for ${cfg.stallMinutes} min; stopping this agent`); child.kill('SIGTERM'); return; }
      if (mins() >= every && mins() % every === 0) {
        const changed = sh('git', ['status', '--porcelain'], dir, true).out.trim().split('\n').filter(Boolean).length;
        log(id, `${tag}still working: ${mins()} min, ${steps} steps, ${changed} files changed, last: ${last} (cost shows when the slice ends)`);
      }
    }, 60e3);
    // Checked more often than the heartbeat, so a stop, fix or reset takes effect in seconds.
    const halt = setInterval(() => {
      if (!stopAsked(id)) return;
      clearInterval(halt);
      log(id, `stopped by you after ${mins()} min, $${dollars(spent).toFixed(2)}`);
      child.kill('SIGTERM');
    }, (cfg.pollSeconds ?? 5) * 1000);
    child.stdout.on('data', (d) => {
      heard = Date.now();
      out.write(d);
      buf += d;
      let i;
      while ((i = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, i);
        buf = buf.slice(i + 1);
        let ev;
        try { ev = JSON.parse(line); } catch { continue; }
        if (ev.type === 'item.completed' && ev.item) {
          steps += 1;
          const it = ev.item;
          const what = it.type === 'command_execution' ? `ran ${String(it.command || '').replace(/\s+/g, ' ').slice(0, 60)}`
            : it.type === 'file_change' ? `edited ${(it.changes || []).map((c) => c.path).filter(Boolean).slice(0, 2).join(', ') || 'files'}`
            : it.type === 'agent_message' ? 'wrote a note' : it.type === 'reasoning' ? 'thinking' : String(it.type || 'step').replace(/_/g, ' ');
          if (steps === 1) log(id, `${tag}agent is running; first step: ${what}`);
          last = what;
        }
        if ((ev.type === 'error' || ev.type === 'turn.failed') && OUT_OF_CREDITS.test(JSON.stringify(ev))) outOfCredits(id);
        const u = ev.usage || ev.turn?.usage;
        if (ev.type === 'turn.completed' && u) {
          const c = credits(u);
          spent += c;
          state.spent += c;
          save();
          log(id, `turn used $${dollars(c).toFixed(2)}; this slice $${dollars(spent).toFixed(2)} in ${mins()} min; all lanes $${dollars(state.spent).toFixed(2)}`);
          if (cfg.budgetDollars && dollars(state.spent) >= cfg.budgetDollars) { stopAll = true; child.kill('SIGTERM'); log(id, 'budget reached, stopping all lanes'); }
          if (cfg.sliceBudgetDollars && dollars(spent) >= cfg.sliceBudgetDollars) { child.kill('SIGTERM'); log(id, 'slice budget reached'); }
        }
      }
    });
    const err = fs.createWriteStream(`${logBase}.err`);
    child.stderr.on('data', (d) => {
      err.write(d);
      // Only Codex's own error lines count, not build or test output that happens to match.
      for (const line of String(d).split('\n')) if (/^\s*(error|ERROR)\b/.test(line) && OUT_OF_CREDITS.test(line)) outOfCredits(id);
    });
    let ended = false;
    child.on('error', (e) => { if (ended) return; ended = true; clearTimeout(timer); clearInterval(beat); clearInterval(halt); out.end(); log(id, `could not start codex: ${e.message}`); resolve({ code: -1, spent, startFailed: true }); });
    child.on('close', (code) => {
      if (ended) return; ended = true; clearTimeout(timer); clearInterval(beat); clearInterval(halt); out.end();
      log(id, `${tag}codex finished in ${mins()} min, $${dollars(spent).toFixed(2)}`);
      // One line per agent run, for --trace.
      const vote = ballot && readBallot(`${logBase}.md`);
      const verdict = vote ? (vote.blocking_defects.length ? 'FAIL' : 'PASS') : undefined;
      fs.appendFileSync(path.join(logs, 'trace.jsonl'), JSON.stringify({ t: new Date().toISOString(), lane: id, run: path.basename(logBase), role: role || 'builder', minutes: Math.round((Date.now() - started) / 6e3) / 10, dollars: Math.round(dollars(spent) * 100) / 100, code, verdict }) + '\n');
      resolve({ code, spent });
    });
  });
}

// Commits whatever an agent left; its last message becomes the commit body.
function commitAll(dir, subject, logBase) {
  if (!sh('git', ['status', '--porcelain'], dir).out.trim()) return;
  const note = fs.existsSync(`${logBase}.md`) ? fs.readFileSync(`${logBase}.md`, 'utf8').trim().slice(0, 4000) : '';
  sh('git', ['add', '-A'], dir);
  sh('git', ['commit', '-q', '-m', subject.replace(/\s+/g, ' ').slice(0, 72), ...(note ? ['-m', note] : [])], dir);
}

// The council checks a slice after its builder: a tester tries to break it, then read-only reviewers
// vote. One cheap triage seat passes an ordinary slice by itself; when it reports a blocking defect, or
// the slice touches a protected path or removes a test, the full seats vote side by side and the slice
// is rejected when `quorum` of them report one. The builder fixes those, and only the seats that
// rejected look again. Returns null when it passes, else { why, findings, stuck }. No readable ballot
// counts as not passed.
async function council(id, l, slice, dir, logBase, st) {
  const c = cfg.council;
  if (!c) return null;
  const halted = () => stopAll || stopAsked(id);
  const owns = [...l.owns, ...cfg.shared, ...(cfg.sharedEdit || [])].join(', ');
  // Each pass is a fresh agent: without this it can ask to undo what an earlier pass or the conductor asked for.
  let previous = '';
  const checked = 'The full check (formatting, Rust tests, clippy, typecheck, UI tests) passes on this commit. Do not run it again: spend your time reading the change.';
  let gone = [];
  const removed = (role) => (gone.length && role !== 'tester' ? `This change removes or renames these existing tests: ${gone.join(', ')}. Reject it unless the slice requires that and the change keeps equal coverage; a test weakened to make the slice pass is a failure.` : '');
  const brief = (role) => [fs.readFileSync(path.join(here, 'prompts', `council-${role}.md`), 'utf8').replace('{{OWNS}}', () => owns).replace('{{SLICE}}', () => slice), decisions(st), c.check && role !== 'tester' ? checked : '', removed(role), previous].filter(Boolean).join('\n\n');
  const agent = async (role, text, sandbox, ballot) => {
    const base = `${logBase}-${role}`;
    const { code } = await runCodex(id, dir, text, base, sandbox, role, ballot);
    return { code, base, note: fs.existsSync(`${base}.md`) ? fs.readFileSync(`${base}.md`, 'utf8').trim() : '' };
  };
  // A refactor is judged by the refactor seat (is it a pure move?) beside the contract seat, and one
  // seat's defect is enough to send it back: a move that changes behaviour is never a matter of taste.
  // It gets no tester: the existing tests, unchanged, are what proves a move.
  const refactor = kindOf(l, slice) === 'refactor';
  // The tester runs once per slice; later tries are review fixes, like the fix rounds.
  if (c.tester && !st.tested && !refactor) {
    const t = await agent('tester', brief('tester'), 'workspace-write');
    if (halted()) return { why: 'stopped' };
    if (t.code !== 0) return { why: 'the tester did not finish' };
    commitAll(dir, `Tests: ${slice}`, t.base);
    st.tested = true;
    save();
  }
  // Deterministic verifier before the reviewers: they never pay to read code that does not pass the
  // check, and the builder gets the exact failure. Returns null when it passes, else why not.
  const verify = async (round) => {
    for (let attempt = 0; ; attempt++) {
      const check = await fullCheck(dir);
      if (halted()) return 'stopped';
      if (check.ok) { st.checked = sh('git', ['rev-parse', 'HEAD'], dir).out.trim(); return null; }
      const tail = check.out.trim().split('\n').slice(-60).join('\n');
      if (attempt >= (c.checkFixes ?? 1)) return `the full check still fails before review round ${round}:\n${tail}`;
      log(id, `full check failed before review round ${round}; the builder fixes it first`);
      const f = await agent(`check${round}`, `${prompt(id, l, slice)}\n\nYour work on this slice is committed on this branch, but \`node tools/work.mjs check\` fails. Make it pass without changing what the slice does:\n${tail}`, 'workspace-write');
      if (halted()) return 'stopped';
      if (f.code !== 0) return 'the builder did not finish fixing the full check';
      commitAll(dir, `Check fixes: ${slice}`, f.base);
    }
  };
  const seats = refactor ? refactorCfg().reviewers : c.reviewers || [];
  if (!seats.length) return null;
  const quorum = Math.min((refactor ? refactorCfg().quorum : c.quorum) || 1, seats.length);
  const rules = () => fs.readFileSync(path.join(here, 'prompts', 'council-ballot.md'), 'utf8');
  // Runs one seat. Returns { role, blocking, text } or null when it gave no ballot.
  const vote = async (role, settings) => {
    const r = await agent(role, `${rules()}\n\n${brief(role)}`, 'read-only', settings);
    const b = r.code === 0 && readBallot(`${r.base}.md`);
    if (!b) return null;
    // An empty list of defects from a seat that never saw the change is not an approval.
    const changed = sh('git', ['diff', '--name-only', `origin/${cfg.base}...HEAD`], dir).out.trim().split('\n');
    if (!b.files_reviewed?.some((f) => changed.some((c) => f === c || f.endsWith(`/${c}`)))) return null;
    const blocking = b.blocking_defects.map((d) => `- ${d.file}:${d.line} (${d.violated_rule}): ${d.reason}`).join('\n');
    const notes = b.advisory_notes.map((n) => `- ${n}`).join('\n');
    return { role, blocking, text: [blocking && `Blocking:\n${blocking}`, notes && `Notes:\n${notes}`].filter(Boolean).join('\n\n').slice(0, 3000) || 'nothing to report' };
  };
  // Their ballots go into the pull request, where the conductor reads them before approving. A defect
  // that too few seats reported to reject the slice is in there.
  const passed = (round, votes) => {
    st.reviewNotes = votes.map((v) => `From the ${v.role} reviewer:\n${v.text}`).join('\n\n');
    const lone = votes.filter((v) => v.blocking).length;
    log(id, `council passed the slice in round ${round}${lone ? `; ${lone} seat(s) still report a defect, see the pull request` : ''}`);
    return null;
  };
  let asked = seats;
  const votes = new Map();
  for (let round = 1; ; round++) {
    gone = removedTests(dir);
    if (gone.length) log(id, `removes or renames tests: ${gone.join(', ').slice(0, 160)}`);
    const broken = c.check ? await verify(round) : null;
    if (broken === 'stopped') return { why: 'stopped' };
    if (broken) return { why: broken.split('\n')[0], findings: broken };
    if (round === 1 && c.triage && !refactor) {
      const guarded = (c.protected || []).map(toRe);
      const risky = gone.length || sh('git', ['diff', '--name-only', `origin/${cfg.base}...HEAD`], dir).out.trim().split('\n').some((f) => guarded.some((r) => r.test(f)));
      if (!risky) {
        const t = await vote(c.triage.reviewer, c.triage);
        if (halted()) return { why: 'stopped' };
        if (!t) return { why: `the ${c.triage.reviewer} reviewer gave no verdict` };
        if (!t.blocking) return passed(round, [t]);
        votes.set(t.role, t);
      }
    }
    const results = await Promise.all(asked.map((role) => vote(role, { effort: c.effort, model: c.model })));
    if (halted()) return { why: 'stopped' };
    const silent = results.findIndex((r) => !r);
    if (silent >= 0) return { why: `the ${asked[silent]} reviewer gave no verdict` };
    for (const r of results) votes.set(r.role, r);
    const rejecting = seats.map((role) => votes.get(role)).filter((v) => v.blocking);
    if (rejecting.length < quorum) return passed(round, [...votes.values()]);
    const findings = rejecting.map((v) => `From the ${v.role} reviewer:\n${v.blocking}`).join('\n\n');
    log(id, `council rejected the slice in round ${round}`);
    if (round >= (c.rounds || 2)) return { why: `the reviewers still reject it after ${round} rounds`, findings, stuck: true };
    const f = await agent(`fix${round}`, `${prompt(id, l, slice)}\n\nYour work on this slice is committed on this branch and the reviewers reject it. Fix exactly these problems and nothing else:\n${findings}`, 'workspace-write');
    if (halted()) return { why: 'stopped' };
    if (f.code !== 0) return { why: "the builder did not finish the reviewers' fixes", findings };
    commitAll(dir, `Review fixes: ${slice}`, f.base);
    asked = rejecting.map((v) => v.role);
    previous = `The previous review pass reported the findings below. Check that each is fixed, and do not ask to undo a fix without saying why the finding was wrong.\n${findings}`;
  }
}

// The conductor's reply to a lane that needs help: a file _retry/<lane>. "done" skips the slice (you
// finished or dropped it yourself); any other text is fed to a fresh attempt. null = stop the lane.
async function reply(id) {
  const file = path.join(root, '_retry', id);
  while (!stopAll && !stopAsked(id)) {
    if (fs.existsSync(file)) { const note = fs.readFileSync(file, 'utf8').trim(); fs.rmSync(file); return note; }
    await pause(30);
  }
  return null;
}

// Build files: each lane needs its own target folder (a shared one makes lanes wait on each other's
// builds), but old copies pile up to several GB per lane. Between slices, a target folder over
// maxTargetGB is replaced by an APFS clone of _seed-target, a build of main: the clone shares the
// seed's disk blocks, so the dependencies are compiled once and stored once for every lane.
// shortcut: cp -c clones only on macOS APFS; elsewhere it is a full copy.
const seed = path.join(root, '_seed-target');
function freshTarget(id, dir) {
  const target = path.join(dir, 'target');
  // A new worktree has no JavaScript packages, and the full check needs them: clone the harness's own.
  const modules = path.join(dir, 'app', 'node_modules');
  const installed = path.resolve(here, '../../app/node_modules');
  if (fs.existsSync(path.dirname(modules)) && !fs.existsSync(modules) && fs.existsSync(installed)) sh('cp', ['-cR', installed, modules], repo, true);
  const gb = fs.existsSync(target) ? Number(sh('du', ['-sk', target], repo, true).out.split('\t')[0]) / 1048576 : 0;
  if (fs.existsSync(target) && !(gb > (cfg.maxTargetGB ?? 4))) return;
  fs.rmSync(target, { recursive: true, force: true });
  if (fs.existsSync(seed)) sh('cp', ['-cR', seed, target], repo, true);
  log(id, `${gb ? `cleared ${gb.toFixed(1)} GB of old build files; ` : ''}${fs.existsSync(target) ? 'cloned the shared build cache' : 'no shared build cache yet'}`);
}

// Runs the builder and the council on a slice and checks the result. Returns { logBase, keep } when
// the branch is ready to push, 'retry' to try the slice again, or 'stop' to end the lane.
async function build(id, l, slice, st, dir, branch, head, mine) {
  const dirty = () => Boolean(sh('git', ['status', '--porcelain'], dir).out.trim());
  const reuse = Boolean(st.salvage && head === branch && dirty());
  // Never throw away this slice's own work: carry on from it.
  const keep = Boolean(mine && (st.feedback || dirty() || sh('git', ['rev-list', '--count', `origin/${cfg.base}..HEAD`], dir).out.trim() !== '0'));
  delete st.salvage;
  // Every other slice starts from the newest main, never from another unmerged branch.
  if (reuse || keep) { /* keep the worktree as it is */ }
  else if (!fs.existsSync(dir)) sh('git', ['worktree', 'add', '-q', '-B', branch, dir, `origin/${cfg.base}`]);
  else {
    sh('git', ['reset', '-q', '--hard'], dir);
    sh('git', ['clean', '-qfd'], dir);
    sh('git', ['checkout', '-q', '-B', branch, `origin/${cfg.base}`], dir);
  }
  if (!keep && !reuse) delete st.tested; // new work has not been tested
  delete st.fresh;
  st.branch = branch;
  freshTarget(id, dir);
  sh('git', ['config', 'user.name', cfg.identity.name], dir);
  sh('git', ['config', 'user.email', cfg.identity.email], dir);

  st.tries += 1;
  save();
  let logBase = path.join(logs, `${id}-${slug(slice)}-${st.tries}`);
  let code = 0, spent = 0, startFailed = false;
  if (reuse) {
    // An earlier attempt finished this slice but could not commit. Use its work instead of paying for a new run.
    const prev = [3, 2, 1].map((n) => path.join(logs, `${id}-${slug(slice)}-${n}`)).find((b) => fs.existsSync(`${b}.md`));
    if (prev) logBase = prev;
    log(id, 'reusing the work an earlier attempt left in its worktree; no new Codex run');
  } else {
    const earlier = !keep ? '' : st.feedback ? `\n\nYour earlier work on this slice is in this worktree. Fix exactly these problems and nothing else:\n${st.feedback}` : '\n\nAn earlier run of this slice was interrupted and its work is in this worktree. Check it and finish the slice.';
    const text = prompt(id, l, slice) + earlier;
    ({ code, spent, startFailed } = await runCodex(id, dir, text, logBase));
  }
  if (startFailed) { st.tries -= 1; save(); stopAll = true; log(id, 'stopping: the Codex CLI could not be started, so no slice was tried'); return 'stop'; }
  st.spent = (st.spent || 0) + spent;
  if (stopAsked(id)) { st.tries -= 1; save(); log(id, `stopped by you; this slice's unfinished work stays in ${dir}`); return 'stop'; }
  // Codex's sandbox cannot write to git, so the harness commits what the agent left, named after the slice.
  if (code === 0 && dirty()) {
    commitAll(dir, (st.feedback ? 'Review fixes: ' : '') + slice, logBase);
    log(id, 'committed the agent\'s changes');
  }

  // findings: given when the commits are worth keeping, so the next try fixes them instead of starting over.
  const fail = (why, findings) => {
    st.lastFailure = why;
    if (findings) st.feedback = findings;
    log(id, `failed: ${why}`);
    if (st.tries >= 2) { st.status = 'needs-you'; st.reason = why; }
    save();
  };
  const commits = sh('git', ['rev-list', '--count', `origin/${cfg.base}..HEAD`], dir).out.trim();
  if (commits === '0' || (keep && !sh('git', ['status', '--porcelain'], dir).out.trim() && code !== 0)) {
    if (creditsGone) { st.tries -= 1; save(); log(id, 'credits ran out before this slice made a commit; it starts over next run'); return 'stop'; }
    fail(code === 0 ? 'no commit made' : `codex exited ${code} with no commit`);
    return 'retry';
  }
  if (sh('git', ['status', '--porcelain'], dir).out.trim()) {
    if (creditsGone) { st.tries -= 1; save(); log(id, `credits ran out mid-slice; its unfinished work stays in ${dir}`); return 'stop'; }
    fail('left uncommitted or untracked files');
    return 'retry';
  }
  const rejected = await council(id, l, slice, dir, logBase, st);
  if (rejected && (stopAll || stopAsked(id))) { st.tries -= 1; save(); log(id, `stopped during the council; the work stays in ${dir}`); return 'stop'; }
  if (rejected) {
    fail(rejected.why, rejected.findings);
    if (rejected.stuck) { st.status = 'needs-you'; st.reason = rejected.why; save(); }
    return 'retry';
  }
  const files = sh('git', ['diff', '--name-only', `origin/${cfg.base}...HEAD`], dir).out.trim().split('\n').filter(Boolean);
  const ok = allowed(l);
  const outside = files.filter((f) => !ok.some((r) => r.test(f)));
  if (outside.length) { const why = `changed files outside the lane: ${outside.join(', ')}`; fail(why, why); return 'retry'; }
  // A slice that deletes a lot is far more likely a mistake than a feature. A refactor moves code, so
  // a renamed file is not a deleted one, its limits are higher, and what it removes must come back:
  // most removed lines reappear elsewhere and no test name disappears.
  const r = kindOf(l, slice) === 'refactor' ? refactorCfg() : null;
  const renames = r ? ['--find-renames'] : [];
  const deleted = sh('git', ['diff', '--name-only', '--diff-filter=D', ...renames, `origin/${cfg.base}...HEAD`], dir).out.trim().split('\n').filter(Boolean);
  const stat = sh('git', ['diff', '--numstat', ...renames, `origin/${cfg.base}...HEAD`], dir).out.trim().split('\n').filter(Boolean);
  const removedLines = stat.reduce((n, l) => n + (Number(l.split('\t')[1]) || 0), 0);
  const addedLines = stat.reduce((n, l) => n + (Number(l.split('\t')[0]) || 0), 0);
  if (deleted.length > ((r || cfg).maxDeletedFiles ?? 3) || removedLines > ((r || cfg).maxRemovedLines ?? 1500)) {
    const why = `deletes too much (${deleted.length} files, ${removedLines} lines); split it or explain why in the final message`;
    fail(why, why);
    return 'retry';
  }
  if (r && addedLines < removedLines * r.minKeptRatio) {
    const why = `a refactor moves code, but this removes ${removedLines} lines and adds only ${addedLines}; put the code back or make it a feature slice`;
    fail(why, why);
    return 'retry';
  }
  const lost = r ? removedTests(dir) : [];
  if (lost.length) {
    const why = `a refactor keeps every test name, and these are gone: ${lost.join(', ').slice(0, 300)}`;
    fail(why, why);
    return 'retry';
  }
  return { logBase, keep };
}

// null while the file is missing or half written: keep the lane as it was.
function readLane(id) {
  try { return JSON.parse(fs.readFileSync(path.join(here, 'lanes.json'), 'utf8')).lanes[id] ?? null; } catch { return null; }
}

async function lane(id) {
  let l = readLane(id) ?? cfg.lanes[id];
  const dir = path.join(root, id);
  for (let qi = 0; qi < l.queue.length; qi++) {
    // A queue or ownership edit in lanes.json takes effect at the next slice, without a restart.
    const edited = readLane(id);
    if (edited && JSON.stringify(edited) !== JSON.stringify(l)) { l = edited; qi = -1; log(id, 'lanes.json changed; reading the queue again'); continue; }
    const item = l.queue[qi];
    if (stopAll) return;
    if (stopAsked(id)) return log(id, 'stopped by you; run with --resume to let it go on');
    const slice = sliceName(item);
    const key = `${id}:${slice}`;
    const st = state.slices[key] || (state.slices[key] = { tries: 0 });
    if (st.status === 'done' || st.status === 'pushed') continue;
    if (st.status === 'needs-you') {
      dropHold(id); // the other lanes go on while this one waits for you
      log(id, `waiting on you: ${st.reason}`);
      const note = once ? null : await reply(id);
      if (note === null) return;
      const fix = /^fix:/i.test(note) && st.branch;
      if (fix) st.notes = [...(st.notes || []), note.slice(4).trim()];
      Object.assign(st, note === 'done' ? { status: 'done' } : { status: undefined, reason: undefined, tries: 0, lastFailure: fix ? undefined : note, feedback: fix ? note.slice(4).trim() : undefined, fresh: !fix });
      save();
      qi--;
      continue;
    }
    if (typeof item === 'object' && item.waitFor && !state.decisions[item.waitFor]) {
      return log(id, `waiting on your decision: ${item.waitFor} (run with --decide "${item.waitFor}")`);
    }
    // A slice that builds on another lane's slice starts once that one is on main.
    if (typeof item === 'object' && item.after) {
      const landed = () => Object.entries(state.slices).some(([k, v]) => v.status === 'done' && k.slice(k.indexOf(':') + 1).startsWith(item.after))
        || sh('git', ['log', '--format=%s', `origin/${cfg.base}`], repo, true).out.split('\n').some((s) => s.startsWith(item.after));
      if (!landed()) {
        log(id, `waiting for ${item.after} to reach main`);
        if (once) return;
        // A waiting lane also has to notice a queue edit, or new work never reaches it.
        const changed = () => JSON.stringify(readLane(id) ?? l) !== JSON.stringify(l);
        while (!landed() && !changed()) { if (stopAll || stopAsked(id)) return; await pause(60); sh('git', ['fetch', '-q', 'origin', cfg.base], repo, true); }
        if (changed()) { qi--; continue; }
      }
    }
    if (!dry) await waitForHold(id, Boolean(l.exclusive));
    const branch = `lane/${id}/${slug(slice)}`;
    log(id, `start: ${slice}`);
    if (dry) { console.log(prompt(id, l, slice)); if (once) return; continue; }

    sh('git', ['fetch', '-q', 'origin', cfg.base]);
    const head = fs.existsSync(dir) ? sh('git', ['rev-parse', '--abbrev-ref', 'HEAD'], dir, true).out.trim() : '';
    // This slice's worktree still holds its own work (a restart, a timeout or review feedback).
    const mine = Boolean(!st.fresh && st.branch && head === st.branch);
    // Its pull request was already open when the harness stopped: only wait for it.
    const prState = st.pr && st.remote && !st.fresh && !st.feedback && !st.lastFailure ? sh('gh', ['pr', 'view', st.pr, '--json', 'state', '--jq', '.state'], repo, true).out.trim() : '';
    const waiting = prState === 'MERGED' || (prState === 'OPEN' && mine);
    let logBase = '';
    let keep = false;
    if (!waiting) {
      const built = await build(id, l, slice, st, dir, branch, head, mine);
      if (built === 'stop') return;
      if (built === 'retry') { if (once) return; qi--; continue; }
      ({ logBase, keep } = built);
    }
    const files = sh('git', ['diff', '--name-only', `origin/${cfg.base}...HEAD`], dir).out.trim().split('\n').filter(Boolean);
    const sharedRes = [...cfg.shared, ...(cfg.sharedEdit || [])].map(toRe);
    const touchesShared = files.some((f) => sharedRes.some((r) => r.test(f)));
    if (touchesShared) await takeSharedLock(id);
    try {
      let remote = st.remote;
      let url = st.pr;
      let auto = false;
      let asked = false;
      if (waiting) log(id, `waiting again for ${url}`);
      else {
        const why = await mergeMainAndCheck(id, dir, st.checked);
        if (why) {
          // A conflict can only be solved from the newest main; a failed check is fixed on this branch.
          if (why.startsWith('main changed')) Object.assign(st, { fresh: true, feedback: undefined });
          else st.feedback = why;
          st.lastFailure = why;
          log(id, `failed: ${why}`);
          if (st.tries >= 2) { st.status = 'needs-you'; st.reason = why; }
          save();
          if (once) return;
          qi--;
          continue;
        }
        const open = keep && st.pr && sh('gh', ['pr', 'view', st.pr, '--json', 'state', '--jq', '.state'], dir, true).out.trim() === 'OPEN';
        remote = open ? st.remote : sh('git', ['ls-remote', '--heads', 'origin', branch], dir).out.trim() ? `${branch}-${Date.now().toString(36)}` : branch;
        sh('git', ['push', '-q', '-u', 'origin', `HEAD:refs/heads/${remote}`], dir);
        const body = [fs.existsSync(`${logBase}.md`) ? fs.readFileSync(`${logBase}.md`, 'utf8') : slice, st.reviewNotes ? `## Council notes\n\n${st.reviewNotes}` : ''].filter(Boolean).join('\n\n');
        url = open ? st.pr : sh('gh', ['pr', 'create', '--base', cfg.base, '--head', remote, '--title', slice.slice(0, 70), '--body', body], dir, true).out.trim().split('\n').pop();
        Object.assign(st, { remote, pr: url, feedback: undefined, lastFailure: undefined });
        save();
        if (open) fs.rmSync(path.join(root, '_approved', url.split('/').pop()), { force: true });
        log(id, `pull request: ${url}${touchesShared ? ' (holds the shared-files lock until it merges)' : ''}`);
        // Auto-merge if the repo allows it; otherwise the harness merges itself once checks pass.
        auto = cfg.autoMerge && !cfg.review && sh('gh', ['pr', 'merge', url, '--auto', '--squash'], dir, true).ok;
        if (cfg.autoMerge && !cfg.review && !auto) log(id, 'auto-merge is not turned on for the repo; merging when checks pass instead');
        if (stopAll) { st.status = 'pushed'; save(); return log(id, `pushed before stopping: ${url}`); }
      }
      // With "review": true nothing merges until the conductor writes _approved/<pull request number>.
      const approval = path.join(root, '_approved', url.split('/').pop());

      // Wait for the merge. If main moves first, update the branch, check again and push again.
      let merged = false;
      for (;;) {
        if (stopAll || stopAsked(id)) break;
        // The conductor wrote feedback while the pull request waits: go fix it on this branch.
        if (fs.existsSync(path.join(root, '_retry', id))) { st.status = 'needs-you'; st.reason = `review feedback on ${url}`; break; }
        const s = sh('gh', ['pr', 'view', url, '--json', 'state', '--jq', '.state'], dir, true).out.trim();
        if (s === 'MERGED') { merged = true; break; }
        if (s === 'CLOSED') break;
        if (!auto) {
          const c = spawnSync('gh', ['pr', 'checks', url], { cwd: dir, encoding: 'utf8' });
          if (c.status === 0) {
            if (!cfg.review || fs.existsSync(approval)) { if (sh('gh', ['pr', 'merge', url, '--squash'], dir, true).ok) continue; }
            else if (!asked) { asked = true; log(id, `ready for review: ${url}`); }
          }
          if (c.status === 1 && !/no checks reported/i.test((c.stdout || '') + (c.stderr || ''))) { st.status = 'needs-you'; st.reason = `checks failed on GitHub: ${url}`; break; }
        }
        sh('git', ['fetch', '-q', 'origin', cfg.base], dir);
        const behind = sh('git', ['rev-list', '--count', `HEAD..origin/${cfg.base}`], dir).out.trim();
        if (behind !== '0') {
          log(id, `main moved by ${behind} commit(s); updating the pull request`);
          const again = await mergeMainAndCheck(id, dir, undefined, true);
          if (again) { st.status = 'needs-you'; st.reason = `${again} (${url})`; break; }
          sh('git', ['push', '-q', 'origin', `HEAD:refs/heads/${remote}`], dir);
        }
        await pause(60);
      }
      if (!merged) {
        if (st.status !== 'needs-you') { st.status = 'needs-you'; st.reason = `pull request not merged: ${url}`; }
        save();
        if (once || stopAll || stopAsked(id)) return log(id, st.reason);
        qi--;
        continue;
      }
      st.pr = url;
    } finally {
      if (touchesShared) dropSharedLock();
    }
    st.status = 'done';
    save();
    dropHold(id);
    if (typeof item === 'object' && item.gate) {
      const next = l.queue[l.queue.indexOf(item) + 1];
      if (next) state.slices[`${id}:${sliceName(next)}`] = { tries: 0, status: 'needs-you', reason: `decision needed: ${item.gate}` };
      save();
      return log(id, `gate: ${item.gate}; lane paused until you decide`);
    }
    if (once) return;
  }
  log(id, 'queue finished');
}

// Applies a waiting command to a lane that has stopped. --restart only forgets why it stopped.
function applyCommand(id) {
  const file = path.join(controlDir, id);
  const { action, text } = JSON.parse(fs.readFileSync(file, 'utf8'));
  fs.rmSync(file);
  fs.rmSync(path.join(stopDir, id), { force: true });
  const l = readLane(id) ?? cfg.lanes[id];
  const slice = l.queue.map(sliceName).find((n) => !['done', 'pushed'].includes(state.slices[`${id}:${n}`]?.status));
  if (!slice) return log(id, `${action}: the queue is finished, so there is no slice to ${action}`);
  const key = `${id}:${slice}`;
  const st = state.slices[key] || (state.slices[key] = { tries: 0 });
  if (st.reason?.startsWith('decision needed:')) return log(id, `${action} ignored: ${st.reason} (use --decide)`);
  const dir = path.join(root, id);
  if (action === 'reset') {
    // Nothing is thrown away: whatever the worktree holds goes on a backup branch first.
    if (fs.existsSync(dir)) {
      commitAll(dir, `Saved before reset: ${slice}`);
      if (sh('git', ['rev-list', '--count', `origin/${cfg.base}..HEAD`], dir).out.trim() !== '0') {
        const backup = `backup/${id}/${slug(slice)}-${Date.now().toString(36)}`;
        sh('git', ['branch', backup, 'HEAD'], dir);
        log(id, `reset: the old work is on branch ${backup}`);
      }
    }
    if (st.pr) sh('gh', ['pr', 'close', st.pr, '--comment', 'Closed: the slice is being started over.'], repo, true);
    state.slices[key] = { tries: 0, fresh: true, notes: st.notes, spent: st.spent };
  } else {
    Object.assign(st, { status: undefined, reason: undefined, lastFailure: undefined, tries: 0 });
    if (action === 'fix') {
      st.notes = [...(st.notes || []), text.trim()];
      // Finished work gets exactly this change; unfinished work carries on and reads it as a decision.
      const committed = st.branch && fs.existsSync(dir) && sh('git', ['rev-list', '--count', `origin/${cfg.base}..HEAD`], dir, true).out.trim() !== '0';
      if (st.pr || committed) st.feedback = text.trim();
    }
  }
  save();
  log(id, `${action}: starting the lane again`);
}

// Runs a lane, and runs it again when a command arrives: after it stopped for that command, or after
// its queue ended while other lanes are still working.
let working = 0;
async function supervise(id) {
  if (!cfg.lanes[id]) return log(id, 'no such lane');
  const waiting = () => fs.existsSync(path.join(controlDir, id));
  for (;;) {
    working += 1;
    if (!waiting()) await lane(id).catch((e) => log(id, `stopped: ${e.message}`)).finally(() => dropHold(id));
    working -= 1;
    while (!once && !dry && !stopAll && !waiting() && working > 0) await pause(5);
    if (dry || stopAll || !waiting()) return;
    try { applyCommand(id); } catch (e) { log(id, `command failed: ${e.message}`); }
  }
}

if (!dry) {
  const v = spawnSync('codex', ['--version'], { encoding: 'utf8' });
  if (v.error || v.status !== 0) {
    console.error('The Codex CLI is not installed or not on your PATH. Install it (npm install -g @openai/codex), run codex login, then try again.');
    process.exit(1);
  }
}
await Promise.all(pick.map(supervise));
log('all', `spent about $${dollars(state.spent).toFixed(2)}${cfg.budgetDollars ? ` of a $${cfg.budgetDollars} cap` : ''}${creditsGone ? '; stopped because the credits ran out' : ''}`);
