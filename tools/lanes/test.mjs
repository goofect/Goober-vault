#!/usr/bin/env node
// Runs the harness on a throwaway repo with stand-in codex and gh programs: node tools/lanes/test.mjs
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'lanes-test-'));
const repo = path.join(tmp, 'repo');
const wt = path.join(tmp, 'wt');
const bin = path.join(tmp, 'bin');
const calls = path.join(tmp, 'calls');
const write = (file, text, mode) => { fs.mkdirSync(path.dirname(file), { recursive: true }); fs.writeFileSync(file, text, { mode }); };
const read = (file) => (fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '');
const git = (cwd, ...a) => { const r = spawnSync('git', a, { cwd, encoding: 'utf8' }); assert.equal(r.status, 0, r.stderr); return r.stdout; };

write(path.join(bin, 'codex'), `#!/usr/bin/env node
const fs = require('fs'), path = require('path');
const a = process.argv.slice(2);
if (a[0] === '--version') process.exit(0);
const dir = a[a.indexOf('-C') + 1], sandbox = a[a.indexOf('--sandbox') + 1], out = a[a.indexOf('--output-last-message') + 1], text = a.at(-1);
const seat = text.match(/You are the (triage|contract|data safety|failure|refactor) reviewer/)?.[1].split(' ')[0];
const role = /reviewers reject/.test(text) ? 'fix' : /check\` fails/.test(text) ? 'check' : /You are the tester/.test(text) ? 'tester' : seat || 'builder';
if (seat && !['--ephemeral', '--ignore-user-config', '--output-schema', 'model_reasoning_effort="' + (seat === 'triage' ? 'low' : 'medium') + '"'].every((x) => a.includes(x))) process.exit(1);
fs.appendFileSync(${JSON.stringify(calls)}, role + ' ' + sandbox + (/removes or renames these existing tests: stays\\./.test(text) ? ' removed' : '') + (text.includes('keep the Z file') ? ' told' : '') + (a.includes('mcp_servers.fake.command="node"') ? ' mcp' : '') + '\\n');
const name = /Never good/.test(text) ? 'bad' : /Lone doubt/.test(text) ? 'lone' : /Unread change/.test(text) ? 'blind' : /Move it/.test(text) ? 'move' : /Lose it/.test(text) ? 'lose' : 'good';
const put = (f) => { fs.mkdirSync(path.join(dir, 'src'), { recursive: true }); fs.writeFileSync(path.join(dir, 'src', f), f + role); };
let note = role;
const keep = path.join(dir, 'src', 'keep.test.ts');
if (role === 'builder' && name === 'move') { fs.mkdirSync(path.join(dir, 'src', 'moved'), { recursive: true }); fs.writeFileSync(path.join(dir, 'src', 'moved', 'keep.test.ts'), fs.readFileSync(keep)); fs.rmSync(keep); }
else if (role === 'builder' && name === 'lose') fs.rmSync(keep);
else if (role === 'builder') put(name);
if (role === 'builder' && name === 'bad') fs.rmSync(path.join(dir, 'src', 'keep.test.ts'), { force: true });
if (role === 'tester') put(name + '.test');
if (role === 'fix') put(name + '.fixed');
if (role === 'check') put(name + '.checked');
// Contract and data block until a fix lands (never, for the bad slice); triage blocks like them.
if (seat) {
  const fixed = fs.existsSync(path.join(dir, 'src', name + '.fixed')) && name === 'good';
  const blocks = ['move', 'lose'].includes(name) ? false : name === 'lone' ? seat === 'data' : !fixed && seat !== 'failure';
  const files = name === 'blind' ? [] : name === 'move' ? ['src/moved/keep.test.ts'] : name === 'lose' ? ['src/keep.test.ts'] : ['src/' + name];
  note = JSON.stringify({ files_reviewed: files, blocking_defects: blocks ? [{ file: 'src/' + name, line: 1, violated_rule: 'the slice', reason: 'is wrong' }] : [], advisory_notes: ['fine'] });
}
fs.writeFileSync(out, note);
`, 0o755);
write(path.join(bin, 'gh'), `#!/usr/bin/env node
const fs = require('fs');
const a = process.argv.slice(2), merged = ${JSON.stringify(path.join(tmp, 'merged'))};
if (a[1] === 'view') console.log(fs.existsSync(merged) ? 'MERGED' : 'OPEN');
if (a[1] === 'create') console.log('https://example.invalid/pull/1');
if (a[1] === 'merge') fs.writeFileSync(merged, '');
`, 0o755);

