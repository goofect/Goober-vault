// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ propertyInspector: vi.fn(), propertyPatchPreview: vi.fn(), noteOverlay: vi.fn() }));
const registryMock = vi.hoisted(() => ({ editorSessionFor: vi.fn(), focusEditorForNote: vi.fn() }));
vi.mock("../../host", () => ({ host: hostMock, errorText: (error: unknown) => String(error) }));
vi.mock("../editor/registry", () => registryMock);

import { setState } from "../../state/vault";
import { setCursorPosition } from "../editor/cursor";
import { propertiesShownBeside } from "../editor/shownProperties";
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

  it("shows the properties inside the note, folds them, and adds one from its button", async () => {
    session.text = "---\nstatus: open\nowner: Bravo\n---\nentry";
    root = document.body.appendChild(document.createElement("div"));
    dispose = render(() => <RecordPanel path="entry.md" inNote />, root);
    const button = (label: string) => root.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)!;
    // What the note itself says stands in until the declared fields are read, so the text below does not jump.
    expect([...root.querySelectorAll(".property-inspector-row")].map((row) => row.textContent)).toEqual(["statusopen", "ownerBravo"]);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.querySelector("h2")).toBeNull();
    // Its own boxes do not count as a panel beside the note.
    expect(propertiesShownBeside("entry.md")).toBe(false);

    button("Fold properties").click();
    expect(root.querySelector(".note-properties")!.hasAttribute("data-folded")).toBe(true);
    expect(root.querySelector(".note-properties-names")!.textContent).toBe("status, owner");
    expect(localStorage.getItem("notes.propertiesFolded")).toBe("true");

    button("Add a property").click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.querySelector(".note-properties")!.hasAttribute("data-folded")).toBe(false);
    expect(root.querySelector<HTMLDetailsElement>(".property-inspector-new")!.open).toBe(true);
    expect(button("Add a property").getAttribute("aria-expanded")).toBe("true");
  });

  it("offers a note without properties only the button to add one", async () => {
    hostMock.propertyInspector.mockResolvedValue({ ...inspectorData, fields: [] });
    root = document.body.appendChild(document.createElement("div"));
    dispose = render(() => <RecordPanel path="entry.md" inNote />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect([...root.querySelectorAll(".note-properties-tools button")].map((each) => each.getAttribute("aria-label"))).toEqual(["Add a property"]);
    expect(root.querySelector(".property-inspector-row")).toBeNull();
  });
});
