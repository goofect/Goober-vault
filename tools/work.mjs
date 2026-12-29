// The routines of a change, each one call that prints a line or a few.
//
//   node tools/work.mjs check [--budget] [--quick] [--only <step>] [--changed <ref>]
//       the spec check (tools/check-spec.mjs), the file size and file name checks, the Rust tests (host-bindings check included), clippy with warnings denied, the UI
//       type-check and the UI tests; --budget adds the bundle budget, --quick leaves out the
//       UI tests (they build the comrak wasm first). Prints `pass: …` or
//       `failed: <step>: <test> — <its first error line>`; the whole output in target/check.txt.
//       --changed <ref>: only the halves the change since <ref> can affect (see affected()).
//       CI on main always runs everything. In CI a failed step's whole output is printed too.
//   node tools/work.mjs digest [--staged | <commit>]
//       what changed, without the diff: each file's lines added and removed, and the functions,
//       types and constants the change touched (tools/symbols.py). With no argument, the
//       working tree against HEAD.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
// rustup's cargo lives in ~/.cargo/bin, which a shell that is not a login shell may not have on its PATH.
process.env.PATH = `${path.join(os.homedir(), '.cargo', 'bin')}${path.delimiter}${process.env.PATH}`;
const cut = (s, n = 200) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);
const sh = (cmd, args, opts = {}) => {
  const r = spawnSync(cmd, args, { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28, ...opts });
  // Colored output (CI turns it on) would hide the FAIL and error lines from PARSE.
  const out = `${r.stdout || ''}${r.stderr || ''}${r.error ? r.error.message : ''}`.replace(/\x1b\[[0-9;]*m/g, '');
  return { ok: r.status === 0, out };
};
const git = (...args) => sh('git', args);

/** The interpreter tools/symbols.py needs (tree-sitter): the one graphify is installed with. */
function python() {
  if (process.env.GRAPHIFY_PYTHON) return process.env.GRAPHIFY_PYTHON;
  const file = path.join(root, 'graphify-out', '.graphify_python');
  return fs.existsSync(file) ? fs.readFileSync(file, 'utf8').trim() : 'python3';
}

/* ---- check ---- */

const first = (lines, from, skip = /^\s*(at |$)/) => (lines.slice(from, from + 6).map((x) => x.trim()).find((x) => x && !skip.test(x)) || '');

/** The failures in each step's output, one line each: what failed, then its first error line. */
const PARSE = {
  // `error: file:line: message`, one per problem.
  spec: (lines) => lines.flatMap((l) => (l.startsWith('error: ') ? [l.slice(7)] : [])),
  // `---- name stdout ----` then `thread 'name' panicked at file:line:col:` and the message.
  'rust tests': (lines) => lines.flatMap((l, i) => {
    const m = /^---- (\S+) stdout ----$/.exec(l);
    if (!m) return [];
    const at = lines.slice(i + 1, i + 12).findIndex((x) => /panicked at/.test(x));
    const where = at >= 0 ? /panicked at (\S+?):?$/.exec(lines[i + 1 + at].trim()) : null;
    return [`${m[1]}${where ? ` (${where[1]})` : ''} — ${at >= 0 ? first(lines, i + 2 + at) : first(lines, i + 1)}`];
  }),
  // `error[E0382]: message` or `error: message`, then ` --> file:line:col`.
  clippy: (lines) => lines.flatMap((l, i) => {
    const m = /^error(?:\[\w+\])?: (.+)$/.exec(l);
    if (!m || /^(could not compile|aborting|build failed)/.test(m[1]) || /generated \d+ warning/.test(m[1])) return [];
    const where = lines.slice(i + 1, i + 4).map((x) => /^\s*--> (.+)$/.exec(x)).find(Boolean);
    return [`${where ? `${where[1]}: ` : ''}${m[1]}`];
  }),
  // `src/file.ts(12,5): error TS2322: message`, or the pretty form `src/file.ts:12:5 - error TS2322: message`.
  typecheck: (lines) => lines.flatMap((l) => {
    const m = /^(\S+?)(?:\((\d+),\d+\)|:(\d+):\d+)(?::| -) error (TS\d+): (.+)$/.exec(l);
    return m ? [`${m[1]}:${m[2] || m[3]}: ${m[4]} ${m[5]}`] : [];
  }),
  // ` FAIL  src/x.test.ts > suite > test`, then its error.
  'ui tests': (lines) => lines.flatMap((l, i) => {
    const m = /^\s*(?:FAIL|×)\s+(.+)$/.exec(l);
    if (!m || /^\d+ failed/.test(m[1])) return [];
    return [`${m[1]} — ${first(lines, i + 1, /^\s*(at |$|[-=]+$|❯)/)}`];
  }),
};

/** The one-line count a passing step leaves in the summary. */
const COUNT = {
  'rust tests': (out) => `${Array.from(out.matchAll(/test result: \w+\. (\d+) passed/g)).reduce((n, m) => n + Number(m[1]), 0)} rust tests`,
  'ui tests': (out) => (/^\s*Tests\s+(\d+) passed/m.exec(out) || [])[0]?.replace(/\s+/g, ' ').toLowerCase().replace('tests ', 'ui tests ').replace(' passed', ' passed') || 'ui tests',
};

/** What a passing step says in the summary line. */
export function summary(name, out) {
  if (COUNT[name]) return COUNT[name](out);
  // By pattern (app/scripts/budget.mjs prints it): bundler warnings follow it in the output.
  if (name === 'budget') return cut((/^entry JS .+ gzipped.*$/m.exec(out) || [])[0] || 'budget ok', 80);
  return { spec: 'spec ok', clippy: 'clippy clean', typecheck: 'types ok' }[name] || `${name} ok`;
}

export function failures(step, out) {
  const lines = out.split('\n');
  const found = (PARSE[step] ? PARSE[step](lines) : []).map((f) => cut(f));
  if (found.length) return [...new Set(found)];
  // Nothing recognised: a step stops where it fails, so its last lines say why. Searching for the first
  // "fail" would find an earlier part's "0 failed".
  const last = lines.filter((l) => l.trim());
  return last.length ? [`no failure recognised; the last lines were:\n  ${last.slice(-15).map((l) => cut(l)).join('\n  ')}`] : ['no output'];
}

/**
 * Which halves of the check a change can affect, from the files changed since `ref` (committed,
 * staged, unstaged and untracked). Generated Host bindings belong to both halves: the Rust tests
 * compare them with the Rust types. A file in no known place, or no change at all, runs everything.
 */
export function halves(files) {
  const rust = /^(crates\/|app\/src-tauri\/|spec\/|Cargo\.(toml|lock)$|app\/src\/host\/(bindings\/|types\.ts$))/;
  const ui = /^app\/(?!src-tauri\/)/;
  const neither = /^(docs\/|graphify-out\/)|^[^/]+\.md$|^LICENSE$/;
  if (!files.length) return { rust: true, ui: true };
  const known = files.every((f) => rust.test(f) || ui.test(f) || neither.test(f));
  return known ? { rust: files.some((f) => rust.test(f)), ui: files.some((f) => ui.test(f)) } : { rust: true, ui: true };
}
function affected(ref) {
  const list = (...a) => git(...a).out.split('\n').map((s) => s.trim()).filter(Boolean);
  return halves([...new Set([...list('diff', '--name-only', `${ref}...HEAD`), ...list('diff', '--name-only', 'HEAD'), ...list('ls-files', '--others', '--exclude-standard')])]);
}

function check(flags) {
  const app = path.join(root, 'app');
  const steps = [
    ['spec', 'node', ['tools/check-spec.mjs'], root],
    ['size', 'node', ['tools/check-size.mjs'], root],
    ['names', 'node', ['tools/check-case.mjs'], root],
    ['format', 'cargo', ['fmt', '--all', '--', '--check'], root],
    ['rust tests', 'cargo', ['test', '--workspace'], root],
    ['clippy', 'cargo', ['clippy', '--workspace', '--all-targets', '--', '-D', 'warnings'], root],
    ['typecheck', 'npm', ['run', '--silent', 'typecheck'], app],
  ];
  if (!flags.includes('--quick')) steps.push(['ui tests', 'npm', ['test'], app]);
  if (flags.includes('--budget')) steps.push(['budget', 'npm', ['run', '--silent', 'budget'], app]);
  // --only <step>: just that one (spec, size, names, format, rust tests, clippy, typecheck, ui tests, budget).
  const only = flags.includes('--only') ? flags[flags.indexOf('--only') + 1] : null;
  if (only) {
    if (!steps.some((s) => s[0] === only) && only === 'ui tests') steps.push(['ui tests', 'npm', ['test'], app]);
    steps.splice(0, steps.length, ...steps.filter((s) => s[0] === only));
    if (!steps.length) return console.log(`no step ${only}`), false;
  }
  const ref = flags.includes('--changed') ? flags[flags.indexOf('--changed') + 1] : null;
  const skipped = [];
  if (ref) {
    const scope = affected(ref);
    const rustSteps = ['format', 'rust tests', 'clippy'];
    for (const [half, names] of [['rust', rustSteps], ['ui', ['typecheck', 'ui tests', 'budget']]]) {
      if (scope[half] || !steps.some((s) => names.includes(s[0]))) continue;
      skipped.push(`${half} (nothing it covers changed)`);
      steps.splice(0, steps.length, ...steps.filter((s) => !names.includes(s[0])));
    }
  }
  const started = Date.now();
  const log = [];
  const said = [];
  const save = () => {
    fs.mkdirSync(path.join(root, 'target'), { recursive: true });
    fs.writeFileSync(path.join(root, 'target', 'check.txt'), log.join('\n'));
  };
  for (const [name, cmd, args, cwd] of steps) {
    const r = sh(cmd, args, { cwd });
    log.push(`== ${name}\n${r.out}`);
    if (!r.ok) {
      save();
      const f = failures(name, r.out);
      // target/check.txt is lost with a CI runner: the job log is all that is left to read.
      if (process.env.CI) console.log(`::group::full output of ${name}\n${r.out}\n::endgroup::`);
      console.log(`failed: ${name}: ${f.slice(0, 5).join('\n  ')}${f.length > 5 ? `\n  and ${f.length - 5} more` : ''}\nmore: target/check.txt`);
      return false;
    }
    said.push(summary(name, r.out));
  }
  save();
  console.log(`pass: ${said.join(', ') || 'nothing to check'}${skipped.length ? `; skipped ${skipped.join(', ')}` : ''} (${Math.round((Date.now() - started) / 1000)}s)`);
  return true;
}

/* ---- digest ---- */

/** Changed line ranges per file from a zero-context diff: { file: { from, to, old: [[a, b]], new: [[c, d]] } }. */
function hunks(diff) {
  const files = {};
  let cur = null;
  for (const l of diff.split('\n')) {
    const f = /^\+\+\+ (?:b\/(.+)|\/dev\/null)$/.exec(l);
    const o = /^--- (?:a\/(.+)|\/dev\/null)$/.exec(l);
    if (o) cur = { from: o[1] || null, old: [], new: [] };
    else if (f && cur) files[f[1] || cur.from] = Object.assign(cur, { to: f[1] || null });
    const h = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(l);
    if (h && cur) {
      const [a, b, c, d] = [h[1], h[2] ?? 1, h[3], h[4] ?? 1].map(Number);
      if (b) cur.old.push([a, a + b - 1]);
      cur.new.push(d ? [c, c + d - 1] : [c, c]); // a deletion: the symbol it sat in
    }
  }
  return files;
}

const SOURCE = /\.(rs|tsx?)$/;
const symbolCache = new Map();
/** A module's symbols as [{ name, start, end }]: tools/symbols.py reads the text; [] when it can't. */
function symbolsIn(text, file) {
  if (!text) return [];
  const key = `${file}\0${text.length}\0${text.slice(0, 64)}\0${text.slice(-64)}`;
  if (!symbolCache.has(key)) {
    const r = spawnSync(python(), [path.join(root, 'tools', 'symbols.py'), 'ranges', path.extname(file)], { input: text, encoding: 'utf8', maxBuffer: 1 << 26 });
    let list = [];
    try { list = r.status === 0 ? JSON.parse(r.stdout) : []; } catch { /* left empty */ }
    symbolCache.set(key, list);
  }
  return symbolCache.get(key);
}

/** The innermost symbol holding each changed range: a member before its type. */
function touched(text, file, ranges) {
  if (!text || !ranges.length) return [];
  const syms = symbolsIn(text, file);
  return [...new Set(ranges.flatMap(([a, b]) => {
    const hit = syms.filter((s) => s.start <= b && s.end >= a);
    return hit.filter((s) => !hit.some((t) => t !== s && t.name.startsWith(`${s.name}.`))).map((s) => s.name);
  }))];
}

function digest(args) {
  let oldRef = 'HEAD';
  let newRef = null; // the working tree
  let range = ['HEAD'];
  if (args[0] === '--staged') {
    newRef = '';
    range = ['--cached', 'HEAD'];
  } else if (args[0]) {
    oldRef = `${args[0]}^`;
    newRef = args[0];
    range = [oldRef, newRef];
  }
  const show = (ref, file) => {
    if (!file) return '';
    if (ref === null) return fs.existsSync(path.join(root, file)) ? fs.readFileSync(path.join(root, file), 'utf8') : '';
    const r = git('show', `${ref}:${file}`);
    return r.ok ? r.out : '';
  };
  const stat = git('diff', '--numstat', '-M', ...range);
  if (!stat.ok) return console.log(cut(stat.out.trim()));
  const byFile = hunks(git('diff', '-U0', '-M', '--no-color', ...range).out);
  const rows = stat.out.trim().split('\n').filter(Boolean).map((l) => {
    const [add, del, ...rest] = l.split('\t');
    const name = rest.join('\t');
    const h = Object.values(byFile).find((x) => x.to === name.replace(/.*=> /, '').replace(/[{}]/g, '') || x.from === name) || null;
    const file = h ? h.to || h.from : name;
    let names = [];
    if (h && SOURCE.test(file)) {
      const newText = show(newRef, h.to);
      const now = touched(newText, file, h.new);
      const alive = new Set(symbolsIn(newText, file).map((s) => s.name));
      const was = touched(show(oldRef, h.from), file, h.old).filter((n) => !now.includes(n) && !alive.has(n));
      names = now.concat(was.map((n) => `${n} (removed)`));
      if (names.length > 8) names = [...names.slice(0, 8), `${names.length - 8} more`];
    }
    const what = !h ? '' : !h.from ? ' (new)' : !h.to ? ' (deleted)' : '';
    return `${name}${what} +${add} -${del}${names.length ? `: ${names.join(', ')}` : ''}`;
  });
  const untracked = args.length ? [] : git('ls-files', '--others', '--exclude-standard').out.trim().split('\n').filter(Boolean);
  untracked.forEach((f) => rows.push(`${f} (untracked)`));
  console.log(rows.length ? rows.join('\n') : 'no changes');
}

const [cmd, ...rest] = process.argv.slice(2);
// Imported (by its test) rather than run: do nothing.
if (process.argv[1] && path.resolve(process.argv[1]) !== fileURLToPath(import.meta.url)) { /* imported */ }
else if (cmd === 'check') process.exitCode = check(rest) ? 0 : 1;
else if (cmd === 'digest') digest(rest);
else console.log('node tools/work.mjs check [--budget] [--quick] [--only <step>] [--changed <ref>] | digest [--staged | <commit>]');