git(tmp, 'init', '-q', '--bare', '-b', 'main', 'origin.git');
git(tmp, 'clone', '-q', 'origin.git', 'repo');
for (const f of ['run.mjs', 'prompts/common.md', 'prompts/refactor.md', 'prompts/council-refactor.md', 'prompts/council-tester.md', 'prompts/council-ballot.md', 'prompts/council-triage.md', 'prompts/council-contract.md', 'prompts/council-data.md', 'prompts/council-failure.md', 'council-ballot.schema.json']) write(path.join(repo, 'tools/lanes', f), read(path.join(here, f)));
// The full check fails on the bad slice until a check fix has run.
write(path.join(repo, 'src/keep.test.ts'), 'it("stays", () => {});\n');
write(path.join(repo, 'tools/work.mjs'), "import fs from 'node:fs';\nprocess.exit(fs.existsSync('src/bad') && !fs.existsSync('src/bad.checked') ? 1 : 0);\n");
write(path.join(repo, 'tools/lanes/lanes.json'), JSON.stringify({
  base: 'main', worktrees: '../wt', identity: { name: 'Test', email: 'test@example.invalid' },
  creditsPerMillion: { input: 0, cachedInput: 0, output: 0 }, dollarsPerCredit: 0, pollSeconds: 0.2,
  autoMerge: true, review: true, shared: [], sharedEdit: ['src/**'],
  council: { tester: true, check: true, triage: { reviewer: 'triage', effort: 'low' }, reviewers: ['contract', 'data', 'failure'], effort: 'medium', quorum: 2, protected: ['src/bad*'], rounds: 2 },
  lanes: { T: { about: 'the test lane', owns: ['src/**'], queue: ['Add one file', 'Never good'] } },
}));
git(repo, 'add', '-A');
git(repo, '-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', 'commit', '-q', '-m', 'start');
git(repo, 'push', '-q', 'origin', 'HEAD:main');

const env = { ...process.env, PATH: `${bin}${path.delimiter}${process.env.PATH}` };
const log = () => read(path.join(wt, '_logs/harness.log'));
const state = () => JSON.parse(read(path.join(wt, '_state.json')));
const harness = (...a) => spawn('node', ['tools/lanes/run.mjs', ...a], { cwd: repo, env, stdio: 'ignore' });
const exit = (child) => new Promise((r) => child.on('close', r));
const until = async (ok) => { for (let i = 0; i < 300; i++) { if (ok()) return; await new Promise((r) => setTimeout(r, 100)); } throw new Error(`timed out:\n${log()}`); };

