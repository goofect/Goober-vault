// Keeps the rulebook, the status file and the legacy ID map consistent.
//
//   node tools/check-spec.mjs [--strict-sections] [--warnings]
//       Prints each problem and exits 1 when there is an error. Section-number citations of the
//       roadmap are warnings, or errors with --strict-sections; --warnings lists every one.
//
// What it checks (see docs/implementation-roadmap.md, "How to read a requirement"):
//   - every `#### REQ-<TOPIC>-<NN>: <title>` heading is unique and has a rule that uses MUST,
//     SHOULD or MAY, a "Done when" line and a valid "Approval" line; a "Detail" link must resolve;
//     a heading that only looks like one is an error, and so is a rule of a few words;
//   - tools/req-ids.json accounts for every ID ever issued, so a requirement cannot be deleted
//     without being listed as retired, or a retired ID used again;
//   - every requirement has exactly one row in docs/status.md and every row has a requirement;
//   - a `verified` row is for an approved or provisional rule; every `backticked` or "quoted" name
//     in its evidence is a test that exists (see test-index.mjs), at least one of them backticked,
//     and it names every test and release gate that the rule's "Done when" line names;
//   - no doc or source file outside the archive cites a requirement that does not exist;
//   - links in topic specs resolve;
//   - docs/archive/legacy-id-map.md has one row for each of D1 to D157, with a target that exists;
//   - no file outside the archive cites a roadmap section number.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { indexTests } from './test-index.mjs';

export const ROADMAP = 'docs/implementation-roadmap.md';
export const STATUS = 'docs/status.md';
export const LEGACY_MAP = 'docs/archive/legacy-id-map.md';
/** `{ "highest": { "<TOPIC>": <last number issued> }, "retired": ["REQ-..."] }` */
export const REGISTRY = 'tools/req-ids.json';
export const STATES = ['verified', 'built', 'not built', 'waiting'];
export const LAST_LEGACY_ID = 157;

