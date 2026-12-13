// @vitest-environment jsdom
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LiveParse, NoteSource, NoteState, Revision, SaveOutcome, SourceEdit } from "../../host/types";

const liveHost = vi.hoisted(() => ({
  liveOpen: vi.fn(async (_key: string, _path: string, revision: number, _source?: string): Promise<LiveParse> => ({ revision, blocks: [], view_blocks: [] })),
  liveEdit: vi.fn(async (_key: string, revision: number, _batches: SourceEdit[][]): Promise<LiveParse> => ({ revision, blocks: [], view_blocks: [] })),
  liveClose: vi.fn(async (_key: string): Promise<void> => {}),
}));
const liveDocuments = vi.hoisted(() => new Map<string, { path: string; source: string }>());
vi.mock("../../host", () => ({ host: liveHost }));
const acceptsSliceText = vi.hoisted(() => vi.fn((_text: string, _listItem?: boolean) => true));
vi.mock("./splitCheck", async (importOriginal) => ({ ...await importOriginal<typeof import("./splitCheck")>(), acceptsSliceText }));

import type { EditorBackend } from "./contract";
import { noteEditorExtensions } from "./extensions";
import type { EmbedContent } from "./livePreview";
import { acquireSession } from "./registry";
import { mountLiveMirror } from "./mirror";
import { EditorSession, type EditorBuffer } from "./session";

function apply(source: string, edits: SourceEdit[]): string {
  let text = source;
  for (const edit of [...edits].sort((a, b) => b.from - a.from)) {
    text = text.slice(0, edit.from) + edit.insert + text.slice(edit.to);
  }
  return text;
}

function applyBatches(source: string, batches: SourceEdit[][]): string {
  return batches.reduce((text, edits) => apply(text, edits), source);
}

function liveParse(revision: number, source: string): LiveParse {
  const blocks = [...source.matchAll(/\^([A-Za-z0-9_-]+)/g)].map((match, ordinal) => {
    const from = source.lastIndexOf("\n", match.index!) + 1;
    const newline = source.indexOf("\n", match.index!);
    const to = newline < 0 ? source.length : newline;
    const text = source.slice(from, to);
    return {
      ordinal: ordinal + 1,
      kind: "list_item",
      parent: null,
      from,
      to,
      anchor: match[1]!,
      heading_path: null,
      heading_level: null,
      section_to: null,
      task_status: /^\s*[-*+]\s+\[([ xX])\]/.exec(text)?.[1] ?? null,
    };
  });
  return { revision, blocks, view_blocks: [] };
}

function makeBackend(initial: Record<string, string>) {
  const files = new Map(Object.entries(initial));
  const versions = new Map([...files.keys()].map((path) => [path, 0]));
  const saves: string[] = [];
  const revision = (path: string): Revision => ({
    size: files.get(path)?.length ?? 0,
    mtime_ms: versions.get(path) ?? 0,
    hash: `${path}:${versions.get(path) ?? 0}`,
  });
  const saved = (path: string, text: string): SaveOutcome => {
    files.set(path, text);
    versions.set(path, (versions.get(path) ?? 0) + 1);
    saves.push(path);
    return { outcome: "saved", revision: revision(path) };
  };
  const backend: EditorBackend = {
    async read(path): Promise<NoteSource> {
      const text = files.get(path);
      if (text === undefined) throw { code: "not_found", message: "missing" };
      return { path, text, revision: revision(path), note_entity_id: null, lossy: false, vault_read_only: false };
    },
    async save(path, text, base) {
      if (base.hash !== revision(path).hash) return { outcome: "conflict", disk: revision(path) };
      return saved(path, text);
    },
    async saveEdits(path, batches, base) {
      if (base.hash !== revision(path).hash) return { outcome: "conflict", disk: revision(path) };
      return saved(path, applyBatches(files.get(path) ?? "", batches));
    },
    async applyEdits(source, batches) { return applyBatches(source, batches); },
    async check(path, base): Promise<NoteState> {
      return base.hash === revision(path).hash ? { state: "unchanged" } : { state: "changed", disk: revision(path) };
    },
  };
  function externalWrite(path: string, text: string): Revision {
    files.set(path, text);
    versions.set(path, (versions.get(path) ?? 0) + 1);
    return revision(path);
  }
  return { backend, files, saves, externalWrite };
}

function contentFor(target: string): EmbedContent {
  const path = `${target.split("#")[0]}.md`;
  return { path, html: "<p>Static note content</p>", line: null };
}

function editorBuffer(view: EditorView): EditorBuffer {
  return {
    getText: () => view.state.doc.toString(),
    replaceText(text) {
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } });
    },
    applyEdits(edits) { view.dispatch({ changes: edits }); },
    setReadOnly() {},
  };
}

