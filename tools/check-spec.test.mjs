// Tests for tools/check-spec.mjs. Run: node tools/check-spec.test.mjs
import assert from 'node:assert/strict';
import test from 'node:test';
import { checkSpec } from './check-spec.mjs';

const ALL_D = Array.from({ length: 157 }, (_, i) => i + 1);

const REQ_A = `#### REQ-STO-01: Files stay readable

A note MUST stay readable in any Markdown editor.

- **Done when:** \`a_test_name\` passes.
- **Approval:** approved
`;
const REQ_B = `#### REQ-ONT-01: Typed links work without setup

A property whose value is a \`[[link]]\` MUST be stored as a relation under its own name.

- **Done when:** \`undeclared_typed_links_are_relations_in_a_plain_vault\` passes.
- **Approval:** provisional
- **Detail:** [Undeclared relations](spec/ontology-and-relations.md#undeclared-relations)
`;

const rulebookOf = (...blocks) => `# Rulebook\n\n## Topics\n\n### STO\n\n${blocks.join('\n')}`;
const statusOf = (...rows) => `# Status\n\n| ID | State | Evidence |\n| --- | --- | --- |\n${rows.join('\n')}\n`;
const mapOf = (rows) => `# Map\n\n| Legacy | New home |\n| --- | --- |\n${rows.join('\n')}\n`;
const fullMap = (target = 'REQ-STO-01', skip = []) => mapOf(ALL_D.filter((n) => !skip.includes(n)).map((n) => `| D${n} | ${target} |`));

/** A valid repository: two requirements, their status rows, a complete map, and one topic spec. */
function valid(over = {}) {
  return {
    rulebook: rulebookOf(REQ_A, REQ_B),
    status: statusOf('| REQ-STO-01 | verified | `a_test_name` |', '| REQ-ONT-01 | not built | test still to write |'),
    legacyMap: fullMap(),
    files: {
      'docs/spec/ontology-and-relations.md': '# Ontology\n\n## Undeclared relations\n\nSee REQ-ONT-01 and REQ-STO-01.\n',
      'docs/adr/A001-example.md': '# A001\n',
    },
    strictSections: false,
    ...over,
  };
}
const run = (over) => checkSpec(valid(over));
const has = (list, re) => assert.ok(list.some((m) => re.test(m)), `expected a message matching ${re}, got:\n${list.join('\n')}`);

test('a valid rulebook has no errors and no warnings', () => {
  const r = run();
  assert.deepEqual(r.errors, []);
  assert.deepEqual(r.warnings, []);
});

test('an example requirement inside a code fence is not a requirement', () => {
  const fenced = '```markdown\n#### REQ-XXX-99: Example\n\n- **Approval:** approved\n```\n';
  const r = run({ rulebook: rulebookOf(REQ_A, REQ_B, fenced) });
  assert.deepEqual(r.errors, []);
});

test('a duplicate ID is an error', () => {
  const r = run({ rulebook: rulebookOf(REQ_A, REQ_A, REQ_B) });
  has(r.errors, /duplicate.*REQ-STO-01/i);
});

test('a requirement without "Done when" is an error', () => {
  const r = run({ rulebook: rulebookOf(REQ_A.replace(/- \*\*Done when:\*\*.*\n/, ''), REQ_B) });
  has(r.errors, /REQ-STO-01.*Done when/);
});

test('a requirement without "Approval" is an error', () => {
  const r = run({ rulebook: rulebookOf(REQ_A.replace(/- \*\*Approval:\*\*.*\n/, ''), REQ_B) });
  has(r.errors, /REQ-STO-01.*Approval/);
});

test('approval values: approved, provisional, "gated by <gate>", and deferred pass; others fail', () => {
  const withApproval = (v) => REQ_A.replace('approved', v);
  for (const ok of ['approved', 'provisional', 'deferred', 'gated by Dual-Authority Gate']) {
    assert.deepEqual(run({ rulebook: rulebookOf(withApproval(ok), REQ_B) }).errors, [], ok);
  }
  for (const bad of ['maybe', 'gated by', 'Approved', 'pending']) {
    has(run({ rulebook: rulebookOf(withApproval(bad), REQ_B) }).errors, /REQ-STO-01.*approval/i);
  }
});

test('a requirement with no MUST, SHOULD, or MAY is an error', () => {
  const r = run({ rulebook: rulebookOf(REQ_A.replace('MUST stay', 'stays'), REQ_B) });
  has(r.errors, /REQ-STO-01.*(MUST|SHOULD|MAY)/);
});

test('a requirement heading must be level 4 and well formed', () => {
  has(run({ rulebook: rulebookOf(REQ_A.replace('#### ', '### '), REQ_B) }).errors, /REQ-STO-01.*level 4|heading/i);
  has(run({ rulebook: rulebookOf(REQ_A.replace('REQ-STO-01', 'REQ-STO-1'), REQ_B) }).errors, /REQ-STO-1.*heading|malformed/i);
});

test('a requirement with no status row is an error', () => {
  const r = run({ status: statusOf('| REQ-STO-01 | verified | `a_test_name` |') });
  has(r.errors, /REQ-ONT-01.*no status row/);
});

test('a status row with no requirement is an error', () => {
  const r = run({ status: statusOf('| REQ-STO-01 | verified | x |', '| REQ-ONT-01 | built | x |', '| REQ-VUE-09 | built | x |') });
  has(r.errors, /REQ-VUE-09.*no requirement/);
});

