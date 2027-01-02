// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({
  layoutReadText: vi.fn(),
  layoutMakerEdit: vi.fn(),
  layoutRestoreText: vi.fn(),
  layoutCopy: vi.fn(),
  layoutDelete: vi.fn(),
  layoutUndelete: vi.fn(),
  layoutSaveText: vi.fn(),
  savedViewsList: vi.fn(),
}));
vi.mock("../../host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../host")>()),
  host: { ...(await importOriginal<typeof import("../../host")>()).host, ...hostMock },
}));

import { NOTE_MENU } from "../workspace/fallbackLayout";
import type { LayoutDocument, LayoutEdit } from "../../host";
import { setState, state } from "../../state/vault";
import { publishDeviceDockSizes, publishDeviceSplitWeights } from "../workspace/deviceSplitWeights";
import { Arrange } from "./Arrange";
import { forgetArrangeHistory } from "./arrangeHistory";
import { closeLookPanel, lookPanelFor } from "../looks/looks";
import { arrangeOpen, closeArrange, toggleArrange } from "./arrangeState";
import { applyArrange } from "./testLayout";

type Json = Record<string, unknown>;
interface Tabs { tabs: Array<{ kind: string }>; size?: number }

const ALPHA = {
  format: 2,
  id: "alpha",
  name: "Alpha",
  root: { type: "row", weights: [1, 1], children: [{ tabs: [{ kind: "file_tree" }] }, { tabs: [{ kind: "editor" }] }] },
};
/** The vault's layout files, as text by ID. */
let files: Map<string, string>;
const hashOf = (text: string) => `h${[...text].reduce((sum, char) => (sum * 31 + char.charCodeAt(0)) >>> 0, 7)}`;
const json = (id: string) => JSON.parse(files.get(id)!) as Json & { root: Json & Tabs & { children: Json[] }; docks: Record<string, Tabs> };
const documentOf = (id: string): LayoutDocument => {
  const text = files.get(id)!;
  const value = JSON.parse(text) as Json;
  const has = JSON.stringify(value).includes("\"kind\"");
  return {
    spec: {
      format: 2, id, name: (value.name as string | undefined) ?? null, docks: [],
      root: { node_type: "tabs", id: `${id}:/root`, panels: has ? [{ id: "p", name: "p", kind: "editor", follow_focus: false, raw: {} }] : [] },
    } as LayoutDocument["spec"],
    hash: hashOf(text), read_only: false, diagnostics: [], raw: value,
  } as LayoutDocument;
};
const check = (id: string, hash: string | null) => {
  if ((files.has(id) ? hashOf(files.get(id)!) : null) !== hash) throw new Error("layout changed on disk");
};

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
const names = () => [...root.querySelectorAll(".arrange-name")].map((name) => name.textContent);
const button = (label: string) =>
  [...root.querySelectorAll<HTMLButtonElement>("button")].find((candidate) => (candidate.getAttribute("aria-label") ?? candidate.textContent?.trim()) === label)!;
const off = (label: string) => button(label).getAttribute("aria-disabled") === "true";
const hint = () => root.querySelector("[role='status']")!.textContent;
const pointer = (type: string, x: number, y: number, shiftKey = false) =>
  new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: x, clientY: y, shiftKey });

const inGallery = (label: string) => [...root.querySelectorAll<HTMLButtonElement>(".piece-card, .look-card")].find((card) => card.lastElementChild!.textContent === label)!;
/** Presses a card or button and waits for what it does. */
const press = async (target: HTMLElement) => {
  target.click();
  await settle();
};
const draw = () => { if (button("Draw").getAttribute("aria-pressed") !== "true") button("Draw").click(); };
/** Opens what is behind "More" for the piece with this name on it. */
const openMore = async (name: string) => {
  const label = [...root.querySelectorAll<HTMLElement>(".arrange-name")].find((each) => each.textContent === name)!;
  if (!label.closest("[data-chosen]") || !root.querySelector(".arrange-pick")) await press(label);
  if (button("More").getAttribute("aria-pressed") !== "true") await press(button("More"));
};
/** Opens a row that is still folded. */
const unfold = async (label: string, within: Element = root) => {
  const row = [...within.querySelectorAll<HTMLButtonElement>(".arrange-fold-row > button")].find((each) => each.textContent === label)!;
  if (row.getAttribute("aria-expanded") !== "true") await press(row);
};
/** A piece over the window, made from the gallery. */
const float = async (label: string) => {
  await press(button("Add"));
  await press(button("More pieces"));
  await press(inGallery(label));
};

async function stroke(from: Element, points: Array<[number, number]>) {
  from.dispatchEvent(pointer("pointerdown", ...points[0]));
  points.slice(1).forEach(([x, y], index) => {
    const [px, py] = points[index];
    for (let step = 1; step <= 10; step += 1) {
      window.dispatchEvent(pointer("pointermove", px + (x - px) * step / 10, py + (y - py) * step / 10));
    }
  });
  window.dispatchEvent(pointer("pointerup", ...points[points.length - 1]));
  await settle();
}
const spaceAt = (index: number) => root.querySelectorAll(".arrange-space")[index];
/** What the core does with `set_hooks`. */
const named = (file: unknown, path: readonly (string | number)[], hooks: string[]) => {
  const node = path.reduce((value, key) => (value as Record<string | number, unknown>)[key], file) as { hooks?: string[] };
  if (hooks.length) node.hooks = hooks;
  else delete node.hooks;
  return file;
};
async function open(active: string | null) {
  setState("activeLayoutId", active);
  dispose = render(() => <Arrange />, root);
  await settle();
}

