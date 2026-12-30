import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import spec from "../../../../spec/table-cells.json";
import { obsidianMarkdown } from "./markdownSyntax";
import {
  activeCell,
  type CellPlace,
  cellAt,
  type Change,
  deleteColumn,
  deleteRow,
  insertColumn,
  insertRow,
  lastRow,
  mergeText,
  placeOf,
  setActiveCell,
  shownText,
  splice,
  splitRow,
  type Table,
  tableAt,
  widthOf,
  writeCell,
  writtenText,
} from "./tableEdit";

const stateOf = (doc: string) =>
  EditorState.create({ doc, extensions: [markdown({ base: markdownLanguage, extensions: obsidianMarkdown }), activeCell] });

/** The first table of `state`. */
function tableIn(state: EditorState): Table {
  for (let n = 1; n <= state.doc.lines; n++) {
    const table = tableAt(state, state.doc.line(n).from);
    if (table) return table;
  }
  throw new Error(`no table in ${JSON.stringify(state.doc.toString())}`);
}

/** Every cell as it is shown, extra ones included. */
const textsIn = (state: EditorState, table = tableIn(state)) =>
  table.rows.map((row) => row.cells.map((cell) => shownText(state.sliceDoc(cell.from, cell.to))));

const apply = (state: EditorState, changes: readonly Change[]) => state.update({ changes }).state;

/** `doc` after typing `text` over everything in one cell. */
function typed(doc: string, place: CellPlace, text: string): string {
  const state = stateOf(doc);
  const table = tableIn(state);
  const edit = writeCell(state.doc, table, cellAt(table, place)!, writtenText(text));
  return edit ? apply(state, [edit.change]).doc.toString() : doc;
}

describe("a table's cells", () => {
  for (const c of spec.cases) {
    it(`splits as the core does: ${c.name}`, () => {
      const state = stateOf(c.markdown);
      const table = tableIn(state);
      const rows = textsIn(state, table).map((row) => Array.from({ length: table.columns }, (_, k) => row[k] ?? ""));
      expect(rows).toEqual(c.rows);
    });
  }

  it("writes a typed bar as \\| and reads it back", () => {
    for (const text of ["a|b", "||", "`a|b`", "[[note|label]]", "a\\\\|b", "x\\", "\\*", "😀|😀"]) {
      expect(shownText(writtenText(text))).toBe(text);
    }
    expect(writtenText("[[note|label]]")).toBe("[[note\\|label]]");
    // A bar typed after a backslash is escaped already.
    expect(writtenText("a\\|b")).toBe("a\\|b");
  });

  it("never rewrites the Markdown of a cell that was not edited", () => {
    for (const written of ["a \\| b", "\\\\\\|", "\\\\", "`\\|`", "\\| \\\\ \\|"]) {
      expect(writtenText(shownText(written))).toBe(written);
    }
  });
});

