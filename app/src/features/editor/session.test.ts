// @vitest-environment node
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { NoteSource, NoteState, Revision, SaveOutcome, SourceEdit } from "../../host/types";
import type { EditorBackend } from "./contract";
import { linkAt } from "./extensions";
import { parkedPaths, returnParked } from "./registry";
import { EditorSession, editorSessionKey, editorTextOf, type EditorBuffer } from "./session";
import { resolveMerge, threeWayMerge } from "./threeWay";
import { LiveSync } from "./liveSync";

const rev = (hash: string): Revision => ({ size: hash.length, mtime_ms: 1, hash });

function applyBatches(source: string, batches: SourceEdit[][]): string {
  let current = source;
  for (const batch of batches) {
    const bom = current.startsWith("\uFEFF") ? 1 : 0;
    let rawAt = bom;
    let editorAt = 0;
    const offsets = new Map<number, number>([[0, bom]]);
    const terminators: string[] = [];
    while (rawAt < current.length) {
      if (current.startsWith("\r\n", rawAt)) {
        terminators.push("\r\n");
        rawAt += 2;
        editorAt += 1;
        offsets.set(editorAt, rawAt);
      } else if (current[rawAt] === "\r" || current[rawAt] === "\n") {
        terminators.push(current[rawAt]);
        rawAt += 1;
        editorAt += 1;
        offsets.set(editorAt, rawAt);
      } else {
        const point = String.fromCodePoint(current.codePointAt(rawAt)!);
        rawAt += point.length;
        editorAt += point.length;
        offsets.set(editorAt, rawAt);
      }
    }
    const counts = new Map<string, number>();
    for (const ending of terminators) counts.set(ending, (counts.get(ending) ?? 0) + 1);
    const dominant = [...counts].sort((a, b) => b[1] - a[1])[0]?.[0] ?? "\n";
    for (const edit of [...batch].sort((a, b) => b.from - a.from)) {
      const from = offsets.get(edit.from);
      const to = offsets.get(edit.to);
      if (from === undefined || to === undefined) throw new Error("test edit was not a character boundary");
      const insert = edit.insert.replace(/\r\n|\r/g, "\n").replace(/\n/g, dominant);
      current = current.slice(0, from) + insert + current.slice(to);
    }
  }
  return current;
}

/** A disk with one note; `save` is compare-and-swap like notes-core. */
class FakeDisk implements EditorBackend {
  text = "hello";
  hash = "h0";
  lossy = false;
  vaultReadOnly = false;
  noteEntityId: string | null = null;
  missing = false;
  saves: string[] = [];
  missingCode = "not_found";
  gate: Promise<void> | null = null;
  private n = 0;

  external(text: string): Revision {
    this.text = text;
    this.hash = `x${++this.n}`;
    return rev(this.hash);
  }
  async read(path: string): Promise<NoteSource> {
    if (this.missing) throw { code: "not_in_vault", message: "gone" };
    return {
      path,
      text: this.text,
      revision: rev(this.hash),
      note_entity_id: this.noteEntityId,
      lossy: this.lossy,
      vault_read_only: this.vaultReadOnly,
    };
  }
  async save(_path: string, text: string, base: Revision): Promise<SaveOutcome> {
    if (this.gate) await this.gate;
    if (this.missing) throw { code: this.missingCode, message: "No such file" };
    if (base.hash !== this.hash) return { outcome: "conflict", disk: rev(this.hash) };
    this.saves.push(text);
    this.text = text;
    this.hash = `s${++this.n}`;
    return { outcome: "saved", revision: rev(this.hash) };
  }
  async saveEdits(_path: string, batches: SourceEdit[][], base: Revision): Promise<SaveOutcome> {
    return this.save("Note.md", applyBatches(this.text, batches), base);
  }
  async applyEdits(source: string, batches: SourceEdit[][]): Promise<string> {
    return applyBatches(source, batches);
  }
  async check(_path: string, base: Revision): Promise<NoteState> {
    if (this.missing) return { state: "missing" };
    return base.hash === this.hash ? { state: "unchanged" } : { state: "changed", disk: rev(this.hash) };
  }
}

class FakeBuffer implements EditorBuffer {
  text = "";
  readOnly = false;
  constructor(private session: () => EditorSession) {}
  getText() { return this.text; }
  replaceText(t: string) { this.text = editorTextOf(t); }
  setReadOnly(ro: boolean) { this.readOnly = ro; }
  applyEdits(edits: SourceEdit[]) {
    for (const edit of [...edits].sort((a, b) => b.from - a.from)) {
      this.text = this.text.slice(0, edit.from) + edit.insert + this.text.slice(edit.to);
    }
  }
  type(t: string) {
    const from = this.text.length;
    this.text += t;
    this.session().noteEdit([{ from, to: from, insert: t }], this);
  }
  apply(edits: SourceEdit[]) {
    for (const edit of [...edits].sort((a, b) => b.from - a.from)) {
      this.text = this.text.slice(0, edit.from) + edit.insert + this.text.slice(edit.to);
    }
    this.session().noteEdit(edits, this);
  }
}

