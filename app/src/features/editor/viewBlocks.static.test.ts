// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ViewBlockRunInput } from "../../host";
import type { LiveParse, NoteSource, Revision, ViewBlockResult } from "../../host/types";
import type { ViewBlockProps } from "../views/ViewBlock";
import type { LiveSync } from "./liveSync";

const mocks = vi.hoisted(() => ({
  mountViewBlock: vi.fn(),
  host: {
    noteRead: vi.fn(),
    liveOpen: vi.fn(),
    liveClose: vi.fn(),
    viewBlockRun: vi.fn(),
    viewBlockSave: vi.fn(),
  },
}));

vi.mock("../../host", () => ({ host: mocks.host }));
vi.mock("../views/ViewBlock", () => ({ mountViewBlock: mocks.mountViewBlock }));

import { mountLiveViewBlock, mountStaticViewBlock } from "./viewBlocks";

const source = "# Alpha\n\n```view\nfirst-view\n```\n\n## Section\n\nText.\n\n```view\nitem-view\n```\n";
const revision: Revision = { size: source.length, mtime_ms: 0, hash: "target" };
const sourceNote: NoteSource = {
  path: "item.md",
  text: source,
  revision,
  note_entity_id: null,
  lossy: false,
  vault_read_only: false,
};

function parse(rev: number): LiveParse {
  return {
    revision: rev,
    blocks: [],
    pages: [], view_blocks: [source.indexOf("```view"), source.lastIndexOf("```view")],
  };
}

afterEach(() => {
  vi.clearAllMocks();
  document.body.innerHTML = "";
});

describe("static view block requests", () => {
  it("uses the core parse revision and ordinal without sending its body", async () => {
    mocks.host.noteRead.mockResolvedValue(sourceNote);
    mocks.host.liveOpen.mockImplementation(async (_key: string, _path: string, rev: number) => parse(rev));
    mocks.host.liveClose.mockResolvedValue(undefined);
    mocks.host.viewBlockRun.mockResolvedValue({
      status: "problem",
      body: "item-view\n",
      diagnostic: { severity: "warning", code: "view_block_unknown_view", message: "No saved view is available." },
    } satisfies ViewBlockResult);
    mocks.mountViewBlock.mockImplementation((_container: HTMLElement, props: ViewBlockProps) => {
      void props.load(null, null);
      return () => {};
    });

    const container = document.createElement("div");
    document.body.append(container);
    const line = source.slice(0, source.lastIndexOf("```view")).split("\n").length;
    const dispose = mountStaticViewBlock("item.md", line, "item-view\n", container);
    try {
      await vi.waitFor(() => expect(mocks.host.viewBlockRun).toHaveBeenCalledOnce());
      const request = mocks.host.viewBlockRun.mock.calls[0]?.[0] as ViewBlockRunInput;
      const noteId = mocks.host.liveOpen.mock.calls[0]?.[0] as string;
      expect(request).toEqual({
        path: "item.md",
        target: { kind: "live", note_id: noteId, rev: 0, block_ordinal: 1 },
        sort: null,
        cursor: null,
        page_size: 20,
      });
      expect(request).not.toHaveProperty("body");
      expect(request).not.toHaveProperty("formula");
      expect(request).not.toHaveProperty("expression");
      expect(mocks.host.noteRead).toHaveBeenCalledTimes(2);
    } finally {
      dispose();
      await vi.waitFor(() => expect(mocks.host.liveClose).toHaveBeenCalledOnce());
      container.remove();
    }
  });

  it("maps a rendered line through BOM, CRLF, and Unicode to the core ordinal", async () => {
    const source = "\uFEFF🧭 café\r\n\r\n```view\r\nfirst-view\r\n```\r\n\r\n```view\r\nitem-view\r\n```\r\n";
    const editorSource = source.replace(/^\uFEFF/u, "").replace(/\r\n?/g, "\n");
    const note: NoteSource = {
      ...sourceNote,
      text: source,
      revision: { size: new TextEncoder().encode(source).length, mtime_ms: 0, hash: "bom-crlf" },
    };
    mocks.host.noteRead.mockResolvedValue(note);
    mocks.host.liveOpen.mockResolvedValue({
      revision: 19,
      blocks: [],
      pages: [], view_blocks: [editorSource.indexOf("```view"), editorSource.lastIndexOf("```view")],
    } satisfies LiveParse);
    mocks.host.liveClose.mockResolvedValue(undefined);
    mocks.host.viewBlockRun.mockResolvedValue({
      status: "problem",
      body: "item-view\n",
      diagnostic: { severity: "warning", code: "view_block_unknown_view", message: "No saved view is available." },
    } satisfies ViewBlockResult);
    mocks.mountViewBlock.mockImplementation((_container: HTMLElement, props: ViewBlockProps) => {
      void props.load(null, null);
      return () => {};
    });

    const container = document.createElement("div");
    const line = source.slice(0, source.lastIndexOf("```view")).split(/\r\n?/u).length;
    const dispose = mountStaticViewBlock("item.md", line, "item-view\n", container);
    try {
      await vi.waitFor(() => expect(mocks.host.viewBlockRun).toHaveBeenCalledOnce());
      expect(mocks.host.viewBlockRun.mock.calls[0]?.[0]).toMatchObject({
        target: { kind: "live", rev: 19, block_ordinal: 1 },
      });
    } finally {
      dispose();
      await vi.waitFor(() => expect(mocks.host.liveClose).toHaveBeenCalledOnce());
      container.remove();
    }
  });

  it("refuses a static request if the saved note changes while its core parse opens", async () => {
    mocks.host.noteRead
      .mockResolvedValueOnce(sourceNote)
      .mockResolvedValueOnce({ ...sourceNote, revision: { ...revision, hash: "changed" } });
    mocks.host.liveOpen.mockResolvedValue(parse(0));
    mocks.host.liveClose.mockResolvedValue(undefined);
    let load: Promise<unknown> | undefined;
    mocks.mountViewBlock.mockImplementation((_container: HTMLElement, props: ViewBlockProps) => {
      load = props.load(null, null).catch(() => undefined);
      return () => {};
    });

    const container = document.createElement("div");
    const dispose = mountStaticViewBlock("item.md", 1, "first-view\n", container);
    try {
      await vi.waitFor(() => expect(mocks.host.liveOpen).toHaveBeenCalledOnce());
      await load;
      expect(mocks.host.viewBlockRun).not.toHaveBeenCalled();
    } finally {
      dispose();
      await vi.waitFor(() => expect(mocks.host.liveClose).toHaveBeenCalledOnce());
      container.remove();
    }
  });
});