describe("typing in a cell", () => {
  const doc = "Before\n\n| Item | Status |\n| :--- | -----: |\n|  Alpha   |open|\n| Beta |\n\n^id-1\n";

  it("replaces only that cell's text", () => {
    expect(typed(doc, { row: 1, col: 0 }, "Al|pha")).toBe(doc.replace("Alpha", "Al\\|pha"));
    expect(typed(doc, { row: 1, col: 1 }, "done")).toBe(doc.replace("open", "done"));
    expect(typed(doc, { row: 0, col: 1 }, "")).toBe(doc.replace("Status", ""));
    expect(typed(doc, { row: 1, col: 1 }, "open")).toBe(doc);
  });

  it("adds a row's missing cells only when one of them gets text", () => {
    expect(typed(doc, { row: 2, col: 1 }, "")).toBe(doc);
    expect(typed(doc, { row: 2, col: 1 }, "new")).toBe(doc.replace("| Beta |", "| Beta | new |"));
    const wide = "| a | b | c |\n| - | - | - |\n1\n|";
    expect(typed(wide, { row: 1, col: 2 }, "x")).toBe("| a | b | c |\n| - | - | - |\n1 |  | x |\n|");
    expect(typed(wide, { row: 2, col: 0 }, "x")).toBe("| a | b | c |\n| - | - | - |\n1\n| x |");
  });

  it("keeps the bar after a cell that ends in a backslash", () => {
    const table = "|a|b|\n|-|-|\n|1|2|";
    const next = typed(table, { row: 1, col: 0 }, "x\\");
    expect(next).toBe("|a|b|\n|-|-|\n|x\\ |2|");
    expect(textsIn(stateOf(next))[1]).toEqual(["x\\", "2"]);
  });

  it("keeps a row a row when its first cell would start a list, a quote or nothing", () => {
    const table = "a | b\n--- | ---\n1 | 2";
    expect(typed(table, { row: 1, col: 0 }, "")).toBe("a | b\n--- | ---\n|  | 2");
    expect(typed(table, { row: 1, col: 0 }, "- x")).toBe("a | b\n--- | ---\n| - x | 2");
    expect(typed(table, { row: 0, col: 0 }, "> x")).toBe("| > x | b\n--- | ---\n1 | 2");
    expect(typed(table, { row: 1, col: 0 }, "2024")).toBe("a | b\n--- | ---\n2024 | 2");
    expect(typed(table, { row: 1, col: 1 }, "")).toBe("a | b\n--- | ---\n1 | ");
    expect(typed(table, { row: 0, col: 1 }, "")).toBe("a |  |\n--- | ---\n1 | 2");
    expect(typed("| a |\n| - |\nx", { row: 1, col: 0 }, "")).toBe("| a |\n| - |\n|  |");
    expect(typed("|a|\n|-|\n|x|", { row: 1, col: 0 }, "")).toBe("|a|\n|-|\n||");
  });

  it("leaves what a quote or a list puts before the row", () => {
    const quoted = "> - | a | b |\n>   | - | - |\n>   | 1 | 2 |";
    expect(typed(quoted, { row: 0, col: 0 }, "x")).toBe(quoted.replace("a", "x"));
    expect(typed(quoted, { row: 1, col: 1 }, "x")).toBe(quoted.replace("2", "x"));
  });
});

describe("rows and columns", () => {
  const after = (doc: string, change: (table: Table, state: EditorState) => Change[]) => {
    const state = stateOf(doc);
    return apply(state, change(tableIn(state), state)).doc.toString();
  };

  it("adds and removes a row, with the marks its neighbour has", () => {
    const quoted = "> | a | b |\n> | - | - |\n> | 1 | 2 |";
    expect(after(quoted, (t) => insertRow(t, 1))).toBe(`${quoted}\n> |  |  |`);
    expect(after(quoted, (t) => insertRow(t, 0))).toBe("> | a | b |\n> | - | - |\n> |  |  |\n> | 1 | 2 |");
    expect(after("- | a |\n  | - |", (t) => insertRow(t, 0))).toBe("- | a |\n  | - |\n  |  |");
    expect(after(quoted, (t) => deleteRow(t, 1))).toBe("> | a | b |\n> | - | - |");
    expect(after(quoted, (t) => deleteRow(t, 0))).toBe(quoted);
  });

  it("puts the last row before a block id written right under the table", () => {
    const state = stateOf("| a |\n| - |\n| 1 |\n^id-1");
    expect(lastRow(tableIn(state), state)).toBe(1);
  });

  it("adds a column, touching nothing else on each line", () => {
    const doc = "|  a |b|\n|:--|--:|\n| 1 | 2 | 3 |\n| 1 |\n";
    expect(after(doc, (t) => insertColumn(t, 0))).toBe("|  |  a |b|\n| --- |:--|--:|\n|  | 1 | 2 | 3 |\n|  | 1 |\n");
    expect(after(doc, (t) => insertColumn(t, 1))).toBe("|  a |  |b|\n|:--| --- |--:|\n| 1 |  | 2 | 3 |\n| 1 |  |\n");
    expect(after(doc, (t) => insertColumn(t, 2))).toBe("|  a |b|  |\n|:--|--:| --- |\n| 1 | 2 |  | 3 |\n| 1 |\n");
    expect(after("a | b\n--- | ---\n1 | 2", (t) => insertColumn(t, 2))).toBe("a | b |  |\n--- | --- | --- |\n1 | 2 |  |");
    expect(after("a | b\n--- | ---", (t) => insertColumn(t, 0))).toBe("|  | a | b\n| --- | --- | ---");
  });

  it("removes a column, but not the last one", () => {
    const doc = "|  a |b|\n|:--|--:|\n| 1 | 2 | 3 |\n| 1 |\n";
    expect(after(doc, (t, s) => deleteColumn(s.doc, t, 0))).toBe("|b|\n|--:|\n| 2 | 3 |\n|  |\n");
    expect(after(doc, (t, s) => deleteColumn(s.doc, t, 1))).toBe("|  a |\n|:--|\n| 1 | 3 |\n| 1 |\n");
    expect(after("a | b\n--- | ---\n1 | 2", (t, s) => deleteColumn(s.doc, t, 0))).toBe("| b\n| --- |\n| 2");
    expect(after("a | b\n--- | ---\n1 | 2", (t, s) => deleteColumn(s.doc, t, 1))).toBe("a |\n--- |\n1 |");
    expect(after("| a |\n| - |", (t, s) => deleteColumn(s.doc, t, 0))).toBe("| a |\n| - |");
  });
});