function setup() {
  const disk = new FakeDisk();
  let s!: EditorSession;
  const buf = new FakeBuffer(() => s);
  s = new EditorSession("vault-a", "Note.md", disk, 1000);
  s.attachBuffer(buf);
  return { disk, buf, s };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("EditorSession", () => {
  it("uses the indexed catalog entity ID as its stable registry key", async () => {
    const { disk, s } = setup();
    disk.noteEntityId = "device:7";
    const register = vi.fn(() => true);
    s.setNoteIdentityRegistrar(register);

    await s.load();

    expect(s.catalogEntityId).toBe("device:7");
    expect(register).toHaveBeenCalledWith("device:7");
    expect(s.registryKey).toBe(editorSessionKey("vault-a", "Note.md", "device:7"));
    expect(s.adoptNoteEntityId("device:8")).toBe(false);
  });

  it("refuses to load content when another path already owns the catalog identity", async () => {
    const { disk, s } = setup();
    disk.noteEntityId = "device:7";
    s.setNoteIdentityRegistrar(() => false);

    await s.load();

    expect(s.catalogEntityId).toBeNull();
    expect(s.status()).toMatchObject({ kind: "error" });
    expect(s.text).toBe("");
  });

  it("loads, autosaves after a pause, and returns to clean", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    expect(s.status().kind).toBe("clean");
    buf.type(" world");
    expect(s.status().kind).toBe("dirty");
    await vi.advanceTimersByTimeAsync(1000);
    expect(disk.saves).toEqual(["hello world"]);
    expect(s.status().kind).toBe("clean");
  });

  it("keeps edits made during a save dirty and saves them next", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    let open!: () => void;
    disk.gate = new Promise((r) => (open = r));
    buf.type("1");
    const first = s.save();
    buf.type("2");
    void s.save(); // coalesces into one follow-up
    open();
    disk.gate = null;
    await first;
    await vi.advanceTimersByTimeAsync(0);
    expect(disk.saves).toEqual(["hello1", "hello12"]);
    expect(s.status().kind).toBe("clean");
  });

  it("refuses a stale save and never overwrites the external change", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    disk.external("from elsewhere");
    buf.type("!");
    await s.save();
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "save_rejected" });
    expect(disk.text).toBe("from elsewhere");
    // No autosave while in conflict.
    buf.type("?");
    await vi.advanceTimersByTimeAsync(5000);
    expect(disk.text).toBe("from elsewhere");
  });

  it("reloads a clean buffer silently when the file changes on disk", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    await s.handleEvent({ type: "file_changed", path: "Note.md", revision: disk.external("new text") });
    expect(buf.text).toBe("new text");
    expect(s.status().kind).toBe("clean");
  });

  it("turns an external change into a conflict when the buffer is dirty", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    buf.type(" mine");
    await s.handleEvent({ type: "file_changed", path: "Note.md", revision: disk.external("theirs") });
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "changed_on_disk" });
    expect(buf.text).toBe("hello mine");

    await s.showDisk();
    expect(s.diskText()).toBe("theirs");
    await s.keepMine();
    expect(disk.text).toBe("hello mine");
    expect(s.status().kind).toBe("clean");
    expect(s.diskText()).toBeNull();
  });

  it("does not lose text typed while keep-mine is preparing the file", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    buf.type(" mine");
    await s.handleEvent({ type: "file_changed", path: "Note.md", revision: disk.external("theirs") });

    const keeping = s.keepMine();
    const apply = disk.applyEdits.bind(disk);
    disk.applyEdits = async (source, batches) => {
      const result = await apply(source, batches);
      buf.type(" later");
      return result;
    };
    await keeping;
    disk.applyEdits = apply;
    await vi.advanceTimersByTimeAsync(5000);

    expect(disk.text).toBe("hello mine later");
    expect(s.dirty).toBe(false);
  });

  it("can take the disk version instead", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    buf.type(" mine");
    await s.handleEvent({ type: "file_changed", path: "Note.md", revision: disk.external("theirs") });
    await s.reloadFromDisk();
    expect(buf.text).toBe("theirs");
    expect(s.status().kind).toBe("clean");
    expect(s.dirty).toBe(false);
  });

  it("ignores the echo of its own save, even when it arrives mid-save", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    let open!: () => void;
    disk.gate = new Promise((r) => (open = r));
    buf.type("!");
    const saving = s.save();
    // The watcher reports the write before the save call returns.
    void s.handleEvent({ type: "note_saved", path: "Note.md", revision: rev("s1") });
    open();
    await saving;
    expect(s.status().kind).toBe("clean");
    expect(buf.text).toBe("hello!");
  });

  it("keeps typing that happens while a changed file is being re-read", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    const revision = disk.external("theirs");
    const reading = s.handleEvent({ type: "file_changed", path: "Note.md", revision });
    buf.type("x"); // before the read resolves
    await reading;
    expect(buf.text).toBe("hellox");
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "changed_on_disk" });
  });

  it("follows renames and reports deletions without dropping text", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    await s.handleEvent({ type: "file_renamed", from: "Note.md", to: "Moved.md", in_app: true });
    expect(s.path()).toBe("Moved.md");
    buf.type(" kept");
    disk.missing = true;
    await s.save();
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "removed" });
    expect(buf.text).toBe("hello kept");
  });

  it("waits briefly on load for a just-created note to be listed", async () => {
    vi.useFakeTimers();
    try {
      const { disk, s } = setup();
      disk.missing = true;
      const loading = s.load();
      await vi.advanceTimersByTimeAsync(250);
      expect(s.status().kind).toBe("loading");
      disk.missing = false;
      await vi.runAllTimersAsync();
      await loading;
      expect(s.status().kind).toBe("clean");
    } finally {
      vi.useRealTimers();
    }
  });

  it("loads a just-created note once an index pass lists it, then saves typing", async () => {
    const { disk, buf, s } = setup();
    disk.missing = true;
    vi.useFakeTimers();
    try {
      const loading = s.load();
      await vi.runAllTimersAsync();
      await loading;
    } finally {
      vi.useRealTimers();
    }
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "removed" });
    disk.missing = false;
    await s.recheckRemoved();
    expect(s.status().kind).toBe("clean");
    buf.type(" typed");
    await s.save();
    expect(disk.saves).toEqual(["hello typed"]);
  });

  it("resumes saving when a note missing at save time is listed again", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    buf.type(" kept");
    disk.missing = true;
    await s.save();
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "removed" });
    disk.missing = false;
    await s.recheckRemoved();
    expect(s.status().kind).toBe("dirty");
    await s.save();
    expect(disk.saves).toEqual(["hello kept"]);
  });

  it("detaches an external rename and retains the old path as a removed conflict", async () => {
    const { buf, s } = setup();
    await s.load();
    buf.type(" mine");
    await s.handleEvent({ type: "file_renamed", from: "Note.md", to: "Moved.md", in_app: false });
    expect(s.path()).toBe("Note.md");
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "removed" });
    expect(buf.text).toBe("hello mine");
  });

  it("shares edits and undo history across attached buffers", async () => {
    const disk = new FakeDisk();
    let s!: EditorSession;
    const first = new FakeBuffer(() => s);
    const second = new FakeBuffer(() => s);
    s = new EditorSession("vault-a", "Note.md", disk, 1000);
    s.attachBuffer(first);
    s.attachBuffer(second);
    await s.load();

    first.type("!");
    expect(first.text).toBe("hello!");
    expect(second.text).toBe("hello!");
    expect(s.text).toBe("hello!");
    expect(s.undo()).toBe(true);
    expect(first.text).toBe("hello");
    expect(second.text).toBe("hello");
    expect(s.redo()).toBe(true);
    expect(first.text).toBe("hello!");
    expect(second.text).toBe("hello!");
  });

  it("records inspector and task edits in the shared session history", async () => {
    const disk = new FakeDisk();
    let s!: EditorSession;
    const first = new FakeBuffer(() => s);
    const second = new FakeBuffer(() => s);
    s = new EditorSession("vault-a", "Note.md", disk, 1000);
    s.attachBuffer(first);
    s.attachBuffer(second);
    await s.load();

    s.applySessionEdits([{ from: 0, to: 5, insert: "entry" }], "inspector");
    expect(first.text).toBe("entry");
    expect(second.text).toBe("entry");
    expect(s.undo()).toBe(true);
    expect(first.text).toBe("hello");
    expect(second.text).toBe("hello");
    expect(s.redo()).toBe(true);
    expect(first.text).toBe("entry");

    s.applySessionEdits([{ from: 0, to: 5, insert: "item!" }], "task");
    expect(first.text).toBe("item!");
    expect(s.undo()).toBe(true);
    expect(first.text).toBe("entry");
  });

  it("compares base, draft and disk, then saves only a confirmed merge against disk", async () => {
    const disk = new FakeDisk();
    disk.text = "first\nsecond\nthird\n";
    let s!: EditorSession;
    const first = new FakeBuffer(() => s);
    const second = new FakeBuffer(() => s);
    s = new EditorSession("vault-a", "Note.md", disk, 1000);
    s.attachBuffer(first);
    s.attachBuffer(second);
    await s.load();

    first.apply([{ from: 0, to: 5, insert: "FIRST" }]);
    disk.external("first\nsecond\nTHIRD\n");
    await s.handleEvent({ type: "file_changed", path: "Note.md", revision: rev(disk.hash) });
    const snapshot = await s.conflictSnapshot();
    expect(snapshot).toMatchObject({
      base: "first\nsecond\nthird\n",
      draft: "FIRST\nsecond\nthird\n",
      disk: "first\nsecond\nTHIRD\n",
    });
    expect(first.text).toBe(snapshot.draft);
    expect(second.text).toBe(snapshot.draft);

    expect(await s.applyConflictCompare(snapshot, "FIRST\nsecond\nTHIRD\n")).toBe("saved");
    expect(disk.text).toBe("FIRST\nsecond\nTHIRD\n");
    expect(first.text).toBe(disk.text);
    expect(second.text).toBe(disk.text);
    expect(s.status().kind).toBe("clean");
  });

  it("rejects a compare result when either the draft or disk moved on", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    buf.type(" mine");
    disk.external("theirs");
    await s.handleEvent({ type: "file_changed", path: "Note.md", revision: rev(disk.hash) });
    const draftSnapshot = await s.conflictSnapshot();
    buf.type(" later");
    expect(await s.applyConflictCompare(draftSnapshot, "chosen")).toBe("stale_draft");
    expect(disk.text).toBe("theirs");

    const diskSnapshot = await s.conflictSnapshot();
    disk.external("newer disk");
    expect(await s.applyConflictCompare(diskSnapshot, "chosen")).toBe("stale_disk");
    expect(buf.text).toBe("hello mine later");
    expect(disk.text).toBe("newer disk");
  });

  it("applies clean CLI patches to every view without keeping undo history", async () => {
    const disk = new FakeDisk();
    let s!: EditorSession;
    const first = new FakeBuffer(() => s);
    const second = new FakeBuffer(() => s);
    s = new EditorSession("vault-a", "Note.md", disk, 1000);
    s.attachBuffer(first);
    s.attachBuffer(second);
    await s.load();
    first.type("!");
    await s.save();
    expect(s.status().kind).toBe("clean");

    await s.applyCliPatch([[{ from: 5, to: 6, insert: "?" }]]);
    expect(disk.text).toBe("hello?");
    expect(first.text).toBe("hello?");
    expect(second.text).toBe("hello?");
    expect(s.undo()).toBe(false);
  });

  it("rejects a CLI patch for a dirty session and reports a stale clean patch", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    buf.type(" mine");
    await expect(s.applyCliPatch([[{ from: 0, to: 1, insert: "H" }]]))
      .rejects.toMatchObject({ code: "session_dirty" });
    expect(disk.text).toBe("hello");

    await s.save();
    disk.external("changed elsewhere");
    await expect(s.applyCliPatch([[{ from: 0, to: 1, insert: "H" }]]))
      .rejects.toThrow("conflicted with a newer disk revision");
    expect(disk.text).toBe("changed elsewhere");
  });

  it("asks the disk when a save fails with an error that does not say the file is gone", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    buf.type("!");
    disk.missing = true;
    disk.missingCode = "io";
    await s.save();
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "removed" });
  });

  it("opens notes that are not valid UTF-8 read-only and never saves them", async () => {
    const { disk, buf, s } = setup();
    disk.lossy = true;
    await s.load();
    expect(s.status().kind).toBe("read_only");
    expect(buf.readOnly).toBe(true);
    await s.save();
    expect(disk.saves).toEqual([]);
  });

  it("opens every note read-only in a read-only vault and never saves", async () => {
    const { disk, buf, s } = setup();
    disk.vaultReadOnly = true;
    await s.load();
    expect(s.status()).toMatchObject({ kind: "read_only", reason: "vault_read_only" });
    expect(buf.readOnly).toBe(true);
    await s.save();
    expect(disk.saves).toEqual([]);
  });

  it("edits mixed line endings without normalizing untouched lines, BOM, or later revisions", async () => {
    const { disk, buf, s } = setup();
    disk.text = "\uFEFFa\r\nb\r\nc\nd\re";
    await s.load();
    expect(buf.text).toBe("a\nb\nc\nd\ne");
    expect(s.status().kind).toBe("clean");
    expect(disk.saves).toEqual([]);

    buf.apply([
      { from: 0, to: 1, insert: "A" },
      { from: 2, to: 3, insert: "B" },
    ]);
    buf.apply([
      { from: 2, to: 3, insert: "β\nrow" },
      { from: 6, to: 7, insert: "D" },
    ]);
    buf.apply([{ from: 12, to: 13, insert: "E" }]);
    await s.save();

    expect(disk.text).toBe("\uFEFFA\r\nβ\r\nrow\r\nc\nD\rE");
    expect(disk.saves).toEqual(["\uFEFFA\r\nβ\r\nrow\r\nc\nD\rE"]);
    expect(s.status().kind).toBe("clean");
  });

  it("never shows a view new text with the previous text's live parse", async () => {
    const disk = new FakeDisk();
    const live = new LiveSync("key", "Note.md", {
      open: async (_key, _path, revision) => ({ revision, blocks: [], pages: [], view_blocks: [] }),
      edit: async (_key, revision) => ({ revision, blocks: [], pages: [], view_blocks: [] }),
      close: async () => {},
    });
    const s = new EditorSession("vault-a", "Note.md", disk, 1000, live);
    await s.load();
    await vi.advanceTimersByTimeAsync(0);
    expect(live.parse()).not.toBeNull();

    const seen: unknown[] = [];
    const buf = new FakeBuffer(() => s);
    s.attachBuffer(buf);
    buf.replaceText = () => { seen.push(live.parse()); };
    await s.handleEvent({ type: "file_changed", path: "Note.md", revision: disk.external("new") });
    await vi.advanceTimersByTimeAsync(0);
    s.restore("draft");
    expect(seen).toEqual([null, null]);
  });

  it("takes in an outside write without dropping text typed meanwhile", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    const read = disk.read.bind(disk);
    disk.read = async (path) => {
      const doc = await read(path);
      buf.type(" typed");
      return doc;
    };

    expect(await s.writeOutside(async () => disk.external("hello ^id"))).toBeNull();

    expect(buf.text).toBe("hello typed");
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "changed_on_disk" });
    expect(disk.text).toBe("hello ^id");
  });

  it("detects changes missed by the watcher when checked directly", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    disk.external("changed while away");
    await s.checkDisk();
    expect(buf.text).toBe("changed while away");
  });

  it("flushes unsaved text when closed", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    buf.type("!");
    expect(await s.close()).toBeNull();
    expect(disk.saves).toEqual(["hello!"]);
  });

  it("saves its own text after closing, not the next note's that the view now shows", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    let open!: () => void;
    disk.gate = new Promise((r) => (open = r));
    buf.type("1");
    void s.save();
    buf.type("2"); // typed during the save: needs a follow-up save
    const closing = s.close();
    buf.text = "the next note"; // the view has moved on
    open();
    disk.gate = null;
    expect(await closing).toBeNull();
    expect(disk.saves).toEqual(["hello1", "hello12"]);
    expect(disk.text).toBe("hello12");
  });

  it("hands back text it could not save, and restores it as a conflict", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    disk.external("from elsewhere");
    buf.type(" mine");
    expect(await s.close()).toBe("hello mine");
    expect(disk.text).toBe("from elsewhere");

    const again = setup();
    again.disk.text = "from elsewhere";
    await again.s.load();
    again.s.restore("hello mine");
    expect(again.buf.text).toBe("hello mine");
    expect(again.s.status()).toMatchObject({ kind: "conflict", reason: "kept_draft" });
    await vi.advanceTimersByTimeAsync(5000);
    expect(again.disk.saves).toEqual([]); // never saved without a choice
    await again.s.keepMine();
    expect(again.disk.text).toBe("hello mine");
  });

  it("does not replace text typed since the load with a restored draft", async () => {
    const { buf, s } = setup();
    await s.load();
    buf.type(" typed");
    expect(s.restore("older draft")).toBe(false);
    expect(await s.close()).not.toBe("older draft");
  });

  it("keeps a restored draft in conflict through a disk check or a failed action", async () => {
    const { disk, buf, s } = setup();
    disk.text = "newer on disk";
    await s.load();
    s.restore("stale draft");

    await s.checkDisk();
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "kept_draft" });
    await s.save();
    expect(disk.text).toBe("newer on disk");

    const read = disk.read.bind(disk);
    disk.read = async () => { throw { code: "io", message: "busy" }; };
    await s.showDisk();
    disk.read = read;
    buf.type("!");
    await vi.advanceTimersByTimeAsync(5000);
    expect(disk.saves).toEqual([]);
    expect(s.status()).toMatchObject({ kind: "conflict" });
    expect(await s.close()).toBe("stale draft!");
  });

  it("offers a choice again when a restored draft's file is removed and returns", async () => {
    const { disk, s } = setup();
    await s.load();
    s.restore("kept draft");
    await s.handleEvent({ type: "file_removed", path: "Note.md" });
    await s.checkDisk();
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "changed_on_disk" });
    expect(disk.saves).toEqual([]);
  });

  it("does not raise a conflict for a CRLF draft equal to the file", async () => {
    const { disk, s } = setup();
    disk.text = "a\r\nb\r\n";
    await s.load();
    expect(s.restore("a\r\nb\r\n")).toBe(true);
    expect(s.status().kind).toBe("clean");
    expect(s.dirty).toBe(false);
  });

  it("makes the person choose between a restored draft and newer disk text", async () => {
    const { disk, s } = setup();
    disk.text = "newer on disk";
    await s.load();
    s.restore("kept draft");

    const snapshot = await s.conflictSnapshot();
    const plan = threeWayMerge(snapshot.base, snapshot.draft, snapshot.disk);
    expect(snapshot.base).toBe("");
    expect(plan.conflicts).toHaveLength(1);
    expect(resolveMerge(plan, {})).toBeNull();

    expect(await s.applyConflictCompare(snapshot, resolveMerge(plan, { 0: "draft" })!)).toBe("saved");
    expect(disk.text).toBe("kept draft");
  });

  it("restores text for a note that is gone, as removed", async () => {
    const { disk, buf, s } = setup();
    disk.missing = true;
    vi.useFakeTimers();
    try {
      const loading = s.load();
      await vi.runAllTimersAsync();
      await loading;
    } finally {
      vi.useRealTimers();
    }
    s.restore("kept text");
    expect(buf.text).toBe("kept text");
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "removed" });
  });
});

