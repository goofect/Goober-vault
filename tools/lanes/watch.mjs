#!/usr/bin/env node
// A live view of the lanes: what each agent is doing, its queue, and what has been spent.
// Usage: node tools/lanes/watch.mjs   (q or Ctrl+C to quit). Reads the harness's files; changes nothing.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '../..');
const read = (file) => { try { return fs.readFileSync(file, 'utf8'); } catch { return ''; } };
const json = (file, fallback) => { try { return JSON.parse(read(file)); } catch { return fallback; } };

const color = process.stdout.isTTY && !process.env.NO_COLOR;
const paint = (code) => (s) => (color ? `\x1b[${code}m${s}\x1b[0m` : s);
const dim = paint('2'), bold = paint('1'), green = paint('32'), yellow = paint('33'), red = paint('31'), cyan = paint('36');
const money = (n) => `$${n.toFixed(2)}`;
// Width without color codes, so columns line up.
const visible = (s) => s.replace(/\x1b\[[0-9;]*m/g, '');
const fit = (s, n) => { const v = visible(s); return v.length > n ? `${v.slice(0, Math.max(0, n - 1))}…` : s + ' '.repeat(n - v.length); };

/** Everything the screen shows, from the harness's config, state and log. */
export function snapshot(cfg, state, logText, now = Date.now()) {
  const rate = cfg.dollarsPerCredit ?? 0;
  const lines = logText.split('\n').filter(Boolean);
  const today = new Date(now).toISOString().slice(0, 10);
  const hourAgo = new Date(now - 3600e3).toISOString();
  let spentToday = 0, spentHour = 0;
  const lanes = {};
  // Per lane from the log: the state file keeps only builder runs per slice, and drops removed slices.
  const laneSpent = {};
  for (const line of lines) {
    const m = /^(\S+) \[([^\]]+)\] (.*)$/.exec(line);
    if (!m) continue;
    const [, at, id, msg] = m;
    const turn = /turn used \$([\d.]+)/.exec(msg);
    if (turn) {
      const d = Number(turn[1]);
      laneSpent[id] = (laneSpent[id] || 0) + d;
      if (at.startsWith(today)) spentToday += d;
      if (at >= hourAgo) spentHour += d;
    }
    const lane = (lanes[id] ||= { at, msg, working: null });
    lane.at = at; lane.msg = msg;
    const work = /^(?:(\w+): )?still working: (\d+) min, (\d+) steps, (\d+) files changed, last: (.*?)(?: \(cost shows when the slice ends\))?$/.exec(msg);
    if (work) lane.working = { role: work[1] || 'builder', minutes: Number(work[2]), steps: Number(work[3]), files: Number(work[4]), last: work[5], at };
    else if (/codex finished|queue finished|waiting on you|pull request:|start: /.test(msg)) lane.working = null;
    const started = /^(?:(\w+): )?agent is running/.exec(msg);
    if (started) lane.working = { role: started[1] || 'builder', minutes: 0, steps: 1, files: 0, last: 'starting', at };
  }
  const rows = Object.entries(cfg.lanes || {}).map(([id, l]) => {
    const names = l.queue.map((q) => (typeof q === 'string' ? q : q.slice));
    const slices = names.map((n) => state.slices?.[`${id}:${n}`] || {});
    const done = slices.filter((s) => s.status === 'done' || s.status === 'pushed').length;
    const i = slices.findIndex((s) => s.status !== 'done' && s.status !== 'pushed');
    const cur = i < 0 ? null : slices[i];
    const spent = laneSpent[id] || 0;
    const log = lanes[id] || {};
    const status = i < 0 ? 'finished'
      : cur.status === 'needs-you' ? 'needs you'
      : /waiting for .* to reach main|waiting on your decision/.test(log.msg || '') ? 'blocked'
      : /^pull request:|ready for review|waiting again for/.test(log.msg || '') ? 'in review'
      : log.working ? 'working' : 'idle';
    return { id, done, total: names.length, slice: i < 0 ? '' : names[i].split(' || ')[0], status, reason: cur?.reason || '', working: log.working, last: log.msg || '', at: log.at, spent, pr: cur?.pr || '' };
  });
  return { rows, total: (state.spent || 0) * rate, spentToday, spentHour, budget: cfg.budgetDollars, events: lines.filter((l) => /waiting on you|pull request:|council (passed|rejected)|full check|queue finished|no output for|timed out|credits/.test(l)).slice(-6) };
}

