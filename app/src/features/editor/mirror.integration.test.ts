// @vitest-environment jsdom
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LiveParse, NoteSource, NoteState, Revision, SaveOutcome, SourceEdit } from "../../host/types";

const liveHost = vi.hoisted(() => ({
  liveOpen: vi.fn(async (_key: string, _path: string, revision: number, _source?: string): Promise<LiveParse> => ({ revision, blocks: [], pages: [], view_blocks: [] })),
  liveEdit: vi.fn(async (_key: string, revision: number, _batches: SourceEdit[][]): Promise<LiveParse> => ({ revision, blocks: [], pages: [], view_blocks: [] })),
  liveBlockOrdinal: vi.fn(async (_key: string, _path: string, _blockId: string): Promise<[number, number | null]> => [0, null]),
  liveClose: vi.fn(async (_key: string): Promise<void> => {}),
  collabOpen: vi.fn(async () => ({ batches: [], parse: null, state: { kind: "off" }, can_undo: false, can_redo: false })),
}));
const liveDocuments = vi.hoisted(() => new Map<string, { path: string; source: string }>());
vi.mock("../../host", () => ({ host: liveHost }));
const acceptsSliceText = vi.hoisted(() => vi.fn((_text: string, _listItem?: boolean) => true));
vi.mock("./splitCheck", async (importOriginal) => ({ ...await importOriginal<typeof import("./splitCheck")>(), acceptsSliceText }));