describe("live view block requests", () => {
  it("runs a fence after a multiline comment by the core ordinal without sending its spec", async () => {
    const source = [
      "%%",
      "```view",
      "missing-view",
      "```",
      "%%",
      "",
      "```view",
      "item-view",
      "```",
    ].join("\n");
    const visiblePosition = source.lastIndexOf("```view");
    const coreParse: LiveParse = { revision: 23, blocks: [], pages: [], view_blocks: [visiblePosition] };
    const flush = vi.fn(async () => {});
    const live = {
      key: "item-session",
      parse: () => coreParse,
      flush,
    } as unknown as LiveSync;
    const runResult: ViewBlockResult = {
      status: "problem",
      body: "item-view\n",
      diagnostic: { severity: "warning", code: "view_block_unknown_view", message: "No saved view is available." },
    };
    mocks.host.viewBlockRun.mockResolvedValue(runResult);
    mocks.host.viewBlockSave.mockResolvedValue({});
    let props: ViewBlockProps | undefined;
    mocks.mountViewBlock.mockImplementation((_container: HTMLElement, mounted: ViewBlockProps) => {
      props = mounted;
      return () => {};
    });

    const container = document.createElement("div");
    const dispose = mountLiveViewBlock(container, {
      body: "item-view\n",
      path: () => "item.md",
      live,
      from: () => 0,
      position: () => visiblePosition,
      changed: () => {},
    });
    try {
      await vi.waitFor(() => expect(mocks.mountViewBlock).toHaveBeenCalledOnce());
      expect(props).toBeDefined();
      await props!.load(null, null);
      await props!.save?.(null);

      expect(flush).toHaveBeenCalledTimes(2);
      expect(mocks.host.viewBlockRun).toHaveBeenCalledOnce();
      expect(mocks.host.viewBlockRun.mock.calls[0]?.[0]).toEqual({
        path: "item.md",
        target: { kind: "live", note_id: "item-session", rev: 23, block_ordinal: 0 },
        sort: null,
        cursor: null,
        page_size: 50,
      } satisfies ViewBlockRunInput);
      expect(mocks.host.viewBlockSave).toHaveBeenCalledOnce();
      expect(mocks.host.viewBlockSave.mock.calls[0]?.[0]).toEqual({
        path: "item.md",
        target: { kind: "live", note_id: "item-session", rev: 23, block_ordinal: 0 },
        sort: null,
      });
      for (const request of [mocks.host.viewBlockRun.mock.calls[0]?.[0], mocks.host.viewBlockSave.mock.calls[0]?.[0]]) {
        expect(request).not.toHaveProperty("body");
        expect(request).not.toHaveProperty("formula");
        expect(request).not.toHaveProperty("expression");
      }
    } finally {
      dispose();
      container.remove();
    }
  });
});
