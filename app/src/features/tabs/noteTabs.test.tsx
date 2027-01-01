// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ vaultSnapshot: vi.fn(), pathTrash: vi.fn() }));
vi.mock("../../host", () => ({ host, errorText: (e: unknown) => String(e) }));

const info = { root: "/vaults/Alpha", name: "Alpha" };
const tree = (...paths: string[]) => ({
  info,
  diagnostics: [],
  entries: paths.map((path, id) => ({ id, path, name: path, parent: null, kind: "note" })),
});
const PATHS = ["Alpha.md", "Bravo.md", "Charlie.md", "Delta.md"];

/** A fresh module per test; what is saved on the device carries over, as it does between runs. */
async function load(...paths: string[]) {
  vi.resetModules();
  const vault = await import("../../state/vault");
  const tabs = await import("./tabState");
  host.vaultSnapshot.mockResolvedValue(tree(...(paths.length ? paths : PATHS)));
  vault.setState({ info: info as never, vaultKey: "vault-a" });
  await vault.handleVaultEvent({ type: "diagnostics_changed" } as never);
  return { ...vault, ...tabs };
}

type App = Awaited<ReturnType<typeof load>>;
const beside = (app: App, path: string) => app.openBeside(() => app.openNote(path));

let dispose: (() => void) | undefined;
beforeEach(() => localStorage.clear());
afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
});

async function strip() {
  // The same copy of Solid as the fresh modules, or the outer node never updates.
  const { render } = await import("solid-js/web");
  const { NoteTabs } = await import("./NoteTabs");
  const root = document.body.appendChild(document.createElement("div"));
  dispose = render(() => <NoteTabs />, root);
  return {
    names: () => [...root.querySelectorAll('[role="tab"]')].map((tab) => tab.textContent),
    front: () => root.querySelector('[role="tab"][aria-selected="true"]')?.textContent,
    tab: (name: string) => [...root.querySelectorAll<HTMLElement>('[role="tab"]')].find((tab) => tab.textContent === name)!,
    root,
  };
}

