// @vitest-environment jsdom
import { Show } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LayoutDocument, LookChange, LookTarget, LookValue, NoteLooks } from "../../host";

const hostMock = vi.hoisted(() => ({
  noteLooks: vi.fn(),
  noteLookSet: vi.fn(),
  noteLookChange: vi.fn(),
  deviceFonts: vi.fn(),
  layoutReadText: vi.fn(),
  layoutMakerEdit: vi.fn(),
  freeFormCssLoad: vi.fn(),
  freeFormCssSetEnabled: vi.fn(),
  freeFormCssReady: vi.fn(),
}));
vi.mock("../../host", async (importOriginal) => {
  const real = await importOriginal<typeof import("../../host")>();
  return { ...real, host: { ...real.host, ...hostMock } };
});
const moves = vi.hoisted(() => ({ next: false }));
vi.mock("../workspace/Workspace", () => ({ lineHeightsMove: () => moves.next }));

import { setState, state } from "../../state/vault";
import { loadFreeFormCss } from "../theme/freeFormCss";
import { LookPanel } from "./LookPanel";
import { closeLookPanel, dressOf, handleLooksEvent, hasOwnFont, lookOf, looks, openLookPanel, lookPanelFor, refreshLooks } from "./looks";

/** A small stand-in for the core: looks by name, and the notes that have them. */
let sheet: Map<string, LookValue[]>;
let notes: Record<string, string>;
let on: boolean;
const answer = (): NoteLooks => structuredClone({
  looks: [...sheet].map(([key, values]) => {
    const [, kind, name] = /^(?:(space|all_spaces|tabs|status_bar|menus):)?(.*)$/.exec(key)!;
    return { target: (kind ?? "note") as LookTarget, name, values, by_hand: null };
  }),
  notes,
});
const loaded = () => {
  const css = JSON.stringify([...sheet]);
  return { enabled: on, safe_start: false, css: on ? `/* ${css} */ a {}` : "", hash: on ? css : "", keep_previous: false };
};
const valuesOf = (name: string) => Object.fromEntries((sheet.get(name) ?? []).map(({ property, value }) => [property, value]));

/** jsdom has no constructed stylesheets; the preview sets values on the one rule it holds. */
class FakeSheet {
  drawn: Record<string, string> = {};
  cssRules = [{ cssRules: [{ style: { setProperty: (name: string, value: string) => { this.drawn[name] = value; } } }] }];
  replaceSync() {}
}
const drawn = () => Object.assign({}, ...(document.adoptedStyleSheets as unknown as FakeSheet[]).map((each) => each.drawn)) as Record<string, string>;

let vaults = 0;
let root: HTMLDivElement;
let dispose: () => void;
const settle = () => new Promise((resolve) => setTimeout(resolve, 30));
const button = (label: string) => [...root.querySelectorAll("button")].find((each) =>
  each.textContent?.trim() === label || each.getAttribute("aria-label") === label)!;
const off = (each: Element) => each.getAttribute("aria-disabled") === "true";
async function press(label: string) {
  button(label).click();
  await settle();
}
/** Opens a control, if it is not the one that is open. */
async function open(tool: string) {
  if (button(tool).getAttribute("aria-pressed") !== "true") await press(tool);
}
const box = () => root.querySelector<HTMLInputElement>(".look-drawer .look-box")!;
async function type(tool: string, value: string) {
  await open(tool);
  box().value = value;
  box().dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
}
async function font(tool: string, name: string) {
  await open(tool);
  box().value = name;
  box().dispatchEvent(new Event("input", { bubbles: true }));
  box().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  await settle();
}
const code = type;

