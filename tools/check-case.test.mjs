// Tests for tools/check-case.mjs. Run: node tools/check-case.test.mjs
import assert from 'node:assert/strict';
import test from 'node:test';
import { clashes } from './check-case.mjs';

test('two files that differ only in letter case clash', () => {
  assert.deepEqual(clashes(['a/item.md', 'a/Item.md']), ['a/item.md and a/Item.md']);
});

test('two folders that differ only in letter case clash once', () => {
  assert.deepEqual(clashes(['a/topic/one.ts', 'a/Topic/two.ts']), ['a/topic and a/Topic']);
});

test('modules an import cannot tell apart clash, whatever their extensions', () => {
  assert.deepEqual(clashes(['a/itemList.ts', 'a/ItemList.tsx']), ['a/itemList.ts and a/ItemList.tsx']);
  assert.deepEqual(clashes(['a/topic/index.ts', 'a/Topic.ts']), ['a/topic and a/Topic.ts']);
});

test('names an import or a file system can tell apart do not clash', () => {
  assert.deepEqual(clashes(['a/item.ts', 'a/item.tsx', 'a/item.test.ts', 'a/Item.css', 'a/item.md', 'b/Item.tsx']), []);
});
