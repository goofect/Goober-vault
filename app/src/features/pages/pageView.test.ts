import { EditorSelection, EditorState, type TransactionSpec } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import type { LivePage } from "../../host";
import { fromDisk } from "../editor/extensions";
import { fromSession } from "../editor/session";
import { offerPages, pageField, pageView, reachable, setPages, showPage, shownPage } from "./pageView";

const TEXT = "shared\n\n<!-- page: Alpha -->\n\nfirst\n\n<!-- page: Beta -->\n\nsecond\n";

/** What the core's parse says of a text like TEXT. */
function pagesOf(text: string): LivePage[] {
  const found = [...text.matchAll(/^<!-- page: (.+) -->$/gm)];
  return found.map((match, i) => ({
    name: match[1]!,
    from: match.index,
    body: Math.min(match.index + match[0].length + 1, text.length),
    to: found[i + 1]?.index ?? text.length,
  }));
}

function open(text = TEXT, ...specs: TransactionSpec[]): EditorState {
  let state = EditorState.create({ doc: text, extensions: pageView });
  state = state.update({ effects: setPages.of(pagesOf(text)) }).state;
  return specs.reduce((now, spec) => now.update(spec).state, state);
}

const on = (name: string, text = TEXT) => open(text, { effects: showPage.of(name) });
const pages = (state: EditorState) => state.field(pageField).pages;
const after = (state: EditorState, spec: TransactionSpec) => state.update(spec).state;
const type = (from: number, insert: string, to = from) => ({ changes: { from, to, insert }, userEvent: "input.type" });

/** The text a person sees. */
const seen = (state: EditorState) => reachable(pages(state), state.doc.length)!.map(({ from, to }) => state.sliceDoc(from, to));

describe("one page at a time", () => {
  it("shows what is above the first page and the first page's lines", () => {
    const state = open();
    expect(shownPage(pages(state))?.name).toBe("Alpha");
    expect(seen(state)).toEqual(["shared\n", "\nfirst\n"]);
    expect(seen(after(state, { effects: showPage.of("beta") }))).toEqual(["shared\n", "\nsecond\n"]);
    expect(reachable(pages(after(state, { effects: showPage.of(null) })), state.doc.length)).toBeNull();
  });

  it("deletes and replaces only what is on screen", () => {
    const state = on("Alpha");
    const all = after(state, { changes: { from: 0, to: state.doc.length }, userEvent: "delete.selection" });
    expect(all.doc.toString()).toBe("\n<!-- page: Alpha -->\n\n<!-- page: Beta -->\n\nsecond\n");
    const typed = after(state, type(0, "x", state.doc.length));
    expect(typed.doc.toString()).toBe("x\n<!-- page: Alpha -->\n\n<!-- page: Beta -->\n\nsecond\n");
  });

  it("selects everything only within the part the cursor is in", () => {
    const state = on("Alpha");
    const everything = { selection: { anchor: 0, head: state.doc.length }, userEvent: "select" };
    const picked = (from: EditorState) => from.sliceDoc(from.selection.main.from, from.selection.main.to);
    const inPage = after(after(state, { selection: { anchor: TEXT.indexOf("first") }, userEvent: "select" }), everything);
    expect(picked(inPage)).toBe("\nfirst\n");
    expect(picked(after(after(state, { selection: { anchor: 2 }, userEvent: "select" }), everything))).toBe("shared\n");
    // A selection of some of both is left as made.
    const some = after(state, { selection: { anchor: 3, head: TEXT.indexOf("first") + 3 }, userEvent: "select" });
    expect(picked(some)).toContain("red\n");
    expect(picked(some)).toContain("fir");
  });

  it("never types into a page line or a hidden page", () => {
    const state = on("Alpha");
    const beta = TEXT.indexOf("<!-- page: Beta");
    for (const at of [TEXT.indexOf("<!-- page: Alpha"), TEXT.indexOf("Alpha"), beta, beta + 4, state.doc.length]) {
      expect(after(state, type(at, "x")).doc.toString()).toBe(TEXT);
    }
    // The breaks on either side of a page line stay.
    for (const at of [TEXT.indexOf("<!-- page: Alpha") - 1, beta - 1]) {
      expect(after(state, { changes: { from: at, to: at + 1 }, userEvent: "delete.forward" }).doc.toString()).toBe(TEXT);
    }
    const end = after(state, type(beta - 1, "more"));
    expect(end.doc.toString()).toBe(TEXT.replace("first\n\n", "first\nmore\n"));
    expect(seen(end)).toEqual(["shared\n", "\nfirst\nmore"]);
  });

  it("keeps the last page's end its own", () => {
    const state = on("Beta");
    expect(after(state, type(state.doc.length, "x")).doc.toString()).toBe(`${TEXT}x`);
    const alpha = on("Alpha");
    expect(after(alpha, type(alpha.doc.length, "x")).doc.toString()).toBe(TEXT);
  });

  it("keeps the cursor on screen when the keyboard moves it", () => {
    const state = after(on("Alpha"), { selection: EditorSelection.single(3, TEXT.length), userEvent: "select" });
    expect(state.selection.main.head).toBe(TEXT.indexOf("<!-- page: Beta") - 1);
    expect(shownPage(pages(state))?.name).toBe("Alpha");
  });

  it("opens the page a jump lands on", () => {
    const state = after(on("Alpha"), { selection: { anchor: TEXT.indexOf("second") } });
    expect(shownPage(pages(state))?.name).toBe("Beta");
    // A jump made before the first parse does too.
    let early = EditorState.create({ doc: TEXT, extensions: pageView, selection: { anchor: TEXT.indexOf("second") } });
    early = early.update({ effects: setPages.of(pagesOf(TEXT)) }).state;
    expect(shownPage(pages(early))?.name).toBe("Beta");
  });

  it("lets other panes and the disk write anywhere", () => {
    const beta = TEXT.indexOf("second");
    const other = after(on("Alpha"), { changes: { from: beta, insert: "x" }, annotations: fromSession.of(true) });
    expect(other.doc.toString()).toContain("xsecond");
    expect(shownPage(pages(other))?.name).toBe("Alpha");
    const reloaded = after(on("Alpha"), { changes: { from: 0, to: TEXT.length, insert: "new" }, annotations: fromDisk.of(true) });
    expect(reloaded.doc.toString()).toBe("new");
    expect(shownPage(pages(reloaded))).toBeNull();
  });

  it("stays on a page that is renamed", () => {
    const state = on("Beta");
    const at = TEXT.indexOf("Beta");
    const renamed = after(state, { changes: { from: at, to: at + 4, insert: "Gamma" }, annotations: fromSession.of(true) });
    const parsed = after(renamed, { effects: setPages.of(pagesOf(renamed.doc.toString())) });
    expect(shownPage(pages(parsed))?.name).toBe("Gamma");
  });

  it("offers only the pages a folder opens, and any page a jump reaches", () => {
    const state = open(TEXT, { effects: offerPages.of(["Beta"]) });
    expect(shownPage(pages(state))?.name).toBe("Beta");
    const jumped = after(state, { selection: { anchor: TEXT.indexOf("first") } });
    expect(shownPage(pages(jumped))?.name).toBe("Alpha");
    expect(pages(jumped).only).toBeNull();
    // A folder whose pages are gone offers the note's.
    expect(shownPage(pages(open(TEXT, { effects: offerPages.of(["Gone"]) })))?.name).toBe("Alpha");
  });
});
