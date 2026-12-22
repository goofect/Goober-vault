// The tests that exist in the repository, as docs/status.md and "Done when" lines name them: Rust
// test functions, UI test titles, and test files.

/** UI test files run by vitest or node:test. */
const UI_FILE = /\.(test|spec)\.(ts|tsx|js|jsx|mjs|cjs)$/;
/** A Rust integration test target: cited by its file name. */
const RUST_TARGET = /^(?:crates\/[^/]+|app\/src-tauri)\/tests\/([^/]+)\.rs$/;

/** Rust source with comments removed and the contents of string and character literals blanked. */
function stripRust(text) {
  const token = /\/\/[^\n]*|\/\*|\b[bc]?r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\[^'\n]+|[^\\'\n])'/g;
  let out = '';
  let from = 0;
  for (let m; (m = token.exec(text)); ) {
    out += text.slice(from, m.index);
    let end = token.lastIndex;
    if (m[0] === '/*') {
      // Block comments nest.
      const mark = /\/\*|\*\//g;
      mark.lastIndex = end;
      let depth = 1;
      for (let c; depth && (c = mark.exec(text)); ) depth += c[0] === '/*' ? 1 : -1;
      end = depth ? text.length : mark.lastIndex;
      out += ' ';
    } else out += m[0].startsWith('//') ? '' : '""';
    from = token.lastIndex = end;
  }
  return out + text.slice(from);
}

/** `#[...]` attributes, then `fn name`. */
const RUST_FN = /((?:#\s*\[(?:[^[\]]|\[[^[\]]*\])*\]\s*)+)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)/g;

function rustTests(text) {
  const out = [];
  for (const [, attributes, name] of stripRust(text).matchAll(RUST_FN)) {
    if (/#\s*\[\s*(?:\w+\s*::\s*)?test\b/.test(attributes)) out.push({ name, ignored: /#\s*\[\s*ignore\b/.test(attributes) });
  }
  return out;
}

const TITLE = String.raw`(["'\`])((?:\\[\s\S]|(?!\1)[^\\])*)\1`;
/** `it("...")`, `test(...)`, `describe(...)` at the start of a line; `skip` and `todo` do not count. */
const UI_CALL = new RegExp(String.raw`^[ \t]*(?:it|test|describe)(?:\.(?:concurrent|sequential|only|each|for|runIf|skipIf)(?:\([^\n]*?\))?)*\(\s*${TITLE}`, 'gm');
/** The title after a table that spans lines: `it.each([ ... ])("title", ...)`. */
const UI_TABLE = new RegExp(String.raw`^[ \t]*\](?: as const)?\)\(\s*${TITLE}`, 'gm');

function uiTitles(text) {
  const code = text.replace(/^[ \t]*\/\*[\s\S]*?\*\//gm, '');
  return [UI_CALL, UI_TABLE].flatMap((re) => [...code.matchAll(re)].map((m) => m[2].replace(/\\(["'`\\])/g, '$1')));
}

/**
 * @param {Record<string, string>} files repo paths to text
 * @returns a lookup: `find(name)` is 'ok', 'ignored' (every Rust test of that name is `#[ignore]`)
 *   or undefined; `directory(name)` is true when UI tests live under that path.
 */
export function indexTests(files) {
  const names = new Map();
  const uiFiles = [];
  const add = (name, ignored = false) => {
    if (!ignored) names.set(name, 'ok');
    else if (!names.has(name)) names.set(name, 'ignored');
  };
  for (const [file, text] of Object.entries(files)) {
    if (file.endsWith('.rs')) {
      const tests = rustTests(text);
      for (const t of tests) add(t.name, t.ignored);
      const target = RUST_TARGET.exec(file);
      if (target && tests.length) {
        add(file);
        add(target[1]);
      }
    } else if (UI_FILE.test(file)) {
      const titles = uiTitles(text);
      for (const t of titles) add(t);
      if (!titles.length) continue;
      uiFiles.push(file);
      // A test file is named by its path, or by any tail of it that starts at a directory.
      const parts = file.split('/');
      for (let i = 0; i < parts.length; i++) add(parts.slice(i).join('/'));
    }
  }
  return {
    find: (name) => names.get(name),
    directory: (name) => name.includes('/') && uiFiles.some((f) => f.startsWith(`${name.replace(/\/$/, '')}/`)),
  };
}
