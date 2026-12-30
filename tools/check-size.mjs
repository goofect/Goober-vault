// node tools/check-size.mjs: source files stay small enough to read and to share between changes.
// A file over LIMIT lines fails unless it is listed in ALLOWED with room left. An inline Rust test
// module at the end of a file is not counted, and neither are test files or generated bindings.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

export const LIMIT = 1200;

/** Files that were already over LIMIT, each with its ceiling. Lower or remove one when you split. */
export const ALLOWED = {
  // Raised for the draft and unavailable-source guards and the kept undo steps, which belong with the session state.
  'app/src/features/editor/session.ts': 1370,
  'crates/cli/src/main.rs': 2000,
  'crates/core/src/formula.rs': 1800,
  'crates/core/src/index/read_formulas.rs': 2200,
  'crates/core/src/migrate.rs': 2600,
  'crates/core/src/session.rs': 3000,
  'crates/core/src/theme.rs': 1900,
  'crates/ext/src/entrypoints.rs': 1300,
};

export const isSource = (file) =>
  /^(crates|app\/src|app\/src-tauri\/src)\/.*\.(rs|ts|tsx|css)$/.test(file) &&
  !/\/(tests|fixtures|bindings)\/|\/tests\.rs$|\.test\./.test(file);

/** Lines of `text` that count: all of them, or those before a Rust file's inline test module. */
export function countLines(file, text) {
  const lines = text.split(/\r?\n/);
  if (lines.at(-1) === '') lines.pop();
  if (!file.endsWith('.rs')) return lines.length;
  const tests = lines.findIndex((line, i) => line === '#[cfg(test)]' && /^mod \w+ \{/.test(lines[i + 1] ?? ''));
  return tests < 0 ? lines.length : tests;
}

/** What is wrong with `sizes` (a Map of file to counted lines), one message each. */
export function problems(sizes, allowed = ALLOWED, limit = LIMIT) {
  const found = [];
  for (const [file, lines] of sizes) {
    const ceiling = allowed[file] ?? limit;
    if (lines > ceiling) {
      found.push(`${file}: ${lines} lines, over its ${ceiling}. Split it, or raise the ceiling in tools/check-size.mjs and say why.`);
    }
  }
  for (const file of Object.keys(allowed)) {
    const lines = sizes.get(file);
    if (lines === undefined || lines <= limit) {
      found.push(`${file}: no longer over ${limit} lines. Remove its entry in tools/check-size.mjs.`);
    }
  }
  return found;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
  const tracked = execFileSync('git', ['ls-files', '--cached', '--others', '--exclude-standard'], { cwd: root, encoding: 'utf8' });
  const sizes = new Map(
    tracked
      .split('\n')
      .filter((file) => isSource(file) && fs.existsSync(path.join(root, file)))
      .map((file) => [file, countLines(file, fs.readFileSync(path.join(root, file), 'utf8'))]),
  );
  const found = problems(sizes);
  for (const message of found) console.log(message);
  if (found.length) process.exit(1);
  console.log(`size ok: ${sizes.size} files`);
}
