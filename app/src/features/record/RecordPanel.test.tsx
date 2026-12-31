// @vitest-environment jsdom
import { Decoration, EditorView, WidgetType } from "@codemirror/view";
import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ propertyInspector: vi.fn(), propertyPatchPreview: vi.fn(), noteOverlay: vi.fn() }));
const registryMock = vi.hoisted(() => ({ editorSessionFor: vi.fn(), focusEditorForNote: vi.fn(), holdEditorSession: vi.fn(() => () => {}) }));
vi.mock("../../host", () => ({ host: hostMock, errorText: (error: unknown) => String(error) }));
vi.mock("../editor/registry", () => registryMock);

import { setState } from "../../state/vault";
import { setCursorPosition } from "../editor/cursor";
import { propertiesShownBeside, type ShownPlace } from "../editor/shownProperties";
import { setFilledSpace } from "../workspace/filledSpace";
import { RecordPanel } from "./RecordPanel";

const revision = { size: 5, mtime_ms: 1, hash: "revision-a" };
const target = { scope: "file" } as const;
const edits = [{ from: 0, to: 0, insert: "status::\n" }];
const inspectorData = {
  revision,
  target,
  breadcrumb: [{ target, label: "entry.md" }],
  fields: [{
    key: "status",
    value_type: "text",
    enum_values: [],
    minimum: null,
    maximum: null,
    storage: "markdown",
    placement: "frontmatter",
    widget: null,
    required: false,
    prompt: false,
    computed: false,
  }],
  properties: [],
  diagnostics: [],
  task_statuses: [],
  transitions: [],
};

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
let session: {
  vaultKey: string;
  path: () => string;
  baseRevision: typeof revision;
  text: string;
  generation: number;
  status: () => { kind: string };
  applySessionEditsIfCurrent: ReturnType<typeof vi.fn>;
};

async function mount(path?: string) {
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <RecordPanel path={path} />, root);
  await new Promise((resolve) => setTimeout(resolve, 0));
}

beforeEach(() => {
  vi.clearAllMocks();
  session = {
    vaultKey: "Alpha",
    path: () => "entry.md",
    baseRevision: revision,
    text: "entry",
    generation: 4,
    status: () => ({ kind: "clean" }),
    applySessionEditsIfCurrent: vi.fn(() => true),
  };
  registryMock.editorSessionFor.mockImplementation((vault: string, path: string) =>
    vault === "Alpha" && path === "entry.md" ? session : undefined,
  );
  hostMock.propertyInspector.mockResolvedValue(inspectorData);
  hostMock.propertyPatchPreview.mockResolvedValue(edits);
  hostMock.noteOverlay.mockResolvedValue(null);
  setState({
    info: null,
    vaultKey: "Alpha",
    current: "entry.md",
    indexVersion: 1,
    readOnly: false,
    treeParents: null,
  });
});

afterEach(() => {
  dispose?.();
  root?.remove();
  setCursorPosition(null);
});

