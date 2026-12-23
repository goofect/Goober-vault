// Tests for tools/check-size.mjs. Run: node tools/check-size.test.mjs
import assert from 'node:assert/strict';
import test from 'node:test';
import { countLines, isSource, problems } from './check-size.mjs';

test('source files are counted; tests and bindings are not', () => {
  assert.equal(isSource('crates/core/src/item.rs'), true);
  assert.equal(isSource('app/src/features/item/Item.tsx'), true);
  assert.equal(isSource('crates/core/src/item/tests.rs'), false);
  assert.equal(isSource('crates/core/tests/item.rs'), false);
  assert.equal(isSource('app/src/item.test.ts'), false);
  assert.equal(isSource('app/src/host/bindings/Item.ts'), false);
  assert.equal(isSource('docs/item.md'), false);
});

test('an inline Rust test module is left out of the count', () => {
  assert.equal(countLines('a.rs', 'fn a() {}\n\n#[cfg(test)]\nmod tests {\n}\n'), 2);
  assert.equal(countLines('a.rs', 'fn a() {}\n#[cfg(test)]\nmod tests;\n'), 3);
  assert.equal(countLines('a.ts', 'a\nb\n'), 2);
});

test('a file over the limit fails unless it has room under its ceiling', () => {
  assert.deepEqual(problems(new Map([['a.rs', 10]]), {}, 10), []);
  assert.match(problems(new Map([['a.rs', 11]]), {}, 10)[0], /a\.rs: 11 lines, over its 10/);
  assert.deepEqual(problems(new Map([['a.rs', 20]]), { 'a.rs': 20 }, 10), []);
  assert.match(problems(new Map([['a.rs', 21]]), { 'a.rs': 20 }, 10)[0], /over its 20/);
});

test('an entry that is no longer needed is reported', () => {
  assert.match(problems(new Map([['a.rs', 9]]), { 'a.rs': 20 }, 10)[0], /Remove its entry/);
  assert.match(problems(new Map(), { 'a.rs': 20 }, 10)[0], /Remove its entry/);
});