let child;
try {
  // Build, test, reject, fix, pass, then wait for review. Kill it hard so its lock is left behind.
  child = harness();
  await until(() => log().includes('ready for review'));
  child.kill('SIGKILL');
  await exit(child);
  assert.deepEqual(read(calls).trim().split('\n').sort(), [
    'builder workspace-write', 'contract read-only', 'contract read-only', 'data read-only', 'data read-only',
    'failure read-only', 'fix workspace-write', 'tester workspace-write', 'triage read-only',
  ], 'triage flags it, three seats vote, and only the two that rejected look again');
  assert.ok(fs.existsSync(path.join(wt, '_locks/shared')), 'the killed harness left its lock');

  // The restart takes over the dead lock and only waits for the open pull request.
  write(calls, '');
  write(path.join(wt, '_approved/1'), '');
  child = harness('--once');
  await exit(child);
  assert.equal(read(calls), '', log());
  assert.equal(state().slices['T:Add one file'].status, 'done', log());
  assert.match(state().slices['T:Add one file'].reviewNotes, /From the failure reviewer:\nNotes:\n- fine/);

  // A slice the reviewers never pass waits for the conductor, with the findings kept.
  fs.rmSync(path.join(tmp, 'merged'));
  child = harness('--once');
  await exit(child);
  const bad = state().slices['T:Never good'];
  assert.equal(bad.status, 'needs-you', log());
  assert.match(bad.feedback, /src\/bad:1 \(the slice\): is wrong/);
  assert.equal(read(calls).split('\n').filter((l) => l.startsWith('fix ')).length, 1);
  assert.equal(read(calls).split('\n').filter((l) => l.startsWith('check ')).length, 1, 'a failing check goes to the builder before any reviewer');
  assert.ok(read(calls).indexOf('check ') < read(calls).indexOf('contract '), read(calls));
  assert.ok(!read(calls).includes('triage '), 'a protected path goes straight to the three seats');
  assert.ok(read(calls).includes('contract read-only removed') && !read(calls).includes('tester workspace-write removed'), 'reviewers are told which tests the slice removed');
  const trace = read(path.join(wt, '_logs/trace.jsonl')).trim().split('\n').map((l) => JSON.parse(l));
  assert.ok(trace.some((r) => r.role === 'contract' && r.verdict === 'FAIL') && trace.some((r) => r.role === 'failure' && r.verdict === 'PASS'), JSON.stringify(trace));
  assert.match(git(path.join(wt, 'T'), 'log', '--format=%s', 'origin/main..HEAD'), /Review fixes: Never good\nCheck fixes: Never good\nTests: Never good\nNever good/);
  // A reply reaches the builder and both reviewers as a decision, and the tester does not run again.
  write(calls, '');
  write(path.join(wt, '_retry/T'), 'fix: keep the Z file');
  child = harness();
  await until(() => read(calls).includes('failure') && state().slices['T:Never good'].status === 'needs-you');
  child.kill('SIGKILL');
  await exit(child);
  const again = read(calls).trim().split('\n');
  assert.ok(!again.some((l) => l.startsWith('tester')), log());
  assert.ok(again.every((l) => l.endsWith(' told')), again.join());
  assert.deepEqual(state().slices['T:Never good'].notes, ['keep the Z file']);
  // A slice that builds on another one waits until that one is done.
  const config = JSON.parse(read(path.join(repo, 'tools/lanes/lanes.json')));
  config.lanes.U = { about: 'a dependent lane', owns: ['src/**'], queue: [{ slice: 'Uses it', after: 'Not built yet' }] };
  write(path.join(repo, 'tools/lanes/lanes.json'), JSON.stringify(config));
  write(calls, '');
  child = harness('--once', '--lanes', 'U');
  await exit(child);
  assert.match(log(), /\[U\] waiting for Not built yet to reach main/);
  assert.equal(read(calls), '');
  config.lanes.U.queue[0].after = 'Add one file';
  write(path.join(repo, 'tools/lanes/lanes.json'), JSON.stringify(config));
  child = harness('--lanes', 'U');
  await until(() => read(calls).startsWith('builder'));
  child.kill('SIGKILL');
  await exit(child);
  assert.match(log(), /\[U\] start: Uses it/);
  // One seat alone cannot reject a slice; its finding reaches the pull request.
  config.lanes.V = { about: 'a doubted lane', owns: ['src/**'], queue: ['Lone doubt'] };
  config.council.protected = ['src/lone*'];
  write(path.join(repo, 'tools/lanes/lanes.json'), JSON.stringify(config));
  child = harness('--once', '--lanes', 'V');
  await exit(child);
  assert.match(state().slices['V:Lone doubt'].reviewNotes, /From the data reviewer:\nBlocking:\n- src\/lone:1/);
  // A ballot that names none of the changed files is no approval.
  config.lanes.W = { about: 'an unread lane', owns: ['src/**'], queue: ['Unread change'] };
  write(path.join(repo, 'tools/lanes/lanes.json'), JSON.stringify(config));
  child = harness('--once', '--lanes', 'W');
  await exit(child);
  assert.match(log(), /\[W\] failed: the triage reviewer gave no verdict/);
  // --fix gives one lane a change to make; --reset starts its slice over and keeps the old work.
  const command = (...a) => exit(harness(...a));
  write(calls, '');
  await command('--fix', 'T', 'keep the Z file');
  child = harness('--once', '--lanes', 'T');
  await exit(child);
  assert.match(log(), /\[T\] fix: starting the lane again/);
  assert.match(read(calls), /^builder workspace-write told$/m, log());
  await command('--reset', 'T');
  write(calls, '');
  child = harness('--once', '--lanes', 'T');
  await exit(child);
  assert.match(log(), /\[T\] reset: the old work is on branch backup\/T\/never-good-/);
  assert.match(git(path.join(wt, 'T'), 'branch', '--list', 'backup/T/*'), /backup/);
  assert.ok(!fs.existsSync(path.join(wt, '_control/T')), 'the command is used up');
  // --restart reaches a running harness: the waiting lane runs again without the harness restarting.
  child = harness('--lanes', 'T');
  await until(() => state().slices['T:Never good'].status === 'needs-you');
  write(calls, '');
  await command('--restart', 'T');
  await until(() => read(calls).includes('builder') || read(calls).includes('contract'));
  assert.equal(child.exitCode, null, log());
  assert.match(log(), /\[T\] restart: starting the lane again/);
  child.kill('SIGKILL');
  await exit(child);
  // A refactor lane holds the others while it works, gets the refactor and contract seats only (no
  // tester, no triage), and may move a file with its tests. Extra Codex settings reach the builder, and
  // an MCP server that is not installed is left out.
  config.lanes = {
    X: { about: 'a refactor lane', kind: 'refactor', exclusive: true, owns: ['src/**'], queue: ['Move it'] },
    Y: { about: 'a feature lane', owns: ['src/**'], queue: ['Add one file'] },
    Z: { about: 'a careless refactor lane', kind: 'refactor', owns: ['src/**'], queue: ['Lose it'] },
  };
  config.codex = { builders: { mcp_servers: { fake: { command: 'node', args: ['x'] }, missing: { command: 'no-such-tool-xyz' } } } };
  write(path.join(repo, 'tools/lanes/lanes.json'), JSON.stringify(config));
  // Stand-in agents of the killed harness above may still be finishing; wait until they stop writing.
  for (let last = -1, i = 0; i < 100 && read(calls).length !== last; i++) { last = read(calls).length; await new Promise((r) => setTimeout(r, 500)); }
  write(calls, '');
  fs.rmSync(path.join(tmp, 'merged'), { force: true });
  fs.rmSync(path.join(wt, '_approved'), { recursive: true, force: true });
  child = harness('--lanes', 'X');
  await until(() => log().includes('[X] ready for review'));
  assert.match(log(), /\[X\] holding the other lanes until this slice lands/);
  assert.match(log(), /MCP server missing left out: no-such-tool-xyz is not installed/);
  assert.deepEqual(read(calls).trim().split('\n').sort(), ['builder workspace-write mcp', 'contract read-only', 'refactor read-only'], read(calls));
  const other = harness('--lanes', 'Y');
  await until(() => log().includes('[Y] waiting: lane X is refactoring and holds the other lanes'));
  other.kill('SIGKILL');
  await exit(other);
  child.kill('SIGKILL');
  await exit(child);
  // The hold of a harness that died is dropped, and the other lane goes on.
  assert.ok(fs.existsSync(path.join(wt, '_locks/hold')), 'the killed harness left its hold');
  child = harness('--lanes', 'Y');
  await until(() => log().includes('[Y] start: Add one file'));
  child.kill('SIGKILL');
  await exit(child);
  // A refactor that removes code and tests without putting them back is refused.
  child = harness('--once', '--lanes', 'Z');
  await exit(child);
  assert.match(log(), /\[Z\] failed: a refactor moves code, but this removes 1 lines and adds only 0/, log());
  console.log('harness test passed');
} finally {
  child?.kill('SIGKILL');
  fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); // a stopped child may still be writing
}
