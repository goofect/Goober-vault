// @vitest-environment node
import { describe, expect, it, vi } from "vitest";

vi.mock("../../host", () => ({ host: {} })); // the registry is tested against a fake store

const { flushEditors, loadDrafts, park, parkedPaths, registerSession, takeParked, trackClosing, useDraftStore } =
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

function fakeSession(path: string, unsaved: string | null) {
  return { path: () => path, save: async () => {}, unsavedText: () => unsaved } as unknown as EditorSession;
}

describe("drafts", () => {
  it("writes the text of open notes that cannot be saved before the window closes", async () => {
    const store = new FakeDrafts();
    useDraftStore(store);
    const done = registerSession(fakeSession("Saved.md", null));
    const conflicted = registerSession(fakeSession("Conflict.md", "my text"));
    await flushEditors();
    expect([...store.saved]).toEqual([["Conflict.md", "my text"]]);
    done();
    conflicted();
  });

  it("refuses to finish a flush when a draft cannot be written", async () => {
    const store = new FakeDrafts();
    store.failPut = true;
    useDraftStore(store);
    const s = registerSession(fakeSession("Conflict.md", "my text"));
    await expect(flushEditors()).rejects.toMatchObject({ message: "disk full" });
    s();
    trackClosing(park("/vault", "Closed.md", "kept").catch((e) => Promise.reject(e)));
    await expect(flushEditors()).rejects.toBeTruthy();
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
});