const REQ_ID = /^REQ-[A-Z]{3}-\d{2,}$/;
const REQ_ANY = /REQ-[A-Z]{3}-\d+/g;
const APPROVAL = /^(approved|provisional|deferred|gated by \S.*)$/;
/** Places that may cite section numbers: the archive keeps old text, and the plans are dated records. */
const EXEMPT = [/^docs\/archive\//, /^docs\/superpowers\//, /^tools\/check-spec(\.test)?\.mjs$/];
/** Places whose REQ citations are not checked: old text, this check's own fixtures, and the registry. */
const UNCHECKED_CITES = [/^docs\/archive\//, /^tools\/check-spec(\.test)?\.mjs$/, /^tools\/req-ids\.json$/];
const MIN_RULE_WORDS = 6;

/** A GitHub-style anchor for a heading's text. */
export function slug(text) {
  return text
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[`*_~]/g, (c) => (c === '_' ? '_' : ''))
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, '')
    .trim()
    .replace(/\s/g, '-');
}

/** The lines of a Markdown text outside fenced code, with their 1-based numbers. */
function* proseLines(text) {
  let fence = null;
  const lines = text.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const f = /^\s*(`{3,}|~{3,})/.exec(line);
    if (f) {
      if (!fence) fence = f[1][0];
      else if (f[1][0] === fence) fence = null;
      continue;
    }
    if (!fence) yield [i + 1, line];
  }
}

function anchorsOf(text) {
  const seen = new Map();
  const out = new Set();
  for (const [, line] of proseLines(text)) {
    const h = /^#{1,6}\s+(.*?)\s*#*\s*$/.exec(line);
    if (!h) continue;
    const base = slug(h[1]);
    const n = seen.get(base) || 0;
    seen.set(base, n + 1);
    out.add(n ? `${base}-${n}` : base);
  }
  return out;
}

/** The requirements in the rulebook: { id, title, level, line, rule, fields }. */
function parseRequirements(rulebook, errors) {
  const reqs = [];
  let cur = null;
  for (const [no, line] of proseLines(rulebook)) {
    const h = /^(#{1,6})\s+(.*?)\s*$/.exec(line);
    if (h) {
      cur = null;
      if (!/^\W*req[\s_-]*[a-z]{2,4}[\s_-]*\d/i.test(h[2])) continue;
      const m = /^(REQ-[A-Z]{3}-\d{2,}): (\S.*)$/.exec(h[2]);
      if (!m) {
        errors.push(`${ROADMAP}:${no}: malformed requirement heading "${h[2]}" (use "#### REQ-ABC-01: Title")`);
        continue;
      }
      if (h[1].length !== 4) errors.push(`${ROADMAP}:${no}: ${m[1]} must be a level 4 heading ("####"), not level ${h[1].length}`);
      cur = { id: m[1], title: m[2], line: no, rule: [], fields: {} };
      reqs.push(cur);
      continue;
    }
    if (!cur) continue;
    const f = /^- \*\*(Done when|Approval|Basis|Detail):\*\*\s*(.*)$/.exec(line);
    if (f) cur.fields[f[1]] = f[2].trim();
    else cur.rule.push(line);
  }
  return reqs;
}

/** The rows of every Markdown table whose first cell satisfies `first`: arrays of trimmed cells. */
function tableRows(text, first) {
  const rows = [];
  for (const [no, line] of proseLines(text)) {
    if (!line.trimStart().startsWith('|')) continue;
    const cells = line.trim().replace(/^\|/, '').replace(/\|$/, '').split(/(?<!\\)\|/).map((c) => c.trim());
    if (first.test(cells[0])) rows.push({ no, cells });
  }
  return rows;
}

function checkRequirement(req, errors, files) {
  const at = `${ROADMAP}:${req.line}: ${req.id}`;
  const rule = req.rule.join(' ').trim();
  if (!/\b(MUST|SHOULD|MAY)\b/.test(rule)) errors.push(`${at}: the rule has no MUST, SHOULD, or MAY`);
  else if (rule.split(/\s+/).length < MIN_RULE_WORDS) errors.push(`${at}: the rule is too short to say anything (under ${MIN_RULE_WORDS} words)`);
  if (!req.fields['Done when']) errors.push(`${at}: no "Done when" line`);
  const approval = req.fields.Approval;
  if (approval === undefined) errors.push(`${at}: no "Approval" line`);
  else if (!APPROVAL.test(approval)) errors.push(`${at}: approval "${approval}" is not approved, provisional, "gated by <gate>", or deferred`);
  const detail = req.fields.Detail;
  if (detail) {
    for (const m of detail.matchAll(/\]\(([^)\s]+)\)/g)) {
      const [target, anchor] = m[1].split('#');
      if (/^[a-z]+:/i.test(target)) continue;
      const file = path.posix.normalize(path.posix.join(path.posix.dirname(ROADMAP), target));
      if (!(file in files)) errors.push(`${at}: Detail link ${m[1]} points to ${file}, which does not exist`);
      else if (anchor && !anchorsOf(files[file]).has(anchor)) errors.push(`${at}: Detail link ${m[1]} has no heading "#${anchor}" in ${file}`);
    }
  }
}

function checkStatus(status, reqs, tests, errors) {
  const seen = new Set();
  for (const { no, cells } of tableRows(status, /^REQ-/)) {
    const [id, state = '', evidence = ''] = cells;
    const at = `${STATUS}:${no}: ${id}`;
    if (!REQ_ID.test(id)) errors.push(`${at}: not a requirement ID`);
    if (seen.has(id)) errors.push(`${STATUS}:${no}: duplicate status row for ${id}`);
    seen.add(id);
    if (!STATES.includes(state)) errors.push(`${at}: state "${state}" is not one of ${STATES.join(', ')}`);
    if (!evidence) errors.push(`${at}: no evidence`);
    const req = reqs.get(id);
    if (!req) errors.push(`${at}: no requirement with this ID in ${ROADMAP}`);
    else if (state === 'verified') checkProof(at, req, evidence, tests, errors);
  }
  for (const id of reqs.keys()) if (!seen.has(id)) errors.push(`${ROADMAP}: ${id} has no status row in ${STATUS}`);
}