describe("text that is not on disk yet", () => {
  it("saves at a bounded interval while typing never pauses", async () => {
    const { disk, buf, s } = setup();
    await s.load();
    // 20 s of typing with no gap as long as the autosave pause.
    for (let i = 0; i < 40; i++) {
      buf.type("w");
      await vi.advanceTimersByTimeAsync(500);
    }
    // No more than the last 5 s (10 keystrokes) may be only in memory.
    expect(disk.text.length).toBeGreaterThanOrEqual("hello".length + 30);
    expect(disk.saves.length).toBeLessThanOrEqual(5); // bounded, not once a keystroke
    await s.close();
  });
});

describe("drafts of text that cannot be saved", () => {
  async function setupDrafts(text = "hello") {
    const all = setup();
    all.disk.text = text;
    const drafts = new Map<string, string>();
    all.s.keepDraftsIn({
      put: async (path, value) => void drafts.set(path, value),
      remove: async (path) => void drafts.delete(path),
    });
    await all.s.load();
    return { ...all, drafts };
  }

  /** A conflicted note: "hello mine" in the editor, "external" on disk. */
  async function conflicted() {
    const all = await setupDrafts();
    all.buf.type(" mine");
    await all.s.handleEvent({ type: "file_changed", path: "Note.md", revision: all.disk.external("external") });
    return all;
  }

  it("stores the text of a conflicted note, and what is typed after, without writing the file", async () => {
    const { disk, buf, drafts } = await conflicted();
    await vi.advanceTimersByTimeAsync(1000);
    expect(drafts.get("Note.md")).toBe("hello mine");
    buf.type(" more");
    await vi.advanceTimersByTimeAsync(1000);
    expect(drafts.get("Note.md")).toBe("hello mine more");
    expect(disk.text).toBe("external");
    expect(disk.saves).toEqual([]);
  });

  it("stores a conflicted draft at a bounded interval while typing never pauses", async () => {
    const { buf, drafts } = await conflicted();
    for (let i = 0; i < 40; i++) {
      buf.type("w");
      await vi.advanceTimersByTimeAsync(500);
    }
    expect(drafts.get("Note.md")!.length).toBeGreaterThanOrEqual("hello mine".length + 30);
  });

  it("keeps the line endings and BOM of the note in its draft", async () => {
    const { disk, buf, s, drafts } = await setupDrafts("\uFEFFa\r\nb\r\n");
    buf.type("c\n");
    await s.handleEvent({ type: "file_changed", path: "Note.md", revision: disk.external("x") });
    await vi.advanceTimersByTimeAsync(1000);
    expect(drafts.get("Note.md")).toBe("\uFEFFa\r\nb\r\nc\r\n");
  });

  it("stores the text of a note that was removed outside", async () => {
    const { disk, buf, s, drafts } = await setupDrafts();
    buf.type(" mine");
    disk.missing = true;
    await s.handleEvent({ type: "file_removed", path: "Note.md" });
    await vi.advanceTimersByTimeAsync(1000);
    expect(drafts.get("Note.md")).toBe("hello mine");
  });

  it("stores the text of a note whose save failed, and drops it once a save succeeds", async () => {
    const { disk, buf, s, drafts } = await setupDrafts();
    const save = disk.save.bind(disk);
    disk.save = async () => { throw { code: "io", message: "not permitted" }; };
    buf.type("!");
    await vi.advanceTimersByTimeAsync(3000);
    expect(s.status().kind).toBe("error");
    expect(drafts.get("Note.md")).toBe("hello!");
    disk.save = save;
    await s.save();
    await vi.advanceTimersByTimeAsync(0);
    expect(disk.text).toBe("hello!");
    expect([...drafts]).toEqual([]);
  });

  it("keeps no draft older than the file once saving works again while typing goes on", async () => {
    const { disk, buf, s, drafts } = await setupDrafts();
    const save = disk.save.bind(disk);
    disk.save = async () => { throw { code: "io", message: "not permitted" }; };
    buf.type("!");
    await vi.advanceTimersByTimeAsync(3000);
    expect(drafts.get("Note.md")).toBe("hello!");
    let open!: () => void;
    disk.gate = new Promise((r) => (open = r));
    disk.save = save;
    buf.type("2");
    const saving = s.save();
    buf.type("3"); // still unsaved when the save lands
    open();
    disk.gate = null;
    await saving;
    await vi.advanceTimersByTimeAsync(0);
    expect(disk.text).toBe("hello!2");
    const stored = drafts.get("Note.md");
    expect(stored === undefined || stored === "hello!23").toBe(true);
    await s.close();
  });

  it("drops the draft when the person takes the disk version or keeps theirs", async () => {
    for (const choose of ["reloadFromDisk", "keepMine"] as const) {
      const { s, drafts } = await conflicted();
      await vi.advanceTimersByTimeAsync(1000);
      expect(drafts.size).toBe(1);
      await s[choose]();
      await vi.advanceTimersByTimeAsync(0);
      expect([...drafts]).toEqual([]);
    }
  });

  it("drops a restored draft once it is resolved", async () => {
    const { disk, s, drafts } = await setupDrafts();
    drafts.set("Note.md", "kept");
    s.restore("kept");
    await s.keepMine();
    await vi.advanceTimersByTimeAsync(0);
    expect(disk.text).toBe("kept");
    expect([...drafts]).toEqual([]);
  });

  it("moves the draft with a note renamed in the app", async () => {
    const { s, drafts } = await conflicted();
    await vi.advanceTimersByTimeAsync(1000);
    await s.handleEvent({ type: "file_renamed", from: "Note.md", to: "Moved.md", in_app: true });
    await vi.advanceTimersByTimeAsync(1000);
    expect([...drafts]).toEqual([["Moved.md", "hello mine"]]);
  });

  it("stores nothing for a note that failed to open", async () => {
    const all = setup();
    const put = vi.fn(async () => {});
    all.s.keepDraftsIn({ put, remove: async () => {} });
    all.disk.missing = true;
    const loading = all.s.load();
    await vi.advanceTimersByTimeAsync(5000);
    await loading;
    expect(put).not.toHaveBeenCalled();
    expect(await all.s.close()).toBeNull();
  });
});

