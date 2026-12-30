// @vitest-environment jsdom
// REQ-WRK-02: the file tree is virtualized, so
// the page holds only the rows in view plus a small overscan, however large the vault.
import { render } from "solid-js/web";
import { reconcile } from "solid-js/store";
import { describe, expect, it, vi } from "vitest";
import { host as appHost, type TreeEntry } from "../../host";
import { setState, state } from "../../state/vault";
import { notifyAppearanceChanged } from "../../state/appearance";
import { setRenaming } from "./actions";
import { FileTree, rowActions } from "./FileTree";

function entries(n: number): TreeEntry[] {
  return Array.from({ length: n }, (_, i) => ({ id: i, path: `item-${i}.md`, name: `item-${i}.md`, depth: 0, kind: "note", parent: null }));
}

describe("FileTree", () => {
  it("keeps the rows in the page bounded, not one per note", async () => {
    // jsdom lays nothing out: give every element a 600 px tall box, like a window.
    const rect = { x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600, toJSON() {} };
    HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 280 });
    setState("entries", entries(10_000));
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => <FileTree />, host);
    await new Promise((r) => setTimeout(r, 50));
    const rows = host.querySelectorAll(".tree-row").length;
    const canvas = host.querySelector<HTMLElement>(".tree-canvas");
    console.info("W1_VIRTUAL_ROWS=" + JSON.stringify({ surface: "file_tree", total: 10_000, rendered: rows }));
    dispose();
    host.remove();
    // 600 px of 28 px rows is about 22, plus the overscan on each side.
    expect(rows).toBeGreaterThan(15);
    expect(rows).toBeLessThan(100);
    // The spacer still stands for every row, so the scrollbar is the vault's full length.
    expect(parseFloat(canvas!.style.height)).toBeGreaterThan(10_000 * 20);
  });

  it("keeps the far active row announced with tree sibling positions", async () => {
    const rect = { x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600, toJSON() {} };
    HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 280 });
    setState("entries", entries(10_000));
    setState("cursor", "item-0.md");
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => <FileTree />, host);
    await new Promise((r) => setTimeout(r, 50));

    const tree = host.querySelector<HTMLElement>("[role='tree']")!;
    tree.focus();
    tree.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
    const activeId = tree.getAttribute("aria-activedescendant");
    const activeRow = activeId ? document.getElementById(activeId) : null;

    expect(document.activeElement).toBe(tree);
    expect(activeRow?.getAttribute("role")).toBe("treeitem");
    expect(activeRow?.getAttribute("aria-level")).toBe("1");
    expect(activeRow?.getAttribute("aria-selected")).toBe("true");
    expect(activeRow?.querySelector(".tree-name")?.textContent).toBe("item-9999.md");
    expect(activeRow?.getAttribute("aria-posinset")).toBe("10000");
    expect(activeRow?.getAttribute("aria-setsize")).toBe("10000");
    expect(host.querySelectorAll("[role='treeitem']").length).toBeLessThan(100);

    setState("entries", entries(10_000).reverse());
    await new Promise((resolve) => setTimeout(resolve, 0));

    const reorderedRow = document.getElementById(activeId!);
    expect(document.activeElement).toBe(tree);
    expect(tree.getAttribute("aria-activedescendant")).toBe(activeId);
    expect(reorderedRow?.querySelector(".tree-name")?.textContent).toBe("item-9999.md");
    expect(reorderedRow?.getAttribute("aria-posinset")).toBe("1");
    expect(reorderedRow?.getAttribute("aria-setsize")).toBe("10000");

    tree.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    const nextActiveId = tree.getAttribute("aria-activedescendant");
    const nextActiveRow = nextActiveId ? document.getElementById(nextActiveId) : null;
    expect(document.activeElement).toBe(tree);
    expect(nextActiveRow?.querySelector(".tree-name")?.textContent).toBe("item-9998.md");
    expect(nextActiveRow?.getAttribute("aria-posinset")).toBe("2");

    dispose();
    host.remove();
  });

  /** jsdom lays nothing out: give every element a 600 px tall box, like a window. */
  function windowSized() {
    const rect = { x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600, toJSON() {} };
    HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 280 });
  }

  /** A tree of 100 notes scrolled to its last row, as jsdom can stand for one. */
  async function scrolledToBottom() {
    windowSized();
    setState("cursor", null);
    setState("entries", reconcile(entries(100), { key: "path" }));
    const root = document.createElement("div");
    document.body.append(root);
    const dispose = render(() => <FileTree />, root);
    await new Promise((r) => setTimeout(r, 50));
    const tree = root.querySelector<HTMLElement>(".tree")!;
    Object.defineProperty(tree, "scrollTop", { configurable: true, writable: true, value: 0 });
    // Down, back and down again: rows come and go, as they do under a real wheel.
    const bottom = 100 * 28 - 600;
    for (const top of [700, 1500, bottom, 900, 0, 1100, bottom]) {
      tree.scrollTop = top;
      tree.dispatchEvent(new Event("scroll"));
      await new Promise((r) => setTimeout(r, 0));
    }
    const rows = () => [...root.querySelectorAll<HTMLElement>(".tree-row")];
    return { root, tree, rows, done: () => { dispose(); root.remove(); } };
  }

  it("shrinks a scrolled tree twice, and every row still acts on the note it shows", async () => {
    const view = await scrolledToBottom();
    const pathTrash = vi.spyOn(appHost, "pathTrash").mockResolvedValue(".trash/x.md");
    let left = entries(100);
    for (const gone of ["item-90.md", "item-95.md", "item-85.md", "item-97.md"]) {
      left = left.filter((e) => e.path !== gone);
      setState("entries", reconcile(left.map((e) => ({ ...e })), { key: "path" }));
      await new Promise((r) => setTimeout(r, 0));

      const shown = view.rows().map((row) => row.querySelector(".tree-name")!.textContent);
      expect(shown).not.toContain(gone);
      expect(shown.at(-1)).toBe("item-99.md");
      for (const row of view.rows()) {
        expect(row.title).toBe(row.querySelector(".tree-name")!.textContent);
      }
    }

    // Each row's own menu trashes the note named on it.
    for (const name of ["item-91.md", "item-96.md", "item-99.md"]) {
      const row = view.rows().find((r) => r.querySelector(".tree-name")!.textContent === name)!;
      row.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
      rowActions(left.find((e) => e.path === state.cursor)).find((a) => a.label === "Move to trash")!.run();
      await vi.waitFor(() => expect(pathTrash).toHaveBeenLastCalledWith(name));
    }

    pathTrash.mockRestore();
    view.done();
  });

  it("renames the note whose field was open when the rows move under it", async () => {
    const view = await scrolledToBottom();
    const rename = vi.spyOn(appHost, "pathRename").mockResolvedValue({ moved: [], rewritten: [], skipped: [] } as never);
    setRenaming("item-95.md");
    const field = view.root.querySelector<HTMLInputElement>(".tree-rename")!;
    field.value = "typed";

    // Another note goes away, so the field's row moves up by one.
    setState("entries", reconcile(entries(100).filter((e) => e.path !== "item-90.md"), { key: "path" }));
    field.dispatchEvent(new FocusEvent("blur"));

    for (const [from] of rename.mock.calls) expect(from).toBe("item-95.md");
    setRenaming(null);
    rename.mockRestore();
    view.done();
  });

  it("keeps the rename field open with the reason when the name is taken", async () => {
    const view = await scrolledToBottom();
    const rename = vi.spyOn(appHost, "pathRename").mockRejectedValueOnce({ code: "already_exists", message: "already exists: taken.md" });
    setRenaming("item-95.md");
    const field = () => view.root.querySelector<HTMLInputElement>(".tree-rename");
    field()!.value = "taken";
    field()!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await vi.waitFor(() => expect(view.root.querySelector('[role="alert"]')?.textContent).toBe("“taken” already exists. Choose another name."));
    expect(field()!.value).toBe("taken");
    // Leaving it then gives the name up, without asking again.
    field()!.blur();
    await vi.waitFor(() => expect(field()).toBeNull());
    expect(rename).toHaveBeenCalledOnce();
    rename.mockRestore();
    view.done();
  });

  it("keeps what was typed in a rename field when a file appears or goes above it", async () => {
    const view = await scrolledToBottom();
    const rename = vi.spyOn(appHost, "pathRename").mockResolvedValue({ moved: [], rewritten: [], skipped: [] } as never);
    const field = () => view.root.querySelector<HTMLInputElement>(".tree-rename")!;
    const rows = async (next: TreeEntry[]) => {
      setState("entries", reconcile(next, { key: "path" }));
      await new Promise((r) => setTimeout(r, 0));
    };
    setRenaming("item-95.md");
    const first = field();
    first.value = "typed";
    first.setSelectionRange(2, 2);
    first.dispatchEvent(new Event("input", { bubbles: true }));

    const added: TreeEntry = { id: 100, path: "added.md", name: "added.md", depth: 0, kind: "note", parent: null };
    for (const next of [[added, ...entries(100)], entries(100).filter((e) => e.path !== "item-90.md")]) {
      const before = field();
      await rows(next);
      expect(field()).not.toBe(before);
      expect(field().value).toBe("typed");
      expect(field().selectionStart).toBe(2);
      expect(document.activeElement).toBe(field());
      // Some web views blur a field as it is taken off the page.
      before.dispatchEvent(new FocusEvent("blur"));
      await new Promise((r) => setTimeout(r, 0));
      expect(rename).not.toHaveBeenCalled();
    }

    field().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await new Promise((r) => setTimeout(r, 0)); // open notes are saved before the rename
    expect(rename.mock.calls).toEqual([["item-95.md", "typed.md"]]);

    // Opened again, the field starts from the file's name.
    setRenaming("item-95.md");
    expect(field().value).toBe("item-95");
    setRenaming(null);
    rename.mockRestore();
    view.done();
  });

  it("renames when the person leaves the field, and leaves focus where they went", async () => {
    setState("entries", reconcile(entries(3), { key: "path" }));
    const rename = vi.spyOn(appHost, "pathRename").mockResolvedValue({ moved: [], rewritten: [], skipped: [] } as never);
    const root = document.createElement("div");
    windowSized();
    const other = document.createElement("button");
    document.body.append(root, other);
    const dispose = render(() => <FileTree />, root);
    await new Promise((r) => setTimeout(r, 50));
    setRenaming("item-1.md");
    root.querySelector<HTMLInputElement>(".tree-rename")!.value = "left";
    other.focus();
    await new Promise((r) => setTimeout(r, 0));

    expect(rename.mock.calls).toEqual([["item-1.md", "left.md"]]);
    expect(document.activeElement).toBe(other);
    rename.mockRestore();
    dispose();
    root.remove();
    other.remove();
  });

  it("stays usable when an expanded folder is renamed and its new name is still closed", async () => {
    const entry = (id: number, path: string, kind: TreeEntry["kind"], parent: number | null = null): TreeEntry =>
      ({ id, path, name: path.split("/").pop()!, depth: parent === null ? 0 : 1, kind, parent });
    const folder = (name: string) => [
      entry(0, name, "folder"), entry(1, `${name}/Alpha.md`, "note", 0), entry(2, "Root.md", "note"),
    ];
    windowSized();
    setState("cursor", null);
    setState("expanded", reconcile({ dir: true }));
    setState("entries", reconcile(folder("dir"), { key: "path" }));
    const root = document.createElement("div");
    document.body.append(root);
    const dispose = render(() => <FileTree />, root);
    await new Promise((r) => setTimeout(r, 50));
    const names = () => [...root.querySelectorAll(".tree-row .tree-name")].map((name) => name.textContent);
    expect(names()).toEqual(["dir", "Alpha.md", "Root.md"]);

    // One row fewer than the list still holds: the renamed folder is not yet marked open.
    setState("cursor", "moved");
    setState("entries", reconcile(folder("moved"), { key: "path" }));
    await new Promise((r) => setTimeout(r, 0));
    expect(names()).toEqual(["moved", "Root.md"]);

    root.querySelector<HTMLElement>(".tree-row")!.click();
    await new Promise((r) => setTimeout(r, 0));
    expect(names()).toEqual(["moved", "Alpha.md", "Root.md"]);

    dispose();
    root.remove();
    setState("expanded", reconcile({}));
    setState("cursor", null);
  });

  it("drops the active descendant when its file disappears", async () => {
    setState("entries", entries(3));
    setState("cursor", "item-1.md");
    const pathTrash = vi.spyOn(appHost, "pathTrash").mockResolvedValue(".trash/item-0.md");
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => <FileTree />, host);

    const tree = host.querySelector<HTMLElement>("[role='tree']")!;
    tree.focus();
    expect(document.getElementById(tree.getAttribute("aria-activedescendant")!)).not.toBeNull();

    setState("entries", [entries(3)[0], entries(3)[2]]);
    expect(document.activeElement).toBe(tree);
    expect(tree.getAttribute("aria-activedescendant")).toBeNull();
    expect(host.querySelectorAll("[role='treeitem']")).toHaveLength(2);

    try {
      tree.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
      expect(pathTrash).not.toHaveBeenCalled();
    } finally {
      pathTrash.mockRestore();
    }

    setState("entries", []);
    expect(document.activeElement).toBe(tree);
    expect(tree.getAttribute("aria-activedescendant")).toBeNull();
    expect(host.querySelectorAll("[role='treeitem']")).toHaveLength(0);

    dispose();
    host.remove();
  });

  it("remeasures virtual rows when root density changes", async () => {
    const stylesheet = document.createElement("style");
    stylesheet.textContent = `
      :root { --row-height: 28px; }
      :root[data-density="compact"] { --row-height: 24.5px; }
    `;
    document.head.append(stylesheet);
    delete document.documentElement.dataset.density;

    const rect = { x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600, toJSON() {} };
    HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 280 });
    setState("entries", entries(10_000));
    const host = document.createElement("div");
    document.body.append(host);
    const dispose = render(() => <FileTree />, host);

    try {
      await new Promise((resolve) => setTimeout(resolve, 50));
      const canvas = host.querySelector<HTMLElement>(".tree-canvas")!;
      expect(canvas.style.height).toBe("280000px");

      document.documentElement.dataset.density = "compact";
      notifyAppearanceChanged();
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(canvas.style.height).toBe("245000px");
    } finally {
      dispose();
      host.remove();
      stylesheet.remove();
      delete document.documentElement.dataset.density;
    }
  });
});
