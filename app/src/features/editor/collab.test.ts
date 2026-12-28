// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ChangeSet, Text } from "@codemirror/state";
import type { CollabState, CollabSync, NoteSource, NoteState, Revision, SaveOutcome, SourceEdit } from "../../host/types";
import type { EditorBackend } from "./contract";
import { EditorSession, editorTextOf, type EditorBuffer } from "./session";
import { LiveSync } from "./liveSync";
import { collabLabel, composeBatches, rebase, type CollabBackend } from "./collab";

const rev = (hash: string): Revision => ({ size: hash.length, mtime_ms: 1, hash });

function apply(text: string, batches: SourceEdit[][]): string {
  let doc = Text.of(text.split("\n"));
  for (const batch of batches) doc = ChangeSet.of(batch, doc.length).apply(doc);
  return doc.toString();
}

describe("rebase", () => {
  const cases: { base: string; remote: SourceEdit[][]; held: SourceEdit[][] }[] = [
    { base: "hello world", remote: [[{ from: 0, to: 0, insert: "A " }]], held: [[{ from: 11, to: 11, insert: "!" }]] },
    { base: "hello world", remote: [[{ from: 6, to: 11, insert: "there" }]], held: [[{ from: 0, to: 5, insert: "bye" }]] },
    { base: "abc", remote: [[{ from: 1, to: 1, insert: "R" }]], held: [[{ from: 1, to: 1, insert: "L" }]] },
    {
      base: "line one\nline two",
      remote: [[{ from: 0, to: 4, insert: "LINE" }], [{ from: 9, to: 9, insert: "> " }]],
      held: [[{ from: 17, to: 17, insert: "\nthree" }], [{ from: 5, to: 8, insert: "1" }]],
    },
    { base: "x", remote: [], held: [[{ from: 1, to: 1, insert: "y" }]] },
    { base: "x", remote: [[{ from: 0, to: 1, insert: "" }]], held: [] },
  ];

  it.each(cases)("ends on the same text in the editor and in the core (%#)", ({ base, remote, held }) => {
    const out = rebase(remote, held, base.length);
    // The editor had applied `held`, then takes the remote edits.
    const editor = apply(apply(base, held), out.remote);
    // The core had applied `remote`, then takes the rebased typing.
    const core = apply(apply(base, remote), out.local);
    expect(editor).toBe(core);
    expect(composeBatches(remote, base.length).length).toBe(base.length);
  });

  it("labels the collaboration states", () => {
    expect(collabLabel({ kind: "off" })).toBe("");
    expect(collabLabel({ kind: "synced" })).toBe("Shared");
    expect(collabLabel({ kind: "waiting", retry_in_ms: 250, reason: "x" })).toContain("waiting");
  });
});

/** The core's copy of one shared note: the live document and the shared Yrs text. */
class FakeCore implements CollabBackend {
  text = "";
  revision = 0;
  state: CollabState = { kind: "synced" };
  /** Edits another device made, applied on the next pull. */
  incoming: SourceEdit[][] = [];
  /** Edits the next undo returns. */
  undoEdits: SourceEdit[] = [];
  calls: string[] = [];
  pullGate: Promise<void> | null = null;
  resolved: { text: string; diskHash: string } | null = null;
  materializeState: CollabState | null = null;

  live = {
    open: async (_k: string, _p: string, revision: number, source?: string) => {
      if (source !== undefined) this.text = editorTextOf(source);
      this.revision = revision;
      return { revision, blocks: [], pages: [], view_blocks: [] };
    },
    edit: async (_k: string, revision: number, batches: SourceEdit[][]) => {
      this.text = apply(this.text, batches);
      this.revision = revision;
      return { revision, blocks: [], pages: [], view_blocks: [] };
    },
    close: async () => {},
  };

