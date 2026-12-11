// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LiveParse, NoteSource, NoteState, Revision, SourceEdit, ViewBlockRequest, ViewBlockResult } from "../../host/types";

const target = "# Top\n\n```view\nfirst\n```\n\n## Section\n\nText.\n\n```view\nentries\n```\n";
const sectionFrom = target.indexOf("## Section");

const hostMock = vi.hoisted(() => ({
  liveOpen: vi.fn(),
  liveEdit: vi.fn(),
  liveClose: vi.fn(async () => {}),
  viewBlockRun: vi.fn(async (_request: Omit<ViewBlockRequest, "today">): Promise<ViewBlockResult> => ({
    status: "problem",
    body: "entries\n",
    diagnostic: { severity: "warning", code: "view_block_unknown_view", message: "No saved view called “entries”." },
  })),
  viewBlockSave: vi.fn(),
}));
vi.mock("../../host", () => ({ host: hostMock, errorText: (error: unknown) => String(error) }));
vi.mock("./splitCheck", () => ({ singleBlockChangeFilter: () => [] }));

import type { EditorBackend } from "./contract";
import { mountLiveMirror } from "./mirror";

function parse(revision: number): LiveParse {
  const heading = (from: number, path: string, level: number, sectionTo: number) => ({
    ordinal: from,
    kind: "heading",
    parent: null,
    from,
    to: target.indexOf("\n", from),
    anchor: null,
    heading_path: path,
    heading_level: level,
    section_to: sectionTo,
    task_status: null,
  });
  return { revision, blocks: [heading(0, "Top", 1, target.length), heading(sectionFrom, "Section", 2, target.length)] };
}

const revision: Revision = { size: target.length, mtime_ms: 0, hash: "target" };
const backend: EditorBackend = {
  async read(path): Promise<NoteSource> {
    return { path, text: target, revision, note_entity_id: null, lossy: false, vault_read_only: false };
  },
  async save() { return { outcome: "saved", revision }; },
  async saveEdits() { return { outcome: "saved", revision }; },
  async applyEdits(source: string, _batches: SourceEdit[][]) { return source; },
  async check(): Promise<NoteState> { return { state: "unchanged" }; },
};

afterEach(() => {
  vi.clearAllMocks();
  document.body.innerHTML = "";
});

describe("view blocks in live mirrors", () => {
  it("count fences from the slice start and use the embedded note as the reference note", async () => {
    hostMock.liveOpen.mockImplementation(async (_key: string, _path: string, rev: number) => parse(rev));
    hostMock.liveEdit.mockImplementation(async (_key: string, rev: number) => parse(rev));
    const container = document.createElement("div");
    document.body.append(container);
    const cleanup = await mountLiveMirror({
      content: { path: "Target.md", html: "<p>Target</p>", line: null, headingPath: "Section" },
      container,
      ancestors: new Set(["Host.md"]),
      vaultKey: "vault-views",
      scope: "/vault-views",
      backend,
    });
    try {
      for (let attempt = 0; attempt < 50 && hostMock.viewBlockRun.mock.calls.length === 0; attempt++) {
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      expect(container.textContent).toContain("Text.");
      expect(container.textContent).not.toContain("first");
      expect(hostMock.viewBlockRun).toHaveBeenCalledOnce();
      const request = hostMock.viewBlockRun.mock.calls[0][0];
      const key = hostMock.liveOpen.mock.calls[0][0] as string;
      expect(request).toEqual({
        path: "Target.md",
        target: { kind: "live", key, from: sectionFrom, ordinal: 0 },
        sort: null,
        cursor: null,
        page_size: 50,
      });
      for (let attempt = 0; attempt < 20 && !container.textContent?.includes("No saved view"); attempt++) {
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      expect(container.querySelector(".cm-lp-view-block .view-block-message")?.textContent).toBe("No saved view called “entries”.");
    } finally {
      cleanup();
    }
  });
});
