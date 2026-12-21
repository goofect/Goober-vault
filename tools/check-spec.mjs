// Keeps the rulebook, the status file and the legacy ID map consistent.
//
//   node tools/check-spec.mjs [--strict-sections] [--warnings]
//       Prints each problem and exits 1 when there is an error. Section-number citations of the
//       roadmap are warnings, or errors with --strict-sections; --warnings lists every one.
//
// What it checks (see docs/implementation-roadmap.md, "How to read a requirement"):
//   - every `#### REQ-<TOPIC>-<NN>: <title>` heading is unique and has a rule that uses MUST,
//     SHOULD or MAY, a "Done when" line and a valid "Approval" line; a "Detail" link must resolve;
//   - every requirement has exactly one row in docs/status.md and every row has a requirement;
//   - topic specs cite only requirements that exist;
//   - docs/archive/legacy-id-map.md has one row for each of D1 to D157, with a target that exists;
//   - no file outside the archive cites a roadmap section number.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const ROADMAP = 'docs/implementation-roadmap.md';
export const STATUS = 'docs/status.md';
export const LEGACY_MAP = 'docs/archive/legacy-id-map.md';
export const STATES = ['verified', 'built', 'not built', 'waiting'];
export const LAST_LEGACY_ID = 157;

const REQ_ID = /^REQ-[A-Z]{3}-\d{2,}$/;
const REQ_ANY = /REQ-[A-Z]{3}-\d+/g;
const APPROVAL = /^(approved|provisional|deferred|gated by \S.*)$/;
/** Places that may cite section numbers: the archive keeps old text, and the plans are dated records. */
const EXEMPT = [/^docs\/archive\//, /^docs\/superpowers\//, /^tools\/check-spec(\.test)?\.mjs$/];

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
      if (!/^REQ-/.test(h[2])) continue;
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
  if (!/\b(MUST|SHOULD|MAY)\b/.test(req.rule.join(' '))) errors.push(`${at}: the rule has no MUST, SHOULD, or MAY`);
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

function checkStatus(status, ids, errors) {
  const seen = new Set();
  for (const { no, cells } of tableRows(status, /^REQ-/)) {
    const [id, state = '', evidence = ''] = cells;
    const at = `${STATUS}:${no}: ${id}`;
    if (!REQ_ID.test(id)) errors.push(`${at}: not a requirement ID`);
    if (seen.has(id)) errors.push(`${STATUS}:${no}: duplicate status row for ${id}`);
    seen.add(id);
    if (!STATES.includes(state)) errors.push(`${at}: state "${state}" is not one of ${STATES.join(', ')}`);
    if (!evidence) errors.push(`${at}: no evidence`);
    if (!ids.has(id)) errors.push(`${at}: no requirement with this ID in ${ROADMAP}`);
  }
  for (const id of ids) if (!seen.has(id)) errors.push(`${ROADMAP}: ${id} has no status row in ${STATUS}`);
}

function checkTopicSpecs(files, ids, errors) {
  for (const [file, text] of Object.entries(files)) {
    const topicSpec = (/^docs\/spec\/[^/]+\.md$/.test(file) && file !== 'docs/spec/README.md') || file === 'docs/encyclopedia-library.md';
    if (!topicSpec) continue;
    for (const [no, line] of proseLines(text)) {
      for (const m of line.matchAll(REQ_ANY)) if (!ids.has(m[0])) errors.push(`${file}:${no}: cites ${m[0]}, which is not in ${ROADMAP}`);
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
  checkStatus(status, ids, errors);
  checkTopicSpecs(files, ids, errors);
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