function render(s, width, now = Date.now()) {
  const ago = (at) => { const m = Math.round((now - Date.parse(at)) / 60e3); return Number.isFinite(m) ? (m < 1 ? 'now' : `${m}m ago`) : ''; };
  const out = [];
  const budget = s.budget ? ` of ${money(s.budget)}` : '';
  out.push(`${bold('Lanes')}  spent ${bold(money(s.total))}${budget}   today ${money(s.spentToday)}   last hour ${money(s.spentHour)}   ${dim(new Date(now).toLocaleTimeString())}`);
  out.push(dim('cost is counted when each agent run ends'));
  out.push('');
  out.push(dim(`${fit('LANE', 5)} ${fit('QUEUE', 11)} ${fit('STATUS', 10)} ${fit('SPENT', 8)} ${fit('NOW', 40)} DETAIL`));
  const paintStatus = { working: yellow, 'needs you': red, finished: green, 'in review': cyan, blocked: dim, idle: dim };
  for (const r of s.rows) {
    const bar = `${'█'.repeat(Math.round((r.done / Math.max(1, r.total)) * 5))}${'░'.repeat(5 - Math.round((r.done / Math.max(1, r.total)) * 5))}`;
    const queue = `${bar} ${r.done}/${r.total}`;
    const w = r.working;
    const detail = r.status === 'needs you' ? r.reason
      : w ? `${w.role} ${w.minutes}m, ${w.steps} steps, ${w.files} files · ${w.last}`
      : `${r.last} ${dim(ago(r.at))}`;
    out.push(`${fit(bold(r.id), 5)} ${fit(queue, 11)} ${fit(paintStatus[r.status](r.status), 10)} ${fit(money(r.spent), 8)} ${fit(r.slice || dim('—'), 40)} ${fit(detail, Math.max(10, width - 79))}`);
  }
  out.push('');
  out.push(bold('Recent'));
  for (const e of s.events) {
    const m = /^(\S+) \[([^\]]+)\] (.*)$/.exec(e);
    out.push(fit(m ? `${dim(ago(m[1]).padStart(8))} ${bold(m[2].padEnd(3))} ${m[3]}` : e, width));
  }
  out.push('');
  out.push(dim('q to quit'));
  return out.map((l) => fit(l, width)).join('\n');
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const frame = () => {
    const cfg = json(path.join(here, 'lanes.json'), { lanes: {} });
    const root = path.resolve(repo, cfg.worktrees || '../gv-lanes');
    return snapshot(cfg, json(path.join(root, '_state.json'), { spent: 0, slices: {} }), read(path.join(root, '_logs', 'harness.log')));
  };
  const draw = () => process.stdout.write(`\x1b[H${render(frame(), process.stdout.columns || 120)}\x1b[J`);
  // Piped: print one plain frame and stop.
  if (!process.stdout.isTTY) { process.stdout.write(`${render(frame(), Number(process.env.COLUMNS) || 120)}\n`); process.exit(0); }
  const quit = () => { process.stdout.write('\x1b[?25h\x1b[?1049l'); process.exit(0); };
  process.stdout.write('\x1b[?1049h\x1b[?25l');
  process.on('SIGINT', quit);
  process.stdout.on('resize', draw);
  if (process.stdin.isTTY) {
    process.stdin.setRawMode(true);
    process.stdin.on('data', (k) => { if (k[0] === 3 || String(k).toLowerCase() === 'q') quit(); });
  }
  draw();
  setInterval(draw, 2000);
}