describe("a kept draft of a note that was gone when it was reopened", () => {
  /** Reopened from "Not saved" while the file is missing, as after NOTES-5's steps. */
  async function reopenedMissing() {
    const all = setup();
    all.disk.missing = true;
    const loading = all.s.load();
    await vi.advanceTimersByTimeAsync(5000);
    await loading;
    all.s.restore("base DIRTY");
    expect(all.s.status()).toMatchObject({ kind: "conflict", reason: "removed" });
    all.disk.missing = false;
    all.disk.external("base");
    return all;
  }

  const ways: [string, (s: EditorSession, disk: FakeDisk) => Promise<void>][] = [
    ["the file appears again", (s) => s.handleEvent({ type: "file_created", path: "Note.md" })],
    ["the file is reported changed", (s, disk) => s.handleEvent({ type: "file_changed", path: "Note.md", revision: rev(disk.hash) })],
    ["\"Check again\" is pressed", (s) => s.checkDisk()],
    ["an index pass ends", (s) => s.recheckRemoved()],
  ];

  it.each(ways)("offers the choice when %s", async (_way, notice) => {
    const { disk, buf, s } = await reopenedMissing();
    await notice(s, disk);
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "changed_on_disk" });
    expect(buf.text).toBe("base DIRTY");
    expect((await s.conflictSnapshot()).disk).toBe("base");
    expect(disk.saves).toEqual([]);
    await s.keepMine();
    expect(disk.text).toBe("base DIRTY");
  });

  it("is simply saved when the file returns holding the same text", async () => {
    const { disk, s } = await reopenedMissing();
    disk.external("base DIRTY");
    await s.checkDisk();
    expect(s.status().kind).toBe("clean");
    expect(s.dirty).toBe(false);
  });

  it("stays removed, and can be tried again, when the returned file cannot be read yet", async () => {
    const { disk, s } = await reopenedMissing();
    const read = disk.read.bind(disk);
    disk.read = async () => { throw { code: "io", message: "busy" }; };
    await s.checkDisk();
    await s.handleEvent({ type: "file_changed", path: "Note.md", revision: rev(disk.hash) });
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "removed" });
    disk.read = read;
    await s.checkDisk();
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "changed_on_disk" });
    await s.keepMine();
    expect(disk.text).toBe("base DIRTY");
  });

  it("stays removed while the file is still missing", async () => {
    const { disk, s } = await reopenedMissing();
    disk.missing = true;
    await s.checkDisk();
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "removed" });
  });
});