beforeEach(() => {
  files = new Map([["alpha", `${JSON.stringify(ALPHA, null, 2)}\n`]]);
  root = document.createElement("div");
  document.body.append(root);
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1200);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(800);
  setState("vaultKey", "vault-alpha");
  setState("readOnly", false);
  setState("layoutRegistry", { layouts: [documentOf("alpha")], diagnostics: [] });
  Object.values(hostMock).forEach((mock) => mock.mockReset());
  forgetArrangeHistory();
  hostMock.savedViewsList.mockResolvedValue({ views: [{ id: "topics", name: "Topics", kind: "board" }], diagnostics: [] });
  hostMock.layoutReadText.mockImplementation(async (id: string) => ({ text: files.get(id)!, hash: hashOf(files.get(id)!) }));
  hostMock.layoutMakerEdit.mockImplementation(async (request: { id: string; edit: LayoutEdit; expected_hash: string }) => {
    check(request.id, request.expected_hash);
    const before = files.get(request.id)!;
    const value = request.edit.op === "set_layout_name"
      ? { ...JSON.parse(before), name: request.edit.name }
      : request.edit.op === "set_hooks"
        ? named(JSON.parse(before), request.edit.node_path, request.edit.hooks)
        : applyArrange(JSON.parse(before), request.edit);
    const text = `${JSON.stringify(value, null, 2)}\n`;
    files.set(request.id, text);
    return { document: documentOf(request.id), text, previous_text: before, changed: text !== before, reapplied: false };
  });
  hostMock.layoutRestoreText.mockImplementation(async (request: { id: string; text: string; expected_hash: string }) => {
    check(request.id, request.expected_hash);
    files.set(request.id, request.text);
    return documentOf(request.id);
  });
  hostMock.layoutSaveText.mockImplementation(async (request: { id: string; raw_json: string; expected_hash: string | null }) => {
    check(request.id, request.expected_hash);
    files.set(request.id, request.raw_json);
    return documentOf(request.id);
  });
});

afterEach(async () => {
  dispose?.();
  dispose = undefined;
  await settle();
  root.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  publishDeviceDockSizes({});
  publishDeviceSplitWeights({});
  setState("vaultKey", null);
  setState("activeLayoutId", null);
  setState("layoutRegistry", null);
  closeArrange();
});

