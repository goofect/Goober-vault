// @vitest-environment jsdom
// Correctness half of the Stage 4 spike (7.1): what can be checked without a real
// WebView. Timings run in the harness page inside the app's WebView.
import { describe, expect, it } from "vitest";
import { EditorSelection, EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { cursorCharRight } from "@codemirror/commands";
import { MemoryDisk, NoteSession, minimalChange } from "./session";
import { spikeDecorations, widgetStats } from "./decorations";

// jsdom has no layout; CodeMirror's measure pass needs these to exist.
const emptyRects = () => Object.assign([], { item: () => null }) as unknown as DOMRectList;
Range.prototype.getClientRects = emptyRects;
Range.prototype.getBoundingClientRect = () => new DOMRect();

const type = (view: EditorView, at: number, text: string) =>
  view.dispatch({ changes: { from: at, insert: text }, userEvent: "input.type" });

describe("two views, one session", () => {
  it("converges edits from both views, keeps selections per view, and shares one undo history", () => {
    const session = new NoteSession(new MemoryDisk("Alpha entry\nitem topic\n"));
    const left = session.attach(document.body);
    const right = session.attach(document.body);
    left.dispatch({ selection: { anchor: 0 } });
    right.dispatch({ selection: { anchor: 12 } });

    type(left, 5, " one");
    type(right, right.state.doc.length, "group\n");
    expect(left.state.doc.toString()).toBe("Alpha one entry\nitem topic\ngroup\n");
    expect(right.state.doc.toString()).toBe(left.state.doc.toString());
    expect(session.text).toBe(left.state.doc.toString());
    // Each view keeps its own selection, mapped through the other's edits.
    expect(left.state.selection.main.head).toBe(0);
    expect(right.state.selection.main.head).toBe(16);

    // Undo from either view undoes the shared history, newest first.
    expect(session.undo()).toBe(true);
    expect(left.state.doc.toString()).toBe("Alpha one entry\nitem topic\n");
    expect(session.undo()).toBe(true);
    expect(right.state.doc.toString()).toBe("Alpha entry\nitem topic\n");
    expect(session.redo()).toBe(true);
    expect(left.state.doc.toString()).toBe("Alpha one entry\nitem topic\n");
  });

  it("converges under interleaved random edits from three views", () => {
    const session = new NoteSession(new MemoryDisk("Alpha entry item topic group\n".repeat(20)));
    const views = [session.attach(document.body), session.attach(document.body), session.attach(document.body)];
    let seed = 11;
    const next = () => ((seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648);
    // History keeps at least 100 events by default; 90 scattered edits stay inside it.
    for (let i = 0; i < 90; i++) {
      const view = views[i % 3]!;
      const length = view.state.doc.length;
      const from = Math.floor(next() * length);
      const to = Math.min(length, from + Math.floor(next() * 4));
      view.dispatch({ changes: { from, to, insert: next() < 0.5 ? "x" : "" }, userEvent: "input" });
    }
    for (const view of views) expect(view.state.doc.toString()).toBe(session.text);
    while (session.undo());
    expect(session.text).toBe("Alpha entry item topic group\n".repeat(20));
    for (const view of views) expect(view.state.doc.toString()).toBe(session.text);
  });

  it("saves through the revision check and conflicts instead of overwriting", () => {
    const disk = new MemoryDisk("Alpha\n");
    const session = new NoteSession(disk);
    const view = session.attach(document.body);
    type(view, 5, " entry");
    expect(session.save()).toBe("saved");
    disk.external("Changed elsewhere\n");
    type(view, 0, "x");
    expect(session.save()).toBe("conflict");
    expect(disk.read().text).toBe("Changed elsewhere\n");
  });
});

describe("external changes (7.6)", () => {
  it("recognises its own write, reloads a clean session everywhere, and keeps a dirty draft", () => {
    const disk = new MemoryDisk("Alpha entry\n\n- item ^b1\n");
    const session = new NoteSession(disk);
    const left = session.attach(document.body);
    const right = session.attach(document.body);
    const slice = session.attachSlice(document.body, { from: 13, to: 23 });

    type(left, 11, " one");
    expect(session.save()).toBe("saved");
    const own = disk.read();
    // The watcher reports the app's own write with its token.
    expect(session.onDiskChange(own.text, own.revision, "w1")).toBe("own_write");

    right.dispatch({ selection: { anchor: 2 } });
    const changed = disk.external("Alpha entry one\n\n- item changed ^b1\n");
    expect(session.onDiskChange(changed.text, changed.revision)).toBe("reloaded");
    expect(left.state.doc.toString()).toBe(changed.text);
    expect(right.state.doc.toString()).toBe(changed.text);
    expect(right.state.selection.main.head).toBe(2);
    expect(slice.view.state.doc.toString()).toBe("- item changed ^b1");
    // A reload is not an undoable edit.
    expect(session.undo()).toBe(true);
    expect(left.state.doc.toString()).toBe("Alpha entry\n\n- item changed ^b1\n");

    type(left, 0, "x");
    const again = disk.external("Somebody else\n");
    expect(session.onDiskChange(again.text, again.revision)).toBe("conflict");
    expect(session.conflict?.disk).toBe("Somebody else\n");
    expect(left.state.doc.toString().startsWith("x")).toBe(true);
  });

  it("finds the minimal change between two texts", () => {
    expect(minimalChange("Alpha entry", "Alpha item entry")).toEqual({ from: 6, to: 6, insert: "item " });
    expect(minimalChange("aaa", "aa")).toEqual({ from: 2, to: 3, insert: "" });
  });
});

describe("block slices and nested embeds (7.3)", () => {
  const note = "Intro line\n\n- Alpha item ^b1\n\nOutro line\n";
  const sliceFrom = note.indexOf("- Alpha");
  const sliceTo = note.indexOf(" ^b1") + 4;

  it("maps slice edits into the note and keeps the bounds through edits before, inside and after", () => {
    const session = new NoteSession(new MemoryDisk(note));
    const whole = session.attach(document.body);
    const slice = session.attachSlice(document.body, { from: sliceFrom, to: sliceTo });
    expect(slice.view.state.doc.toString()).toBe("- Alpha item ^b1");

    // Inside, from the slice: lands in the note; the slice grows.
    type(slice.view, 8, "entry ");
    expect(whole.state.doc.toString()).toContain("- Alpha entry item ^b1");
    // At the slice's own edges, from the slice: stays inside.
    type(slice.view, 0, "");
    type(slice.view, slice.view.state.doc.length, " end");
    expect(slice.view.state.doc.toString()).toBe("- Alpha entry item ^b1 end");

    // Before, from the whole view: bounds shift, the slice text does not change.
    type(whole, 0, "New first line\n");
    expect(slice.view.state.doc.toString()).toBe("- Alpha entry item ^b1 end");
    expect(session.text.slice(slice.bounds.from, slice.bounds.to)).toBe("- Alpha entry item ^b1 end");
    // At the slice's edges, from outside: stays outside.
    type(whole, slice.bounds.from, ">");
    type(whole, slice.bounds.to, "<");
    expect(slice.view.state.doc.toString()).toBe("- Alpha entry item ^b1 end");
    // Inside, from the whole view: reaches the slice.
    type(whole, slice.bounds.from + 2, "Group ");
    expect(slice.view.state.doc.toString()).toBe("- Group Alpha entry item ^b1 end");
    // After: nothing changes in the slice.
    type(whole, whole.state.doc.length, "Tail\n");
    expect(session.text.slice(slice.bounds.from, slice.bounds.to)).toBe(slice.view.state.doc.toString());
    // Undo through the shared history reaches the slice too.
    while (session.undo());
    expect(slice.view.state.doc.toString()).toBe("- Alpha item ^b1");
  });

  it("rejects a slice edit that splits the block, and detaches when the block is deleted", () => {
    const session = new NoteSession(new MemoryDisk(note));
    const whole = session.attach(document.body);
    const oneBlock = (text: string) => !/\n\s*\n/.test(text.trim());
    const slice = session.attachSlice(document.body, { from: sliceFrom, to: sliceTo }, oneBlock);
    type(slice.view, 7, "\n\nSecond block");
    expect(session.rejectedSplits).toBe(1);
    expect(whole.state.doc.toString()).toBe(note);
    whole.dispatch({ changes: { from: sliceFrom - 1, to: sliceTo + 1 } });
    expect(slice.detached()).toBe(true);
  });

  it("routes a nested embed's edits to its own note", () => {
    const noteB = "Before\n\n- Item with ![[C#^c1]] ^b1\n";
    const noteC = "C intro\n\nValue line ^c1\n";
    const sessionB = new NoteSession(new MemoryDisk(noteB));
    const sessionC = new NoteSession(new MemoryDisk(noteC));
    const bFrom = noteB.indexOf("- Item");
    const sliceB = sessionB.attachSlice(document.body, { from: bFrom, to: noteB.length - 1 });
    const cFrom = noteC.indexOf("Value");
    const sliceC = sessionC.attachSlice(document.body, { from: cFrom, to: noteC.length - 1 });
    type(sliceC.view, 0, "New ");
    expect(sessionC.text).toBe("C intro\n\nNew Value line ^c1\n");
    expect(sessionB.text).toBe(noteB);
    type(sliceB.view, 2, "An ");
    expect(sessionB.text).toBe("Before\n\n- An Item with ![[C#^c1]] ^b1\n");
    expect(sessionC.text).toBe("C intro\n\nNew Value line ^c1\n");
  });
});

describe("decoration rules (D23)", () => {
  const doc = "Alpha **bold** entry\n\n![[entry]]\n\nItem **strong** text\n";

  it("keeps embed widget DOM through unrelated edits (eq reuse)", () => {
    const view = new EditorView({
      parent: document.body,
      state: EditorState.create({ doc, extensions: spikeDecorations() }),
    });
    const before = widgetStats.created;
    const embed = view.dom.querySelector(".spike-embed");
    expect(embed).not.toBeNull();
    for (let i = 0; i < 20; i++) type(view, 0, "x");
    expect(widgetStats.created).toBe(before);
    expect(view.dom.querySelector(".spike-embed")).toBe(embed);
  });

  it("treats hidden markers as atomic ranges for cursor motion", () => {
    const view = new EditorView({
      parent: document.body,
      state: EditorState.create({ doc, extensions: [spikeDecorations(), EditorState.allowMultipleSelections.of(true)] }),
    });
    // The cursor is on line 5, so line 1's markers are hidden.
    view.dispatch({ selection: { anchor: doc.length - 2 } });
    const start = doc.indexOf("**bold");
    const atomic = view.state.facet(EditorView.atomicRanges).map((f) => f(view));
    let covered = false;
    for (const set of atomic) set.between(start, start + 2, (from, to) => void (covered ||= from === start && to === start + 2));
    expect(covered).toBe(true);
    // A second cursor just before the hidden marker steps over it (the main cursor stays
    // on line 5, so line 1's markers stay hidden).
    view.dispatch({
      selection: EditorSelection.create([EditorSelection.cursor(start), EditorSelection.cursor(doc.length - 2)], 1),
    });
    cursorCharRight(view);
    expect(view.state.selection.ranges[0]!.head).toBe(start + 2);
  });
});