  private reply(batches: SourceEdit[][], revision: number): CollabSync {
    if (batches.length > 0) this.revision = revision;
    return { batches, parse: null, state: this.state, can_undo: true, can_redo: false };
  }
  async open(_key: string, revision: number) {
    this.calls.push("open");
    return this.reply([], revision);
  }
  async pull(_key: string, revision: number) {
    this.calls.push("pull");
    if (this.pullGate) await this.pullGate;
    const batches = this.incoming.splice(0);
    this.text = apply(this.text, batches);
    return this.reply(batches, revision);
  }
  async materialize() {
    this.calls.push("materialize");
    if (this.materializeState) this.state = this.materializeState;
    return this.reply([], this.revision);
  }
  async resolve(_key: string, revision: number, text: string, diskHash: string) {
    this.calls.push("resolve");
    this.resolved = { text, diskHash };
    const batch = [{ from: 0, to: this.text.length, insert: text }];
    this.text = text;
    this.state = { kind: "synced" };
    this.materializeState = null;
    return this.reply([batch], revision);
  }
  async undo(_key: string, revision: number) {
    this.calls.push("undo");
    const batch = this.undoEdits.splice(0);
    this.text = apply(this.text, [batch]);
    return this.reply(batch.length ? [batch] : [], revision);
  }
}

class FakeDisk implements EditorBackend {
  text = "hello";
  hash = "h0";
  saves: string[] = [];
  async read(path: string): Promise<NoteSource> {
    return { path, text: this.text, revision: rev(this.hash), note_entity_id: "dev:1", lossy: false, vault_read_only: false };
  }
  async save(_p: string, text: string): Promise<SaveOutcome> {
    this.saves.push(text);
    this.text = text;
    this.hash = `s${this.saves.length}`;
    return { outcome: "saved", revision: rev(this.hash) };
  }
  async saveEdits(p: string, batches: SourceEdit[][]) { return this.save(p, apply(this.text, batches)); }
  async applyEdits(source: string, batches: SourceEdit[][]) { return apply(source, batches); }
  async check(_p: string, base: Revision): Promise<NoteState> {
    return base.hash === this.hash ? { state: "unchanged" } : { state: "changed", disk: rev(this.hash) };
  }
}

class FakeBuffer implements EditorBuffer {
  text = "";
  origins: string[] = [];
  constructor(private session: () => EditorSession) {}
  getText() { return this.text; }
  replaceText(t: string) { this.text = editorTextOf(t); }
  setReadOnly() {}
  applyEdits(edits: SourceEdit[], change?: { origin: string }) {
    this.text = apply(this.text, [edits]);
    if (change) this.origins.push(change.origin);
  }
  type(at: number, t: string) {
    this.text = this.text.slice(0, at) + t + this.text.slice(at);
    this.session().noteEdit([{ from: at, to: at, insert: t }], this);
  }
}