describe("Arrange", () => {
  it("divides a space where a line is drawn, and saves it", async () => {
    await open("alpha");
    expect(names()).toEqual(["FileTree", "NoteEditor"]);
    draw();
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    expect(names()).toEqual(["FileTree", "Choose", "NoteEditor"]);
    const saved = json("alpha").root.children[1] as unknown as { type: string; weights: number[] };
    expect(saved.type).toBe("column");
    expect(saved.weights[0]).toBeCloseTo(302 / 800, 5);
    expect(hint()).toContain("Divided");
  });

  it("divides into equal parts or a grid after a line, and changes its mind", async () => {
    await open("alpha");
    draw();
    await stroke(spaceAt(1), [[700, 20], [700, 700]]);
    const count = () => root.querySelectorAll(".arrange-space").length;
    expect(count()).toBe(3);
    await press(button("Divide into 3 equal parts"));
    expect(count()).toBe(4);
    await press(button("Divide both ways, into a grid"));
    expect(count()).toBe(5);
    await press(button("Divide into 2 equal parts"));
    expect(count()).toBe(3);
    // The next line can be drawn at once.
    await stroke(spaceAt(0), [[10, 400], [180, 400]]);
    expect(count()).toBe(4);
  });

  it("lays a piece over the window where a small box is drawn, and puts it in the window instead", async () => {
    await open("alpha");
    draw();
    const ring: Array<[number, number]> = [[600, 200], [760, 200], [760, 250], [600, 250], [601, 204]];
    await stroke(spaceAt(1), ring);
    expect(root.querySelectorAll(".arrange-space")).toHaveLength(2);
    expect(root.querySelector(".arrange-slot")).not.toBeNull();
    const names = [...root.querySelectorAll(".piece-card")].map((card) => card.lastElementChild!.textContent);
    expect(names).toHaveLength(6);
    expect(names).toContain("Button");
    await press(inGallery("Button"));
    expect(json("alpha").floating).toMatchObject([{ tabs: [{ kind: "buttons", form: "filled" }], width: 160, height: 50 }]);

    await stroke(spaceAt(1), [[600, 300], [900, 300], [900, 500], [600, 500], [601, 304]]);
    await press(button("In the window"));
    expect(root.querySelectorAll(".arrange-space").length).toBeGreaterThan(2);
    await press(button("Over the window"));
    expect(root.querySelectorAll(".arrange-space")).toHaveLength(2);
    expect(json("alpha").floating).toHaveLength(1);
  });

  it("fills a space from the gallery, with a saved view beside a built-in piece", async () => {
    await open("alpha");
    draw();
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    // An empty space asks what goes in it.
    await stroke(spaceAt(1), [[900, 100]]);
    expect(root.querySelector(".arrange-tray h2")!.textContent).toBe("What goes here?");
    await press(button("More pieces"));
    await press(inGallery("ProblemList"));
    expect(names()).toContain("ProblemList");
    await openMore("ProblemList");
    await press(button("Add a piece here"));
    await press(inGallery("Topics"));
    expect(names()).toContain("ProblemList + Topics");
    expect(JSON.stringify(json("alpha"))).toContain('{"kind":"board","name":"Topics","source":{"view":"topics"}}');
    await openMore("ProblemList + Topics");
    await unfold("ProblemList");
    await press(button("Take out ProblemList"));
    expect(names()).toContain("Topics");
  });

  it("has a space keep its width, and stretch again", async () => {
    await open("alpha");
    const keep = (axis: string) => [...root.querySelectorAll("label")].find((each) => each.textContent!.includes(`Keep this ${axis}`))?.querySelector("input");
    await openMore("FileTree");
    await unfold("Size and split");
    // It is as high as the window, so there is no height to keep.
    expect(keep("height")).toBeUndefined();
    const width = Number.parseFloat((spaceAt(0) as HTMLElement).style.width);
    await press(keep("width")!);
    expect(JSON.stringify(json("alpha"))).toContain(`"keep":{"width":${width}}`);
    await press(keep("width")!);
    expect(JSON.stringify(json("alpha"))).not.toContain('"keep"');
  });

  it("swaps two spaces when one is dropped onto the other", async () => {
    await open("alpha");
    await stroke(spaceAt(0), [[300, 400], [900, 400]]);
    expect(names().sort()).toEqual(["FileTree", "NoteEditor"]);
    expect((json("alpha").root.children[0] as unknown as Tabs).tabs[0].kind).toBe("editor");
    // The same with two presses.
    await press(root.querySelectorAll<HTMLElement>(".arrange-name")[0]);
    await press(button("Swap with another space"));
    await press(root.querySelectorAll<HTMLElement>(".arrange-name")[1]);
    expect((json("alpha").root.children[0] as unknown as Tabs).tabs[0].kind).toBe("file_tree");
  });

  it("moves a space beside another or to a side of the window, by dragging and by pressing", async () => {
    await open("alpha");
    const kinds = () => json("alpha").root.children.map((child) => (child as unknown as Tabs).tabs[0].kind);
    const drag = pointer("pointerdown", 100, 400);
    spaceAt(0).dispatchEvent(drag);
    window.dispatchEvent(pointer("pointermove", 1100, 400));
    window.dispatchEvent(pointer("pointermove", 1190, 400));
    // What it would do is said and shown before it is done.
    expect(hint()).toBe("Let go to put it on the right.");
    expect((spaceAt(0) as HTMLElement).style.left).toBe("600px");
    expect(kinds()).toEqual(["file_tree", "editor"]);
    window.dispatchEvent(pointer("pointerup", 1190, 400));
    await settle();
    expect(kinds()).toEqual(["editor", "file_tree"]);
    expect(hint()).toBe("FileTree is now on the right.");

    await press([...root.querySelectorAll<HTMLElement>(".arrange-name")].find((each) => each.textContent === "FileTree")!);
    await press(button("Move"));
    await press(button("Put it along the top"));
    expect(json("alpha").root.type).toBe("column");
    expect(kinds()).toEqual(["file_tree", "editor"]);
  });

  it("changes nothing when a dragged space is let go with Escape", async () => {
    await open("alpha");
    const before = files.get("alpha");
    spaceAt(0).dispatchEvent(pointer("pointerdown", 100, 400));
    window.dispatchEvent(pointer("pointermove", 1190, 400));
    root.querySelector(".arrange")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    window.dispatchEvent(pointer("pointerup", 1190, 400));
    await settle();
    expect(files.get("alpha")).toBe(before);
    expect((spaceAt(0) as HTMLElement).style.left).toBe("0px");
  });

  it("rubs out a line that is scribbled over, and undoes and redoes with exact text", async () => {
    await open("alpha");
    const before = files.get("alpha")!;
    draw();
    await stroke(spaceAt(0), [[550, 300], [650, 320], [550, 340], [650, 360], [550, 380]]);
    expect(names()).toHaveLength(1);
    const after = files.get("alpha")!;
    button("Undo").click();
    await settle();
    expect(files.get("alpha")).toBe(before);
    expect(names()).toEqual(["FileTree", "NoteEditor"]);
    button("Redo").click();
    await settle();
    expect(files.get("alpha")).toBe(after);
  });

  it("moves and rubs out a line with the keyboard", async () => {
    await open("alpha");
    const line = () => root.querySelector<HTMLElement>("[role='separator']")!;
    line().focus();
    for (let step = 0; step < 3; step += 1) line().dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", shiftKey: true, bubbles: true }));
    expect(line().getAttribute("aria-valuenow")).toBe("660");
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(hostMock.layoutMakerEdit).toHaveBeenCalledTimes(1);
    line().dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
    await settle();
    expect(names()).toHaveLength(1);
  });

  it("keeps a change made while the one before it is being written", async () => {
    await open("alpha");
    const write = hostMock.layoutMakerEdit.getMockImplementation()!;
    let release!: () => void;
    hostMock.layoutMakerEdit.mockImplementationOnce(async (request) => {
      await new Promise<void>((resolve) => { release = resolve; });
      return write(request);
    });
    draw();
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    draw();
    await stroke(spaceAt(0), [[100, 500], [590, 500]]);
    release();
    await settle();
    expect(hostMock.layoutMakerEdit).toHaveBeenCalledTimes(2);
    expect(json("alpha").root.children.map((child) => child.type)).toEqual(["column", "column"]);
  });

  it("starts from the sizes on screen, and Undo goes back to them", async () => {
    publishDeviceSplitWeights({ alpha: { "alpha:/root": { "alpha:/root/children/0": 1, "alpha:/root/children/1": 3 } } });
    const forgotten = vi.fn();
    window.addEventListener("workspace:forget-sizes", forgotten);
    await open("alpha");
    expect((spaceAt(0) as HTMLElement).style.width).toBe("300px");
    draw();
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    expect(forgotten).toHaveBeenCalled();
    window.removeEventListener("workspace:forget-sizes", forgotten);
    button("Undo").click();
    await settle();
    expect(names()).toEqual(["FileTree", "NoteEditor"]);
    expect((spaceAt(0) as HTMLElement).style.width).toBe("300px");
  });

  it("shows the fallback without writing, and the first change makes a layout", async () => {
    files.clear();
    setState("layoutRegistry", { layouts: [], diagnostics: [] });
    await open(null);
    expect(names()).toEqual(["FileTree", "NoteEditor", "ButtonGroup"]);
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();
    draw();
    await stroke(spaceAt(1), [[400, 500], [900, 500]]);
    expect([...files.keys()]).toEqual(["layout-1"]);
    expect(state.activeLayoutId).toBe("layout-1");
    expect(Object.keys(json("layout-1").docks)).toEqual(["left"]);
    expect(json("layout-1").root.children[0].type).toBe("column");
    button("Undo").click();
    await settle();
    expect(names()).toEqual(["FileTree", "NoteEditor", "ButtonGroup"]);
  });

  it("makes a new layout as one empty space, used once it shows something", async () => {
    await open("alpha");
    await press(button("Looks"));
    await press(button("More looks"));
    await press(inGallery("New layout"));
    expect(root.querySelector("h2")!.textContent).toBe("Draw a line to start");
    expect(state.activeLayoutId).toBe("alpha");
    await stroke(spaceAt(0), [[600, 400]]);
    await press(button("More pieces"));
    await press(inGallery("NoteEditor"));
    expect(state.activeLayoutId).toBe("layout-2");
  });

  it("reads the file again when it changed elsewhere, and writes nothing over it", async () => {
    await open("alpha");
    files.set("alpha", `${JSON.stringify({ ...ALPHA, root: { tabs: [{ kind: "diagnostics" }] } })}\n`);
    const theirs = files.get("alpha");
    draw();
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    expect(files.get("alpha")).toBe(theirs);
    expect(names()).toEqual(["ProblemList"]);
    expect(hint()).toContain("layout changed on disk");
  });

  it("changes nothing in a file that cannot be read", async () => {
    hostMock.layoutReadText.mockRejectedValue(new Error("not valid JSON"));
    await open("alpha");
    expect(root.querySelector("[role='alert']")!.textContent).toContain("nothing will be written");
    expect((["Add", "Draw"] as const).every((label) => button(label).disabled)).toBe(true);
  });

  it("puts the window back as it was when it opened, and Undo takes that back", async () => {
    await open("alpha");
    const before = files.get("alpha");
    expect(button("Put it back").disabled).toBe(true);
    draw();
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    await stroke(spaceAt(0), [[100, 500], [590, 500]]);
    const after = files.get("alpha");
    expect(after).not.toBe(before);
    await press(button("Put it back"));
    expect(files.get("alpha")).toBe(before);
    expect(names()).toEqual(["FileTree", "NoteEditor"]);
    await press(button("Undo"));
    expect(files.get("alpha")).toBe(after);
  });

  it("takes away the file the first change made when the built-in layout is put back", async () => {
    files.clear();
    setState("layoutRegistry", { layouts: [], diagnostics: [] });
    await open(null);
    draw();
    await stroke(spaceAt(1), [[400, 500], [900, 500]]);
    hostMock.layoutDelete.mockImplementation(async ({ id }: { id: string }) => { files.delete(id); return { deleted_as: `${id}.1` }; });
    await press(button("Put it back"));
    expect(state.activeLayoutId).toBeNull();
    expect(files.size).toBe(0);
    expect(button("Bring it back")).toBeDefined();
  });

  it("tries a look and goes back, and remembers none of it", async () => {
    await open("alpha");
    const before = files.get("alpha")!;
    const kinds = () => JSON.stringify(json("alpha").root).match(/"kind":"\w+"/g)!.map((kind) => kind.slice(8, -1));
    await press(button("Looks"));
    await press(inGallery("Other way round"));
    expect(kinds()).toEqual(["editor", "file_tree"]);
    await press(inGallery("With outline"));
    await settle();
    expect(kinds()).toEqual(["file_tree", "editor", "outline"]);
    await press(inGallery("Yours now"));
    await settle();
    expect(files.get("alpha")).toBe(before);
  });

  const done = async () => {
    dispose?.();
    dispose = undefined;
    await settle();
  };
  const startEmpty = async () => {
    await press(button("Looks"));
    await press(button("More looks"));
    await unfold("Change Alpha");
    await press(button("Start from an empty window"));
  };

  it("still undoes an empty start after Done, on the layout it emptied", async () => {
    const before = files.get("alpha")!;
    await open("alpha");
    await startEmpty();
    await done();
    expect(state.activeLayoutId).toBeNull();

    await open(state.activeLayoutId);
    // On the emptied layout, not on Fallback, which would name its spaces.
    expect(names()).toEqual([]);
    expect(off("Undo")).toBe(false);
    button("Undo").click();
    await settle();
    expect(files.get("alpha")).toBe(before);
    expect(state.activeLayoutId).toBe("alpha");

    await done();
    await open(state.activeLayoutId);
    expect(button("Redo")).toBeDefined();
  });

  it("drops the history of a file that was changed outside", async () => {
    await open("alpha");
    draw();
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    await done();
    const outside = `${JSON.stringify({ ...ALPHA, name: "Beta" }, null, 2)}\n`;
    files.set("alpha", outside);
    setState("layoutRegistry", { layouts: [documentOf("alpha")], diagnostics: [] });

    await open("alpha");
    expect(off("Undo")).toBe(true);
    expect(files.get("alpha")).toBe(outside);
  });

  it("goes between layouts without calling the other one changed", async () => {
    files.set("bravo", `${JSON.stringify({ format: 2, id: "bravo", name: "Bravo", root: { tabs: [{ kind: "diagnostics" }] } })}\n`);
    setState("layoutRegistry", { layouts: [documentOf("alpha"), documentOf("bravo")], diagnostics: [] });
    await open("alpha");
    await press(button("Looks"));
    await press(button("More looks"));
    await press(inGallery("Bravo"));
    expect(names()).toEqual(["ProblemList"]);
    expect(hint()).not.toContain("changed somewhere else");
    expect(state.activeLayoutId).toBe("bravo");
  });

  it("deletes a layout and brings it back", async () => {
    await open("alpha");
    const text = files.get("alpha")!;
    hostMock.layoutDelete.mockImplementation(async () => { files.delete("alpha"); return { deleted_as: "alpha.1" }; });
    hostMock.layoutUndelete.mockImplementation(async () => { files.set("alpha", text); return documentOf("alpha"); });
    await press(button("Looks"));
    await press(button("More looks"));
    await unfold("Change Alpha");
    await press(button("Delete this layout"));
    expect(state.activeLayoutId).toBeNull();
    expect(names()).toEqual(["FileTree", "NoteEditor", "ButtonGroup"]);
    button("Bring it back").click();
    await settle();
    expect(state.activeLayoutId).toBe("alpha");
    expect(names()).toEqual(["FileTree", "NoteEditor"]);
  });

  it("forgets the history of a layout that is deleted", async () => {
    await open("alpha");
    draw();
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    const text = files.get("alpha")!;
    hostMock.layoutDelete.mockImplementation(async () => { files.delete("alpha"); return { deleted_as: "alpha.1" }; });
    hostMock.layoutUndelete.mockImplementation(async () => { files.set("alpha", text); return documentOf("alpha"); });
    await press(button("Looks"));
    await press(button("More looks"));
    await unfold("Change Alpha");
    await press(button("Delete this layout"));
    button("Bring it back").click();
    await settle();
    expect(off("Undo")).toBe(true);
  });

  it("keeps saving after an Undo that had nothing left to write", async () => {
    await open("alpha");
    draw();
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    button("Undo").click();
    await settle();
    draw();
    await stroke(spaceAt(0), [[100, 500], [590, 500]]);
    expect(json("alpha").root.children[0].type).toBe("column");
  });

  it("puts a heading and buttons in a space, and says what they do", async () => {
    await open("alpha");
    const set = async (field: HTMLInputElement | HTMLSelectElement, value: string) => {
      field.value = value;
      field.dispatchEvent(new Event("change", { bubbles: true }));
      await settle();
    };
    await openMore("FileTree");
    await press(button("Add a piece here"));
    await press(inGallery("Heading"));
    await openMore("FileTree + Heading");
    await unfold("FileTree");
    await press(button("Take out FileTree"));
    await unfold("Heading");
    await set(root.querySelector<HTMLInputElement>(".arrange-field input")!, "Today");
    expect(names()[0]).toBe("Today");
    await press(button("Add a piece here"));
    await press(inGallery("ButtonGroup"));
    await openMore("Today + ButtonGroup");
    await unfold("ButtonGroup");
    await unfold("New note");
    await set(root.querySelector<HTMLSelectElement>(".arrange-entry select")!, "layout:alpha");
    await set(root.querySelector<HTMLInputElement>(".arrange-entry input")!, "Home");
    expect(json("alpha").root.children[0]).toEqual({ tabs: [
      { kind: "heading", text: "Today" },
      { kind: "buttons", items: [{ label: "Home", layout: "alpha" }] },
    ] });
    await press(button("Take out button 1"));
    expect(JSON.stringify(json("alpha"))).toContain('"items":[]');
  });

  it("shows one row for each button, opens one at a time, and puts them in another order", async () => {
    await open("alpha");
    await openMore("FileTree");
    const rows = () => [...root.querySelectorAll<HTMLElement>(".arrange-buttons > .arrange-entry")];
    const isOpen = () => rows().map((row) => row.querySelector("button")!.getAttribute("aria-expanded"));
    await press(rows()[1].querySelector("button")!);
    await press(button("Take out button 2"));
    await press(button("Add button"));
    // The new one is open to be set up.
    expect(isOpen()).toEqual(["false", "true"]);
    const icon = [...rows()[1].querySelectorAll<HTMLElement>(".arrange-icons button")].find((each) => each.getAttribute("aria-label") === "Plus")!;
    await press(icon);
    await press(rows()[0].querySelector("button")!);
    expect(isOpen()).toEqual(["true", "false"]);
    await press(rows()[0].querySelector("button")!);
    rows()[0].querySelector("button")!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", altKey: true, bubbles: true, cancelable: true }));
    await settle();
    const items = () => (JSON.parse(files.get("alpha")!.match(/"items":\s*(\[[^\]]*\])/)![1]) as { icon?: string }[]).map((each) => each.icon);
    expect(items()).toEqual(["plus", "new-note"]);
    // The same by dragging the handle of the first past the second.
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function rect(this: HTMLElement) {
      const at = rows().findIndex((row) => row.contains(this));
      return new DOMRect(0, Math.max(0, at) * 30, 200, 30);
    });
    rows()[0].querySelector(".arrange-grip")!.dispatchEvent(pointer("pointerdown", 5, 10));
    window.dispatchEvent(pointer("pointermove", 5, 45));
    window.dispatchEvent(pointer("pointerup", 5, 45));
    await settle();
    expect(items()).toEqual(["new-note", "plus"]);
  });

  it("changes the buttons beside the folder's name, starting from the app's own", async () => {
    await open("alpha");
    await openMore("FileTree");
    expect(files.get("alpha")).not.toContain('"items"');
    await press([...root.querySelectorAll<HTMLElement>(".arrange-entry button")][1]);
    await press(button("Take out button 2"));
    expect(JSON.stringify(json("alpha"))).toContain('{"kind":"file_tree","items":[{"icon":"new-note","command":"new-note"}]}');
  });

  it("changes the menu over a note, starting from the app's own", async () => {
    await open("alpha");
    await openMore("NoteEditor");
    await unfold("Menu over the note");
    const menu = () => JSON.parse(files.get("alpha")!.match(/"menu":\s*(\[[^\]]*\])/)![1]) as { command?: string; list?: string; line?: boolean }[];
    const rows = () => [...root.querySelectorAll<HTMLElement>(".arrange-entry .arrange-fold-row > button")];
    await press(rows()[0]);
    await press(button("Take out entry 1"));
    expect(menu()).toEqual(NOTE_MENU.slice(1));
    await press(rows()[1]);
    await press(button("Move entry 2 up"));
    expect(menu()[0]).toEqual(NOTE_MENU[2]);
    // It stays open where it went.
    const what = root.querySelector<HTMLSelectElement>(".arrange-entry select")!;
    what.value = "list:views";
    what.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    await press(root.querySelector<HTMLInputElement>(".arrange-entry input[type=checkbox]")!);
    expect(menu()[0]).toEqual({ list: "views", line: true });
  });

  it("gives a button an icon or a menu of its own", async () => {
    await open("alpha");
    await openMore("FileTree");
    await press(root.querySelector<HTMLElement>(".arrange-entry button")!);
    await press(root.querySelector<HTMLElement>(".arrange-icons [aria-label='More']")!);
    const what = root.querySelector<HTMLSelectElement>(".arrange-entry select")!;
    what.value = "menu:";
    what.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    await unfold("In its menu");
    await press(button("Add entry"));
    const text = JSON.stringify(json("alpha"));
    expect(text).toContain('{"icon":"more","menu":[{"command":"new-note"}]}');
  });

  it("chooses where a note keeps its properties", async () => {
    await open("alpha");
    await openMore("NoteEditor");
    const place = (label: string) => root.querySelector<HTMLButtonElement>(`.arrange-places [aria-label="${label}"]`)!;
    expect(place("Behind an icon").getAttribute("aria-pressed")).toBe("true");
    place("Along the bottom").click();
    await settle();
    expect(JSON.stringify(json("alpha"))).toContain('{"kind":"editor","properties":"strip"}');
    expect(place("Along the bottom").getAttribute("aria-pressed")).toBe("true");
    expect(root.querySelector(".arrange-places legend")!.textContent).toBe("Properties of a note: along the bottom");
    // The usual place is not written.
    place("Behind an icon").click();
    await settle();
    expect(files.get("alpha")).not.toContain('"properties"');
  });

  it("keeps the size of a space drawn too thin to stretch", async () => {
    await open("alpha");
    draw();
    await stroke(spaceAt(1), [[610, 50], [1190, 50]]);
    expect(JSON.stringify(json("alpha").root)).toContain('"keep":{"height":50}');
  });

  it("styles a line, and undoes it", async () => {
    await open("alpha");
    const line = root.querySelector<HTMLElement>(".arrange-line")!;
    line.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await press(button("Thickness, style and color"));
    const style = root.querySelector<HTMLSelectElement>("#arrange-line-style")!;
    style.value = "dashed";
    style.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    const thick = root.querySelector<HTMLInputElement>(".arrange-panel input[type='number']")!;
    thick.value = "4";
    thick.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(JSON.stringify(json("alpha"))).toContain('"line":{"style":"dashed","width":4}');
    expect(root.querySelector<HTMLElement>(".arrange-line")!.style.getPropertyValue("--line-width")).toBe("4px");
    expect(root.querySelector<HTMLElement>(".arrange-line")!.style.height).not.toBe("");
    button("Undo").click();
    await settle();
    button("Undo").click();
    await settle();
    expect(files.get("alpha")).not.toContain('"line"');
  });

  it("gives a space names for the person's own CSS, and takes them away", async () => {
    await open("alpha");
    await openMore("NoteEditor");
    await unfold("CSS names");
    const field = () => root.querySelector<HTMLInputElement>("input[aria-label='Names for your CSS']")!;
    const type = async (text: string) => {
      field().value = text;
      field().dispatchEvent(new Event("change", { bubbles: true }));
      await settle();
    };
    const node = () => json("alpha").root.children[1] as unknown as { hooks?: string[] };
    await type("alpha, bravo  alpha");
    expect(node().hooks).toEqual(["alpha", "bravo"]);
    expect(field().value).toBe("alpha bravo");
    await type("alpha Not.one");
    expect(node().hooks).toEqual(["alpha", "bravo"]);
    expect(field().value).toBe("alpha bravo");
    expect(hint()).toContain("lowercase");
    button("Undo").click();
    await settle();
    expect(node().hooks).toBeUndefined();
    // Reading the file again draws the plan afresh, so the panel is opened again.
    button("Redo").click();
    await settle();
    expect(node().hooks).toEqual(["alpha", "bravo"]);
    await openMore("NoteEditor");
    await unfold("CSS names");
    expect(field().value).toBe("alpha bravo");
    await type("");
    expect(node().hooks).toBeUndefined();
  });

  it("goes back to the window to style a space", async () => {
    toggleArrange();
    await open("alpha");
    (root.querySelectorAll<HTMLElement>("[data-name]")[1]).click();
    button("Text, color and border").click();
    await settle();
    expect(arrangeOpen()).toBe(false);
    expect(lookPanelFor()).toMatchObject({ kind: "space", layout: "alpha", id: expect.stringMatching(/^alpha:\/(root|docks)\b/) });
    closeLookPanel();
  });

  it("floats what a space holds, moves and sizes it, and puts it back", async () => {
    await open("alpha");
    await openMore("FileTree");
    await press(button("Float over the window"));

    // The other space takes the room, and the piece lies where its space was.
    expect(json("alpha").root).toEqual({ tabs: [{ kind: "editor" }] });
    expect(json("alpha").floating).toEqual([{ tabs: [{ kind: "file_tree" }], x: 12, y: 12, width: 576, height: 776, anchor: "top-left" }]);

    const piece = () => root.querySelector<HTMLElement>(".arrange-float")!;
    await stroke(piece().querySelector(".arrange-corner")!, [[588, 788], [312, 212]]);
    expect(json("alpha").floating).toMatchObject([{ width: 300, height: 200 }]);
    // Dropped near the far corner, it is measured from there.
    await stroke(piece(), [[20, 20], [896, 586]]);
    expect(json("alpha").floating).toMatchObject([{ x: 12, y: 22, anchor: "bottom-right" }]);

    piece().querySelector(".arrange-name")!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", shiftKey: true, bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(json("alpha").floating).toMatchObject([{ x: 32 }]);

    piece().dispatchEvent(pointer("pointerdown", 900, 600));
    window.dispatchEvent(pointer("pointerup", 900, 600));
    await settle();
    await openMore("FileTree");
    await press(button("Put into the space under it"));
    expect(json("alpha").floating).toBeUndefined();
    expect(json("alpha").root).toEqual({ tabs: [{ kind: "editor" }, { kind: "file_tree" }] });
  });

  it("lays a new piece over the window, and gives it a frame", async () => {
    await open("alpha");
    await float("Heading");
    const piece = { tabs: [{ kind: "heading", text: "Heading" }], x: 440, y: 364, width: 320, height: 72, anchor: "top-left" };
    expect(json("alpha").floating).toEqual([{ ...piece, bare: true }]);
    await openMore("Heading");
    await unfold("Place and size");
    await press([...root.querySelectorAll("label")].find((each) => each.textContent!.includes("Frame and background"))!.querySelector("input")!);
    expect(json("alpha").floating).toEqual([piece]);

    await press(button("Remove this piece"));
    expect(json("alpha").floating).toBeUndefined();
  });

  it("puts a piece from the gallery where it is dropped", async () => {
    await open("alpha");
    const drop = async (label: string, to: [number, number]) => {
      await press(button("Add"));
      await press(button("More pieces"));
      const card = inGallery(label);
      await stroke(card, [[600, 700], to]);
    };
    await drop("OutlineTree", [1195, 400]);
    expect(names()).toEqual(["FileTree", "NoteEditor", "OutlineTree"]);
    // A piece that is words or a drawing lies over the window, with its middle under the pointer.
    await drop("Shape", [300, 300]);
    expect(json("alpha").floating).toMatchObject([{ tabs: [{ kind: "ornament" }], x: 240, y: 240 }]);
    // Anything else dropped on a full space becomes a tab of it.
    await drop("TagGroup", [200, 400]);
    expect(names()).toContain("FileTree + TagGroup");
  });

  it("finds a piece by its name, its group and the word on its tab", async () => {
    await open("alpha");
    await press(button("Add"));
    expect(root.querySelectorAll(".piece-card").length).toBe(6);
    await press(button("More pieces"));
    const found = (words: string) => {
      const field = root.querySelector<HTMLInputElement>("input[type=search]")!;
      field.value = words;
      field.dispatchEvent(new Event("input", { bubbles: true }));
      return [...root.querySelectorAll(".piece-card")].map((card) => card.lastElementChild!.textContent);
    };
    expect(found("buttong")).toEqual(["ButtonGroup"]);
    expect(found("media")).toEqual(["Image", "Shape"]);
    expect(found("files")).toEqual(["FileTree"]);
    expect(found("zzz")).toEqual([]);
    expect(root.querySelector(".arrange-tray")!.textContent).toContain("No piece has that name.");
  });

  it("says what a text, a line and an ornament show", async () => {
    await open("alpha");
    const panel = () => root.querySelector<HTMLElement>(".arrange-panel")!;
    const change = async (field: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement, value: string) => {
      field.value = value;
      field.dispatchEvent(new Event("change", { bubbles: true }));
      await settle();
    };
    const another = async (label: string, to: string) => {
      await openMore(to);
      await press(button("Add a piece here"));
      await press(inGallery(label));
    };
    await float("Text");
    await openMore("Text");
    await change(panel().querySelector("textarea")!, "Alpha");
    await another("Separator", "Alpha");
    await openMore("Alpha + Separator");
    await unfold("Separator", panel());
    await change(panel().querySelector<HTMLSelectElement>("select:not([id])")!, "double");
    await another("Shape", "Alpha + Separator");
    await openMore("Alpha + Separator + Starburst");
    await unfold("Starburst", panel());
    await press(panel().querySelector<HTMLButtonElement>('[aria-label="Curl"]')!);
    expect(json("alpha").floating).toMatchObject([{
      tabs: [{ kind: "text", text: "Alpha" }, { kind: "line", line: { style: "double" } }, { kind: "ornament", ornament: "curl" }],
    }]);
  });

  it("adds the small pieces, and turns one into another of its kind", async () => {
    await open("alpha");
    const panel = () => root.querySelector<HTMLElement>(".arrange-panel")!;
    const change = async (label: string, value: string) => {
      const field = [...panel().querySelectorAll("label")].find((each) => each.querySelector("span")?.textContent?.startsWith(label))!
        .querySelector<HTMLInputElement>("input, select, textarea")!;
      field.value = value;
      field.dispatchEvent(new Event("change", { bubbles: true }));
      await settle();
    };
    await float("TextField");
    await openMore("TextField");
    await change("Property", "state");
    await openMore("state");
    await change("Shown as", "select");
    await change("Choices", "open\n\n done ");
    expect(json("alpha").floating).toMatchObject([{ tabs: [{ kind: "property", property: "state", form: "select", options: ["open", "done"] }] }]);
    await press(button("Undo"));
    expect((json("alpha").floating as { tabs: Record<string, unknown>[] }[])[0].tabs[0]).not.toHaveProperty("options");
  });

  it("picks several pieces, groups them, moves them as one, and copies them with the keys", async () => {
    await open("alpha");
    await float("Shape");
    await float("Shape");
    const arrange = () => root.querySelector<HTMLElement>(".arrange")!;
    const pieces = () => [...root.querySelectorAll<HTMLElement>(".arrange-float")];
    const press = async (key: string, more: KeyboardEventInit = {}, on: Element = arrange()) => {
      on.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more }));
      await new Promise((resolve) => setTimeout(resolve, 300));
    };
    const tool = async (label: string) => {
      if (!root.querySelector(".arrange-tools")) button("More").click();
      root.querySelector<HTMLButtonElement>(`.arrange-tools [aria-label^="${label}"]`)!.click();
      await settle();
    };
    const places = () => (json("alpha").floating as { x: number; y: number; group?: number }[]).map(({ x, y, group }) => [x, y, group]);

    await press("a", { ctrlKey: true });
    expect(pieces().map((piece) => piece.hasAttribute("data-chosen"))).toEqual([true, true]);
    await press("g", { ctrlKey: true });
    // The second lies a step aside. It is past the middle, so it is measured from the far corner.
    expect(places()).toEqual([[540, 340, 1], [516, 316, 1]]);
    // One arrow moves the whole group.
    await press("ArrowLeft", { shiftKey: true }, pieces()[0].querySelector(".arrange-name")!);
    expect(places()).toEqual([[520, 340, 1], [536, 316, 1]]);
    await tool("Line up left sides");
    expect(places()).toEqual([[0, 340, 1], [24, 316, 1]]);

    await press("d", { ctrlKey: true });
    // The copies are lower than the middle of the window, so they are measured from the bottom.
    expect(places()).toEqual([[0, 340, 1], [24, 316, 1], [16, 324, 2], [40, 300, 2]]);
    await press("g", { ctrlKey: true, shiftKey: true });
    expect(places().map(([, , group]) => group)).toEqual([1, 1, undefined, undefined]);
    await tool("Remove");
    expect(places()).toHaveLength(2);
    await press("z", { ctrlKey: true });
    expect(places()).toHaveLength(4);
  });

  it("locks a piece where it is, hides it, and brings it back from the list", async () => {
    await open("alpha");
    await float("Shape");
    const arrange = () => root.querySelector<HTMLElement>(".arrange")!;
    const pieces = () => [...root.querySelectorAll<HTMLElement>(".arrange-float")];
    const press = async (key: string, more: KeyboardEventInit = {}, on: Element = arrange()) => {
      on.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more }));
      await new Promise((resolve) => setTimeout(resolve, 300));
    };
    const labelled = async (label: string) => {
      root.querySelector<HTMLButtonElement>(`button[aria-label^="${label}"]`)!.click();
      await settle();
    };
    const saved = () => (json("alpha").floating as { x: number; locked?: boolean; hidden?: boolean }[])[0];

    await press("a", { ctrlKey: true });
    await press("l", { ctrlKey: true, shiftKey: true });
    expect(saved().locked).toBe(true);
    expect(pieces()[0].hasAttribute("data-locked")).toBe(true);
    expect(pieces()[0].querySelector(".arrange-corner")).toBeNull();
    // Neither a key, a drag nor Delete takes it anywhere.
    const name = () => pieces()[0].querySelector(".arrange-name")!;
    await press("ArrowLeft", {}, name());
    expect(hint()).toContain("locked");
    await stroke(pieces()[0], [[560, 350], [200, 200]]);
    await press("Delete", {}, name());
    expect(saved()).toMatchObject({ x: 540, locked: true });

    await press("l", { ctrlKey: true, shiftKey: true });
    expect(saved().locked).toBeUndefined();
    await press("h", { ctrlKey: true, shiftKey: true });
    expect(saved().hidden).toBe(true);
    expect(pieces()).toHaveLength(0);

    await labelled("List of pieces");
    await labelled("Show Starburst");
    expect(saved().hidden).toBeUndefined();
    expect(pieces()).toHaveLength(1);
    // The list stays open, so that the next can be done from it.
    await labelled("Lock Starburst");
    expect(saved().locked).toBe(true);
    expect(root.querySelector(".arrange-list")).not.toBeNull();
    await press("Escape");
    expect(root.querySelector(".arrange-list")).toBeNull();
  });

  it("sizes a piece from any side, and takes its place and size as numbers", async () => {
    await open("alpha");
    await float("Shape");
    const piece = () => root.querySelector<HTMLElement>(".arrange-float")!;
    const saved = () => (json("alpha").floating as { x: number; y: number; width: number; height: number; anchor: string }[])[0];
    const before = saved();
    expect([...piece().querySelectorAll(".arrange-edge")].map((edge) => edge.getAttribute("data-edge"))).toEqual(["n", "e", "s", "w", "ne", "se", "sw", "nw"]);

    // Pulled from the left, the right side stays where it was.
    await stroke(piece().querySelector('[data-edge="w"]')!, [[540, 400], [440, 400]]);
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(saved().width).toBe(before.width + 100);
    expect(saved().x).toBe(before.x - 100);

    await press(piece().querySelector<HTMLElement>(".arrange-name")!);
    await press(button("More"));
    await unfold("Place and size");
    const field = (label: string) => [...root.querySelectorAll<HTMLLabelElement>(".arrange-rect label")].find((each) => each.textContent === label)!.querySelector("input")!;
    const type = async (label: string, value: string) => {
      field(label).value = value;
      field(label).dispatchEvent(new Event("change", { bubbles: true }));
      await new Promise((resolve) => setTimeout(resolve, 300));
    };
    await type("Left", "10");
    await type("Top", "20");
    await type("Width", "300");
    expect(saved()).toMatchObject({ x: 10, y: 20, width: 300, anchor: "top-left" });
    // No size is under the least, and the box says what was kept.
    await type("Height", "1");
    expect(saved().height).toBe(16);
    expect(field("Height").value).toBe("16");
  });

  it("undoes twice when Undo is pressed twice before the first is written", async () => {
    await open("alpha");
    await float("Shape");
    const first = files.get("alpha")!;
    await float("Shape");
    expect(json("alpha").floating).toHaveLength(2);

    const press = () => root.querySelector(".arrange")!.dispatchEvent(new KeyboardEvent("keydown", { key: "z", ctrlKey: true, bubbles: true, cancelable: true }));
    press();
    press();
    await new Promise((resolve) => setTimeout(resolve, 100));

    expect(first).not.toBe(files.get("alpha"));
    expect(json("alpha").floating).toBeUndefined();
    expect(hint()).toBe("Undone.");
  });

  it("starts with a few things to do, and keeps the rest behind More", async () => {
    await open("alpha");
    const shown = () => [...root.querySelectorAll<HTMLElement>("button, input, select, textarea")].filter((each) => !each.closest(".arrange-name")).map((each) => each.getAttribute("aria-label") ?? each.textContent!.trim());
    expect(shown()).toEqual(["Add", "Looks", "Draw", "Undo", "Put it back", "Done"]);
    for (const name of ["FileTree", "NoteEditor"]) {
      await press([...root.querySelectorAll<HTMLElement>(".arrange-name")].find((each) => each.textContent === name)!);
      expect([...root.querySelectorAll(".arrange-pick button")].map((each) => each.textContent)).toEqual(["Move", "Swap", "Look", "Remove", "More"]);
    }
    await openMore("FileTree");
    // Everything else starts as rows, one line each.
    expect(root.querySelectorAll(".arrange-panel :is(button, input, select, textarea)").length).toBeLessThanOrEqual(10);
    expect(root.querySelector(".arrange-panel :is(select, input)")).toBeNull();
  });

  it("sets up how a piece moves, and goes from there to what else there is", async () => {
    const MOTION = "Motion: how it appears and moves";
    await open("alpha");
    await float("Shape");
    await press(button(MOTION));
    await press(inGallery("Grow"));
    const shape = () => (json("alpha") as unknown as { floating: { tabs: Record<string, unknown>[] }[] }).floating[0]!.tabs[0]!;
    expect(shape().motion).toEqual({ steps: [{ on: "show", change: { size: 0.6, opacity: 0 }, time: 0.7, ease: "spring" }] });
    await press(button("More"));
    expect(root.querySelector(".arrange-motion")).toBeNull();
    expect(root.querySelector(".arrange-panel")).not.toBeNull();
    await press(button(MOTION));
    await press(inGallery("None"));
    expect(shape()).not.toHaveProperty("motion");
    // A note has nothing that moves.
    await press(root.querySelector<HTMLElement>("[data-name]")!);
    expect(button(MOTION)).toBeUndefined();
  });

  it("puts each new piece a step aside from the ones already there", async () => {
    await open("alpha");
    for (let count = 0; count < 3; count += 1) {
      await float("Shape");
    }
    const places = [...root.querySelectorAll<HTMLElement>(".arrange-float")].map((piece) => `${piece.style.left} ${piece.style.top}`);
    expect(places).toEqual(["540px 340px", "564px 364px", "588px 388px"]);
  });

  it("says on the help line what is picked", async () => {
    await open("alpha");
    await float("Shape");
    await float("Shape");
    const press = async (key: string, more: KeyboardEventInit = {}) => {
      root.querySelector(".arrange")!.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more }));
      await settle();
    };
    await press("Escape");
    await press("a", { ctrlKey: true });
    expect(hint()).toContain("2 pieces picked");
    await press("l", { ctrlKey: true, shiftKey: true });
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(hint()).toContain("Locked.");
    // Picking again says what is picked now, not what was done before.
    await press("Escape");
    await press("a", { ctrlKey: true });
    expect(hint()).toContain("These pieces are locked");
  });

  it("names a tab and says whether it follows the open note", async () => {
    await open("alpha");
    await openMore("NoteEditor");
    await unfold("Tab");
    const named = () => root.querySelector<HTMLInputElement>(".arrange-panel input[type='text']")!;
    const follow = () => root.querySelector<HTMLInputElement>(".arrange-panel input[type='checkbox']")!;
    const note = () => (json("alpha").root.children[1] as unknown as Tabs).tabs[0];

    expect(named().placeholder).toBe("Note");
    named().value = "Entry";
    named().dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(note()).toEqual({ kind: "editor", name: "Entry" });
    expect(names()).toEqual(["FileTree", "Entry"]);

    expect(follow().checked).toBe(false);
    follow().click();
    await settle();
    expect(note()).toEqual({ kind: "editor", name: "Entry", follow_focus: true });

    named().value = "";
    named().dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(note()).toEqual({ kind: "editor", follow_focus: true });
  });

  it("opens the layout's file in the JSON editor from its menu", async () => {
    const asked = vi.fn();
    window.addEventListener("workspace:layout-edit", asked);
    await open("alpha");
    await press(button("Looks"));
    await press(button("More looks"));
    await unfold("Change Alpha");
    await press(button("Edit as JSON"));
    window.removeEventListener("workspace:layout-edit", asked);
    expect(asked.mock.calls.map(([event]) => (event as CustomEvent).detail)).toEqual([{ layoutId: "alpha" }]);
  });

  it("keeps its keys after a panel closes and leaves the page holding the focus", async () => {
    await open("alpha");
    await float("Shape");
    const press = async (key: string, more: KeyboardEventInit = {}) => {
      (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more }));
      await new Promise((resolve) => setTimeout(resolve, 300));
    };
    await press("Escape");
    (document.activeElement as HTMLElement).blur();
    await press("z", { ctrlKey: true });
    expect(root.querySelectorAll(".arrange-float")).toHaveLength(0);
  });

  it("opens and closes from one command", () => {
    toggleArrange();
    expect(arrangeOpen()).toBe(true);
    toggleArrange();
    expect(arrangeOpen()).toBe(false);
  });
});
