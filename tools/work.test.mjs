// node tools/work.test.mjs: which halves of the check a change runs, and what a step reports.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { failures, halves, summary } from './work.mjs';

assert.deepEqual(halves(['crates/core/src/index.rs']), { rust: true, ui: false });
assert.deepEqual(halves(['app/src/App.tsx']), { rust: false, ui: true });
assert.deepEqual(halves(['app/src-tauri/src/lib.rs']), { rust: true, ui: false });
assert.deepEqual(halves(['app/src/host/bindings/Hit.ts']), { rust: true, ui: true });
assert.deepEqual(halves(['docs/development.md', 'docs/implementation-roadmap.md']), { rust: false, ui: false });
assert.deepEqual(halves(['tools/work.mjs']), { rust: true, ui: true }, 'an unknown place runs everything');
assert.deepEqual(halves([]), { rust: true, ui: true });

// The bundler's warnings go to stderr, which sh() appends after the budget's own lines.
const budget = [
  'dist/assets/index-abc.js  900.00 kB │ gzip: 250.00 kB',
  'entry JS 900000 B raw / 250000 B gzipped, entry CSS 45000 B raw',
  'workspace JS 500000 B raw / 120000 B gzipped',
  'workspace CSS 9000 B raw; Dockview isolated',
  '(!) Some chunks are larger than 500 kB after minification. Consider:',
  '- Adjust chunk size limit for this warning via build.chunkSizeWarningLimit.',
].join('\n');
assert.equal(summary('budget', budget), 'entry JS 900000 B raw / 250000 B gzipped, entry CSS 45000 B raw');
assert.equal(summary('budget', 'only a warning'), 'budget ok');
// A test binary the `rust` job leaves out must be run by name in `release-gates`.
const workflow = fs.readFileSync(new URL('../.github/workflows/checks.yml', import.meta.url), 'utf8');
const skipped = [...workflow.matchAll(/binary\(=(\w+)\)/g)].map((m) => m[1]);
assert.ok(skipped.length, 'checks.yml names the gate binaries it leaves to release-gates');
for (const name of skipped) assert.match(workflow, new RegExp(`cargo test -p notes-core --test ${name}\\b`), name);
// `npm test` runs the wasm crate's tests before vitest: their "0 failed" is not the failure.
const unknown = failures('ui tests', 'test result: ok. 3 passed; 0 failed\n\nUnhandled Rejection: boom\n');
assert.match(unknown[0], /Unhandled Rejection: boom/);
// A build script's warning is not why clippy failed.
assert.deepEqual(failures('clippy', 'warning: failed to parse serde attribute\n\nerror: needless borrow\n --> a.rs:1:2\n'), ['a.rs:1:2: needless borrow']);
console.log('work test passed');
