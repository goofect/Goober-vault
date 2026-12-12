import { describe, expect, it, vi } from "vitest";
import type { QueryDelta, QueryRow, QuerySubscription, RuleEvaluation } from "../../host";
import { deliverQueryDelta } from "./queryDeltas";
import type { LineAttributes } from "./lineAttributes";
import { followNoteRuleAttributes, liveBlockEnd, type RuleAttributeBackend } from "./noteRuleAttributes";

const rules = (value: string): RuleEvaluation => ({
  attributes: [{ name: "data-level", value, rule_id: "level", targets: ["block"] }],
  diagnostics: [],
});

const row = (blockId: string, value: string | null): QueryRow => ({
  entity_id: blockId,
  note: "Record.md",
  modified: null,
  block_id: blockId,
  kind: "paragraph",
  properties: [],
  formulas: {},
  rules: value === null ? { attributes: [], diagnostics: [] } : rules(value),
});

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

function backend(initial: QueryRow[]) {
  const unsubscribed: string[] = [];
  const api: RuleAttributeBackend & { requests: unknown[] } = {
    requests: [],
    querySubscribe: vi.fn(async (request) => {
      api.requests.push(request);
      return { subscription_id: "sub-1", initial: { rows: initial, next_cursor: null } };
    }),
    queryUnsubscribe: vi.fn(async (id: string) => {
      unsubscribed.push(id);
      return true;
    }),
    noteBlocks: vi.fn(async () => ({
      revision: { mtime_ms: 0, size: 0, hash: "" } as never,
      blocks: [
        { block: { note: "Record.md", block_id: "b1" }, kind: "paragraph", line: 3, authored_anchor: null, heading_path: null, can_make_portable: false, can_move: false },
        { block: { note: "Record.md", block_id: "b2" }, kind: "paragraph", line: 6, authored_anchor: null, heading_path: null, can_make_portable: false, can_move: false },
      ],
    })),
  };
  return { api, unsubscribed };
}