beforeEach(async () => {
  vi.stubGlobal("CSSStyleSheet", FakeSheet);
  Object.defineProperty(document, "adoptedStyleSheets", { value: [], writable: true, configurable: true });
  sheet = new Map();
  notes = {};
  on = true;
  moves.next = false;
  hostMock.noteLooks.mockImplementation(async () => answer());
  hostMock.noteLookSet.mockImplementation(async (paths: string[], look: string | null) => {
    for (const path of paths) {
      if (look === null) delete notes[path];
      else notes[path] = look;
    }
    return answer();
  });
  hostMock.noteLookChange.mockImplementation(async (target: LookTarget, tag: string, changes: LookChange[]) => {
    const name = target === "note" ? tag : `${target}:${tag}`;
    const values = new Map((sheet.get(name) ?? []).map(({ property, value }) => [property, value]));
    for (const { property, value } of changes) {
      if (value === null) values.delete(property);
      else values.set(property, value);
    }
    if (values.size) sheet.set(name, [...values].map(([property, value]) => ({ property, value })));
    else sheet.delete(name);
    return answer();
  });
  hostMock.deviceFonts.mockResolvedValue(["Alpha Sans", "Beta Serif"]);
  hostMock.freeFormCssLoad.mockImplementation(async () => loaded());
  hostMock.freeFormCssSetEnabled.mockImplementation(async (enabled: boolean) => { on = enabled; return loaded(); });
  hostMock.freeFormCssReady.mockResolvedValue(undefined);
  setState({ vaultKey: `vault-${(vaults += 1)}`, readOnly: false, notice: null, error: null });
  await refreshLooks(true);
  await loadFreeFormCss(true);
  root = document.createElement("div");
  document.body.append(root);
  root.insertAdjacentHTML("beforebegin", `<div class="workspace-shell"></div><dialog data-part="palette"></dialog><div data-part="editor" data-note-path="Notes/Alpha item.md"></div>`);
  document.querySelector<HTMLElement>("[data-part='editor']")!.getClientRects = () => [{}] as unknown as DOMRectList;
  dispose = render(() => <LookPanel styled={{ kind: "note", path: "Notes/Alpha item.md" }} />, root);
  await settle();
});
afterEach(() => {
  dispose();
  document.body.replaceChildren();
  vi.unstubAllGlobals();
});

