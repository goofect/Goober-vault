// node tools/work.test.mjs: which halves of the check a change runs.
import assert from 'node:assert/strict';
import { halves } from './work.mjs';

assert.deepEqual(halves(['crates/core/src/index.rs']), { rust: true, ui: false });
assert.deepEqual(halves(['app/src/App.tsx']), { rust: false, ui: true });
assert.deepEqual(halves(['app/src-tauri/src/lib.rs']), { rust: true, ui: false });
assert.deepEqual(halves(['app/src/host/bindings/Hit.ts']), { rust: true, ui: true });
assert.deepEqual(halves(['docs/save-contract.md', 'docs/implementation-roadmap.md']), { rust: false, ui: false });
assert.deepEqual(halves(['tools/work.mjs']), { rust: true, ui: true }, 'an unknown place runs everything');
assert.deepEqual(halves([]), { rust: true, ui: true });
console.log('work test passed');