describe("a kept draft the editor could not take in", () => {
  /** A note that opens locked while the store holds an earlier session's draft of it. */
  async function locked() {
    const all = setup();
    const drafts = new Map<string, string>([["Note.md", "kept draft"]]);
    all.s.keepDraftsIn({
      put: async (path, value) => void drafts.set(path, value),
      remove: async (path) => void drafts.delete(path),
    });
    all.disk.vaultReadOnly = true;
    await all.s.load();
    expect(all.s.restore("kept draft")).toBe(false);
    return { ...all, drafts };
  }

  it("leaves it alone while the note is removed and returns", async () => {
    const { disk, s, drafts } = await locked();
    disk.missing = true;
    await s.handleEvent({ type: "file_removed", path: "Note.md" });
    await vi.advanceTimersByTimeAsync(10000);
    expect(drafts.get("Note.md")).toBe("kept draft");
    expect(await s.unsavedText()).toBeNull();
    disk.missing = false;
    await s.checkDisk();
    await vi.advanceTimersByTimeAsync(10000);
    expect(drafts.get("Note.md")).toBe("kept draft");
  });

  it("hands nothing back over it when the note closes while removed or moved", async () => {
    const { s, drafts } = await locked();
    await s.handleEvent({ type: "file_renamed", from: "Note.md", to: "Else.md", in_app: false });
    await vi.advanceTimersByTimeAsync(10000);
    expect(await s.close()).toBeNull();
    expect([...drafts]).toEqual([["Note.md", "kept draft"]]);
  });

  it("offers it once the note can be written again", async () => {
    const { disk, buf, s, drafts } = await locked();
    disk.vaultReadOnly = false;
    await s.handleEvent({ type: "file_changed", path: "Note.md", revision: disk.external("newer") });
    expect(s.status()).toMatchObject({ kind: "conflict", reason: "kept_draft" });
    expect(buf.text).toBe("kept draft");
    expect(disk.saves).toEqual([]);
    await s.keepMine();
    await vi.advanceTimersByTimeAsync(0);
    expect(disk.text).toBe("kept draft");
    expect([...drafts]).toEqual([]);
  });

  it("takes it off the parked list once the editor has it, so a later open cannot bring it back", async () => {
    const { disk, s } = await locked();
    s.holdDraft("kept draft", returnParked("held-scope", "Note.md", "kept draft"));
    expect(parkedPaths("held-scope")).toEqual(["Note.md"]);
    disk.vaultReadOnly = false;
    await s.handleEvent({ type: "file_changed", path: "Note.md", revision: disk.external("newer") });
    expect(parkedPaths("held-scope")).toEqual([]);
  });

  it("leaves a draft it could not read where it is", async () => {
    const { disk, s } = setup();
    const put = vi.fn(async () => {});
    const remove = vi.fn(async () => {});
    s.keepDraftsIn({ put, remove });
    await s.load();
    s.holdDraft(null);
    disk.missing = true;
    await s.handleEvent({ type: "file_removed", path: "Note.md" });
    await vi.advanceTimersByTimeAsync(10000);
    expect(await s.close()).toBeNull();
    expect(put).not.toHaveBeenCalled();
    expect(remove).not.toHaveBeenCalled();
  });
});

