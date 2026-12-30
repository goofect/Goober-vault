// @vitest-environment node
// Undo across stores (D98, REQ-EDT-17).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  AppPropertyRestore, AppPropertyState, NoteSource, NoteState, PropertyMoveOutcome, PropertyMoveRequest, Revision,
  SaveOutcome, SourceEdit,
} from "../../host/types";
import type { AppValueBackend, EditorBackend } from "./contract";
import { EditorSession, editorTextOf, type AppPart, type EditorBuffer, type KeptHistory } from "./session";

const rev = (hash: string): Revision => ({ size: hash.length, mtime_ms: 1, hash });

function apply(text: string, edits: SourceEdit[]): string {
  for (const edit of [...edits].sort((a, b) => b.from - a.from)) {
    text = text.slice(0, edit.from) + edit.insert + text.slice(edit.to);
  }
  return text;
}

/** An append-only catalog: every write is a new head; nothing is ever removed. */
class FakeCatalog implements AppValueBackend {
  events: { entity: string; key: string; kind: "set" | "retire"; value: unknown }[] = [];
  private states = new Map<string, AppPropertyState>();
  constructor(private disk: FakeDisk) {}

  state(entity: string, key: string): AppPropertyState {
    return this.states.get(`${entity}\0${key}`) ?? { value: null, heads: [], conflicted: false, present: false };
  }
  /** A write from another device or the CLI. */
  external(entity: string, key: string, value: unknown) {
    this.write(entity, key, "set", value);
  }
  write(entity: string, key: string, kind: "set" | "retire", value: unknown): AppPropertyState {
    this.events.push({ entity, key, kind, value });
    const state = {
      value: kind === "set" ? value : null,
      heads: [`e${this.events.length}`],
      conflicted: false,
      present: kind === "set",
    };
    this.states.set(`${entity}\0${key}`, state);
    return state;
  }
  async read(entity: string, key: string) { return this.state(entity, key); }
  async restore(entity: string, restores: AppPropertyRestore[]) {
    for (const restore of restores) {
      if (JSON.stringify(this.state(entity, restore.key).heads) !== JSON.stringify(restore.expected_heads)) {
        throw { code: "catalog", message: `app-property revision conflict for ${restore.key}` };
      }
    }
    return restores.map((restore) => restore.retire
      ? this.write(entity, restore.key, "retire", null)
      : this.write(entity, restore.key, "set", restore.value));
  }
  /** Promote appends `key:: value` to the note; demote removes that line. */
  async move(request: PropertyMoveRequest): Promise<PropertyMoveOutcome> {
    if (request.source_revision.hash !== this.disk.hash) {
      return { outcome: "conflict", path: request.source_path, disk: rev(this.disk.hash) };
    }
    const key = request.key;
    if (request.source_storage === "app") {
      const state = this.state(request.source_path, key);
      if (JSON.stringify(state.heads) !== JSON.stringify(request.source_app_revision)) {
        throw { code: "catalog", message: "app-property revision conflict" };
      }
      this.disk.write(`${this.disk.text}\n${key}:: ${String(state.value)}`);
      this.write(request.source_path, key, "retire", null);
    } else {
      const line = this.disk.text.split("\n").find((item) => item.startsWith(`${key}:: `));
      if (!line) throw { code: "unsafe_patch", message: "no value to move" };
      const dest = this.state(request.destination_path, key);
      if (JSON.stringify(dest.heads) !== JSON.stringify(request.destination_app_revision ?? [])) {
        throw { code: "catalog", message: "app-property revision conflict" };
      }
      this.write(request.destination_path, key, "set", line.slice(key.length + 3));
      this.disk.write(this.disk.text.replace(`\n${line}`, ""));
    }
    this.moves.push(request);
    return { outcome: "saved", source_revision: rev(this.disk.hash), destination_revision: rev(this.disk.hash) };
  }
  moves: PropertyMoveRequest[] = [];
}