test('a duplicate status row is an error', () => {
  const r = run({ status: statusOf('| REQ-STO-01 | verified | x |', '| REQ-STO-01 | built | x |', '| REQ-ONT-01 | built | x |') });
  has(r.errors, /duplicate.*REQ-STO-01/i);
});

test('a state other than verified, built, not built, or waiting is an error', () => {
  for (const state of ['done', 'Verified', 'not-built', '']) {
    const r = run({ status: statusOf(`| REQ-STO-01 | ${state} | x |`, '| REQ-ONT-01 | built | x |') });
    has(r.errors, /REQ-STO-01.*state/i);
  }
  for (const state of ['verified', 'built', 'not built', 'waiting']) {
    const r = run({ status: statusOf(`| REQ-STO-01 | ${state} | x |`, '| REQ-ONT-01 | built | x |') });
    assert.deepEqual(r.errors, [], state);
  }
});

test('a status row without evidence is an error', () => {
  const r = run({ status: statusOf('| REQ-STO-01 | verified |  |', '| REQ-ONT-01 | built | x |') });
  has(r.errors, /REQ-STO-01.*evidence/i);
});

test('a "Detail" link to a missing file or a missing heading is an error', () => {
  const noFile = run({ files: { 'docs/adr/A001-example.md': '# A001\n' } });
  has(noFile.errors, /REQ-ONT-01.*Detail.*spec\/ontology-and-relations\.md/);
  const noAnchor = run({ files: { 'docs/spec/ontology-and-relations.md': '# Ontology\n\n## Something else\n', 'docs/adr/A001-example.md': '' } });
  has(noAnchor.errors, /REQ-ONT-01.*Detail.*undeclared-relations/);
});

test('a topic spec that cites an unknown REQ ID is an error', () => {
  const r = run({ files: { 'docs/spec/ontology-and-relations.md': '## Undeclared relations\n\nSee REQ-ONT-77.\n', 'docs/adr/A001-example.md': '' } });
  has(r.errors, /ontology-and-relations\.md.*REQ-ONT-77/);
});

test('a missing legacy ID is an error', () => {
  const r = run({ legacyMap: fullMap('REQ-STO-01', [5, 6, 157]) });
  has(r.errors, /legacy.*D5, D6, D157|legacy.*missing.*D5/i);
});

test('a legacy ID outside D1-D157, or listed twice, is an error', () => {
  const extra = fullMap().replace(/\n$/, '\n| D158 | REQ-STO-01 |\n| D3 | REQ-STO-01 |\n');
  const r = run({ legacyMap: extra });
  has(r.errors, /D158/);
  has(r.errors, /D3.*twice|duplicate.*D3/i);
});

test('a legacy target must exist: a REQ, an ADR, or a file', () => {
  has(run({ legacyMap: fullMap().replace('| D10 | REQ-STO-01 |', '| D10 | REQ-STO-99 |') }).errors, /D10.*REQ-STO-99/);
  has(run({ legacyMap: fullMap().replace('| D10 | REQ-STO-01 |', '| D10 | A099 |') }).errors, /D10.*A099/);
  has(run({ legacyMap: fullMap().replace('| D10 | REQ-STO-01 |', '| D10 | `docs/spec/nope.md` |') }).errors, /D10.*docs\/spec\/nope\.md/);
  const ok = fullMap().replace('| D10 | REQ-STO-01 |', '| D10 | A001 |').replace('| D11 | REQ-STO-01 |', '| D11 | `docs/spec/ontology-and-relations.md` |');
  assert.deepEqual(run({ legacyMap: ok }).errors, []);
});

test('a roadmap section number is a warning, or an error when strict', () => {
  const files = { ...valid().files, 'crates/core/src/x.rs': '//! See the roadmap section 9 for the schema.\n', 'docs/archive/old.md': 'roadmap section 9\n' };
  const loose = run({ files });
  assert.deepEqual(loose.errors, []);
  has(loose.warnings, /crates\/core\/src\/x\.rs:1/);
  assert.ok(!loose.warnings.some((m) => /docs\/archive/.test(m)), 'the archive may cite sections');
  const strict = run({ files, strictSections: true });
  has(strict.errors, /crates\/core\/src\/x\.rs:1/);
  assert.deepEqual(strict.warnings, []);
});

test('section citations are found in several spellings, and ID citations are not', () => {
  const lines = [
    '/// Roadmap section 9 defines it.',
    '// (roadmap §8 W4)',
    'See section 12 of `docs/implementation-roadmap.md`.',
    '[the schema](implementation-roadmap.md#9-sqlite-reference-schema)',
  ];
  const clean = ['// INV-CONFLICT-01 and REQ-STO-01 apply.', '// docs/free-form-css.md §9 and §23 hold the style rules.', '// Stage 3 section of the plan.'];
  const r = run({ files: { ...valid().files, 'a.rs': lines.join('\n'), 'b.rs': clean.join('\n') } });
  assert.equal(r.warnings.filter((m) => m.startsWith('a.rs:')).length, 4, r.warnings.join('\n'));
  assert.equal(r.warnings.filter((m) => m.startsWith('b.rs:')).length, 0, r.warnings.join('\n'));
});

test('a section number written inside the rulebook is also found', () => {
  const r = run({ rulebook: `${rulebookOf(REQ_A, REQ_B)}\nSee Section 9 for the tables.\n` });
  has(r.warnings, /docs\/implementation-roadmap\.md:\d+/);
});
