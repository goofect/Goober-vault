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
    expect(names()).toEqual(["Files", "Note"]);
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    expect(names()).toEqual(["Files", "Choose", "Note"]);
    const saved = json("alpha").root.children[1] as unknown as { type: string; weights: number[] };
    expect(saved.type).toBe("column");
    expect(saved.weights[0]).toBeCloseTo(302 / 800, 5);
    expect(hint()).toContain("Divided");
  });

  it("fills a space from its panel, with a saved view beside a built-in panel", async () => {
    await open("alpha");
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    await stroke(spaceAt(1), [[900, 100]]);
    button("Problems").click();
    await settle();
    expect(button("Problems").getAttribute("aria-pressed")).toBe("true");
    button("Topics").click();
    await settle();
    expect(names()).toContain("Problems + Topics");
    expect(JSON.stringify(json("alpha"))).toContain('{"kind":"board","name":"Topics","source":{"view":"topics"}}');
    button("Problems").click();
    await settle();
    expect(names()).toContain("Topics");
  });

  it("has a space keep its width, and stretch again", async () => {
    await open("alpha");
    const keep = (axis: string) => button(`Keep this ${axis} when the window changes size`);
    await stroke(spaceAt(0), [[20, 400]]);
    // It is as high as the window, so there is no height to keep.
    expect(keep("height")).toBeUndefined();
    const width = Number.parseFloat((spaceAt(0) as HTMLElement).style.width);
    keep("width").click();
    await settle();
    expect(JSON.stringify(json("alpha"))).toContain(`"keep":{"width":${width}}`);
    keep("width").click();
    await settle();
    expect(JSON.stringify(json("alpha"))).not.toContain('"keep"');
  });

  it("swaps two spaces when a name is dragged onto the other", async () => {
    await open("alpha");
    await stroke(root.querySelectorAll(".arrange-name")[0], [[300, 400], [900, 400]]);
    expect(names()).toEqual(["Note", "Files"]);
    expect((json("alpha").root.children[0] as unknown as Tabs).tabs[0].kind).toBe("editor");
  });

  it("rubs out a line that is scribbled over, and undoes and redoes with exact text", async () => {
    await open("alpha");
    const before = files.get("alpha")!;
    await stroke(spaceAt(0), [[550, 300], [650, 320], [550, 340], [650, 360], [550, 380]]);
    expect(names()).toHaveLength(1);
    const after = files.get("alpha")!;
    button("Undo").click();
    await settle();
    expect(files.get("alpha")).toBe(before);
    expect(names()).toEqual(["Files", "Note"]);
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
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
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
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    expect(forgotten).toHaveBeenCalled();
    window.removeEventListener("workspace:forget-sizes", forgotten);
    button("Undo").click();
    await settle();
    expect(names()).toEqual(["Files", "Note"]);
    expect((spaceAt(0) as HTMLElement).style.width).toBe("300px");
  });

  it("shows the fallback without writing, and the first change makes a layout", async () => {
    files.clear();
    setState("layoutRegistry", { layouts: [], diagnostics: [] });
    await open(null);
    expect(names()).toEqual(["Files", "Note", "Buttons"]);
    expect(hostMock.layoutSaveText).not.toHaveBeenCalled();
    await stroke(spaceAt(1), [[400, 500], [900, 500]]);
    expect([...files.keys()]).toEqual(["layout-1"]);
    expect(state.activeLayoutId).toBe("layout-1");
    expect(Object.keys(json("layout-1").docks)).toEqual(["left"]);
    expect(json("layout-1").root.children[0].type).toBe("column");
    button("Undo").click();
    await settle();
    expect(names()).toEqual(["Files", "Note", "Buttons"]);
  });

  it("makes a new layout as one empty space, used once it shows something", async () => {
    await open("alpha");
    button("New layout").click();
    await settle();
    expect(root.querySelector("h2")!.textContent).toBe("Draw a line to start");
    expect(state.activeLayoutId).toBe("alpha");
    await stroke(spaceAt(0), [[600, 400]]);
    button("Note").click();
    await settle();
    expect(state.activeLayoutId).toBe("layout-2");
  });

  it("reads the file again when it changed elsewhere, and writes nothing over it", async () => {
    await open("alpha");
    files.set("alpha", `${JSON.stringify({ ...ALPHA, root: { tabs: [{ kind: "diagnostics" }] } })}\n`);
    const theirs = files.get("alpha");
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    expect(files.get("alpha")).toBe(theirs);
    expect(names()).toEqual(["Problems"]);
    expect(hint()).toContain("layout changed on disk");
  });

  it("changes nothing in a file that cannot be read", async () => {
    hostMock.layoutReadText.mockRejectedValue(new Error("not valid JSON"));
    await open("alpha");
    expect(root.querySelector("[role='alert']")!.textContent).toContain("nothing will be written");
    expect(off("Start over")).toBe(true);
  });

  it("starts over only on a second press", async () => {
    await open("alpha");
    const before = files.get("alpha");
    button("Start over").click();
    await settle();
    expect(files.get("alpha")).toBe(before);
    expect(hint()).toContain("Press Start over again");
    button("Start over").click();
    await settle();
    expect(files.get("alpha")).not.toBe(before);
  });

  const done = async () => {
    dispose?.();
    dispose = undefined;
    await settle();
  };
  const startOver = async () => {
    button("Start over").click();
    button("Start over").click();
    await settle();
  };

  it("still undoes Start over after Done, on the layout it emptied", async () => {
    const before = files.get("alpha")!;
    await open("alpha");
    await startOver();
    await done();
    expect(state.activeLayoutId).toBeNull();

    await open(state.activeLayoutId);
    // On the emptied layout, not on Fallback, which would name its spaces.
    expect(button("Alpha")).toBeDefined();
    expect(names()).toEqual([]);
    expect(off("Undo")).toBe(false);
    button("Undo").click();
    await settle();
    expect(files.get("alpha")).toBe(before);
    expect(state.activeLayoutId).toBe("alpha");

    await done();
    await open(state.activeLayoutId);
    expect(off("Redo")).toBe(false);
  });

  it("drops the history of a file that was changed outside", async () => {
    await open("alpha");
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
    button("Bravo").click();
    await settle();
    expect(names()).toEqual(["Problems"]);
    expect(hint()).not.toContain("changed outside");
    expect(state.activeLayoutId).toBe("bravo");
  });

  it("deletes a layout and brings it back", async () => {
    await open("alpha");
    const text = files.get("alpha")!;
    hostMock.layoutDelete.mockImplementation(async () => { files.delete("alpha"); return { deleted_as: "alpha.1" }; });
    hostMock.layoutUndelete.mockImplementation(async () => { files.set("alpha", text); return documentOf("alpha"); });
    button("Alpha").click();
    button("Delete this layout").click();
    await settle();
    expect(state.activeLayoutId).toBeNull();
    expect(names()).toEqual(["Files", "Note", "Buttons"]);
    button("Bring it back").click();
    await settle();
    expect(state.activeLayoutId).toBe("alpha");
    expect(names()).toEqual(["Files", "Note"]);
  });

  it("forgets the history of a layout that is deleted", async () => {
    await open("alpha");
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    const text = files.get("alpha")!;
    hostMock.layoutDelete.mockImplementation(async () => { files.delete("alpha"); return { deleted_as: "alpha.1" }; });
    hostMock.layoutUndelete.mockImplementation(async () => { files.set("alpha", text); return documentOf("alpha"); });
    button("Alpha").click();
    button("Delete this layout").click();
    await settle();
    button("Bring it back").click();
    await settle();
    expect(off("Undo")).toBe(true);
  });

  it("keeps saving after an Undo that had nothing left to write", async () => {
    await open("alpha");
    await stroke(spaceAt(1), [[900, 300], [1190, 302]]);
    button("Undo").click();
    await settle();
    await stroke(spaceAt(0), [[100, 500], [590, 500]]);
    expect(json("alpha").root.children[0].type).toBe("column");
  });

  it("puts a heading and buttons in a space, and says what they do", async () => {
    await open("alpha");
    const pick = async (label: string) => {
      button(label).click();
      await settle();
    };
    const set = async (field: HTMLInputElement | HTMLSelectElement, value: string) => {
      field.value = value;
      field.dispatchEvent(new Event("change", { bubbles: true }));
      await settle();
    };
    root.querySelector<HTMLElement>(".arrange-name")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    if (!root.querySelector(".arrange-panel")) { root.querySelector<HTMLElement>(".arrange-name")!.click(); await settle(); }
    await pick("Files");
    await pick("Heading");
    await set(root.querySelector<HTMLInputElement>(".arrange-field input")!, "Today");
    expect(names()[0]).toBe("Today");
    await pick("Buttons");
    button("Add a button").click();
    await settle();
    await set(root.querySelector<HTMLSelectElement>(".arrange-buttons select")!, "layout:alpha");
    await set(root.querySelector<HTMLInputElement>(".arrange-buttons input")!, "Home");
    expect(json("alpha").root.children[0]).toEqual({ tabs: [
      { kind: "heading", text: "Today" },
      { kind: "buttons", items: [{ label: "Home", layout: "alpha" }] },
    ] });
    root.querySelector<HTMLButtonElement>("[aria-label='Take out button 1']")!.click();
    await settle();
    expect(JSON.stringify(json("alpha"))).toContain('"items":[]');
  });

  it("changes the buttons beside the folder's name, starting from the app's own", async () => {
    await open("alpha");
    [...root.querySelectorAll<HTMLElement>(".arrange-name")].find((each) => each.textContent === "Files")!.click();
    await settle();
    expect(root.querySelector(".arrange-buttons legend")!.textContent).toBe("Buttons beside the folder's name");
    expect(files.get("alpha")).not.toContain('"items"');
    button("Take out button 2").click();
    await settle();
    expect(JSON.stringify(json("alpha"))).toContain('{"kind":"file_tree","items":[{"icon":"new-note","command":"new-note"}]}');
  });

  it("changes the menu over a note, starting from the app's own", async () => {
    await open("alpha");
    [...root.querySelectorAll<HTMLElement>(".arrange-name")].find((each) => each.textContent === "Note")!.click();
    await settle();
    const menu = () => JSON.parse(files.get("alpha")!.match(/"menu":\s*(\[[^\]]*\])/)![1]) as { command?: string; list?: string; line?: boolean }[];
    button("Take out entry 1").click();
    await settle();
    expect(menu()).toEqual(NOTE_MENU.slice(1));
    button("Move entry 2 up").click();
    await settle();
    expect(menu()[0]).toEqual(NOTE_MENU[2]);
    const first = root.querySelector<HTMLElement>(".arrange-menu [aria-label='Entry 1']")!;
    const what = first.querySelector("select")!;
    what.value = "list:views";
    what.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    root.querySelector<HTMLInputElement>(".arrange-menu [aria-label='Entry 1'] input[type=checkbox]")!.click();
    await settle();
    expect(menu()[0]).toEqual({ list: "views", line: true });
  });

  it("gives a button a picture or a menu of its own", async () => {
    await open("alpha");
    [...root.querySelectorAll<HTMLElement>(".arrange-name")].find((each) => each.textContent === "Files")!.click();
    await settle();
    const choose = async (label: string, value: string) => {
      const select = root.querySelector<HTMLSelectElement>(`.arrange-buttons [aria-label='Button 1'] [aria-label='${label}']`)!;
      select.value = value;
      select.dispatchEvent(new Event("change", { bubbles: true }));
      await settle();
    };
    await choose("Picture", "more");
    await choose("What it does", "menu:");
    root.querySelector<HTMLButtonElement>("[aria-label='Button 1'] .arrange-menu .arrange-buttons > button")!.click();
    await settle();
    const text = JSON.stringify(json("alpha"));
    expect(text).toContain('{"icon":"more","menu":[{"command":"new-note"}]}');
  });

  it("chooses where a note keeps its properties", async () => {
    await open("alpha");
    const note = [...root.querySelectorAll<HTMLElement>(".arrange-name")].find((each) => each.textContent === "Note")!;
    note.click();
    await settle();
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
    await stroke(spaceAt(1), [[610, 50], [1190, 50]]);
    expect(JSON.stringify(json("alpha").root)).toContain('"keep":{"height":50}');
  });

  it("styles a line, and undoes it", async () => {
    await open("alpha");
    const line = root.querySelector<HTMLElement>(".arrange-line")!;
    line.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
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

  it("keeps the layouts in one row, whatever the field for CSS names looks like", async () => {
    await open("alpha");
    root.querySelector<HTMLElement>("[data-name]")!.click();
    const row = root.querySelector(".arrange-bar [aria-label='Layouts']")!;
    const field = root.querySelector("input[aria-label='Names for your CSS']")!.closest("label")!;
    expect([...field.classList].filter((name) => row.classList.contains(name))).toEqual([]);
  });

  it("gives a space names for the person's own CSS, and takes them away", async () => {
    await open("alpha");
    (root.querySelectorAll<HTMLElement>("[data-name]")[1]).click();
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
    (root.querySelectorAll<HTMLElement>("[data-name]")[1]).click();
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
    spaceAt(0).querySelector<HTMLButtonElement>(".arrange-name")!.click();
    await settle();
    button("Float over the window").click();
    await settle();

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
    button("Put into the space under it").click();
    await settle();
    expect(json("alpha").floating).toBeUndefined();
    expect(json("alpha").root).toEqual({ tabs: [{ kind: "editor" }, { kind: "file_tree" }] });
  });

  it("makes a new floating piece, fills it, and takes its frame off", async () => {
    await open("alpha");
    button("Float a piece").click();
    await settle();
    const tick = async (label: string) => {
      button(label).click();
      await settle();
    };
    await tick("Heading");
    await tick("Frame and background");
    expect(json("alpha").floating).toEqual([{ tabs: [{ kind: "heading", text: "Heading" }], x: 480, y: 320, width: 240, height: 160, anchor: "top-left", bare: true }]);

    button("Remove this piece").click();
    await settle();
    expect(json("alpha").floating).toBeUndefined();
  });

  it("says what a text, a line and an ornament show", async () => {
    await open("alpha");
    button("Float a piece").click();
    await settle();
    const panel = () => root.querySelector<HTMLElement>(".arrange-panel")!;
    const tick = async (label: string) => {
      button(label).click();
      await settle();
    };
    const change = async (field: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement, value: string) => {
      field.value = value;
      field.dispatchEvent(new Event("change", { bubbles: true }));
      await settle();
    };
    await tick("Text");
    await change(panel().querySelector("textarea")!, "Alpha");
    await tick("Line");
    await change(panel().querySelector<HTMLSelectElement>("select:not([id])")!, "double");
    await tick("Ornament");
    panel().querySelector<HTMLButtonElement>('[aria-label="Curl"]')!.click();
    await settle();
    expect(json("alpha").floating).toMatchObject([{
      tabs: [{ kind: "text", text: "Alpha" }, { kind: "line", line: { style: "double" } }, { kind: "ornament", ornament: "curl" }],
    }]);
  });

  it("picks several pieces, groups them, moves them as one, and copies them with the keys", async () => {
    await open("alpha");
    button("Float a piece").click();
    await settle();
    button("Float a piece").click();
    await settle();
    const arrange = () => root.querySelector<HTMLElement>(".arrange")!;
    const pieces = () => [...root.querySelectorAll<HTMLElement>(".arrange-float")];
    const press = async (key: string, more: KeyboardEventInit = {}, on: Element = arrange()) => {
      on.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more }));
      await new Promise((resolve) => setTimeout(resolve, 300));
    };
    const tool = async (label: string) => {
      root.querySelector<HTMLButtonElement>(`.arrange-tools [aria-label^="${label}"]`)!.click();
      await settle();
    };
    const places = () => (json("alpha").floating as { x: number; y: number; group?: number }[]).map(({ x, y, group }) => [x, y, group]);

    await press("a", { ctrlKey: true });
    expect(pieces().map((piece) => piece.hasAttribute("data-chosen"))).toEqual([true, true]);
    await press("g", { ctrlKey: true });
    // The second lies a step aside. It is past the middle, so it is measured from the far corner.
    expect(places()).toEqual([[480, 320, 1], [456, 296, 1]]);
    // One arrow moves the whole group.
    await press("ArrowLeft", { shiftKey: true }, pieces()[0].querySelector(".arrange-name")!);
    expect(places()).toEqual([[460, 320, 1], [476, 296, 1]]);
    await tool("Line up left sides");
    expect(places()).toEqual([[0, 320, 1], [24, 296, 1]]);

    await press("d", { ctrlKey: true });
    // The copies are lower than the middle of the window, so they are measured from the bottom.
    expect(places()).toEqual([[0, 320, 1], [24, 296, 1], [16, 304, 2], [40, 280, 2]]);
    await press("g", { ctrlKey: true, shiftKey: true });
    expect(places().map(([, , group]) => group)).toEqual([1, 1, undefined, undefined]);
    await tool("Remove");
    expect(places()).toHaveLength(2);
    await press("z", { ctrlKey: true });
    expect(places()).toHaveLength(4);
  });

  it("locks a piece where it is, hides it, and brings it back from the list", async () => {
    await open("alpha");
    button("Float a piece").click();
    await settle();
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
    await stroke(pieces()[0], [[500, 350], [200, 200]]);
    await press("Delete", {}, name());
    expect(saved()).toMatchObject({ x: 480, locked: true });

    await press("l", { ctrlKey: true, shiftKey: true });
    expect(saved().locked).toBeUndefined();
    await press("h", { ctrlKey: true, shiftKey: true });
    expect(saved().hidden).toBe(true);
    expect(pieces()).toHaveLength(0);

    await labelled("List of pieces");
    await labelled("Show Empty piece");
    expect(saved().hidden).toBeUndefined();
    expect(pieces()).toHaveLength(1);
    // The list stays open, so that the next can be done from it.
    await labelled("Lock Empty piece");
    expect(saved().locked).toBe(true);
    expect(root.querySelector(".arrange-list")).not.toBeNull();
    await press("Escape");
    expect(root.querySelector(".arrange-list")).toBeNull();
  });

  it("sizes a piece from any side, and takes its place and size as numbers", async () => {
    await open("alpha");
    button("Float a piece").click();
    await settle();
    const piece = () => root.querySelector<HTMLElement>(".arrange-float")!;
    const saved = () => (json("alpha").floating as { x: number; y: number; width: number; height: number; anchor: string }[])[0];
    const before = saved();
    expect([...piece().querySelectorAll(".arrange-edge")].map((edge) => edge.getAttribute("data-edge"))).toEqual(["n", "e", "s", "w", "ne", "se", "sw", "nw"]);

    // Pulled from the left, the right side stays where it was.
    await stroke(piece().querySelector('[data-edge="w"]')!, [[480, 400], [380, 400]]);
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(saved().width).toBe(before.width + 100);
    expect(saved().x).toBe(before.x - 100);

    piece().querySelector<HTMLElement>(".arrange-name")!.click();
    await settle();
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
    button("Float a piece").click();
    await settle();
    const first = files.get("alpha")!;
    button("Float a piece").click();
    await settle();
    expect(json("alpha").floating).toHaveLength(2);

    const press = () => root.querySelector(".arrange")!.dispatchEvent(new KeyboardEvent("keydown", { key: "z", ctrlKey: true, bubbles: true, cancelable: true }));
    press();
    press();
    await new Promise((resolve) => setTimeout(resolve, 100));

    expect(first).not.toBe(files.get("alpha"));
    expect(json("alpha").floating).toBeUndefined();
    expect(hint()).toBe("Undone.");
  });

  it("keeps what a space can do above what it can hold", async () => {
    await open("alpha");
    root.querySelector<HTMLElement>(".arrange-name")!.click();
    await settle();
    const all = [...root.querySelectorAll(".arrange-panel button")];
    const at = (label: string) => all.indexOf(button(label));
    for (const action of ["Swap with another space", "Remove this space", "Divide into 2, side by side"]) {
      expect(at(action)).toBeGreaterThanOrEqual(0);
      expect(at(action)).toBeLessThan(at("Note"));
    }
    // A menu is folded until it is asked for, so it pushes nothing else out of sight.
    expect(root.querySelector<HTMLDetailsElement>(".arrange-menu")!.open).toBe(false);
    // One icon each, not a column of words.
    expect(button("Problems").textContent).toBe("");
    for (const kind of ["Search", "Links", "Relations", "Problems"]) expect(button(kind).querySelector("svg"), kind).not.toBeNull();
    expect(root.querySelector(".arrange-panel :not(.arrange-check) > input[type='checkbox'], .arrange-panel > .arrange-check")).toBeNull();
  });

  it("puts each new piece a step aside from the ones already there", async () => {
    await open("alpha");
    for (let count = 0; count < 3; count += 1) {
      button("Float a piece").click();
      await settle();
    }
    const places = [...root.querySelectorAll<HTMLElement>(".arrange-float")].map((piece) => `${piece.style.left} ${piece.style.top}`);
    expect(places).toEqual(["480px 320px", "504px 344px", "528px 368px"]);
  });

  it("says on the help line what is picked", async () => {
    await open("alpha");
    button("Float a piece").click();
    await settle();
    button("Float a piece").click();
    await settle();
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
    await stroke(spaceAt(1), [[900, 100]]);
    const named = () => root.querySelector<HTMLInputElement>(".arrange-settings input[type='text']")!;
    const follow = () => root.querySelector<HTMLInputElement>(".arrange-settings input[type='checkbox']")!;
    const note = () => (json("alpha").root.children[1] as unknown as Tabs).tabs[0];

    expect(named().placeholder).toBe("Note");
    named().value = "Entry";
    named().dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(note()).toEqual({ kind: "editor", name: "Entry" });
    expect(names()).toEqual(["Files", "Entry"]);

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
    root.querySelector<HTMLButtonElement>("[aria-haspopup='dialog']")!.click();
    await settle();
    button("Edit as JSON").click();
    await settle();
    window.removeEventListener("workspace:layout-edit", asked);
    expect(asked.mock.calls.map(([event]) => (event as CustomEvent).detail)).toEqual([{ layoutId: "alpha" }]);
  });

  it("keeps its keys after a panel closes and leaves the page holding the focus", async () => {
    await open("alpha");
    button("Float a piece").click();
    await settle();
    const press = async (key: string, more: KeyboardEventInit = {}) => {
      (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...more }));
      await new Promise((resolve) => setTimeout(resolve, 300));
    };
    await press("Escape");
    expect(document.activeElement).toBe(document.body);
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