describe("following the edited cell through changes made elsewhere", () => {
  const doc = "Before\n\n| a | b |\n| - | - |\n| 1 | 2 |\n| 3 | 4 |\n";
  const editing = (place: CellPlace, text = doc) => {
    const state = stateOf(text);
    return state.update({ effects: setActiveCell.of(cellAt(tableIn(state), place)) }).state;
  };
  const where = (state: EditorState) => {
    const cell = state.field(activeCell);
    return cell && { ...placeOf(tableIn(state), cell), text: state.sliceDoc(cell.from, cell.to) };
  };
  const replace = (state: EditorState, from: string, to: string) => {
    const at = state.doc.toString().indexOf(from);
    return state.update({ changes: { from: at, to: at + from.length, insert: to } }).state;
  };
  const reload = (state: EditorState, text: string) =>
    state.update({ changes: { from: 0, to: state.doc.length, insert: text } }).state;

  it("moves with the text around it", () => {
    const state = editing({ row: 2, col: 1 });
    expect(where(replace(state, "| 1 | 2 |\n", ""))).toEqual({ row: 1, col: 1, text: "4" });
    expect(where(replace(state, "| 1 |", "| x |\n| 1 |"))).toEqual({ row: 3, col: 1, text: "4" });
    expect(where(replace(state, "| 3 |", "| 3 | y |"))).toEqual({ row: 2, col: 2, text: "4" });
    expect(where(replace(state, "4", "45"))).toEqual({ row: 2, col: 1, text: "45" });
  });

  it("finds its cell again when the whole note is reloaded", () => {
    const state = editing({ row: 2, col: 1 });
    expect(where(reload(state, `More\n${doc}`))).toEqual({ row: 2, col: 1, text: "4" });
  });

  it("lets go when its row, its column or the table is gone", () => {
    const state = editing({ row: 2, col: 1 });
    expect(where(replace(state, "\n| 3 | 4 |", ""))).toBeNull();
    expect(replace(state, "| - | - |", "text").field(activeCell)).toBeNull();
    expect(reload(state, "Other text\n").field(activeCell)).toBeNull();
    expect(where(replace(state, " 4 |", ""))).toBeNull();
  });

  it("keeps a missing cell missing until its row reaches it", () => {
    const state = editing({ row: 1, col: 1 }, "| a | b |\n| - | - |\n| 1 |");
    expect(replace(state, "1", "12").field(activeCell)).toMatchObject({ col: 1, missing: true });
    expect(replace(state, "| 1 |", "| 1 | 2 |").field(activeCell)).toMatchObject({ col: 1, missing: false });
  });
});