import type { EditorBackend } from "./contract";
import { noteEditorExtensions } from "./extensions";
import type { EmbedContent } from "./livePreview";
import { acquireSession, editorSessionFor, useDraftStore } from "./registry";
import { mountLiveMirror, resolveMirrorRange } from "./mirror";
import { EditorSession, type EditorBuffer } from "./session";
import { LiveSync } from "./liveSync";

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
  return { revision, blocks, pages: [], view_blocks: [] };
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
  it("resolves an unanchored canonical block to its core-selected live source range", () => {
    const content: EmbedContent = {
      path: "Target.md",
      html: "<p>Entry</p>",
      line: 2,
      blockId: "block-current",
      ordinal: 1,
      anchor: null,
      headingPath: null,
    };
    const parse: LiveParse = {
      revision: 4,
      pages: [], view_blocks: [], blocks: [
        { ordinal: 0, kind: "heading", parent: null, from: 0, to: 8, anchor: null, heading_path: "Target#Alpha", heading_level: 1, section_to: 20, task_status: null },
        { ordinal: 1, kind: "paragraph", parent: 0, from: 9, to: 14, anchor: null, heading_path: null, heading_level: null, section_to: null, task_status: null },
      ],
    };

    expect(resolveMirrorRange(content, parse, "# Alpha\n\nEntry\n")).toEqual({ from: 9, to: 14 });
  });

  it("re-resolves an unanchored canonical block against the live revision before mounting", async () => {
    const source = "# Alpha\n\nInserted.\n\nTarget.\n";
    const { backend } = makeBackend({ "Target.md": source });
    liveHost.liveOpen.mockImplementation(async (_key, _path, revision) => ({
      revision,
      pages: [], view_blocks: [], blocks: [
        { ordinal: 0, kind: "heading", parent: null, from: 0, to: 7, anchor: null, heading_path: "Target#Alpha", heading_level: 1, section_to: source.length, task_status: null },
        { ordinal: 1, kind: "paragraph", parent: 0, from: 9, to: 18, anchor: null, heading_path: null, heading_level: null, section_to: null, task_status: null },
        { ordinal: 2, kind: "paragraph", parent: 0, from: 20, to: 27, anchor: null, heading_path: null, heading_level: null, section_to: null, task_status: null },
      ],
    }));
    liveHost.liveBlockOrdinal.mockResolvedValueOnce([0, 2]).mockResolvedValue([1, 2]);
    const container = document.createElement("div");
    document.body.append(container);

    try {
      const cleanup = await mountLiveMirror({
        content: {
          path: "Target.md",
          html: "<p>Target.</p>",
          line: 3,
          blockId: "block-target",
          ordinal: 1,
        },
        container,
        ancestors: new Set(),
        vaultKey: "vault-current-block",
        scope: "/vault-current-block",
        backend,
      });

      expect(liveHost.liveBlockOrdinal).toHaveBeenCalledTimes(2);
      expect(liveHost.liveBlockOrdinal).toHaveBeenLastCalledWith(expect.stringContaining("Target.md"), "Target.md", "block-target");
      expect(viewIn(container).state.doc.toString()).toBe("Target.");
      cleanup();
    } finally {
      container.remove();
    }
  });

  it("waits for the shared session load when two mirrors mount at once", async () => {
    const source = "- shared entry ^shared\n";
    const { backend } = makeBackend({ "Target.md": source });
    let finishRead!: (note: NoteSource) => void;
    backend.read = () => new Promise((resolve) => { finishRead = resolve; });
    liveHost.liveOpen.mockImplementation(async (_key, _path, revision, text) => liveParse(revision, text ?? source));
    const first = document.createElement("div");
    const second = document.createElement("div");
    document.body.append(first, second);
    let disposeFirst: (() => void) | undefined;
    let disposeSecond: (() => void) | undefined;

    const options = (container: HTMLElement) => ({
      content: { path: "Target.md", html: "<p>shared entry</p>", line: 1, anchor: "shared" },
      container,
      ancestors: new Set<string>(),
      vaultKey: "vault-concurrent-mirrors",
      scope: "/vault-concurrent-mirrors",
      backend,
    });
    const firstMount = mountLiveMirror(options(first));
    const secondMount = mountLiveMirror(options(second));

    try {
      await new Promise((resolve) => setTimeout(resolve, 1_300));
      finishRead({
        path: "Target.md",
        text: source,
        revision: { size: source.length, mtime_ms: 0, hash: "Target.md:0" },
        note_entity_id: null,
        lossy: false,
        vault_read_only: false,
      });
      [disposeFirst, disposeSecond] = await Promise.all([firstMount, secondMount]);

      expect(first.querySelector(".cm-editor")).not.toBeNull();
      expect(second.querySelector(".cm-editor")).not.toBeNull();
    } finally {
      disposeFirst?.();
      disposeSecond?.();
      first.remove();
      second.remove();
    }
  });

  it("maps a saved unanchored block through pre-mount edits and stays static if the block splits", async () => {
    const saved = "# Alpha\n\nTarget.\n";
    const heading = "# A longer heading";
    const block = "A much longer updated target.";
    const edits: SourceEdit[] = [
      { from: 0, to: 7, insert: heading },
      { from: 9, to: 16, insert: block },
    ];
    const { backend } = makeBackend({ "Target.md": saved });
    const revisions = new Map<string, number>();
    const parseSource = (revision: number, source: string): LiveParse => {
      const headingTo = source.indexOf("\n");
      const blocks: LiveParse["blocks"] = [
        { ordinal: 0, kind: "heading", parent: null, from: 0, to: headingTo, anchor: null, heading_path: "Target#Alpha", heading_level: 1, section_to: source.length, task_status: null },
      ];
      let blockFrom = source.indexOf("\n\n") + 2;
      while (blockFrom < source.length) {
        while (source[blockFrom] === "\n") blockFrom++;
        if (blockFrom >= source.length) break;
        const blockEnd = source.indexOf("\n", blockFrom);
        const to = blockEnd < 0 ? source.length : blockEnd;
        blocks.push({ ordinal: blocks.length, kind: "paragraph", parent: 0, from: blockFrom, to, anchor: null, heading_path: null, heading_level: null, section_to: null, task_status: null });
        if (blockEnd < 0) break;
        blockFrom = blockEnd + 1;
      }
      return {
        revision,
        pages: [], view_blocks: [], blocks,
      };
    };
    liveHost.liveOpen.mockImplementation(async (key, path, revision, source) => {
      const text = source ?? "";
      liveDocuments.set(key, { path, source: text });
      revisions.set(key, revision);
      return parseSource(revision, text);
    });
    liveHost.liveEdit.mockImplementation(async (key, revision, batches) => {
      const doc = liveDocuments.get(key);
      if (!doc) return { revision, blocks: [], pages: [], view_blocks: [] };
      doc.source = applyBatches(doc.source, batches);
      revisions.set(key, revision);
      return parseSource(revision, doc.source);
    });
    liveHost.liveBlockOrdinal.mockImplementation(async (key) => {
      const doc = liveDocuments.get(key);
      return [revisions.get(key) ?? 0, doc?.source === saved ? 1 : null];
    });

    const vaultKey = "vault-first-mount-edit";
    const sourceLease = acquireSession(vaultKey, "Target.md", () => new EditorSession(
      vaultKey,
      "Target.md",
      backend,
      60_000,
      new LiveSync(`${vaultKey}\u0000Target.md\u0000source`, "Target.md", {
        open: (key, path, revision, source) => liveHost.liveOpen(key, path, revision, source),
        edit: (key, revision, batches) => liveHost.liveEdit(key, revision, batches),
        close: (key) => liveHost.liveClose(key),
      }, 60_000),
    ), async (session) => { await session.close(); });
    const container = document.createElement("div");
    document.body.append(container);
    let cleanup: (() => void) | undefined;

    try {
      await sourceLease.ready;
      await sourceLease.session.load();
      await sourceLease.session.live?.flush();
      sourceLease.session.noteEdit(edits);
      await sourceLease.session.live?.flush();

      cleanup = await mountLiveMirror({
        content: { path: "Target.md", html: "<p>Target.</p>", line: 3, blockId: "block-target", ordinal: 1 },
        container,
        ancestors: new Set(),
        vaultKey,
        scope: "/vault-first-mount-edit",
        backend,
      });

      expect(sourceLease.session.text).toBe(`${heading}\n\n${block}\n`);
      expect(liveHost.liveBlockOrdinal).toHaveBeenCalledTimes(2);
      expect(viewIn(container).state.doc.toString()).toBe(block);

      cleanup();
      cleanup = undefined;
      const blockFrom = sourceLease.session.text.indexOf(block);
      sourceLease.session.noteEdit([{ from: blockFrom, to: blockFrom + block.length, insert: "First paragraph.\n\nSecond paragraph." }]);
      await sourceLease.session.live?.flush();
      const staticContainer = document.createElement("div");
      document.body.append(staticContainer);
      cleanup = await mountLiveMirror({
        content: { path: "Target.md", html: "<p>Target.</p>", line: 3, blockId: "block-target", ordinal: 1 },
        container: staticContainer,
        ancestors: new Set(),
        vaultKey,
        scope: "/vault-first-mount-edit",
        backend,
      });
      expect(staticContainer.querySelector(".cm-editor")).toBeNull();
      expect(staticContainer.textContent).toContain("Target.");
      expect(staticContainer.textContent).toContain("saved identity could not be matched safely");
      staticContainer.remove();
    } finally {
      cleanup?.();
      await sourceLease.session.save();
      sourceLease.release();
      container.remove();
    }
  });

  it("keeps an unanchored mirror on its canonical block after an external insertion", async () => {
    let targetOrdinal = 1;
    let liveRevision = 1;
    const initial = "# Alpha\n\nTarget.\n";
    const { backend, externalWrite } = makeBackend({ "Target.md": initial });
    liveHost.liveOpen.mockImplementation(async (_key, _path, revision, text) => {
      liveRevision = revision;
      const source = text ?? "";
      const inserted = source.includes("Inserted.");
      const targetFrom = inserted ? 20 : 9;
      return {
        revision,
        pages: [], view_blocks: [], blocks: [
          { ordinal: 0, kind: "heading", parent: null, from: 0, to: 7, anchor: null, heading_path: "Target#Alpha", heading_level: 1, section_to: source.length, task_status: null },
          ...(inserted ? [{ ordinal: 1, kind: "paragraph", parent: 0, from: 9, to: 18, anchor: null, heading_path: null, heading_level: null, section_to: null, task_status: null }] : []),
          { ordinal: targetOrdinal, kind: "paragraph", parent: 0, from: targetFrom, to: targetFrom + 7, anchor: null, heading_path: null, heading_level: null, section_to: null, task_status: null },
        ],
      };
    });
    liveHost.liveBlockOrdinal.mockImplementation(async () => [liveRevision, targetOrdinal]);
    const container = document.createElement("div");
    document.body.append(container);
    let releaseMirror: (() => void) | undefined;
    let lease: ReturnType<typeof acquireSession> | undefined;

    try {
      releaseMirror = await mountLiveMirror({
        content: { path: "Target.md", html: "<p>Target.</p>", line: 3, blockId: "block-target", ordinal: 1 },
        container,
        ancestors: new Set(),
        vaultKey: "vault-moving-block",
        scope: "/vault-moving-block",
        backend,
      });
      lease = acquireSession("vault-moving-block", "Target.md", () => { throw new Error("target session should already be open"); }, () => {});
      expect(viewIn(container).state.doc.toString()).toBe("Target.");

      const previousParseRevision = lease.session.live?.parse()?.revision;
      targetOrdinal = 2;
      const revision = externalWrite("Target.md", "# Alpha\n\nInserted.\n\nTarget.\n");
      await lease.session.handleEvent({ type: "file_changed", path: "Target.md", revision });
      await vi.waitFor(() => expect(lease?.session.text).toContain("Inserted."));
      await vi.waitFor(() => expect(lease?.session.live?.parse()?.revision).not.toBe(previousParseRevision));
      await vi.waitFor(() => expect(viewIn(container).state.doc.toString()).toBe("Target."));
    } finally {
      lease?.release();
      releaseMirror?.();
      container.remove();
    }
  });

  it("restores a mirror's caret and selection after its viewport mount is torn down", async () => {
    const { backend } = makeBackend({ "Target.md": "0123456789" });
    const viewState: NonNullable<Parameters<typeof mountLiveMirror>[0]["viewState"]> = {};
    const first = document.createElement("div");
    const second = document.createElement("div");
    document.body.append(first, second);

    try {
      const firstCleanup = await mountLiveMirror({
        content: { path: "Target.md", html: "<p>0123456789</p>", line: null },
        container: first,
        viewState,
        ancestors: new Set(),
        vaultKey: "vault-selection",
        scope: "/vault-selection",
        backend,
      });
      viewIn(first).dispatch({ selection: { anchor: 2, head: 7 } });
      expect(viewState.selection).toEqual({ ranges: [{ anchor: 2, head: 7 }], mainIndex: 0 });
      viewIn(first).scrollDOM.scrollTop = 38;
      viewIn(first).scrollDOM.scrollLeft = 12;
      viewIn(first).scrollDOM.dispatchEvent(new Event("scroll"));
      expect(viewState.scrollTop).toBe(38);
      expect(viewState.scrollLeft).toBe(12);
      firstCleanup();

      const secondCleanup = await mountLiveMirror({
        content: { path: "Target.md", html: "<p>0123456789</p>", line: null },
        container: second,
        viewState,
        ancestors: new Set(),
        vaultKey: "vault-selection",
        scope: "/vault-selection",
        backend,
      });

      expect(viewIn(second).state.selection.main).toMatchObject({ anchor: 2, head: 7 });
      expect(viewIn(second).scrollDOM.scrollTop).toBe(38);
      expect(viewIn(second).scrollDOM.scrollLeft).toBe(12);
      secondCleanup();
    } finally {
      first.remove();
      second.remove();
    }
  });

  it("maps a culled mirror's caret through edits before it in the shared session", async () => {
    const { backend } = makeBackend({ "Target.md": "0123456789" });
    const viewState: NonNullable<Parameters<typeof mountLiveMirror>[0]["viewState"]> = {};
    const first = document.createElement("div");
    const second = document.createElement("div");
    document.body.append(first, second);
    let sourceLease: ReturnType<typeof acquireSession> | undefined;
    let firstCleanup: (() => void) | undefined;
    let secondCleanup: (() => void) | undefined;

    try {
      firstCleanup = await mountLiveMirror({
        content: { path: "Target.md", html: "<p>0123456789</p>", line: null },
        container: first,
        viewState,
        ancestors: new Set(),
        vaultKey: "vault-selection-mapped",
        scope: "/vault-selection-mapped",
        backend,
      });
      sourceLease = acquireSession("vault-selection-mapped", "Target.md", () => {
        throw new Error("target session should already be open");
      }, () => {});
      viewIn(first).dispatch({ selection: { anchor: 2, head: 7 } });
      firstCleanup();
      firstCleanup = undefined;

      sourceLease.session.noteEdit([{ from: 1, to: 1, insert: "ABC" }]);
      await sourceLease.session.live?.flush();

      secondCleanup = await mountLiveMirror({
        content: { path: "Target.md", html: "<p>0123456789</p>", line: null },
        container: second,
        viewState,
        ancestors: new Set(),
        vaultKey: "vault-selection-mapped",
        scope: "/vault-selection-mapped",
        backend,
      });

      expect(viewIn(second).state.doc.toString()).toBe("0ABC123456789");
      expect(viewIn(second).state.selection.main).toMatchObject({ anchor: 5, head: 10 });
      secondCleanup();
      secondCleanup = undefined;

      sourceLease.session.noteEdit([{ from: 5, to: 6, insert: "X" }]);
      await sourceLease.session.live?.flush();
      secondCleanup = await mountLiveMirror({
        content: { path: "Target.md", html: "<p>0123456789</p>", line: null },
        container: second,
        viewState,
        ancestors: new Set(),
        vaultKey: "vault-selection-mapped",
        scope: "/vault-selection-mapped",
        backend,
      });

      expect(viewIn(second).state.selection.main).toMatchObject({ anchor: 0, head: 0 });
    } finally {
      secondCleanup?.();
      firstCleanup?.();
      sourceLease?.release();
      first.remove();
      second.remove();
    }
  });

  it("mounts an unanchored canonical block in its core-resolved live range", async () => {
    const source = "# Alpha\n\nEntry text.\n";
    const { backend } = makeBackend({ "Target.md": source });
    acceptsSliceText.mockReturnValueOnce(false);
    liveHost.liveOpen.mockResolvedValue({
      revision: 1,
      pages: [], view_blocks: [], blocks: [
        { ordinal: 0, kind: "heading", parent: null, from: 0, to: 8, anchor: null, heading_path: "Target#Alpha", heading_level: 1, section_to: source.length, task_status: null },
        { ordinal: 1, kind: "paragraph", parent: 0, from: 9, to: 20, anchor: null, heading_path: null, heading_level: null, section_to: null, task_status: null },
      ],
    });
    liveHost.liveBlockOrdinal.mockResolvedValue([1, 1]);
    const container = document.createElement("div");
    document.body.append(container);

    try {
      const cleanup = await mountLiveMirror({
        content: {
          path: "Target.md",
          html: "<p>Entry text.</p>",
          line: 3,
          blockId: "block-unanchored",
          ordinal: 1,
        },
        container,
        ancestors: new Set(),
        vaultKey: "vault-unanchored",
        scope: "/vault-unanchored",
        backend,
      });

      const view = viewIn(container);
      expect(view.state.doc.toString()).toBe("Entry text.");
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: "First.\n\nSecond." } });
      expect(acceptsSliceText).toHaveBeenCalledWith("First.\n\nSecond.", false);
      expect(view.state.doc.toString()).toBe("Entry text.");
      cleanup();
    } finally {
      container.remove();
    }
  });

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
      if (!doc) return { revision, blocks: [], pages: [], view_blocks: [] };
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
      pages: [], view_blocks: [],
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

  it("mounts a mirror as it nears the viewport, without it taking focus", async () => {
    const margins: (string | undefined)[] = [];
    vi.stubGlobal("IntersectionObserver", class extends ImmediateIntersectionObserver {
      constructor(callback: IntersectionObserverCallback, options?: IntersectionObserverInit) {
        super(callback);
        margins.push(options?.rootMargin);
      }
    });
    const source = "![[#^one]]\n\nsee ![[#^one]] ^one\n";
    const block = "see ![[#^one]] ^one";
    const { backend } = makeBackend({ "Self.md": source });
    liveHost.liveOpen.mockImplementation(async (_key, _path, revision) => ({
      revision,
      blocks: [{
        ordinal: 1, kind: "paragraph", parent: null, from: source.indexOf(block), to: source.indexOf(block) + block.length,
        anchor: "one", heading_path: null, heading_level: null, section_to: null, task_status: null,
      }],
      pages: [], view_blocks: [],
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
      // The margin lets a mirror be live before it is scrolled into sight.
      expect(margins).toContain("300px");
      expect(root.querySelector(".cm-lp-embed-live")!.contains(document.activeElement)).toBe(false);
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
      if (!doc) return { revision, blocks: [], pages: [], view_blocks: [] };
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
      if (!doc) return { revision, blocks: [], pages: [], view_blocks: [] };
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
      const shown = () => container.querySelector(".cm-content")?.textContent ?? "";
      expect(shown()).toContain("target");
      expect(shown()).not.toContain("^move");
      const movedRevision = externalWrite("Target.md", "New preface\n\nMiddle\n\n- [ ] moved ^move\nAfter\n");
      await lease.session.handleEvent({ type: "file_changed", path: "Target.md", revision: movedRevision });
      for (let attempt = 0; attempt < 30 && !shown().includes("moved"); attempt++) {
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      expect(files.get("Target.md")).toContain("- [ ] moved ^move");
      expect(shown()).toContain("moved");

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

  it("says that an embedded note is in conflict, keeps what was typed, and offers to open it", async () => {
    const { backend, files, externalWrite } = makeBackend({ "Alpha.md": "shared line\nlast\n" });
    const drafts = new Map<string, string>();
    useDraftStore({
      put: async (path, text) => void drafts.set(path, text),
      remove: async (path) => void drafts.delete(path),
      read: async (path) => drafts.get(path) ?? null,
      list: async () => [...drafts.keys()],
    });
    const container = document.createElement("div");
    document.body.append(container);
    const followed = vi.fn();
    const cleanup = await mountLiveMirror({
      content: { path: "Alpha.md", html: "<p>shared line</p>", line: null },
      container,
      ancestors: new Set(["Beta.md"]),
      vaultKey: "vault-conflict",
      scope: "/vault-conflict",
      backend,
      onFollowLink: followed,
    });
    const session = editorSessionFor("vault-conflict", "Alpha.md")!;
    const view = viewIn(container);
    const type = (text: string) => view.dispatch({ changes: { from: view.state.doc.length, insert: text }, userEvent: "input.type" });
    const alert = () => container.querySelector<HTMLElement>('[role="alert"]:not([hidden])');

    try {
      expect(alert()).toBeNull();
      type(" LOCAL");
      await session.handleEvent({ type: "file_changed", path: "Alpha.md", revision: externalWrite("Alpha.md", "external\n") });
      expect(alert()?.textContent).toContain("changed on disk");
      expect(alert()?.textContent).toContain("Nothing has been overwritten");
      type(" MORE");
      await vi.waitFor(() => expect(drafts.get("Alpha.md")).toBe("shared line\nlast\n LOCAL MORE"), { timeout: 4000 });
      expect(files.get("Alpha.md")).toBe("external\n");

      alert()!.querySelector("button")!.click();
      expect(followed).toHaveBeenCalledWith("Alpha.md");

      await session.reloadFromDisk();
      expect(alert()).toBeNull();
    } finally {
      cleanup();
      container.remove();
    }
  });

  it("says when an embedded note could not be saved", async () => {
    const { backend } = makeBackend({ "Alpha.md": "shared line\n" });
    backend.saveEdits = async () => { throw { code: "io", message: "not permitted" }; };
    const container = document.createElement("div");
    document.body.append(container);
    const cleanup = await mountLiveMirror({
      content: { path: "Alpha.md", html: "<p>shared line</p>", line: null },
      container,
      ancestors: new Set(["Beta.md"]),
      vaultKey: "vault-error",
      scope: "/vault-error",
      backend,
    });
    const session = editorSessionFor("vault-error", "Alpha.md")!;
    const view = viewIn(container);

    try {
      view.dispatch({ changes: { from: 0, insert: "x" }, userEvent: "input.type" });
      await session.save();
      const alert = () => container.querySelector<HTMLElement>('[role="alert"]:not([hidden])');
      expect(alert()?.textContent).toContain("Not saved: not permitted");
      // Typing on does not make the warning blink away before the next save has worked.
      view.dispatch({ changes: { from: 0, insert: "y" }, userEvent: "input.type" });
      expect(alert()).not.toBeNull();
    } finally {
      cleanup();
      container.remove();
    }
  });
});

describe("a shared note opened first through an embed", () => {
  it("joins the shared document, like the note's own editor", async () => {
    liveHost.collabOpen.mockClear();
    const container = document.createElement("div");
    document.body.append(container);
    const dispose = await mountLiveMirror({
      content: { path: "Shared.md", html: "<p>hello</p>", line: 1, blockId: null, ordinal: null, anchor: null, headingPath: null },
      container,
      ancestors: new Set(),
      vaultKey: "vault-shared",
      scope: "vault-shared",
      backend: makeBackend({ "Shared.md": "hello\n" }).backend,
    });
    await vi.waitFor(() => expect(liveHost.collabOpen).toHaveBeenCalled());
    dispose();
    container.remove();
  });
});