describe("following a note's rule attributes", () => {
  it("asks for the note's blocks, draws attributes on their lines and follows deltas", async () => {
    const { api, unsubscribed } = backend([row("b1", "high"), row("b2", null)]);
    const applied: LineAttributes[][] = [];
    let deliver: ((delta: QueryDelta) => void) | undefined;
    const stop = followNoteRuleAttributes({
      backend: api,
      path: "Record.md",
      apply: (entries) => applied.push(entries),
      blockEnd: (line) => line + 1,
      onDelta: (id, listener) => {
        expect(id).toBe("sub-1");
        deliver = listener;
        return () => { deliver = undefined; };
      },
    });
    await flush();
    expect(api.requests[0]).toMatchObject({ scope: "blocks", note: "Record.md" });
    expect(applied.at(-1)).toEqual([{ from: 3, to: 4, attributes: { "data-level": "high" } }]);

    deliver!({ subscription_id: "sub-1", added: [], changed: [row("b2", "low")], removed: ["b1"], refreshing: [], refreshed: [] });
    await flush();
    expect(applied.at(-1)).toEqual([{ from: 6, to: 7, attributes: { "data-level": "low" } }]);

    stop();
    expect(deliver).toBeUndefined();
    expect(unsubscribed).toEqual(["sub-1"]);
  });

  it("replays a delta delivered before the subscription response", async () => {
    const { api } = backend([row("b1", "high")]);
    api.querySubscribe = vi.fn(async () => {
      deliverQueryDelta({
        subscription_id: "sub-race",
        added: [],
        changed: [row("b1", "low")],
        removed: [],
        refreshing: [],
        refreshed: [],
      });
      return {
        subscription_id: "sub-race",
        initial: { rows: [row("b1", "high")], next_cursor: null },
      };
    });
    const applied: LineAttributes[][] = [];
    const stop = followNoteRuleAttributes({
      backend: api,
      path: "Record.md",
      apply: (entries) => applied.push(entries),
    });
    await flush();

    expect(applied.at(-1)).toEqual([{ from: 3, to: 3, attributes: { "data-level": "low" } }]);
    stop();
  });

  it("replays an early delta through a caller-provided listener", async () => {
    const { api } = backend([row("b1", "high")]);
    api.querySubscribe = vi.fn(async () => {
      deliverQueryDelta({
        subscription_id: "sub-custom-race",
        added: [],
        changed: [row("b1", "low")],
        removed: [],
        refreshing: [],
        refreshed: [],
      });
      return {
        subscription_id: "sub-custom-race",
        initial: { rows: [row("b1", "high")], next_cursor: null },
      };
    });
    const applied: LineAttributes[][] = [];
    let deliver: ((delta: QueryDelta) => void) | undefined;
    const stop = followNoteRuleAttributes({
      backend: api,
      path: "Record.md",
      apply: (entries) => applied.push(entries),
      onDelta: (id, listener) => {
        expect(id).toBe("sub-custom-race");
        deliver = listener;
        return () => { deliver = undefined; };
      },
    });
    await flush();

    expect(applied.at(-1)).toEqual([{ from: 3, to: 3, attributes: { "data-level": "low" } }]);
    deliver!({
      subscription_id: "sub-custom-race",
      added: [],
      changed: [row("b1", "later")],
      removed: [],
      refreshing: [],
      refreshed: [],
    });
    await flush();
    expect(applied.at(-1)).toEqual([{ from: 3, to: 3, attributes: { "data-level": "later" } }]);
    stop();
    expect(deliver).toBeUndefined();
  });

  it("clears attributes without reading blocks when no rule applies", async () => {
    const { api } = backend([row("b1", null)]);
    const applied: LineAttributes[][] = [];
    const stop = followNoteRuleAttributes({ backend: api, path: "Record.md", apply: (entries) => applied.push(entries), onDelta: () => () => {} });
    await flush();
    expect(applied).toEqual([[]]);
    expect(api.noteBlocks).not.toHaveBeenCalled();
    stop();
  });

  it("forwards note-level rule diagnostics even when no rule attribute applies", async () => {
    const failed: QueryRow = {
      ...row("b1", null),
      rules: {
        attributes: [],
        diagnostics: [{
          code: "rule_evaluation_failed",
          message: "Rule 'unknown' did not apply: unknown property 'statuz'",
          severity: "warning",
        }],
      },
    };
    const { api } = backend([failed]);
    const onDiagnostics = vi.fn();
    const stop = followNoteRuleAttributes({
      backend: api,
      path: "Record.md",
      apply: () => {},
      onDiagnostics,
      onDelta: () => () => {},
    });
    await flush();

    expect(onDiagnostics).toHaveBeenLastCalledWith([failed.rules!.diagnostics[0]]);
    stop();
  });

  it("unsubscribes a query that answers after it was stopped", async () => {
    const { api, unsubscribed } = backend([row("b1", "high")]);
    const apply = vi.fn();
    const stop = followNoteRuleAttributes({ backend: api, path: "Record.md", apply, onDelta: () => () => {} });
    stop();
    await flush();
    expect(unsubscribed).toEqual(["sub-1"]);
    expect(apply).not.toHaveBeenCalled();
  });

  it("does not clear the current note when a stopped query later rejects", async () => {
    let rejectQuery: ((error: Error) => void) | undefined;
    const { api } = backend([row("b1", "high")]);
    api.querySubscribe = vi.fn(() => new Promise<QuerySubscription>((_, reject) => { rejectQuery = reject; }));
    const apply = vi.fn();
    const onDiagnostics = vi.fn();
    const stop = followNoteRuleAttributes({
      backend: api,
      path: "Old.md",
      apply,
      onDiagnostics,
    });
    await flush();
    stop();
    apply.mockClear();
    onDiagnostics.mockClear();

    rejectQuery?.(new Error("closed"));
    await flush();

    expect(apply).not.toHaveBeenCalled();
    expect(onDiagnostics).not.toHaveBeenCalled();
  });
});

describe("live block ends", () => {
  it("finds the last line of the live block of the same kind starting on a line", async () => {
    const { Text } = await import("@codemirror/state");
    const doc = Text.of(["# Title", "", "first line", "second line", "", "after"]);
    const parse = { blocks: [
      { kind: "heading", from: 0, to: 7 },
      { kind: "paragraph", from: doc.line(3).from, to: doc.line(4).to + 1 },
    ] };
    expect(liveBlockEnd(parse, doc, 3, "paragraph")).toBe(4);
    expect(liveBlockEnd(parse, doc, 3, "list_item")).toBeNull();
    expect(liveBlockEnd(null, doc, 3, "paragraph")).toBeNull();
    expect(liveBlockEnd(parse, doc, 99, "paragraph")).toBeNull();
  });
});