async function sharedSession(state: CollabState = { kind: "synced" }) {
  const core = new FakeCore();
  core.state = state;
  const disk = new FakeDisk();
  const live = new LiveSync("key", "Note.md", core.live, 10);
  let s!: EditorSession;
  const buf = new FakeBuffer(() => s);
  s = new EditorSession("vault-a", "Note.md", disk, 100, live, core);
  s.attachBuffer(buf);
  await s.load();
  await vi.advanceTimersByTimeAsync(0);
  return { core, disk, live, s, buf };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("a shared note", () => {
  it("stays a local note when the vault does not share it", async () => {
    const { core, disk, s, buf } = await sharedSession({ kind: "off" });
    expect(core.calls).toEqual(["open"]);
    expect(s.collabState).toBeNull();
    buf.type(5, "!");
    await vi.advanceTimersByTimeAsync(200);
    expect(disk.saves).toEqual(["hello!"]);
  });

  it("applies another device's edits without history and never sends them back", async () => {
    const { core, s, buf } = await sharedSession();
    expect(s.collabState).toEqual({ kind: "synced" });
    buf.type(5, " mine");
    await vi.advanceTimersByTimeAsync(20);
    expect(core.text).toBe("hello mine");
    core.incoming = [[{ from: 0, to: 0, insert: "theirs " }]];
    await s.handleEvent({ type: "collab_changed", entities: ["dev:1"], config: false });
    expect(s.text).toBe("theirs hello mine");
    expect(buf.text).toBe("theirs hello mine");
    expect(buf.origins).toContain("remote");
    // The remote edit went to the core by pull only, not again through the live feed.
    await vi.advanceTimersByTimeAsync(20);
    expect(core.text).toBe("theirs hello mine");
  });

  it("rebases typing that happens while a pass is out", async () => {
    const { core, s, buf } = await sharedSession();
    let open!: () => void;
    core.pullGate = new Promise((resolve) => { open = resolve; });
    core.incoming = [[{ from: 0, to: 0, insert: "R" }]];
    const pulling = s.shared!.pull();
    await vi.advanceTimersByTimeAsync(0);
    buf.type(5, "L"); // "helloL" in the editor; the core has not seen it
    open();
    await pulling;
    await vi.advanceTimersByTimeAsync(50);
    expect(s.text).toBe("RhelloL");
    expect(core.text).toBe("RhelloL");
  });

  it("writes through the core instead of saving the file itself", async () => {
    const { core, disk, s, buf } = await sharedSession();
    buf.type(0, "x");
    await vi.advanceTimersByTimeAsync(200);
    expect(core.calls).toContain("materialize");
    expect(disk.saves).toEqual([]);
    expect(s.status().kind).toBe("clean");
  });

  it("undoes through the shared document, keeping peers' edits", async () => {
    const { core, s, buf } = await sharedSession();
    buf.type(5, "!");
    await vi.advanceTimersByTimeAsync(20);
    core.undoEdits = [{ from: 5, to: 6, insert: "" }];
    expect(s.undo()).toBe(true);
    await vi.advanceTimersByTimeAsync(20);
    expect(core.calls).toContain("undo");
    expect(s.text).toBe("hello");
    expect(buf.text).toBe("hello");
  });

  it("waits the core's backoff delay before retrying, and Retry sync goes at once", async () => {
    const { core, s } = await sharedSession();
    core.state = { kind: "waiting", retry_in_ms: 1000, reason: "sync incomplete" };
    await s.shared!.pull();
    const pulls = () => core.calls.filter((call) => call === "pull").length;
    expect(pulls()).toBe(1);
    await vi.advanceTimersByTimeAsync(999);
    expect(pulls()).toBe(1);
    await vi.advanceTimersByTimeAsync(2);
    expect(pulls()).toBe(2);
    core.state = { kind: "synced" };
    await s.shared!.retryNow();
    expect(pulls()).toBe(3);
    await vi.advanceTimersByTimeAsync(5000);
    expect(pulls()).toBe(3);
  });

  it("shows a pause as a conflict and resolves it through the core", async () => {
    const { core, disk, s, buf } = await sharedSession();
    disk.text = "outside";
    disk.hash = "x1";
    core.materializeState = { kind: "paused", disk_hash: "x1" };
    buf.type(5, "!");
    await vi.advanceTimersByTimeAsync(200);
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "changed_on_disk" });
    await s.keepMine();
    expect(core.resolved).toEqual({ text: "hello!", diskHash: "x1" });
    expect(s.status().kind).toBe("clean");
    expect(disk.saves).toEqual([]);
  });

  it("leaves no draft behind on close: the text is in the shared log", async () => {
    const { s, buf } = await sharedSession();
    buf.type(0, "x");
    expect(await s.close()).toBeNull();
  });
});

describe("closing a shared note", () => {
  it("sends typing that is still waiting to be sent, also while paused", async () => {
    const { core, s, buf } = await sharedSession({ kind: "paused", disk_hash: "h0" });
    buf.type(5, " tail");
    await s.close();
    expect(core.text).toBe("hello tail");
  });

  it("hands the text back when the core can no longer take it", async () => {
    const { core, s, buf } = await sharedSession();
    core.live.edit = async () => { throw new Error("gone"); };
    buf.type(5, " tail");
    await expect(s.close()).resolves.toBe("hello tail");
  });
});
