// node tools/lanes/watch.test.mjs: what the lanes view reads from the harness's files.
import assert from 'node:assert/strict';
import { snapshot } from './watch.mjs';

const cfg = { dollarsPerCredit: 0.5, lanes: { A: { queue: ['One', 'Two || FILES x'] }, B: { queue: [{ slice: 'Three', after: 'X' }] } } };
const state = { spent: 10, slices: { 'A:One': { status: 'done', spent: 2 }, 'A:Two || FILES x': { spent: 1 }, 'B:Three': { status: 'needs-you', reason: 'reviewers reject it', spent: 4 } } };
const log = [
  '2026-12-13T10:00:00.000Z [A] turn used $1.50; this slice $1.50 in 3 min; all lanes $5.00',
  '2026-12-13T11:30:00.000Z [A] turn used $0.25; this slice $1.75 in 9 min; all lanes $5.25',
  '2026-12-13T11:40:00.000Z [A] tester: still working: 4 min, 12 steps, 2 files changed, last: ran cargo test (cost shows when the slice ends)',
  '2026-12-13T11:41:00.000Z [B] waiting on you: reviewers reject it',
].join('\n');
const s = snapshot(cfg, state, log, Date.parse('2026-12-13T12:00:00.000Z'));
assert.equal(s.total, 5);
assert.equal(s.spentToday, 1.75);
assert.equal(s.spentHour, 0.25);
const [a, b] = s.rows;
assert.deepEqual([a.done, a.total, a.slice, a.status, a.spent], [1, 2, 'Two', 'working', 1.75]);
assert.deepEqual([a.working.role, a.working.steps, a.working.files, a.working.last], ['tester', 12, 2, 'ran cargo test']);
assert.deepEqual([b.status, b.reason, b.spent], ['needs you', 'reviewers reject it', 0]);
assert.equal(s.events.length, 1);
console.log('watch test passed');
