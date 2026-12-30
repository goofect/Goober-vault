// @vitest-environment node
import { describe, expect, it, vi } from "vitest";

vi.mock("../../host", () => ({ host: {} })); // the registry is tested against a fake store

const { acquireSession, applyCliPatch, dispatchToEditors, editorSessionFor, flushEditors, focusEditorForNote, loadDrafts, park, parkedPaths, registerEditorFocus, takeParked, keepPlace, KEPT_NOTES, placeIn, trackClosing, useDraftStore, registerFlush, useActiveVault } =
  await import("./registry");
import type { DraftStore } from "./contract";
import type { DraftSink } from "./draftKeeper";
import { editorSessionKey, type EditorSession } from "./session";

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
  let noteEntityId: string | null = null;
  let registerIdentity: ((id: string) => boolean) | null = null;
  return {
    vaultKey,
    path: () => currentPath,
    get registryKey() { return editorSessionKey(vaultKey, currentPath, noteEntityId); },
    get catalogEntityId() { return noteEntityId; },
    setNoteIdentityRegistrar(register: (id: string) => boolean) { registerIdentity = register; },
    adoptNoteEntityId(id: string) {
      if (noteEntityId === id) return true;
      if (noteEntityId !== null || (registerIdentity && !registerIdentity(id))) return false;
      noteEntityId = id;
      return true;
    },
    async handleEvent(event: { type: string; from?: string; to?: string; in_app?: boolean }) {
      if (event.type === "file_renamed" && event.in_app && event.from === currentPath) currentPath = event.to!;
    },
    applyCliPatch: vi.fn(async () => {}),
    save: async () => {},
    unsavedText: () => unsaved,
    keepDraftsIn() {},
    keepHistoryIn() {},
    draftStored() {},
  } as unknown as EditorSession;
}

