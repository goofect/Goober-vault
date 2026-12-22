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
const RUST_TESTS = 'crates/core/tests/sample.rs';
const rustTest = (name) => `#[test]\nfn ${name}() {}\n`;
const registry = (highest = { STO: 1, ONT: 1 }, retired = []) => JSON.stringify({ highest, retired });

/** A valid repository: two requirements, their status rows, a complete map, and one topic spec. */
function valid(over = {}) {
  return {
    rulebook: rulebookOf(REQ_A, REQ_B),
    status: statusOf('| REQ-STO-01 | verified | `a_test_name` |', '| REQ-ONT-01 | not built | test still to write |'),
    legacyMap: fullMap(),
    files: {
      'docs/spec/ontology-and-relations.md': '# Ontology\n\n## Undeclared relations\n\nSee REQ-ONT-01 and REQ-STO-01.\n',
      'docs/adr/A001-example.md': '# A001\n',
      [RUST_TESTS]: rustTest('a_test_name') + rustTest('undeclared_typed_links_are_relations_in_a_plain_vault'),
      'tools/req-ids.json': registry(),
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
  const built = statusOf('| REQ-STO-01 | built | x |', '| REQ-ONT-01 | built | x |');
  for (const ok of ['approved', 'provisional', 'deferred', 'gated by Dual-Authority Gate']) {
    assert.deepEqual(run({ rulebook: rulebookOf(withApproval(ok), REQ_B), status: built }).errors, [], ok);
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
    const r = run({ status: statusOf(`| REQ-STO-01 | ${state} | \`a_test_name\` |`, '| REQ-ONT-01 | built | x |') });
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

/* ---- evidence ---- */

/** A run where REQ-STO-01 is verified with the given "Done when" text and evidence cell. */
function proof(doneWhen, evidence, extra = {}, approval = 'approved') {
  const req = REQ_A.replace(/(\*\*Done when:\*\*).*/, (_, k) => `${k} ${doneWhen}`).replace('approved', approval);
  return run({
    rulebook: rulebookOf(req, REQ_B),
    status: statusOf(`| REQ-STO-01 | verified | ${evidence} |`, '| REQ-ONT-01 | not built | x |'),
    files: { ...valid().files, ...extra },
  });
}

test('a verified row needs a backticked test name in its evidence', () => {
  for (const evidence of ['x', 'That UI test (CI)', 'the named tests']) {
    has(proof('A manual check.', evidence).errors, /REQ-STO-01.*no backticked test/);
  }
});

test('a name in a verified row must be a real test', () => {
  has(proof('A manual check.', '`no_such_test`').errors, /REQ-STO-01.*`no_such_test`.*not a test/);
  has(proof('A manual check.', '`a_test_name`, `applies_to`').errors, /REQ-STO-01.*`applies_to`.*not a test/);
  has(proof('A manual check.', '`a_test_name`, "no such title"').errors, /REQ-STO-01.*"no such title".*not a test/);
  has(proof('A manual check.', 'the tests in `crates/core/src/session/tests.rs`', { 'crates/core/src/session/tests.rs': rustTest('other') }).errors, /not a test/);
});

test('a built row may name what is not a test', () => {
  const r = run({ status: statusOf('| REQ-STO-01 | built | `no_such_test` |', '| REQ-ONT-01 | not built | `applies_to` |') });
  assert.deepEqual(r.errors, []);
});

test('only a function marked as a test counts as a Rust test', () => {
  const rust = [
    'fn helper() {}',
    '// #[test]\n// fn commented_out() {}',
    '/* #[test]\nfn block_commented() {} /* nested */ */',
    'const S: &str = "#[test] fn in_a_string() {}";',
    'const R: &str = r#"\n#[test]\nfn in_a_raw_string() {}\n"#;',
    "const Q: char = '\"';",
    '#[test]\n#[ignore = "slow"]\nfn ignored_one() {}',
    '/// Docs.\n#[test]\n#[should_panic(expected = "no")]\n// why\nfn documented() {}',
    'proptest! {\n    #![proptest_config(config(1))]\n    #[test]\n    fn inside_proptest(x in 0..1) {}\n}',
    '#[tokio::test]\nasync fn async_one() {}',
  ].join('\n');
  const files = { 'crates/core/src/x.rs': rust };
  for (const real of ['documented', 'inside_proptest', 'async_one']) {
    assert.deepEqual(proof('A manual check.', `\`${real}\``, files).errors, [], real);
  }
  for (const fake of ['helper', 'commented_out', 'block_commented', 'in_a_string', 'in_a_raw_string']) {
    has(proof('A manual check.', `\`${fake}\``, files).errors, /not a test/);
  }
  has(proof('A manual check.', '`ignored_one`', files).errors, /`ignored_one`.*ignored/);
});

test('a UI test title or a test file counts', () => {
  const ui = [
    'describe("a group", () => {',
    '  it("draws a row", () => {});',
    "  test('a title with \"quotes\"', () => {});",
    '  it(\n    "a wrapped title",\n    () => {},\n  );',
    '  it.each([1])("each %s", () => {});',
    '  it.each([\n    1,\n  ])("a table title", () => {});',
    '  it.skip("skipped title", () => {});',
    '  // it("commented title", () => {});',
    '  /*\n  it("block commented title", () => {});\n  */',
    '});',
  ].join('\n');
  const files = { 'app/src/features/views/Row.test.tsx': ui, 'app/src/empty.test.ts': '// nothing\n', 'crates/core/tests/gate_x.rs': rustTest('inner') };
  for (const real of ['a group', 'draws a row', 'a title with "quotes"', 'a wrapped title', 'each %s', 'a table title', 'Row.test.tsx', 'app/src/features/views/Row.test.tsx', 'gate_x']) {
    assert.deepEqual(proof('A manual check.', `\`${real}\``, files).errors, [], real);
  }
  for (const fake of ['skipped title', 'commented title', 'block commented title', 'empty.test.ts', 'Missing.test.tsx', 'ow.test.tsx']) {
    has(proof('A manual check.', `\`${fake}\``, files).errors, /not a test/);
  }
});

test('every test a verified rule names in "Done when" exists and is in the evidence', () => {
  const files = { 'app/src/features/views/Row.test.tsx': 'it("draws a row", () => {});\n', 'app/src/Other.test.ts': 'it("other", () => {});\n' };
  has(proof('`a_test_name` and `gone` pass.', '`a_test_name`').errors, /REQ-STO-01.*"Done when".*`gone`.*not a test/);
  has(proof('`a_test_name` and `undeclared_typed_links_are_relations_in_a_plain_vault` pass.', '`a_test_name`').errors, /REQ-STO-01.*`undeclared_typed_links_are_relations_in_a_plain_vault`.*evidence/);
  has(proof('The test "draws a row" passes.', '`Row.test.tsx`', files).errors, /REQ-STO-01.*"draws a row".*evidence/);
  has(proof('The test "draws nothing" passes.', '"draws nothing"', files).errors, /"draws nothing".*not a test/);
  has(proof('`Row.test.tsx` passes.', '`Other.test.ts`', files).errors, /REQ-STO-01.*`Row\.test\.tsx`.*evidence/);
  assert.deepEqual(proof('The test "draws a row" passes, as does `Row.test.tsx`.', '"draws a row" in `app/src/features/views/Row.test.tsx`', files).errors, []);
  assert.deepEqual(proof('the cases in `app/src/features/views` pass.', '`app/src/features/views`', files).errors, []);
  has(proof('A manual check.', '`app/src/features/views`', files).errors, /not a test/);
});

test('a release gate named in "Done when" is named in the evidence', () => {
  has(proof('`a_test_name` passes, as does release gate 3.', '`a_test_name`').errors, /REQ-STO-01.*release gate 3/);
  assert.deepEqual(proof('`a_test_name` passes, as does release gate 3.', '`a_test_name`, release gate 3').errors, []);
});

test('a rule whose check is still to write cannot be verified', () => {
  has(proof('A test to write shows it.', '`a_test_name`').errors, /REQ-STO-01.*still/);
  has(proof('Not defined yet.', '`a_test_name`').errors, /REQ-STO-01.*still/);
});

test('a deferred or gated rule cannot be verified', () => {
  for (const approval of ['deferred', 'gated by Some Gate']) {
    has(proof('`a_test_name` passes.', '`a_test_name`', {}, approval).errors, /REQ-STO-01.*verified.*(deferred|gated)/);
  }
});

/* ---- IDs ---- */

const withRegistry = (json, over = {}) => run({ files: { ...valid().files, 'tools/req-ids.json': json }, ...over });

test('deleting a requirement fails, even with its status row', () => {
  const r = run({ rulebook: rulebookOf(REQ_B), status: statusOf('| REQ-ONT-01 | not built | x |'), legacyMap: fullMap('REQ-ONT-01') });
  has(r.errors, /REQ-STO-01.*(deleted|retired)/);
});

test('a retired ID stays retired, and a new ID is registered', () => {
  has(withRegistry(registry({ STO: 1, ONT: 1 }, ['REQ-STO-01'])).errors, /REQ-STO-01.*retired/);
  has(withRegistry(registry({ ONT: 1 })).errors, /REQ-STO-01.*highest/);
  assert.deepEqual(withRegistry(registry({ STO: 2, ONT: 1 }, ['REQ-STO-02'])).errors, []);
  has(withRegistry(registry({ STO: 2, ONT: 1 })).errors, /REQ-STO-02.*(deleted|retired)/);
});

test('a missing or unreadable ID registry is an error', () => {
  has(withRegistry(undefined).errors, /req-ids\.json/);
  has(withRegistry('{').errors, /req-ids\.json/);
});

test('a heading that looks like a requirement but is not one is an error', () => {
  for (const bad of ['#### Req-STO-99: X', '#### REQ_STO_99: X', '### req-sto-99', '#### `REQ-STO-99`: X', '#### REQ STO 99: X']) {
    has(run({ rulebook: rulebookOf(REQ_A, REQ_B, `${bad}\n\nIt MUST do the thing that is described.\n`) }).errors, /malformed requirement heading/);
  }
});

test('a rule that says nothing is an error', () => {
  const r = run({ rulebook: rulebookOf(REQ_A.replace('A note MUST stay readable in any Markdown editor.', 'It MAY.'), REQ_B) });
  has(r.errors, /REQ-STO-01.*too short/);
});

test('a citation of an unknown REQ ID fails in any doc or source file', () => {
  for (const file of ['docs/how-the-app-works.md', 'docs/adr/A002-x.md', 'crates/core/src/x.rs', 'app/src/x.test.mjs', 'tools/work.mjs', 'README.md']) {
    has(run({ files: { ...valid().files, [file]: 'one\nSee REQ-STO-77.\n' } }).errors, new RegExp(`${file.replace(/[./]/g, '\\$&')}:2: cites REQ-STO-77`));
  }
  const fine = { 'docs/archive/old.md': 'REQ-STO-77\n', 'docs/x.md': '```\nREQ-STO-77\n```\n' };
  assert.deepEqual(run({ files: { ...valid().files, ...fine } }).errors, []);
});

test('only an ADR may cite a retired ID', () => {
  const json = registry({ STO: 2, ONT: 1 }, ['REQ-STO-02']);
  assert.deepEqual(withRegistry(json, { files: { ...valid().files, 'tools/req-ids.json': json, 'docs/adr/A002-x.md': 'REQ-STO-02 was retired.\n' } }).errors, []);
  has(run({ files: { ...valid().files, 'tools/req-ids.json': json, 'a.rs': '// REQ-STO-02\n' } }).errors, /a\.rs:1: cites REQ-STO-02/);
});

/* ---- links and sections ---- */

test('a broken link in a topic spec is an error', () => {
  const spec = (body) => run({ files: { ...valid().files, 'docs/spec/x.md': `# X\n\n## Here\n\n${body}\n` } });
  has(spec('[a](gone.md)').errors, /docs\/spec\/x\.md:5:.*gone\.md/);
  has(spec('[a](ontology-and-relations.md#nowhere)').errors, /x\.md:5:.*#nowhere/);
  has(spec('[a](#nowhere)').errors, /x\.md:5:.*#nowhere/);
  has(spec('[a](../adr/gone.md "title")').errors, /x\.md:5:.*gone\.md/);
  assert.deepEqual(spec('[a](#here) [b](ontology-and-relations.md#undeclared-relations) [c](../adr) [d](https://example.com/x) `[e](gone.md)`').errors, []);
});

test('a section citation of the plan or the rulebook is found', () => {
  const lines = ['see §4 of the plan', 'section 12 of the master plan', '(rulebook §3)', 'MASTER-PLAN section 2'];
  const r = run({ files: { ...valid().files, 'a.rs': lines.join('\n') } });
  assert.equal(r.warnings.filter((m) => m.startsWith('a.rs:')).length, lines.length, r.warnings.join('\n'));
});