describe("linkAt", () => {
  it("finds the wikilink or Markdown link under the cursor", () => {
    const line = "See [[Save contract|the contract]] and [docs](Notes%20app.md#Index).";
    expect(linkAt(line, 8)).toBe("Save contract");
    expect(linkAt(line, 4)).toBe("Save contract");
    expect(linkAt(line, 42)).toBe("Notes%20app.md#Index");
    expect(linkAt(line, 36)).toBeNull();
    expect(linkAt("[[Architecture#^save-rule]]", 3)).toBe("Architecture#^save-rule");
  });
});

describe("typing before the note has loaded", () => {
  it("keeps a view read-only until the text is on screen, and never stores a fragment", async () => {
    const disk = new FakeDisk();
    const s = new EditorSession("vault-a", "Note.md", disk, 1000);
    const buf = new FakeBuffer(() => s);
    s.attachBuffer(buf);
    const loading = s.load();
    expect(buf.readOnly).toBe(true);
    const late = new FakeBuffer(() => s);
    s.attachBuffer(late);
    expect(late.readOnly).toBe(true);
    s.noteEdit([{ from: 0, to: 0, insert: "typed" }]);
    await loading;
    expect(buf.readOnly).toBe(false);
    expect(late.readOnly).toBe(false);
    expect(s.dirty).toBe(false);
    await s.close();
  });
});