describe("Style this note", () => {
  it("gives the note its own look with the first change, and undoes it", async () => {
    await font("Typeface", "beta");
    expect(valuesOf("alpha-item")).toEqual({ "font-family": '"Beta Serif", var(--font-text)' });
    expect(notes).toEqual({ "Notes/Alpha item.md": "alpha-item" });
    await type("Text size", "21.5");
    expect(valuesOf("alpha-item")).toMatchObject({
      "font-size": "21.5px", "--editor-line-height": "1.6em", "--editor-h1-line-height": "1.3em",
    });
    await press("Undo");
    await press("Undo");
    expect([sheet.size, notes]).toEqual([0, {}]);
    await press("Redo");
    expect(valuesOf("alpha-item")).toEqual({ "font-family": '"Beta Serif", var(--font-text)' });
    expect(lookOf("Notes/Alpha item.md")).toBe("alpha-item");
  });

  it("undoes a change to a note that was renamed since, and nothing from another vault", async () => {
    await type("Text size", "20");
    notes = { "Gamma.md": "alpha-item" };
    setState("lastFileRename", { from: "Notes/Alpha item.md", to: "Gamma.md", inApp: true });
    const vault = state.vaultKey;
    setState("vaultKey", "another");
    expect(off(button("Undo"))).toBe(true);
    setState("vaultKey", vault);
    await press("Undo");
    expect([sheet.size, notes]).toEqual([0, {}]);
  });

  it("turns the text light on a dark background until the text color is chosen", async () => {
    await code("Background", "#102040");
    expect(valuesOf("alpha-item")).toEqual({ "background-color": "#102040", color: "#f5f5f5" });
    await code("Background", "#fff3d0");
    expect(valuesOf("alpha-item").color).toBe("#1a1a1a");
    await code("Text color", "#e8d8a0");
    await code("Background", "#ffffff");
    expect(valuesOf("alpha-item")).toEqual({ "background-color": "#ffffff", color: "#e8d8a0" });
    expect(root.querySelector(".look-warning")!.getAttribute("aria-label")).toMatch(/^Hard to read: /);
    expect([...root.querySelectorAll(".look-used button")].map((each) => each.getAttribute("title"))).toContain("#e8d8a0");
  });

  it("keeps a code that is not a color out", async () => {
    await code("Text color", "nope");
    expect(hostMock.noteLookChange).not.toHaveBeenCalled();
  });

  it("shows a value while it is dragged, and writes it once on release", async () => {
    await type("Text width", "500");
    hostMock.noteLookChange.mockClear();
    const strip = root.querySelector<HTMLInputElement>("input[type='range'][aria-label='Text width']")!;
    for (const width of ["600", "640", "700"]) {
      strip.value = width;
      strip.dispatchEvent(new Event("input", { bubbles: true }));
    }
    expect(hostMock.noteLookChange).not.toHaveBeenCalled();
    expect(drawn()).toEqual({ "--measure": "700px" });
    strip.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(hostMock.noteLookChange).toHaveBeenCalledTimes(1);
    expect(valuesOf("alpha-item")["--measure"]).toBe("700px");
    expect(drawn()).toEqual({});
  });

  it("says when other notes share the look, and can copy it for this one", async () => {
    sheet.set("plain", [{ property: "font-size", value: "20px" }]);
    notes = { "Notes/Alpha item.md": "plain", "Beta.md": "plain" };
    await refreshLooks();
    await settle();
    expect(root.textContent).toMatch(/Another note has this look too/);
    await press("Copy to a new look");
    box().value = "Quiet Reading!";
    box().form!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await settle();
    expect(notes).toEqual({ "Notes/Alpha item.md": "quiet-reading", "Beta.md": "plain" });
    expect(valuesOf("quiet-reading")).toEqual({ "font-size": "20px" });
  });

  it("takes a deleted look from every note, and brings it back", async () => {
    sheet.set("plain", [{ property: "font-size", value: "20px" }]);
    notes = { "Notes/Alpha item.md": "plain", "Beta.md": "plain" };
    await refreshLooks();
    await settle();
    await press("Delete this look");
    expect([sheet.size, notes]).toEqual([0, {}]);
    await press("Undo");
    expect(valuesOf("plain")).toEqual({ "font-size": "20px" });
    expect(Object.keys(notes)).toHaveLength(2);
  });

  it("takes back a change that would move lines, and says so", async () => {
    moves.next = true;
    await type("Text size", "30");
    expect([sheet.size, notes]).toEqual([0, {}]);
    expect(state.notice).toMatch(/was not kept/);
    expect(off(button("Undo"))).toBe(true);
  });

  it("leaves nothing behind when the core refuses a value", async () => {
    hostMock.noteLookChange.mockRejectedValueOnce({ code: "invalid", message: "That is not a size." });
    await type("Text size", "30");
    expect([looks().length, notes]).toEqual([0, {}]);
    expect(state.error).toMatch(/That is not a size/);
  });

  it("offers to turn the CSS file on, and changes nothing until then", async () => {
    dispose();
    on = false;
    await loadFreeFormCss();
    dispose = render(() => <LookPanel styled={{ kind: "note", path: "Notes/Alpha item.md" }} />, root);
    await settle();
    await open("Text size");
    expect(box().disabled).toBe(true);
    await press("Turn it on");
    expect(box().disabled).toBe(false);
  });

  it("follows a rename, and closes when another vault opens", async () => {
    notes = { "Notes/Alpha item.md": "plain" };
    await refreshLooks();
    openLookPanel("Notes/Alpha item.md");
    handleLooksEvent({ type: "file_renamed", from: "Notes/Alpha item.md", to: "Gamma.md", in_app: true });
    expect([lookOf("Gamma.md"), lookOf("Notes/Alpha item.md"), lookPanelFor()]).toEqual(["plain", undefined, { kind: "note", path: "Gamma.md" }]);
    await refreshLooks(true);
    expect(lookPanelFor()).toBeNull();
    closeLookPanel();
  });

  it("styles the note's space, then every space, and undoes each where it was made", async () => {
    const space = document.createElement("div");
    space.innerHTML = `<div data-panel-name="Notes"></div>`;
    Object.assign(space.dataset, { part: "space", spaceId: "alpha:/root/children/1" });
    space.getClientRects = () => [{}] as unknown as DOMRectList;
    const editor = document.querySelector("[data-part='editor']")!;
    editor.before(space);
    space.append(editor);
    let look: string | undefined;
    const layout = () => ({
      spec: {
        id: "alpha", format: 2, name: null, docks: [],
        root: { node_type: "split", id: "alpha:/root", direction: "row", children: [
          { weight: 1, node: { node_type: "tabs", id: "alpha:/root/children/0", panels: [] } },
          { weight: 1, node: { node_type: "tabs", id: "alpha:/root/children/1", panels: [], ...(look ? { look } : {}) } },
        ] },
      },
    }) as unknown as LayoutDocument;
    hostMock.layoutReadText.mockResolvedValue({ text: "{}", hash: "one" });
    hostMock.layoutMakerEdit.mockImplementation(async ({ edit }: { edit: { look: string | null } }) => {
      look = edit.look ?? undefined;
      return { document: layout(), text: "{}", previous_text: "{}", changed: true, reapplied: false };
    });
    setState({ activeLayoutId: "alpha", layoutRegistry: { layouts: [layout()], diagnostics: [] } });
    dispose();
    openLookPanel("Notes/Alpha item.md");
    dispose = render(() => <LookPanel styled={lookPanelFor()!} />, root);
    await settle();
    await press("This space");
    expect(root.querySelector("h2")!.textContent).toBe("Style Notes");
    await type("Text size", "17");
    expect(hostMock.layoutMakerEdit).toHaveBeenLastCalledWith(expect.objectContaining({
      id: "alpha", expected_hash: "one", edit: { op: "set_look", node_path: ["root", "children", 1], look: "notes" },
    }));
    expect(valuesOf("space:notes")).toMatchObject({ "--text-size": "17px", "--editor-line-height": "1.6em" });
    await press("Every space");
    await code("Background", "#102040");
    expect(valuesOf("all_spaces:")).toEqual({ "background-color": "#102040", color: "#f5f5f5" });
    expect(notes).toEqual({});
    await press("Undo");
    await press("Undo");
    expect([sheet.size, look]).toEqual([0, undefined]);
    dispose();
    dispose = () => undefined;
    closeLookPanel();
    setState({ activeLayoutId: null, layoutRegistry: null });
  });

  it("gives headings a typeface of their own, and puts graphics on the note", async () => {
    await font("Heading typeface", "alpha");
    await font("Typeface", "Poppins");
    expect(valuesOf("alpha-item")).toEqual({
      "--font-heading": '"Alpha Sans", var(--font-ui)', "font-family": '"Poppins", var(--font-text)',
    });
    expect(hasOwnFont("alpha-item")).toBe(false);
    await open("Graphic");
    await press("Both");
    await press("Graphic color");
    const color = root.querySelector<HTMLInputElement>(".look-code")!;
    color.value = "#336699";
    color.dispatchEvent(new Event("change", { bubbles: true }));
    await settle();
    expect(valuesOf("alpha-item")).toMatchObject({ "--graphic-burst": "64px", "--graphic-curl": "56px", "--ornament": "#336699" });
    await press("Curl");
    expect(valuesOf("alpha-item")).not.toHaveProperty("--graphic-burst");
    await press("None");
    expect(valuesOf("alpha-item")).not.toHaveProperty("--graphic-curl");
    await press("Heading typeface");
    await press("Reset");
    expect(hasOwnFont("alpha-item")).toBe(true);
  });

  it("styles the tabs, the status bar and the menus, each once, and comes back to the note", async () => {
    dispose();
    openLookPanel("Notes/Alpha item.md");
    dispose = render(() => <Show when={lookPanelFor()}>{(styled) => <LookPanel styled={styled()} />}</Show>, root);
    await settle();
    await open("Graphic");
    await press("Status bar");
    // What only a note has is not offered, so another control is open.
    expect([button("Graphic"), button("Text size").getAttribute("aria-pressed")]).toEqual([undefined, "true"]);
    await type("Text size", "15");
    await type("Space around", "20");
    expect(valuesOf("status_bar:")).toEqual({ "font-size": "15px", "padding-inline": "20px" });
    expect(root.querySelector("[data-part='menu']")).toBeNull();
    await press("Menus");
    await code("Background", "#102040");
    expect(dressOf("menus")).toEqual({ "data-own-colors": "", "data-own-size": undefined });
    expect(root.querySelector("[data-part='menu']")!.hasAttribute("data-own-colors")).toBe(true);
    await press("Tabs");
    await type("Corners", "6");
    expect(valuesOf("tabs:")).toEqual({ "border-radius": "6px" });
    expect(notes).toEqual({});
    expect([off(button("Looks")), off(button("Copy to a new look"))]).toEqual([true, true]);
    await press("Delete this look");
    expect(sheet.has("tabs:")).toBe(false);
    await press("This note");
    expect(lookPanelFor()).toEqual({ kind: "note", path: "Notes/Alpha item.md" });
    closeLookPanel();
  });

  it("has a name for every picture, and one control open at a time", async () => {
    for (const each of root.querySelectorAll("button")) expect(each.getAttribute("aria-label") ?? each.textContent).toBeTruthy();
    await open("Text color");
    await open("Border");
    expect([button("Text color"), button("Border")].map((each) => each.getAttribute("aria-pressed"))).toEqual(["false", "true"]);
    await press("Dashed");
    expect(valuesOf("alpha-item")).toEqual({ "border-style": "dashed", "border-width": "1px" });
    await press("Border");
    expect(root.querySelector(".look-drawer")).toBeNull();
  });
});
