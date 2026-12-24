// node tools/check-case.mjs: no two names in the repository differ only in letter case. macOS and
// Windows open either one for the other, while Linux, where most of CI runs, keeps them apart.
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

// An import leaves these off, so `./item` and `./Item` collide even as item.ts and Item.tsx.
const MODULE = /\.(ts|tsx|mts|cts|js|jsx|mjs|cjs|json)$/;

/** The clashes among `files` and the folders that hold them, one "a and b" each. */
export function clashes(files) {
  const names = new Set();
  for (const file of files) {
    for (let name = file; name !== '.'; name = path.posix.dirname(name)) names.add(name);
  }
  const found = new Set();
  const compare = (spelled) => {
    const seen = new Map();
    for (const name of names) {
      const as = spelled(name);
      const first = seen.get(as.toLowerCase());
      if (!first) seen.set(as.toLowerCase(), { as, name });
      else if (first.as !== as) found.add(`${first.name} and ${name}`);
    }
  };
  compare((name) => name);
  compare((name) => name.replace(MODULE, ''));
  return [...found];
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
  const tracked = execFileSync('git', ['ls-files', '-z', '--cached', '--others', '--exclude-standard'], { cwd: root, encoding: 'utf8', maxBuffer: 1 << 26 });
  const files = tracked.split('\0').filter(Boolean);
  const found = clashes(files);
  for (const clash of found) console.error(`${clash}: differ only in letter case, so macOS and Windows confuse them. Rename one.`);
  if (found.length) process.exit(1);
  console.log(`${files.length} names, none differ only in letter case`);
}