describe("drafts", () => {
  it("exposes the open note session and returns focus to its editor", () => {
    const lease = acquireSession("vault-a", "Entry.md", () => fakeSession("vault-a", "Entry.md", null), () => {});
    const focus = vi.fn();
    const unregister = registerEditorFocus(lease.session, focus);

    expect(editorSessionFor("vault-a", "Entry.md")).toBe(lease.session);
    focusEditorForNote("vault-a", "Entry.md");
    unregister();
    focusEditorForNote("vault-a", "Entry.md");
    expect(focus).toHaveBeenCalledOnce();

    lease.release();
    expect(editorSessionFor("vault-a", "Entry.md")).toBeUndefined();
  });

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

  it("gives each open note the draft store, and a flush waits for writes under way", async () => {
    const store = new FakeDrafts();
    let finish!: () => void;
    const put = store.put.bind(store);
    store.put = async (path, text) => {
      await new Promise<void>((resolve) => (finish = resolve));
      await put(path, text);
    };
    useDraftStore(store);
    let sink!: DraftSink;
    const lease = acquireSession("vault-a", "Entry.md", () => {
      const session = fakeSession("vault-a", "Entry.md", null);
      session.keepDraftsIn = (s) => void (sink = s);
      return session;
    }, () => {});
    void sink.put("Entry.md", "kept");
    let flushed = false;
    const flushing = flushEditors().then(() => (flushed = true));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(flushed).toBe(false);
    finish();
    await flushing;
    expect([...store.saved]).toEqual([["Entry.md", "kept"]]);
    lease.release();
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

  it("promotes a temporary path key to the catalog entity ID without replacing the session", () => {
    const first = acquireSession("vault-a", "Entry.md", () => fakeSession("vault-a", "Entry.md", null), () => {});
    expect(first.session.adoptNoteEntityId("note-id-a")).toBe(true);
    expect(first.session.registryKey).toBe(editorSessionKey("vault-a", "Entry.md", "note-id-a"));

    const pane = acquireSession("vault-a", "Entry.md", () => fakeSession("vault-a", "Entry.md", null), () => {});
    expect(pane.created).toBe(false);
    expect(pane.session).toBe(first.session);
    first.release();
    pane.release();
  });

  it("keeps distinct paths separate when a catalog identity is already active elsewhere", () => {
    const original = acquireSession("vault-a", "Entry.md", () => fakeSession("vault-a", "Entry.md", null), () => {});
    expect(original.session.adoptNoteEntityId("note-id-a")).toBe(true);
    const otherPath = acquireSession("vault-a", "Moved.md", () => fakeSession("vault-a", "Moved.md", null), () => {});

    expect(otherPath.session).not.toBe(original.session);
    expect(otherPath.session.adoptNoteEntityId("note-id-a")).toBe(false);
    expect(otherPath.session.catalogEntityId).toBeNull();
    original.release();
    otherPath.release();
  });

  it("rekeys the canonical session after an in-app rename", () => {
    const first = acquireSession("vault-a", "Entry.md", () => fakeSession("vault-a", "Entry.md", null), () => {});
    expect(first.session.adoptNoteEntityId("note-id-a")).toBe(true);
    const stableKey = first.session.registryKey;
    dispatchToEditors({ type: "file_renamed", from: "Entry.md", to: "Moved/Entry.md", in_app: true });
    expect(first.session.registryKey).toBe(stableKey);
    const moved = acquireSession("vault-a", "Moved/Entry.md", () => fakeSession("vault-a", "Moved/Entry.md", null), () => {});
    expect(moved.created).toBe(false);
    expect(moved.session).toBe(first.session);
    first.release();
    moved.release();
  });

  it("routes connected CLI patches to the canonical open session", async () => {
    const lease = acquireSession("vault-a", "Entry.md", () => fakeSession("vault-a", "Entry.md", null), () => {});
    expect(lease.session.adoptNoteEntityId("note-id-a")).toBe(true);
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
    expect(first.session.adoptNoteEntityId("note-id-r")).toBe(true);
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

it("keeps the place of a bounded number of notes, dropping the one left longest ago", () => {
  const place = { anchor: 1, head: 1, top: 0, margin: 0 };
  for (let i = 0; i <= KEPT_NOTES; i++) {
    keepPlace("vault-a", `${i}.md`, place);
    keepPlace("vault-a", "0.md", place);
  }
  expect(placeIn("vault-a", "0.md")).toEqual(place);
  expect(placeIn("vault-a", "1.md")).toBeUndefined();
  expect(placeIn("vault-b", "0.md")).toBeUndefined();
});

describe("text that must not be lost at quit or vault switch", () => {
  it("retries a parked draft whose write failed, and refuses to close while it still fails", async () => {
    const store = new FakeDrafts();
    useDraftStore(store);
    store.failPut = true;
    await expect(park("vault-a", "Failed.md", "mine")).rejects.toBeTruthy();
    await expect(flushEditors()).rejects.toBeTruthy();
    store.failPut = false;
    await flushEditors();
    expect(store.saved.get("Failed.md")).toBe("mine");
  });

  it("waits for work that other panels have not saved yet", async () => {
    useDraftStore(new FakeDrafts());
    const save = vi.fn(async () => {});
    const unregister = registerFlush(save);
    await flushEditors();
    unregister();
    await flushEditors();
    expect(save).toHaveBeenCalledOnce();
  });

  it("leaves the new vault's drafts alone when an old vault's editor is released", async () => {
    const store = new FakeDrafts();
    useDraftStore(store);
    store.saved.set("Same.md", "the new vault's draft");
    const onRelease = vi.fn(async () => {});
    const session = fakeSession("vault-old", "Same.md", null);
    const retire = vi.fn();
    (session as unknown as { retire: () => void }).retire = retire;
    const lease = acquireSession("vault-old", "Same.md", () => session, onRelease);
    useActiveVault(() => "vault-new");
    lease.release();
    await flushEditors();
    useActiveVault(() => null);
    expect(onRelease).not.toHaveBeenCalled();
    expect(retire).toHaveBeenCalledOnce();
    expect(store.saved.get("Same.md")).toBe("the new vault's draft");
  });
});
