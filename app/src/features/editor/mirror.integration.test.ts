// @vitest-environment jsdom
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LiveParse, NoteSource, NoteState, Revision, SaveOutcome, SourceEdit } from "../../host/types";

const liveHost = vi.hoisted(() => ({
  liveOpen: vi.fn(async (_key: string, _path: string, revision: number, _source?: string): Promise<LiveParse> => ({ revision, blocks: [] })),
  liveEdit: vi.fn(async (_key: string, revision: number, _batches: SourceEdit[][]): Promise<LiveParse> => ({ revision, blocks: [] })),
  liveClose: vi.fn(async (_key: string): Promise<void> => {}),
}));
vi.mock("../../host", () => ({ host: liveHost }));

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
      return { path, text, revision: revision(path), lossy: false, vault_read_only: false };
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
  return { backend, files, saves };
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
});

describe("mounted live mirrors", () => {
  it("routes parent, transclusion, and nested task edits to their own notes", async () => {
    vi.stubGlobal("IntersectionObserver", ImmediateIntersectionObserver);
    const { backend, files, saves } = makeBackend({
      "A.md": "host entry\n\n![[B]]\n",
      "B.md": "- [ ] task B ^b1\n\n![[C]]\n\n![[A]]\n",
      "C.md": "- [ ] task C ^c1\n\n![[C]]\n",
    });
    liveHost.liveOpen.mockImplementation(async (_key, _path, revision, _source) => ({ revision, blocks: [] }));
    liveHost.liveEdit.mockImplementation(async (_key, revision, _batches) => ({ revision, blocks: [] }));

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

  it("keeps ten live views of one note in sync and saves one source file", async () => {
    const { backend, files, saves } = makeBackend({ "Target.md": "- [ ] shared task\n" });
    liveHost.liveOpen.mockImplementation(async (_key, _path, revision, _source) => ({ revision, blocks: [] }));
    liveHost.liveEdit.mockImplementation(async (_key, revision, _batches) => ({ revision, blocks: [] }));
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
          content: { path: "Target.md", html: "<p>Task</p>", line: null },
          container,
          ancestors: new Set(),
          vaultKey: "vault-ten",
          scope: "/vault-ten",
          backend,
        }));
      }
      const checkboxes = [...document.querySelectorAll<HTMLInputElement>(".cm-lp-task")];
      expect(checkboxes).toHaveLength(10);
      checkboxes[0]!.click();

      expect(containers.map((container) => container.querySelector<HTMLInputElement>(".cm-lp-task")?.checked)).toEqual(Array(10).fill(true));
      lease = acquireSession("vault-ten", "Target.md", () => { throw new Error("target session should already be open"); }, () => {});
      await lease.session.save();
      expect(files.get("Target.md")).toBe("- [x] shared task\n");
      expect(saves).toEqual(["Target.md"]);
    } finally {
      lease?.release();
      cleanups.forEach((cleanup) => cleanup());
      containers.forEach((container) => container.remove());
    }
  });
});