const wellFormed = (text: string) => !/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/.test(text);

describe("text changes", () => {
  it("never parts the halves of one character", () => {
    for (const [before, after] of [["😀", "😁"], ["a😀b", "a🨀b"], ["😀😀", "😀"], ["𝒳😀", "🌀"]] as const) {
      const change = splice(before, after)!;
      expect(wellFormed(change.insert)).toBe(true);
      expect(wellFormed(before.slice(0, change.from)) && wellFormed(before.slice(change.to))).toBe(true);
      expect(before.slice(0, change.from) + change.insert + before.slice(change.to)).toBe(after);
    }
  });

  it("keeps both what was typed and what changed under it", () => {
    expect(mergeText("one two", "one two three", "ONE two")).toBe("ONE two three");
    expect(mergeText("", "typed", "theirs")).toMatch(/typed/);
  });
});

// ---------------------------------------------------------------------------------------

function spliced<T>(list: readonly T[], at: number, remove: number, ...add: T[]): T[] {
  const copy = [...list];
  copy.splice(at, remove, ...add);
  return copy;
}

/** Repeatable random numbers. */
function randomFrom(seed: number) {
  return (below: number) => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) % below;
  };
}

const PIECES = ["a", "7", "é", "見", "😀", " ", " ", "|", "\\", "`", "*", "-", ">", "#", ":", "[[n|l]]", "1. ", "^id", "\t", "<b>"];