/** The `backticked` and "quoted" names in a line, in order. A quote inside backticks is not split. */
const namesIn = (text) => [...text.matchAll(/`([^`]+)`|"([^"]+)"/g)].map((m) => (m[1] === undefined ? { name: m[2], shown: `"${m[2]}"` } : { name: m[1], shown: `\`${m[1]}\``, ticked: true }));

const sameTest = (a, b) => a === b || a.endsWith(`/${b}`) || b.endsWith(`/${a}`);

/** What a `verified` row claims: the rule may be built, and the checks it names exist and are cited. */
function checkProof(at, req, evidence, tests, errors) {
  const approval = req.fields.Approval || '';
  if (/^(deferred|gated)/.test(approval)) errors.push(`${at}: verified, but the rule is ${approval}`);
  const doneWhen = req.fields['Done when'] || '';
  if (/a test to write|not defined yet/i.test(doneWhen)) errors.push(`${at}: verified, but its "Done when" line still asks for a check to be written`);
  const wanted = namesIn(doneWhen);
  const cited = namesIn(evidence);
  if (!cited.some((c) => c.ticked)) errors.push(`${at}: verified, but the evidence has no backticked test name`);
  const verify = (where, { name, shown }) => {
    const found = tests.find(name);
    if (found === 'ok' || (tests.directory(name) && wanted.some((w) => w.name === name))) return;
    errors.push(`${at}: ${where} ${shown} ${found === 'ignored' ? 'is an ignored test' : 'is not a test in the repository'}`);
  };
  for (const c of cited) verify('evidence', c);
  for (const w of wanted) {
    verify('"Done when" names', w);
    if (!cited.some((c) => sameTest(c.name, w.name))) errors.push(`${at}: "Done when" names ${w.shown}, which is not in the evidence`);
  }
  for (const [gate] of doneWhen.matchAll(/release gate \d+/gi)) {
    if (!evidence.toLowerCase().includes(gate.toLowerCase())) errors.push(`${at}: "Done when" names ${gate.toLowerCase()}, which is not in the evidence`);
  }
}

/** Every number up to the highest issued in a topic is a requirement or a retired ID. */
function checkRegistry(text, ids, errors) {
  let highest, retired;
  try {
    ({ highest, retired } = JSON.parse(text));
    if (!highest || !Array.isArray(retired)) throw new Error('it needs "highest" and "retired"');
  } catch (e) {
    errors.push(`${REGISTRY}: missing or unreadable (${text === undefined ? 'no such file' : e.message})`);
    return new Set();
  }
  const gone = new Set(retired);
  for (const id of ids) {
    const [, topic, n] = id.split('-');
    if (gone.has(id)) errors.push(`${REGISTRY}: ${id} is retired, so its ID cannot be used again`);
    else if (!(Number(n) <= highest[topic])) errors.push(`${REGISTRY}: ${id} is new: raise "highest" for ${topic} to it`);
  }
  for (const [topic, last] of Object.entries(highest)) {
    for (let n = 1; n <= last; n++) {
      const id = `REQ-${topic}-${String(n).padStart(2, '0')}`;
      if (!ids.has(id) && !gone.has(id)) errors.push(`${ROADMAP}: ${id} was deleted: list it in "retired" in ${REGISTRY}`);
    }
  }
  return gone;
}

/** Every REQ citation in docs and source names a requirement. ADRs may also name retired ones. */
function checkCitations(files, rulebook, ids, retired, errors) {
  for (const [file, text] of Object.entries({ ...files, [ROADMAP]: rulebook })) {
    if (UNCHECKED_CITES.some((re) => re.test(file)) || !text) continue;
    const lines = file.endsWith('.md') ? proseLines(text) : text.split('\n').map((line, i) => [i + 1, line]);
    for (const [no, line] of lines) {
      for (const [id] of line.matchAll(REQ_ANY)) {
        if (ids.has(id) || (retired.has(id) && file.startsWith('docs/adr/'))) continue;
        errors.push(`${file}:${no}: cites ${id}, which is not in ${ROADMAP}`);
      }
    }
  }
}

