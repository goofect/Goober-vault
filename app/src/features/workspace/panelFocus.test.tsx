// @vitest-environment jsdom
// The app has one Suspense above the workspace, and every panel inherits it. A panel
// that suspends while it reads again takes the whole workspace off the page, and focus
// with it. These hold each reply back and check that nothing is removed meanwhile.
import { createSignal, onCleanup, onMount, Suspense, type JSX } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  propertyInspector: vi.fn(),
  appProperty: vi.fn(),
  linkSuggestForNote: vi.fn(),
  linkBacklinks: vi.fn(),
  tagList: vi.fn(),
  noteBlocks: vi.fn(),
}));
vi.mock("../../host", () => ({ host, errorText: (error: unknown) => String(error) }));

import { PropertyInspector } from "../editor/PropertyInspector";
import { Backlinks } from "../backlinks/Backlinks";
import { Sidebar } from "../sidebar/Sidebar";
import { setState } from "../../state/vault";

const snapshot = (path: string) => ({
  revision: { size: 1, mtime_ms: 1, hash: path },
  target: { scope: "file" },
  breadcrumb: [{ target: { scope: "file" }, label: path }],
  fields: [{ key: "source", value_type: "link", enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: null, widget: null }],
  properties: [{ key: "source", value_type: "link", value: "[[Alpha]]", source_block_id: null, origin: "frontmatter", inheritance_depth: 0, conflicted: false, diagnostics: [] }],
  diagnostics: [],
  task_statuses: [],
  transitions: [],
});

/** A reply that does not arrive during the test. */
const held = () => new Promise<never>(() => {});
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

/** As Dockview does it: a render root of its own, made under the app's Suspense. */
function Panel(props: { view: () => JSX.Element }) {
  const element = document.createElement("div");
  onMount(() => onCleanup(render(props.view, element)));
  return element;
}

async function mount(view: () => JSX.Element) {
  dispose = render(() => (
    <Suspense fallback={<p>blank</p>}>
      <input aria-label="Note source" />
      <Panel view={view} />
    </Suspense>
  ), root);
  await settle();
  await settle();
  return root.querySelector<HTMLInputElement>('[aria-label="Note source"]')!;
}

beforeEach(() => {
  vi.clearAllMocks();
  setState({ indexVersion: 1, current: null, info: null, sidebarView: "files", entries: [], query: "" });
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
});

function inspector(path: () => string, version: () => number) {
  return () => (
    <PropertyInspector path={path()} line={null} indexVersion={version()} disabled={() => false} applyMarkdownPatch={async () => true} />
  );
}

describe("a panel that reads again keeps the page in place", () => {
  it("keeps the editor focused while the properties are read after an index update", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("item.md"));
    const [version, setVersion] = createSignal(1);
    const editor = await mount(inspector(() => "item.md", version));
    editor.focus();

    host.propertyInspector.mockImplementation(held);
    setVersion(2);
    await settle();

    expect(host.propertyInspector).toHaveBeenCalledTimes(2);
    expect(document.activeElement).toBe(editor);
    expect(root.querySelector('[aria-label="source"]')).not.toBeNull();
  });

  it("shows no property of the previous note while the next one is read", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("item.md"));
    const [path, setPath] = createSignal("item.md");
    const editor = await mount(inspector(path, () => 1));
    editor.focus();

    host.propertyInspector.mockImplementation(held);
    setPath("entry.md");
    await settle();

    expect(document.activeElement).toBe(editor);
    expect(root.querySelector('[aria-label="source"]')).toBeNull();
    expect(root.querySelector(".property-inspector")!.textContent).toContain("Loading…");
  });

  it("writes nothing from a field removed because the note changed", async () => {
    const base = snapshot("item.md");
    host.propertyInspector.mockResolvedValue({
      ...base,
      fields: [{ ...base.fields[0]!, key: "owner", value_type: "text", storage: "app", required: true }],
      properties: [],
    });
    const [path, setPath] = createSignal("item.md");
    await mount(inspector(path, () => 1));
    const field = root.querySelector<HTMLInputElement>('[aria-label="owner"]')!;
    field.value = "Alp";
    field.dispatchEvent(new InputEvent("input", { bubbles: true }));

    host.propertyInspector.mockImplementation(held);
    setPath("entry.md");
    // A browser fires blur on a focused field as it is removed.
    field.dispatchEvent(new FocusEvent("blur"));
    await settle();

    expect(host.appProperty).not.toHaveBeenCalled();
  });

  it("keeps a link field focused while its suggestions are read", async () => {
    host.propertyInspector.mockResolvedValue(snapshot("item.md"));
    host.linkSuggestForNote.mockImplementation(held);
    await mount(inspector(() => "item.md", () => 1));
    const field = root.querySelector<HTMLInputElement>('[aria-label="source"]')!;
    field.focus();

    field.value = "B";
    field.dispatchEvent(new InputEvent("input", { bubbles: true }));
    await settle();

    expect(host.linkSuggestForNote).toHaveBeenCalled();
    expect(document.activeElement).toBe(field);
  });

  it("keeps the editor focused while backlinks are read again", async () => {
    host.linkBacklinks.mockResolvedValue([{ source_path: "entry.md", target: "item", line: 1 }]);
    const editor = await mount(() => <Backlinks path="item.md" />);
    editor.focus();

    host.linkBacklinks.mockImplementation(held);
    setState("indexVersion", 2);
    await settle();

    expect(host.linkBacklinks).toHaveBeenCalledTimes(2);
    expect(document.activeElement).toBe(editor);
    expect(root.querySelector(".backlinks-title")!.textContent).toBe("Linked from 1 note");
  });

  const info = { name: "Vault", root: "/v", note_count: 0, scan_ms: 0 } as never;

  it("keeps the editor focused while tags are read again", async () => {
    setState({ info, sidebarView: "tags" });
    host.tagList.mockResolvedValue([{ name: "alpha", notes: 1 }]);
    const editor = await mount(() => <Sidebar />);
    editor.focus();

    host.tagList.mockImplementation(held);
    setState("indexVersion", 2);
    await settle();

    expect(host.tagList).toHaveBeenCalledTimes(2);
    expect(document.activeElement).toBe(editor);
    expect(root.querySelector(".tag-name")!.textContent).toBe("alpha");
  });

  it.each([
    ["tags", "Tags"],
    ["outline", "Outline"],
  ])("keeps the chosen tab focused while %s is read the first time", async (view, label) => {
    setState({ info, current: "item.md" });
    host.tagList.mockImplementation(held);
    host.noteBlocks.mockImplementation(held);
    await mount(() => <Sidebar />);
    const tab = [...root.querySelectorAll<HTMLButtonElement>('[role="tab"]')].find((item) => item.textContent === label)!;
    tab.focus();

    setState("sidebarView", view as never);
    await settle();

    expect(document.activeElement).toBe(tab);
  });
});