describe("any table", () => {
  it("holds exactly what was typed, and nothing else changes", () => {
    for (let seed = 1; seed <= 1500; seed++) {
      const random = randomFrom(seed);
      const pick = <T,>(from: readonly T[]) => from[random(from.length)]!;
      const words = (most: number) => Array.from({ length: random(most + 1) }, () => pick(PIECES)).join("");
      const columns = 1 + random(4);
      const [first, rest] = pick([["", ""], ["", ""], ["> ", "> "], [">", ">"], ["- ", "  "], ["1. ", "   "], ["> - ", ">   "]] as const);
      const pad = () => pick(["", " ", " ", "  ", "\t"]);
      const line = (count: number, cell: () => string, whole: boolean) => {
        const led = whole || random(4) > 0;
        const closed = whole || random(4) > 0;
        return (led ? "|" : "") + Array.from({ length: count }, (_, k) => (k || led ? pad() : "") + cell() + pad()).join("|") + (closed ? "|" : "");
      };
      // Text that keeps the row a row: its bars are escaped and its last backslash is not loose.
      const content = () => {
        const text = writtenText(words(4).trim());
        return /\\$/.test(text) ? `${text}x` : text;
      };
      const plain = () => `x${content()}`;
      const source = [
        first + line(columns, plain, columns === 1),
        rest + line(columns, () => pick(["-", "---", ":-", "-:", ":-:"]), true),
        ...Array.from({ length: random(4) }, () => rest + line(1 + random(columns + 2), random(2) ? plain : () => `x${content()}`, false)),
      ].join("\n");
      const doc = `${pick(["", "Before\n\n"])}${source}${pick(["", "\n", "\n\nAfter | text\n", "\n\n^id-1\n"])}`;

      let state = stateOf(doc);
      let table = tableIn(state);
      const row = random(table.rows.length);
      const col = random(widthOf(table, row));
      const before = textsIn(state, table);
      let cell = cellAt(table, { row, col })!;
      const text = words(6);

      // Typed one character at a time, as a person does.
      let sofar = "";
      for (const char of ["", ...text]) {
        sofar += char;
        const edit = writeCell(state.doc, table, cell, writtenText(sofar));
        if (!edit) continue;
        state = state.update({ changes: edit.change }).state;
        table = tableIn(state);
        cell = edit.cell;
      }

      const told = `seed ${seed}: ${JSON.stringify(doc)} [${row},${col}] = ${JSON.stringify(text)} gives ${JSON.stringify(state.doc.toString())}`;
      const now = textsIn(state, table);
      const want = shownText(writtenText(text));
      expect(state.sliceDoc(cell.from, cell.to), told).toBe(cell.missing ? "" : writtenText(text));
      expect((now[row]![col] ?? "").trim(), told).toBe(want.replace(/^[ \t]+|[ \t]+$/g, ""));
      const others = (rows: string[][]) => rows.map((each, r) => {
        const cells = r === row ? each.map((value, c) => (c === col ? "" : value)) : [...each];
        while (cells.length && !cells.at(-1)) cells.pop(); // a missing cell is an empty one
        return cells;
      });
      expect(others(now), told).toEqual(others(before));
      // Every other line is byte for byte what it was, and on its own line only bars and spaces were added.
      const at = state.doc.lineAt(table.rows[row]!.from).number;
      const [old, fresh] = [doc.split("\n"), state.doc.toString().split("\n")];
      expect(spliced(fresh, at - 1, 1), told).toEqual(spliced(old, at - 1, 1));
      const start = stateOf(doc);
      const was = cellAt(tableIn(start), { row, col })!;
      const lineFrom = start.doc.line(at).from;
      const kept = [old[at - 1]!.slice(0, was.from - lineFrom), old[at - 1]!.slice(was.to - lineFrom)];
      const cellInLine = [cell.from, cell.to].map((pos) => pos - state.doc.line(at).from) as [number, number];
      const outside = [fresh[at - 1]!.slice(0, cellInLine[0]), fresh[at - 1]!.slice(cellInLine[1])];
      const added = (long: string, short: string) => {
        const change = splice(short, long);
        return change === null || (change.from === change.to && /^[| \t]*$/.test(change.insert));
      };
      expect(added(outside[0]!, kept[0]!) && added(outside[1]!, kept[1]!), told).toBe(true);
    }
  });

  it("stays one table, with the same text, when rows and columns come and go", () => {
    for (let seed = 1; seed <= 500; seed++) {
      const random = randomFrom(seed);
      const columns = 1 + random(4);
      const led = random(3) > 0;
      const line = (count: number, cell: () => string) =>
        `${led ? "| " : ""}${Array.from({ length: count }, cell).join(" | ")}${random(3) || columns === 1 ? " |" : ""}`;
      let n = 0;
      const doc = [
        line(columns, () => `h${n++}`),
        line(columns, () => "---"),
        ...Array.from({ length: random(4) }, () => line(1 + random(columns + 1), () => `c${n++}`)),
      ].join("\n");
      const state = stateOf(doc);
      const table = tableIn(state);
      const grid = textsIn(state, table);
      const told = `seed ${seed}: ${JSON.stringify(doc)}`;
      const padded = (rows: string[][]) => rows.map((row) => { const r = [...row]; while (r.length && !r.at(-1)) r.pop(); return r; });
      const check = (changes: Change[], want: string[][], width: number) => {
        const next = apply(state, changes);
        const fresh = tableIn(next);
        expect(fresh.columns, told).toBe(width);
        expect(fresh.rows[0]!.cells.length, told).toBe(width);
        expect(padded(textsIn(next, fresh)), told).toEqual(padded(want));
      };
      const row = random(grid.length);
      check(insertRow(table, row), spliced(grid, row + 1, 0, []), columns);
      if (row > 0) check(deleteRow(table, row), spliced(grid, row, 1), columns);
      const at = random(columns + 1);
      check(insertColumn(table, at), grid.map((cells) => (cells.length >= at ? spliced(cells, at, 0, "") : cells)), columns + 1);
      if (columns > 1) check(deleteColumn(state.doc, table, at % columns), grid.map((cells) => spliced(cells, at % columns, 1)), columns - 1);
    }
  });
});

it("splits a row the same wherever it starts", () => {
  const { cells } = splitRow("| a | b |", 10);
  expect(cells.map(({ from, to }) => [from, to])).toEqual([[12, 13], [16, 17]]);
});