function viewIn(container: Element): EditorView {
  const content = container.querySelector<HTMLElement>(".cm-content");
  const view = content ? EditorView.findFromDOM(content) : null;
  if (!view) throw new Error("Expected a mounted CodeMirror view.");
  return view;
}

class ImmediateIntersectionObserver {
  constructor(private readonly callback: IntersectionObserverCallback) {}
  observe(target: Element) {
    queueMicrotask(() => this.callback(
      [{ isIntersecting: true, target } as unknown as IntersectionObserverEntry],
      this as unknown as IntersectionObserver,
    ));
  }
  disconnect() {}
  unobserve() {}
  takeRecords(): IntersectionObserverEntry[] { return []; }
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
  liveDocuments.clear();
});

describe("mounted live mirrors", () => {
  it("routes parent, transclusion, and nested task edits to their own notes", async () => {
    vi.stubGlobal("IntersectionObserver", ImmediateIntersectionObserver);
    const { backend, files, saves } = makeBackend({
      "A.md": "host entry\n\n![[B]]\n",
      "B.md": "- [ ] task B ^b1\n\n![[C]]\n\n![[A]]\n",
      "C.md": "- [ ] task C ^c1\n\n![[C]]\n",
    });
    liveHost.liveOpen.mockImplementation(async (key, path, revision, source) => {
      const text = source ?? "";
      liveDocuments.set(key, { path, source: text });
      return liveParse(revision, text);
    });
    liveHost.liveEdit.mockImplementation(async (key, revision, batches) => {
      const doc = liveDocuments.get(key);
      if (!doc) return { revision, blocks: [], view_blocks: [] };
      doc.source = applyBatches(doc.source, batches);
      return liveParse(revision, doc.source);
    });

    const root = document.createElement("div");
    document.body.append(root);
    const parentSession = new EditorSession("vault", "A.md", backend, 60_000);
    await parentSession.load();
    let parentBuffer: EditorBuffer;
    const parentView = new EditorView({
      parent: root,
      state: EditorState.create({
        doc: parentSession.text,
        extensions: noteEditorExtensions({
          onEdit: (edits, selection, userEvent) => parentSession.noteEdit(edits, parentBuffer, selection, userEvent),
          undo: () => parentSession.undo(),
          redo: () => parentSession.redo(),
          onSave: () => void parentSession.save(),
          onBlur: () => {},
          onFollowLink: () => {},
          embed: async (target) => contentFor(target),
          ancestorPaths: () => new Set(["A.md"]),
          mountMirror: (content, container, ancestors) => mountLiveMirror({
            content,
            container,
            ancestors,
            vaultKey: "vault",
            scope: "/vault",
            backend,
            embed: async (target) => contentFor(target),
          }),
        }),
      }),
    });
    parentBuffer = editorBuffer(parentView);
    const detachParent = parentSession.attachBuffer(parentBuffer);
    const cleanups: (() => void)[] = [];
    const leases: { release: () => void }[] = [];

    try {
      for (let attempt = 0; attempt < 30 && root.querySelectorAll(".cm-lp-task").length < 2; attempt++) {
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      expect(root.querySelectorAll(".cm-lp-task")).toHaveLength(2);
      expect([...root.querySelectorAll(".cm-lp-embed-message")].some((node) => node.textContent === "Embed cycle stopped.")).toBe(true);

      parentView.dispatch({ changes: { from: 0, to: 4, insert: "parent" } });
      await parentSession.save();
      expect(files.get("A.md")).toBe("parent entry\n\n![[B]]\n");

      const transclusionTask = root.querySelector<HTMLInputElement>(".cm-lp-embed-live .cm-lp-task");
      expect(transclusionTask).not.toBeNull();
      transclusionTask!.click();
      const bLease = acquireSession("vault", "B.md", () => { throw new Error("B session should already be open"); }, () => {});
      leases.push(bLease);
      await bLease.session.save();
      expect(files.get("B.md")).toContain("- [x] task B ^b1");
      expect(saves).toEqual(["A.md", "B.md"]);

      const nestedTask = root.querySelectorAll<HTMLInputElement>(".cm-lp-embed-live .cm-lp-task")[1];
      expect(nestedTask).toBeTruthy();
      nestedTask!.click();
      const cLease = acquireSession("vault", "C.md", () => { throw new Error("C session should already be open"); }, () => {});
      leases.push(cLease);
      await cLease.session.save();
      expect(files.get("C.md")).toContain("- [x] task C ^c1");
      expect(files.get("B.md")).toContain("![[C]]");
      expect(saves).toEqual(["A.md", "B.md", "C.md"]);
    } finally {
      leases.forEach((lease) => lease.release());
      parentView.destroy();
      detachParent();
      await parentSession.close();
      root.remove();
      for (const cleanup of cleanups) cleanup();
    }
  });

  it("mirrors a block of the same note and stops only when that block recurs", async () => {
    vi.stubGlobal("IntersectionObserver", ImmediateIntersectionObserver);
    const source = "![[#^one]]\n\nsee ![[#^one]] ^one\n";
    const block = "see ![[#^one]] ^one";
    const { backend } = makeBackend({ "Self.md": source });
    liveHost.liveOpen.mockImplementation(async (_key, _path, revision) => ({
      revision,
      blocks: [{
        ordinal: 1, kind: "paragraph", parent: null, from: source.indexOf(block), to: source.indexOf(block) + block.length,
        anchor: "one", heading_path: null, heading_level: null, section_to: null, task_status: null,
      }],
      view_blocks: [],
    }));
    const embed = async (): Promise<EmbedContent> => ({ path: "Self.md", html: "<p>see</p>", line: null, anchor: "one" });
    const root = document.createElement("div");
    document.body.append(root);
    const view = new EditorView({
      parent: root,
      state: EditorState.create({
        doc: "![[#^one]]\n",
        extensions: noteEditorExtensions({
          onEdit: () => {},
          undo: () => false,
          redo: () => false,
          onSave: () => {},
          onBlur: () => {},
          onFollowLink: () => {},
          embed,
          ancestorPaths: () => new Set(["Self.md"]),
          mountMirror: (content, container, ancestors) => mountLiveMirror({
            content, container, ancestors, vaultKey: "vault-self", scope: "/vault-self", backend, embed,
          }),
        }),
      }),
    });

    try {
      await vi.waitFor(() => expect(root.querySelector(".cm-lp-embed-live .cm-editor")).not.toBeNull());
      await vi.waitFor(() => expect(root.querySelector(".cm-lp-embed-live .cm-lp-embed-static")?.textContent).toBe("Embed cycle stopped."));
      expect(root.querySelectorAll(".cm-editor")).toHaveLength(2);
    } finally {
      view.destroy();
      root.remove();
    }
  });

  it("keeps ten live views of one anchored block in sync and saves one source file", async () => {
    const { backend, files, saves } = makeBackend({ "Target.md": "- [ ] shared task ^shared\n\noutside\n" });
    liveHost.liveOpen.mockImplementation(async (key, path, revision, source) => {
      const text = source ?? "";
      liveDocuments.set(key, { path, source: text });
      return liveParse(revision, text);
    });
    liveHost.liveEdit.mockImplementation(async (key, revision, batches) => {
      const doc = liveDocuments.get(key);
      if (!doc) return { revision, blocks: [], view_blocks: [] };
      doc.source = applyBatches(doc.source, batches);
      return liveParse(revision, doc.source);
    });
    const containers = Array.from({ length: 10 }, () => {
      const element = document.createElement("div");
      document.body.append(element);
      return element;
    });
    const cleanups: (() => void)[] = [];
    let lease: ReturnType<typeof acquireSession> | undefined;

    try {
      for (const container of containers) {
        cleanups.push(await mountLiveMirror({
          content: { path: "Target.md", html: "<p>Task</p>", line: null, anchor: "shared" },
          container,
          ancestors: new Set(),
          vaultKey: "vault-ten",
          scope: "/vault-ten",
          backend,
        }));
      }
      const checkboxes = [...document.querySelectorAll<HTMLInputElement>(".cm-lp-task")];
      expect(checkboxes).toHaveLength(10);
      expect(containers.map((container) => viewIn(container).state.doc.toString())).toEqual(Array(10).fill("- [ ] shared task ^shared"));
      checkboxes[0]!.click();

      expect(containers.map((container) => container.querySelector<HTMLInputElement>(".cm-lp-task")?.checked)).toEqual(Array(10).fill(true));
      expect(containers.map((container) => viewIn(container).state.doc.toString())).toEqual(Array(10).fill("- [x] shared task ^shared"));
      lease = acquireSession("vault-ten", "Target.md", () => { throw new Error("target session should already be open"); }, () => {});
      await lease.session.save();
      expect(files.get("Target.md")).toBe("- [x] shared task ^shared\n\noutside\n");
      expect(saves).toEqual(["Target.md"]);
    } finally {
      lease?.release();
      cleanups.forEach((cleanup) => cleanup());
      containers.forEach((container) => container.remove());
    }
  });

  it("keeps every keystroke typed at the start or end of a mirrored slice", async () => {
    const { backend } = makeBackend({ "Target.md": "before\n\nentry ^edge\n\nafter\n" });
    liveHost.liveOpen.mockImplementation(async (_key, _path, revision, source) => liveParse(revision, source ?? ""));
    const container = document.createElement("div");
    document.body.append(container);
    const cleanup = await mountLiveMirror({
      content: { path: "Target.md", html: "<p>Entry</p>", line: null, anchor: "edge" },
      container,
      ancestors: new Set(),
      vaultKey: "vault-edge",
      scope: "/vault-edge",
      backend,
    });
    const lease = acquireSession("vault-edge", "Target.md", () => { throw new Error("target session should already be open"); }, () => {});

    try {
      const view = viewIn(container);
      const type = (at: number, insert: string) => view.dispatch({ changes: { from: at, insert }, selection: { anchor: at + insert.length } });
      type(0, "a");
      type(1, "b");
      type(view.state.doc.length, "c");
      type(view.state.doc.length, "d");

      expect(view.state.doc.toString()).toBe("abentry ^edgecd");
      expect(acceptsSliceText).toHaveBeenLastCalledWith("abentry ^edgecd", true); // the mock parses every block as a list item
      expect(lease.session.text).toBe("before\n\nabentry ^edgecd\n\nafter\n");
    } finally {
      lease.release();
      cleanup();
      container.remove();
    }
  });

  it("survives typing in the source while a reloaded note is not parsed yet", async () => {
    const { backend, externalWrite } = makeBackend({ "Target.md": "a long preface line\n\nentry ^late\n" });
    liveHost.liveOpen.mockImplementation(async (_key, _path, revision, source) => liveParse(revision, source ?? ""));
    const container = document.createElement("div");
    document.body.append(container);
    const cleanup = await mountLiveMirror({
      content: { path: "Target.md", html: "<p>Entry</p>", line: null, anchor: "late" },
      container,
      ancestors: new Set(),
      vaultKey: "vault-late",
      scope: "/vault-late",
      backend,
    });
    const lease = acquireSession("vault-late", "Target.md", () => { throw new Error("target session should already be open"); }, () => {});

    try {
      liveHost.liveOpen.mockImplementation(() => new Promise<LiveParse>(() => {}));
      await lease.session.handleEvent({ type: "file_changed", path: "Target.md", revision: externalWrite("Target.md", "^late\n") });
      expect(() => lease.session.noteEdit([{ from: 0, to: 0, insert: "x" }])).not.toThrow();
    } finally {
      lease.release();
      cleanup();
      container.remove();
    }
  });

  it("re-resolves an open anchored mirror when its block moves or disappears", async () => {
    const { backend, files, externalWrite } = makeBackend({ "Target.md": "Before\n\n- [ ] target ^move\nAfter\n" });
    liveHost.liveOpen.mockImplementation(async (key, path, revision, source) => {
      const text = source ?? "";
      liveDocuments.set(key, { path, source: text });
      return liveParse(revision, text);
    });
    liveHost.liveEdit.mockImplementation(async (key, revision, batches) => {
      const doc = liveDocuments.get(key);
      if (!doc) return { revision, blocks: [], view_blocks: [] };
      doc.source = applyBatches(doc.source, batches);
      return liveParse(revision, doc.source);
    });
    const container = document.createElement("div");
    document.body.append(container);
    const cleanup = await mountLiveMirror({
      content: { path: "Target.md", html: "<p>Target</p>", line: null, anchor: "move" },
      container,
      ancestors: new Set(["Parent.md"]),
      vaultKey: "vault-move",
      scope: "/vault-move",
      backend,
    });
    const lease = acquireSession("vault-move", "Target.md", () => { throw new Error("target session should already be open"); }, () => {});

    try {
      expect(container.textContent).toContain("target ^move");
      const movedRevision = externalWrite("Target.md", "New preface\n\nMiddle\n\n- [ ] moved ^move\nAfter\n");
      await lease.session.handleEvent({ type: "file_changed", path: "Target.md", revision: movedRevision });
      for (let attempt = 0; attempt < 30 && !container.textContent?.includes("moved ^move"); attempt++) {
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      expect(files.get("Target.md")).toContain("- [ ] moved ^move");
      expect(container.textContent).toContain("moved ^move");

      const removedRevision = externalWrite("Target.md", "New preface\n\nMiddle\n\nAfter\n");
      await lease.session.handleEvent({ type: "file_changed", path: "Target.md", revision: removedRevision });
      for (let attempt = 0; attempt < 30; attempt++) {
        const message = container.querySelector<HTMLElement>(".cm-lp-embed-message");
        if (message && !message.hidden) break;
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      const missing = container.querySelector<HTMLElement>(".cm-lp-embed-message");
      expect(missing?.hidden).toBe(false);
      expect(missing?.textContent).toContain("no longer resolves");
    } finally {
      lease.release();
      cleanup();
      container.remove();
    }
  });
});
