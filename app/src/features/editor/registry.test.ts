// @vitest-environment node
import { describe, expect, it, vi } from "vitest";

vi.mock("../../host", () => ({ host: {} })); // the registry is tested against a fake store

const { acquireSession, applyCliPatch, dispatchToEditors, flushEditors, loadDrafts, park, parkedPaths, takeParked, trackClosing, useDraftStore } =
  await import("./registry");
import type { DraftStore } from "./contract";
import type { EditorSession } from "./session";

class FakeDrafts implements DraftStore {
  saved = new Map<string, string>();
  failPut = false;
  async put(path: string, text: string) {
    if (this.failPut) throw { code: "io", message: "disk full" };
    this.saved.set(path, text);
  }
  async read(path: string) { return this.saved.get(path) ?? null; }
  async list() { return [...this.saved.keys()]; }
  async remove(path: string) { this.saved.delete(path); }
}

function fakeSession(vaultKey: string, path: string, unsaved: string | null) {
  let currentPath = path;
  return {
    vaultKey,
    path: () => currentPath,
    get registryKey() { return JSON.stringify([vaultKey, currentPath]); },
    async handleEvent(event: { type: string; from?: string; to?: string; in_app?: boolean }) {
      if (event.type === "file_renamed" && event.in_app && event.from === currentPath) currentPath = event.to!;
    },
    applyCliPatch: vi.fn(async () => {}),
    save: async () => {},
    unsavedText: () => unsaved,
  } as unknown as EditorSession;
}

describe("drafts", () => {
  it("writes the text of open notes that cannot be saved before the window closes", async () => {
    const store = new FakeDrafts();
    useDraftStore(store);
    const done = acquireSession("vault-a", "Saved.md", () => fakeSession("vault-a", "Saved.md", null), () => {});
    const conflicted = acquireSession("vault-a", "Conflict.md", () => fakeSession("vault-a", "Conflict.md", "my text"), () => {});
    await flushEditors();
    expect([...store.saved]).toEqual([["Conflict.md", "my text"]]);
    done.release();
    conflicted.release();
  });

  it("refuses to finish a flush when a draft cannot be written", async () => {
    const store = new FakeDrafts();
    store.failPut = true;
    useDraftStore(store);
    const s = acquireSession("vault-a", "Conflict.md", () => fakeSession("vault-a", "Conflict.md", "my text"), () => {});
    await expect(flushEditors()).rejects.toMatchObject({ message: "disk full" });
    s.release();
    trackClosing(park("/vault", "Closed.md", "kept").catch((e) => Promise.reject(e)));
    await expect(flushEditors()).rejects.toBeTruthy();
  });

  it("uses one canonical session per vault key and path", () => {
    const first = acquireSession("vault-a", "Entry.md", () => fakeSession("vault-a", "Entry.md", null), () => {});
    const pane = acquireSession("vault-a", "Entry.md", () => fakeSession("vault-a", "Entry.md", null), () => {});
    const otherVault = acquireSession("vault-b", "Entry.md", () => fakeSession("vault-b", "Entry.md", null), () => {});
    expect(first.created).toBe(true);
    expect(pane.created).toBe(false);
    expect(pane.session).toBe(first.session);
    expect(otherVault.session).not.toBe(first.session);
    first.release();
    pane.release();
    otherVault.release();
  });

  it("rekeys the canonical session after an in-app rename", () => {
    const first = acquireSession("vault-a", "Entry.md", () => fakeSession("vault-a", "Entry.md", null), () => {});
    dispatchToEditors({ type: "file_renamed", from: "Entry.md", to: "Moved/Entry.md", in_app: true });
    const moved = acquireSession("vault-a", "Moved/Entry.md", () => fakeSession("vault-a", "Moved/Entry.md", null), () => {});
    expect(moved.created).toBe(false);
    expect(moved.session).toBe(first.session);
    first.release();
    moved.release();
  });

  it("routes connected CLI patches to the canonical open session", async () => {
    const lease = acquireSession("vault-a", "Entry.md", () => fakeSession("vault-a", "Entry.md", null), () => {});
    const batches = [[{ from: 0, to: 0, insert: "entry" }]];
    await applyCliPatch("vault-a", "Entry.md", batches);
    expect(lease.session.applyCliPatch).toHaveBeenCalledWith(batches);
    lease.release();
  });

  it("lists drafts from earlier sessions and gives their text back once", async () => {
    const store = new FakeDrafts();
    store.saved.set("Old.md", "from yesterday");
    useDraftStore(store);
    await loadDrafts("/vault");
    expect(parkedPaths("/vault")).toContain("Old.md");
    expect(parkedPaths("/other")).not.toContain("Old.md");
    expect(await takeParked("/vault", "Old.md")).toBe("from yesterday");
    expect(parkedPaths("/vault")).not.toContain("Old.md");
    expect(store.saved.has("Old.md")).toBe(true); // removed only once the note is saved
  });

  it("makes a reopened note wait until its previous session has finished closing", async () => {
    let finishClose!: () => void;
    const closed = new Promise<void>((resolve) => (finishClose = resolve));
    const first = acquireSession("vault-r", "Reopen.md", () => fakeSession("vault-r", "Reopen.md", null), () => closed);
    first.release();
    const second = acquireSession("vault-r", "Reopen.md", () => fakeSession("vault-r", "Reopen.md", null), () => {});
    expect(second.created).toBe(true);
    let ready = false;
    void second.ready.then(() => (ready = true));
    await Promise.resolve();
    await Promise.resolve();
    expect(ready).toBe(false);
    finishClose();
    await second.ready;
    expect(ready).toBe(true);
    second.release();
  });
});