describe("RecordPanel", () => {
  it("routes inspector edits through the active revision-checked editor session", async () => {
    await mount();

    const add = root.querySelector<HTMLSelectElement>('[aria-label="Add property"]')!;
    add.value = "status";
    add.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(hostMock.propertyPatchPreview).toHaveBeenCalledWith(
      "entry.md", revision, "entry", target, "status", { kind: "add", value: null },
    );
    expect(session.applySessionEditsIfCurrent).toHaveBeenCalledWith(edits, "inspector", "entry", 4);
  });

  it("uses a cursor line only when it belongs to the inspected note", async () => {
    setCursorPosition({ path: "other.md", line: 7, column: 1 });
    await mount();
    expect(hostMock.propertyInspector).toHaveBeenLastCalledWith("entry.md", undefined, undefined);

    setCursorPosition({ path: "entry.md", line: 3, column: 1 });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(hostMock.propertyInspector).toHaveBeenLastCalledWith("entry.md", 3, undefined);
  });

  it("follows the focused note path", async () => {
    await mount();
    const otherSession = {
      ...session,
      path: () => "other.md",
    };
    registryMock.editorSessionFor.mockImplementation((vault: string, path: string) =>
      vault === "Alpha" && path === "other.md" ? otherSession : undefined,
    );
    setState("current", "other.md");
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(hostMock.propertyInspector).toHaveBeenLastCalledWith("other.md", undefined, undefined);
    expect(root.querySelector(".record-panel")?.textContent).toContain("Properties");
  });

  it("returns source editing focus to the editor for the active note", async () => {
    hostMock.propertyInspector.mockResolvedValue({
      ...inspectorData,
      fields: [{ ...inspectorData.fields[0], key: "group", value_type: "list", items: { oneOf: [{ type: "string" }] } }],
      properties: [{
        key: "group",
        value_type: "list",
        value: ["Alpha"],
        source_block_id: null,
        origin: "frontmatter",
        inheritance_depth: 0,
        conflicted: false,
        diagnostics: [],
      }],
    });
    await mount();

    root.querySelector<HTMLButtonElement>(".property-inspector-list-readonly button")!.click();
    expect(registryMock.focusEditorForNote).toHaveBeenCalledWith("Alpha", "entry.md");
  });

  it("keeps a pinned record inspector read-only when no editor session exists", async () => {
    registryMock.editorSessionFor.mockReturnValue(undefined);
    setState("current", null);
    await mount("group/entry.md");

    expect(hostMock.propertyInspector).toHaveBeenLastCalledWith("group/entry.md", undefined, undefined);
    expect(root.querySelector<HTMLSelectElement>('[aria-label="Add property"]')?.disabled).toBe(true);
    expect(hostMock.propertyPatchPreview).not.toHaveBeenCalled();
  });

  it("keeps properties that no type declares in the order the note has them", async () => {
    const row = (key: string) => ({ key, value_type: "text", value: "Alpha", source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [] });
    hostMock.propertyInspector.mockResolvedValue({ ...inspectorData, fields: [], properties: [row("group"), row("owner"), row("status")] });
    registryMock.editorSessionFor.mockReturnValue({ ...session, text: "---\nstatus: Alpha\ngroup: Alpha\nowner: Alpha\n---\n" });
    await mount();

    expect([...root.querySelectorAll(".property-inspector-list .property-inspector-key")].map((key) => key.textContent)).toEqual(["status", "group", "owner"]);
  });

  it("keeps a value open for the keyboard while the note is written, and holds an edit made then", async () => {
    const value = { key: "status", value_type: "text", value: "open", source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [] };
    hostMock.propertyInspector.mockResolvedValue({ ...inspectorData, properties: [value] });
    const [status, setStatus] = createSignal({ kind: "saving" });
    session.status = status;
    await mount();
    const box = root.querySelector<HTMLInputElement>('[aria-label="status"]')!;
    expect(box.disabled).toBe(false);
    box.value = "done";
    box.dispatchEvent(new Event("change", { bubbles: true }));
    expect(hostMock.propertyPatchPreview).not.toHaveBeenCalled();

    setStatus({ kind: "clean" });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(session.applySessionEditsIfCurrent).toHaveBeenCalledTimes(1);
  });

  it("tells the note when its properties are on screen beside it", async () => {
    let seen!: (entries: { isIntersecting: boolean }[]) => void;
    vi.stubGlobal("IntersectionObserver", class { constructor(report: typeof seen) { seen = report; } observe() {} disconnect() {} });
    try {
      await mount();
      expect(propertiesShownBeside("entry.md")).toBe(false);
      seen([{ isIntersecting: true }]);
      expect([propertiesShownBeside("entry.md"), propertiesShownBeside("other.md")]).toEqual([true, false]);
      // While one space fills the window, the panel is out of sight.
      setFilledSpace({ areaId: "main", groupId: "group" });
      expect(propertiesShownBeside("entry.md")).toBe(false);
      setFilledSpace(null);
      seen([{ isIntersecting: false }]);
      expect(propertiesShownBeside("entry.md")).toBe(false);
    } finally { vi.unstubAllGlobals(); }
  });

  it("lists other parents for the selected tree note", async () => {
    setState("treeParents", { owner: "query-tree", note: "item.md", parents: ["Alpha.md", "Bravo.md"] });
    await mount();

    const parents = root.querySelector<HTMLElement>(".record-tree-parents")!;
    expect(parents.getAttribute("aria-label")).toBe("Other parents of item.md");
    expect(parents.textContent).toContain("Alpha.md");
    expect(parents.textContent).toContain("Bravo.md");
  });

  async function card(onClose = vi.fn(), place: ShownPlace = "card") {
    const [path, setPath] = createSignal("entry.md");
    root = document.body.appendChild(document.createElement("div"));
    dispose = render(() => <RecordPanel path={path()} place={place} onClose={onClose} />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const button = (label: string) => root.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)!;
    return { button, onClose, setPath };
  }

  it("is a card over the note that adds a property, opens the text, and closes", async () => {
    session.text = "---\nstatus: open\n---\nentry";
    const { button, onClose, setPath } = await card();
    expect(root.querySelector("h2")).toBeNull();
    // The card is not a panel beside the note, which would take its place.
    expect(propertiesShownBeside("entry.md")).toBe(false);

    button("Add a property").click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.querySelector<HTMLDetailsElement>(".property-inspector-new")!.open).toBe(true);
    expect(button("Add a property").getAttribute("aria-expanded")).toBe("true");
    button("Edit YAML").click();
    expect(registryMock.focusEditorForNote).toHaveBeenCalledWith("Alpha", "entry.md");

    button("Close properties").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    button("Close properties").click();
    expect(onClose).toHaveBeenCalledTimes(2);

    setPath("other.md");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(button("Add a property").getAttribute("aria-expanded")).toBe("false");
  });

  it("opens the note's own YAML, not an embed's, when the note shows an embed", async () => {
    const text = "---\nstatus: open\n---\nentry";
    session.text = text;
    // The embed is a widget inside the note's content, as in the app.
    let embed!: EditorView;
    class Embed extends WidgetType {
      toDOM() {
        embed = new EditorView({ doc: text });
        return embed.dom;
      }
    }
    const widget = Decoration.widget({ widget: new Embed(), side: 1 }).range(text.length);
    const outer = new EditorView({ doc: text, parent: document.body, extensions: EditorView.decorations.of(Decoration.set([widget])) });
    registryMock.focusEditorForNote.mockImplementation(() => outer.contentDOM.focus());
    const { button } = await card();

    button("Edit YAML").click();

    expect(outer.state.selection.main.head).toBe(text.indexOf("status"));
    expect(embed.state.selection.main.head).toBe(0);
    embed.destroy();
    outer.destroy();
    outer.dom.remove();
  });

  it.each(["above", "below", "strip"] as const)("has nothing to close when it is always in the note (%s)", async (place) => {
    const { button, onClose } = await card(undefined, place);
    expect(root.querySelector<HTMLElement>(".note-properties")!.dataset.place).toBe(place);
    expect(button("Close properties")).toBeNull();
    button("Add a property").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    expect(onClose).not.toHaveBeenCalled();
  });

  it("lets the keyboard stop on each part that scrolls by itself along the bottom, and only there", async () => {
    hostMock.propertyInspector.mockResolvedValue({ ...inspectorData, diagnostics: [{ message: "Relation 'part' contains a cycle." }] });
    hostMock.noteOverlay.mockResolvedValue({
      entity_id: "id-entry", status: "active", redirects_out: [], redirects_in: [], inferred: [], inferred_truncated: false, assertions: [],
      labels: [{ label: "Alpha", lang: "", kind: "alt", scope_note: null, origin: "catalog" }],
    });
    const stops = () => [...root.querySelectorAll(".overlay-sections, .property-inspector-diagnostics")].map((part) => part.getAttribute("tabindex"));
    await card(undefined, "strip");
    expect(stops()).toEqual(["0", "0"]);
    dispose!();
    root.remove();
    await card(undefined, "below");
    expect(stops()).toEqual([null, null]);
  });

  it("says when a note has no properties, and still offers to add one", async () => {
    hostMock.propertyInspector.mockResolvedValue({ ...inspectorData, fields: [] });
    const { button } = await card();
    expect(root.textContent).toContain("No properties yet.");
    expect(button("Add a property")).not.toBeNull();
    expect(button("Edit YAML")).toBeNull();
  });
});