class FakeDisk implements EditorBackend {
  text = "Entry.";
  hash = "h0";
  entity: string | null = null;
  readOnly = false;
  private n = 0;
  app = new FakeCatalog(this);
  write(text: string) {
    this.text = text;
    this.hash = `w${++this.n}`;
  }
  async read(path: string): Promise<NoteSource> {
    return { path, text: this.text, revision: rev(this.hash), note_entity_id: this.entity, lossy: false, vault_read_only: this.readOnly };
  }
  async save(_path: string, text: string, base: Revision): Promise<SaveOutcome> {
    if (base.hash !== this.hash) return { outcome: "conflict", disk: rev(this.hash) };
    this.write(text);
    return { outcome: "saved", revision: rev(this.hash) };
  }
  async saveEdits(path: string, batches: SourceEdit[][], base: Revision): Promise<SaveOutcome> {
    return this.save(path, batches.reduce(apply, this.text), base);
  }
  async applyEdits(source: string, batches: SourceEdit[][]): Promise<string> {
    return batches.reduce(apply, source);
  }
  async check(_path: string, base: Revision): Promise<NoteState> {
    return base.hash === this.hash ? { state: "unchanged" } : { state: "changed", disk: rev(this.hash) };
  }
}

class FakeBuffer implements EditorBuffer {
  text = "";
  readOnly = false;
  constructor(private session: () => EditorSession) {}
  getText() { return this.text; }
  replaceText(text: string) { this.text = editorTextOf(text); }
  setReadOnly(readOnly: boolean) { this.readOnly = readOnly; }
  applyEdits(edits: SourceEdit[]) { this.text = apply(this.text, edits); }
  type(text: string) {
    const from = this.text.length;
    this.text += text;
    this.session().noteEdit([{ from, to: from, insert: text }], this, undefined, "input.type");
  }
}

async function setup() {
  const disk = new FakeDisk();
  let session!: EditorSession;
  const buffer = new FakeBuffer(() => session);
  session = new EditorSession("vault-a", "Note.md", disk, 1000);
  session.attachBuffer(buffer);
  await session.load();
  return { disk, catalog: disk.app, buffer, session };
}

/** What the inspector does for an app field: write, then record the step. */
async function inspectorAppEdit(catalog: FakeCatalog, session: EditorSession, keys: Record<string, unknown>) {
  const part: AppPart = { entity: "Note.md", keys: [] };
  for (const [key, value] of Object.entries(keys)) {
    const before = catalog.state("Note.md", key);
    const written = catalog.write("Note.md", key, "set", value);
    part.keys.push({
      key,
      before: { present: before.present, value: before.value },
      after: { present: true, value },
      heads: written.heads,
    });
  }
  session.recordAppStep(part);
}