describe("note tabs", () => {
  it("shows nothing until a second note is kept open", async () => {
    const app = await load();
    const view = await strip();
    await app.openNote("Alpha.md");
    await app.openNote("Bravo.md");
    expect(view.names()).toEqual([]);
    await beside(app, "Charlie.md");
    expect(view.names()).toEqual(["Bravo", "Charlie"]);
    expect(view.front()).toBe("Charlie");
  });

  it("shows a neighbour when the note in front is trashed", async () => {
    const app = await load();
    const view = await strip();
    const { trash } = await import("../file-tree/actions");
    host.pathTrash.mockResolvedValue(".trash/Bravo.md");
    await app.openNote("Alpha.md");
    await beside(app, "Bravo.md");
    await beside(app, "Charlie.md");
    await app.openNote("Bravo.md");
    await trash("Bravo.md");
    await vi.waitFor(() => expect(app.state.current).toBe("Charlie.md"));
    expect(view.names()).toEqual(["Alpha", "Charlie"]);
    expect(view.front()).toBe("Charlie");
  });

  it("opens a note in the tab in front, and goes to the tab that already has it", async () => {
    const app = await load();
    const view = await strip();
    await app.openNote("Alpha.md");
    await beside(app, "Bravo.md");
    await app.openNote("Charlie.md");
    expect(view.names()).toEqual(["Alpha", "Charlie"]);
    await app.openNote("Alpha.md");
    expect(view.names()).toEqual(["Alpha", "Charlie"]);
    expect(view.front()).toBe("Alpha");
    await beside(app, "Delta.md");
    expect(view.names()).toEqual(["Alpha", "Delta", "Charlie"]);
  });

  it("closes a tab, brings its neighbor forward, and reopens it", async () => {
    const app = await load();
    const view = await strip();
    await app.openNote("Alpha.md");
    await beside(app, "Bravo.md");
    await beside(app, "Charlie.md");
    view.root.querySelector<HTMLButtonElement>('[aria-label="Close Charlie"]')!.click();
    expect(app.state.current).toBe("Bravo.md");
    expect(view.names()).toEqual(["Alpha", "Bravo"]);
    app.closeTab("Alpha.md");
    expect(app.state.current).toBe("Bravo.md");
    app.reopenTab();
    expect(app.state.current).toBe("Alpha.md");
    expect(view.names()).toEqual(["Bravo", "Alpha"]);
    app.closeTab();
    app.closeTab();
    expect(app.state.current).toBeNull();
  });

  it("does nothing more for the keyboard once the page is gone", async () => {
    const app = await load();
    await app.openNote("Alpha.md");
    vi.useFakeTimers();
    try {
      app.closeTab();
      vi.stubGlobal("document", undefined);
      expect(() => vi.advanceTimersByTime(25)).not.toThrow();
    } finally {
      vi.unstubAllGlobals();
      vi.useRealTimers();
    }
  });

  it("moves between tabs and moves a tab along", async () => {
    const app = await load();
    const view = await strip();
    await app.openNote("Alpha.md");
    await beside(app, "Bravo.md");
    app.stepTab(1);
    expect(app.state.current).toBe("Alpha.md");
    app.stepTab(-1);
    expect(app.state.current).toBe("Bravo.md");
    app.shiftTab(-1);
    expect(view.names()).toEqual(["Bravo", "Alpha"]);
    view.tab("Bravo").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    expect(app.state.current).toBe("Alpha.md");
    view.tab("Alpha").dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
    expect(app.state.current).toBe("Bravo.md");
    expect(view.names()).toEqual([]);
  });

  it("keeps a renamed note's tab and drops the tab of a note that is gone", async () => {
    const app = await load();
    const view = await strip();
    await app.openNote("Alpha.md");
    await beside(app, "Bravo.md");
    await beside(app, "Charlie.md");
    host.vaultSnapshot.mockResolvedValue(tree("Echo.md", "Charlie.md", "Delta.md"));
    await app.handleVaultEvent({ type: "file_renamed", from: "Alpha.md", to: "Echo.md", in_app: true } as never);
    await app.handleVaultEvent({ type: "diagnostics_changed" } as never);
    expect(view.names()).toEqual(["Echo", "Charlie"]);
  });

  it("remembers the tabs on this device for each folder, and opens on the one in front", async () => {
    const first = await load();
    await first.openNote("Alpha.md");
    await beside(first, "Bravo.md");
    const app = await load();
    const view = await strip();
    expect(view.names()).toEqual(["Alpha", "Bravo"]);
    app.setState("opening", true);
    app.setState("opening", false);
    expect(app.state.current).toBe("Bravo.md");
    app.setState({ current: null, vaultKey: "vault-b" });
    expect(view.names()).toEqual([]);
  });
});

describe("asking for a new tab", () => {
  it("does so from a file with Ctrl, the middle button, Ctrl+Enter and its menu", async () => {
    const app = await load();
    const { render } = await import("solid-js/web");
    const { FileTree, rowActions } = await import("../file-tree/FileTree");
    const view = await strip();
    const rect = { x: 0, y: 0, top: 0, left: 0, right: 280, bottom: 600, width: 280, height: 600, toJSON() {} };
    HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 280 });
    app.setState({ entries: tree(...PATHS).entries.map((entry) => ({ ...entry, depth: 0 })) as never });
    const root = document.body.appendChild(document.createElement("div"));
    const removeTree = render(() => <FileTree />, root);
    await new Promise((resolve) => setTimeout(resolve, 20));
    const row = (path: string) => root.querySelector<HTMLElement>(`.tree-row[title="${path}"]`)!;
    row("Alpha.md").click();
    row("Bravo.md").dispatchEvent(new MouseEvent("click", { bubbles: true, ctrlKey: true }));
    row("Charlie.md").dispatchEvent(new MouseEvent("auxclick", { bubbles: true, button: 1 }));
    expect(view.names()).toEqual(["Alpha", "Bravo", "Charlie"]);
    app.setState("cursor", "Delta.md");
    root.querySelector(".tree")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", ctrlKey: true, bubbles: true }));
    expect(view.names()).toEqual(["Alpha", "Bravo", "Charlie", "Delta"]);
    app.closeTab("Delta.md");
    rowActions(app.state.entries[3]).find((item) => item.label === "Open in new tab")!.run();
    expect(app.state.current).toBe("Delta.md");
    expect(view.names()).toHaveLength(4);
    removeTree();
  });
});
