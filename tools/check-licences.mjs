// Fails when a Rust dependency offers no licence from the list below.
import { execFileSync } from 'node:child_process';

// Permissive licences, and MPL-2.0, whose conditions stay with the dependency's own files.
const ALLOWED = new Set([
  '0BSD', 'Apache-2.0', 'Apache-2.0 WITH LLVM-exception', 'BSD-2-Clause', 'BSD-3-Clause',
  'BSL-1.0', 'CC0-1.0', 'ISC', 'MIT', 'MIT-0', 'MPL-2.0', 'Unicode-3.0', 'Unicode-DFS-2016',
  'Unlicense', 'Zlib',
]);

/** Whether an SPDX expression can be met with allowed licences. `/` is the old form of OR. */
export function allowed(expression) {
  const tokens = expression.replaceAll('/', ' OR ').match(/\(|\)|[^\s()]+/g) || [];
  let at = 0;
  const one = () => {
    if (tokens[at] === '(') {
      at += 1;
      const inner = either();
      at += 1;
      return inner;
    }
    let id = tokens[at++];
    if (tokens[at] === 'WITH') {
      id += ` WITH ${tokens[at + 1]}`;
      at += 2;
    }
    return ALLOWED.has(id);
  };
  const all = () => {
    let ok = one();
    while (tokens[at] === 'AND') { at += 1; ok = one() && ok; }
    return ok;
  };
  const either = () => {
    let ok = all();
    while (tokens[at] === 'OR') { at += 1; ok = all() || ok; }
    return ok;
  };
  return tokens.length > 0 && either();
}

console.assert(allowed('(MIT OR GPL-3.0) AND Zlib') && !allowed('MIT AND GPL-3.0') && !allowed(''));

const metadata = execFileSync('cargo', ['metadata', '--locked', '--format-version', '1'], {
  encoding: 'utf8', maxBuffer: 256 * 1024 * 1024,
});
// Packages without a source are this repository's own.
const refused = JSON.parse(metadata).packages
  .filter((p) => p.source && !allowed(p.license || ''))
  .map((p) => `${p.name} ${p.version}: ${p.license || 'no licence stated'}`);

if (refused.length) {
  console.error(`licences not on the list in tools/check-licences.mjs:\n${refused.join('\n')}`);
  process.exit(1);
}
console.log('licences ok');