async function settle() {
  for (let i = 0; i < 20; i++) await Promise.resolve();
  await vi.runAllTimersAsync();
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("undo across stores (D98)", () => {
  it("undoes typing, a Markdown inspector edit and an app edit in the order done", async () => {
    const { catalog, buffer, session } = await setup();
    buffer.type(" typed");
    session.applySessionEdits([{ from: 0, to: 0, insert: "status:: open\n" }], "inspector");
    await inspectorAppEdit(catalog, session, { field_status: "done" });

    expect(session.undo()).toBe(true);
    await settle();
    expect(catalog.state("Note.md", "field_status").present).toBe(false);
    expect(buffer.text).toBe("status:: open\nEntry. typed");

    expect(session.undo()).toBe(true);
    expect(buffer.text).toBe("Entry. typed");
    expect(session.undo()).toBe(true);
    expect(buffer.text).toBe("Entry.");

    expect(session.redo()).toBe(true);
    expect(session.redo()).toBe(true);
    expect(session.redo()).toBe(true);
    await settle();
    expect(buffer.text).toBe("status:: open\nEntry. typed");
    expect(catalog.state("Note.md", "field_status").value).toBe("done");
  });

  it("appends a restoring event and never removes one", async () => {
    const { catalog, session } = await setup();
    catalog.write("Note.md", "field_status", "set", "open");
    await inspectorAppEdit(catalog, session, { field_status: "done" });
    const before = catalog.events.length;
    session.undo();
    await settle();
    expect(catalog.events.length).toBe(before + 1);
    expect(catalog.events.at(-1)).toMatchObject({ kind: "set", value: "open" });
    expect(catalog.state("Note.md", "field_status").value).toBe("open");
  });

  it("restores an explicit empty value and clears a value that was absent", async () => {
    const { catalog, session } = await setup();
    catalog.write("Note.md", "field_empty", "set", null);
    await inspectorAppEdit(catalog, session, { field_empty: "x", field_new: "y" });
    session.undo();
    await settle();
    expect(catalog.state("Note.md", "field_empty")).toMatchObject({ present: true, value: null });
    expect(catalog.state("Note.md", "field_new").present).toBe(false);
    expect(catalog.events.at(-1)).toMatchObject({ key: "field_new", kind: "retire" });
  });

  it("refuses a stale undo with a notice naming the key, discards it, and undoes the step below next", async () => {
    const { catalog, buffer, session } = await setup();
    buffer.type(" typed");
    await inspectorAppEdit(catalog, session, { field_status: "done" });
    catalog.external("Note.md", "field_status", "other");

    session.undo();
    await settle();
    expect(session.historyNotice()).toContain("field_status");
    expect(catalog.state("Note.md", "field_status").value).toBe("other");
    expect(buffer.text).toBe("Entry. typed");

    session.undo();
    await settle();
    expect(buffer.text).toBe("Entry.");
    expect(session.historyNotice()).toBeNull();

    // Redo passes over the discarded step as well.
    session.redo();
    session.redo();
    await settle();
    expect(buffer.text).toBe("Entry. typed");
    expect(catalog.state("Note.md", "field_status").value).toBe("other");
  });

  it("keeps a step whose write failed for another reason", async () => {
    const { catalog, session } = await setup();
    await inspectorAppEdit(catalog, session, { field_status: "done" });
    const restore = vi.spyOn(catalog, "restore").mockRejectedValueOnce({ code: "io", message: "disk full" });
    session.undo();
    await settle();
    expect(session.historyNotice()).toContain("disk full");
    expect(catalog.state("Note.md", "field_status").value).toBe("done");
    restore.mockRestore();
    session.undo();
    await settle();
    expect(catalog.state("Note.md", "field_status").present).toBe(false);
  });

  it("treats a transition batch as one step", async () => {
    const { catalog, session } = await setup();
    await inspectorAppEdit(catalog, session, { field_status: "done", field_owner: "Alpha" });
    const restore = vi.spyOn(catalog, "restore");
    session.undo();
    await settle();
    expect(restore).toHaveBeenCalledTimes(1);
    expect(restore.mock.calls[0][1].map((item) => item.key)).toEqual(["field_status", "field_owner"]);
    expect(catalog.state("Note.md", "field_status").present).toBe(false);
    expect(catalog.state("Note.md", "field_owner").present).toBe(false);
    expect(session.undo()).toBe(false);
  });

  it("undoes a promote whole through the reverse move, app part first, keeping the history below", async () => {
    const { disk, catalog, buffer, session } = await setup();
    buffer.type(" typed");
    await session.save();
    const app = catalog.write("Note.md", "field_status", "set", "ready");
    const request: PropertyMoveRequest = {
      source_path: "Note.md", source_revision: rev(disk.hash), source_target: { scope: "file" }, source_storage: "app",
      source_app_revision: app.heads, destination_path: "Note.md", destination_revision: rev(disk.hash),
      destination_target: { scope: "file" }, destination_storage: "markdown", destination_app_revision: null,
      key: "field_status",
    };
    expect((await session.moveProperty(request)).outcome).toBe("saved");
    expect(buffer.text).toBe("Entry. typed\nfield_status:: ready");
    expect(session.status().kind).toBe("clean");

    session.undo();
    await settle();
    const reverse = catalog.moves.at(-1)!;
    expect(reverse).toMatchObject({ source_storage: "markdown", destination_storage: "app" });
    expect(catalog.state("Note.md", "field_status").value).toBe("ready");
    expect(buffer.text).toBe("Entry. typed");

    session.undo();
    await settle();
    expect(buffer.text).toBe("Entry.");

    session.redo();
    session.redo();
    await settle();
    expect(buffer.text).toBe("Entry. typed\nfield_status:: ready");
    expect(catalog.state("Note.md", "field_status").present).toBe(false);
  });

  it("refuses the reverse move when the destination changed, leaving both text and value", async () => {
    const { disk, catalog, buffer, session } = await setup();
    const app = catalog.write("Note.md", "field_status", "set", "ready");
    await session.moveProperty({
      source_path: "Note.md", source_revision: rev(disk.hash), source_target: { scope: "file" }, source_storage: "app",
      source_app_revision: app.heads, destination_path: "Note.md", destination_revision: rev(disk.hash),
      destination_target: { scope: "file" }, destination_storage: "markdown", destination_app_revision: null,
      key: "field_status",
    });
    catalog.external("Note.md", "field_status", "other");
    session.undo();
    await settle();
    expect(session.historyNotice()).toContain("field_status");
    expect(buffer.text).toBe("Entry.\nfield_status:: ready");
    expect(catalog.state("Note.md", "field_status").value).toBe("other");
  });

  it("clears history, app steps included, when a CLI patch lands", async () => {
    const { catalog, session } = await setup();
    await inspectorAppEdit(catalog, session, { field_status: "done" });
    await session.applyCliPatch([[{ from: 0, to: 0, insert: "cli " }]]);
    expect(session.undo()).toBe(false);
    await settle();
    expect(catalog.state("Note.md", "field_status").value).toBe("done");
  });
});

describe("undo after the note was closed and opened again", () => {
  async function reopenable() {
    const disk = new FakeDisk();
    disk.entity = "note-1";
    const kept = new Map<string, KeptHistory>();
    const open = async () => {
      let session!: EditorSession;
      const buffer = new FakeBuffer(() => session);
      session = new EditorSession("vault-a", "Note.md", disk, 1000);
      session.keepHistoryIn({
        put: (path, history) => void kept.set(path, history),
        take: (path) => { const history = kept.get(path); kept.delete(path); return history; },
      });
      session.attachBuffer(buffer);
      await session.load();
      return { session, buffer };
    };
    return { disk, open };
  }

  it("steps back through text and app values in the order done, and saves the result", async () => {
    const { disk, open } = await reopenable();
    const first = await open();
    first.buffer.type(" typed");
    await inspectorAppEdit(disk.app, first.session, { field_status: "done" });
    expect(await first.session.close()).toBeNull();
    expect(disk.text).toBe("Entry. typed");

    const { session, buffer } = await open();
    session.undo();
    await settle();
    expect(disk.app.state("Note.md", "field_status").present).toBe(false);
    session.undo();
    expect(buffer.text).toBe("Entry.");
    await session.save();
    expect(disk.text).toBe("Entry.");
    session.redo();
    expect(buffer.text).toBe("Entry. typed");
  });

  it("leaves an app value alone that was changed while the note was closed", async () => {
    const { disk, open } = await reopenable();
    const first = await open();
    await inspectorAppEdit(disk.app, first.session, { field_status: "done" });
    await first.session.close();
    disk.app.external("Note.md", "field_status", "newer");
    const { session } = await open();
    session.undo();
    await settle();
    expect(disk.app.state("Note.md", "field_status").value).toBe("newer");
  });

  it.each<[string, (disk: FakeDisk) => void]>([
    ["the file changed", (disk) => disk.write("Newer text.")],
    ["another note has its path", (disk) => { disk.entity = "note-2"; }],
    ["the vault became read-only", (disk) => { disk.readOnly = true; }],
  ])("has nothing to undo when %s meanwhile", async (_why, change) => {
    const { disk, open } = await reopenable();
    const first = await open();
    first.buffer.type(" typed");
    await first.session.close();
    change(disk);
    const text = disk.text;
    const { session, buffer } = await open();
    expect(session.undo()).toBe(false);
    expect(buffer.text).toBe(text);
    await session.close();
    expect(disk.text).toBe(text);
  });
});