/** Relative links in topic specs point at a file or directory that exists, and at a real heading. */
function checkTopicLinks(files, errors) {
  for (const [file, text] of Object.entries(files)) {
    if (!/^docs\/spec\/[^/]+\.md$/.test(file) && file !== 'docs/encyclopedia-library.md') continue;
    for (const [no, line] of proseLines(text)) {
      for (const [, link] of line.replace(/`[^`]*`/g, '').matchAll(/\]\(<?([^)\s>]+)>?[^)]*\)/g)) {
        if (/^[a-z][a-z0-9+.-]*:/i.test(link)) continue;
        const [target, anchor] = link.split('#');
        const to = target ? path.posix.normalize(path.posix.join(path.posix.dirname(file), target)).replace(/\/$/, '') : file;
        if (!(to in files)) {
          if (!Object.keys(files).some((f) => f.startsWith(`${to}/`))) errors.push(`${file}:${no}: link ${link} points to ${to}, which does not exist`);
        } else if (anchor && to.endsWith('.md') && !anchorsOf(files[to]).has(anchor)) errors.push(`${file}:${no}: link ${link} has no heading "#${anchor}" in ${to}`);
      }
    }
  }
}

function checkLegacyMap(legacyMap, ids, files, errors) {
  const exists = (p) => p in files || Object.keys(files).some((f) => f.startsWith(`${p.replace(/\/$/, '')}/`));
  const rows = new Map();
  for (const { no, cells } of tableRows(legacyMap, /^D\d+$/)) {
    const n = Number(cells[0].slice(1));
    const at = `${LEGACY_MAP}:${no}: ${cells[0]}`;
    if (n < 1 || n > LAST_LEGACY_ID) errors.push(`${at}: legacy IDs run from D1 to D${LAST_LEGACY_ID}`);
    if (rows.has(n)) errors.push(`${at}: listed twice (duplicate row)`);
    rows.set(n, cells);
    const targets = (cells[1] || '').split(/[,;]/).map((t) => t.trim().replace(/^`|`$/g, '')).filter(Boolean);
    if (!targets.length) errors.push(`${at}: no new home`);
    for (const t of targets) {
      if (/^REQ-/.test(t)) {
        if (!ids.has(t)) errors.push(`${at}: ${t} is not a requirement in ${ROADMAP}`);
      } else if (/^A\d{3}$/.test(t)) {
        if (!Object.keys(files).some((f) => f.startsWith(`docs/adr/${t}-`))) errors.push(`${at}: no ADR file docs/adr/${t}-*.md`);
      } else if (!exists(t.split('#')[0])) {
        errors.push(`${at}: ${t} does not exist`);
      }
    }
  }
  const missing = [];
  for (let n = 1; n <= LAST_LEGACY_ID; n++) if (!rows.has(n)) missing.push(`D${n}`);
  if (missing.length) errors.push(`${LEGACY_MAP}: missing rows for ${missing.slice(0, 12).join(', ')}${missing.length > 12 ? `, and ${missing.length - 12} more` : ''}`);
}

const CITES = [
  /\broadmap\b[^\n]{0,80}?(?:\bsections?\b|§)\s*\d+/i,
  /(?:\bsections?\b|§)\s*\d+[^\n]{0,60}?\broadmap\b/i,
  /implementation-roadmap\.md#\d+-/,
  // The rulebook by its other names. Other bare numbers belong to other documents' sections.
  /(?:\bsections?\b|§)\s*\d+[^\n]{0,20}?\bof\s+(?:the\s+)?(?:master[- ]plan|plan|rulebook)\b/i,
  /\b(?:master[- ]plan|rulebook)\b[^\n]{0,20}?(?:\bsections?\b|§)\s*\d+/i,
];
// Inside the rulebook itself any "Section N" is a citation of its old numbering.
const OWN_CITE = /\bsections?\s+\d+/i;

function checkSections(files, rulebook, found) {
  const scan = { ...files, [ROADMAP]: rulebook };
  for (const [file, text] of Object.entries(scan)) {
    if (EXEMPT.some((re) => re.test(file)) || !text) continue;
    const own = file === ROADMAP;
    text.split('\n').forEach((line, i) => {
      if (own ? OWN_CITE.test(line) : CITES.some((re) => re.test(line))) found.push(`${file}:${i + 1}: cites a roadmap section number (cite a REQ-* or INV-* ID, or link a file)`);
    });
  }
}

/**
 * @param {{ rulebook: string, status: string, legacyMap: string, files?: Record<string, string>, strictSections?: boolean }} input
 *   `files` maps repo paths to text (an empty string for a file that is not text).
 * @returns {{ errors: string[], warnings: string[], requirements: number }}
 */
export function checkSpec({ rulebook, status, legacyMap, files = {}, strictSections = false }) {
  const errors = [];
  const reqs = parseRequirements(rulebook, errors);
  const ids = new Set();
  for (const r of reqs) {
    if (ids.has(r.id)) errors.push(`${ROADMAP}:${r.line}: duplicate requirement ${r.id}`);
    ids.add(r.id);
    checkRequirement(r, errors, files);
  }
  const retired = checkRegistry(files[REGISTRY], ids, errors);
  checkStatus(status, new Map(reqs.map((r) => [r.id, r])), indexTests(files), errors);
  checkCitations(files, rulebook, ids, retired, errors);
  checkTopicLinks(files, errors);
  checkLegacyMap(legacyMap, ids, files, errors);
  const sections = [];
  checkSections(files, rulebook, sections);
  const count = reqs.length;
  return strictSections ? { errors: [...errors, ...sections], warnings: [], requirements: count } : { errors, warnings: sections, requirements: count };
}

/* ---- command line ---- */

const TEXT = /\.(md|rs|tsx?|jsx?|mjs|json|toml|ya?ml|sql|css|html|txt|sh|py|ebnf|ndjson)$/;
const SKIP = /(^|\/)(package-lock\.json|Cargo\.lock|graphify-out\/)/;

function readRepo(root) {
  const r = spawnSync('git', ['ls-files', '-z', '--cached', '--others', '--exclude-standard'], { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28 });
  if (r.status !== 0) throw new Error(`git ls-files failed: ${r.stderr}`);
  const files = {};
  for (const f of r.stdout.split('\0').filter(Boolean)) {
    const abs = path.join(root, f);
    if (!fs.existsSync(abs)) continue;
    let text = '';
    if (TEXT.test(f) && !SKIP.test(f) && fs.statSync(abs).size < (1 << 21)) {
      text = fs.readFileSync(abs, 'utf8');
      if (text.includes('\0')) text = '';
    }
    files[f] = text;
  }
  return files;
}

function main(args) {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const files = readRepo(root);
  const need = [ROADMAP, STATUS, LEGACY_MAP].filter((f) => !files[f]);
  if (need.length) {
    console.log(`error: missing ${need.join(', ')}`);
    return 1;
  }
  const { errors, warnings, requirements } = checkSpec({ rulebook: files[ROADMAP], status: files[STATUS], legacyMap: files[LEGACY_MAP], files, strictSections: args.includes('--strict-sections') });
  for (const e of errors) console.log(`error: ${e}`);
  if (warnings.length) {
    const byFile = new Set(warnings.map((w) => w.split(':')[0]));
    console.log(`warning: ${warnings.length} section-number citations in ${byFile.size} files${args.includes('--warnings') ? ':' : ' (list them with --warnings)'}`);
    if (args.includes('--warnings')) for (const w of warnings) console.log(`  ${w}`);
  }
  console.log(errors.length ? `failed: ${errors.length} errors` : `spec ok: ${requirements} requirements`);
  return errors.length ? 1 : 0;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) process.exitCode = main(process.argv.slice(2));
