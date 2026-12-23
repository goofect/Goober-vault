import { Text } from "@codemirror/state";
import { describe, expect, it, vi } from "vitest";
import type { QueryDelta, QueryRow, RuleEvaluation } from "../../host";
import { deliverQueryDelta } from "./queryDeltas";
import type { LineStyles } from "./lineStyles";
import { followNoteRuleStyles, followOwnRuleStyles, liveBlockEnd, type OwnRuleStyles, type RuleStyleBackend } from "./noteRuleStyles";

const rules = (value: string): RuleEvaluation => ({
  styles: [{ target: "block", set: { accent: value } }],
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
  rules: value === null ? { styles: [], diagnostics: [] } : rules(value),
});

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

function backend(initial: QueryRow[]) {
  const unsubscribed: string[] = [];
  const api: RuleStyleBackend & { requests: unknown[] } = {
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

describe("following what rules say about the note itself", () => {
  it("applies the note target only, follows changes, and ends clean", async () => {
    const entry = (value: string | null): QueryRow => ({
      ...row("Record.md", null),
      rules: value === null ? undefined : {
        styles: [{ target: "note", set: { accent: value, style_tag: ["late"] } }, { target: "row", set: { ink: "blue" } }],
        diagnostics: [],
      },
    });
    const { api, unsubscribed } = backend([entry("red")]);
    const applied: OwnRuleStyles[] = [];
    const stop = followOwnRuleStyles(api, "Record.md", (styles) => applied.push(styles));
    await flush();
    expect(api.requests[0]).toMatchObject({ scope: "notes", note: "Record.md" });
    expect(applied.at(-1)).toEqual({ tags: "late", variables: { "--rule-accent": "red" } });
    const delta = { subscription_id: "sub-1", added: [], changed: [entry("green")], removed: [], refreshing: [] } as unknown as QueryDelta;
    deliverQueryDelta(delta);
    expect(applied.at(-1)?.variables).toEqual({ "--rule-accent": "green" });
    deliverQueryDelta({ ...delta, changed: [entry(null)] });
    expect(applied.at(-1)).toEqual({ tags: undefined, variables: {} });
    stop();
    expect(unsubscribed).toEqual(["sub-1"]);
  });
});

describe("following a note's rule styles", () => {
  it("asks for the note's blocks, maps their styles to lines and follows deltas", async () => {
    const { api, unsubscribed } = backend([row("b1", "red"), row("b2", null)]);
    const applied: LineStyles[][] = [];
    let deliver: ((delta: QueryDelta) => void) | undefined;
    const stop = followNoteRuleStyles({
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
    expect(applied.at(-1)).toEqual([{ from: 3, to: 4, variables: { "--rule-accent": "red" } }]);

    deliver!({ subscription_id: "sub-1", added: [], changed: [row("b2", "blue")], removed: ["b1"], refreshing: [], refreshed: [] });
    await flush();
    expect(applied.at(-1)).toEqual([{ from: 6, to: 7, variables: { "--rule-accent": "blue" } }]);

    stop();
    expect(deliver).toBeUndefined();
    expect(unsubscribed).toEqual(["sub-1"]);
    expect(applied.at(-1)).toEqual([]);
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
    const applied: LineStyles[][] = [];
    const stop = followNoteRuleStyles({
      backend: api,
      path: "Record.md",
      apply: (entries) => applied.push(entries),
    });
    await flush();

    expect(applied.at(-1)).toEqual([{ from: 3, to: 3, variables: { "--rule-accent": "low" } }]);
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
    const applied: LineStyles[][] = [];
    let deliver: ((delta: QueryDelta) => void) | undefined;
    const stop = followNoteRuleStyles({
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

    expect(applied.at(-1)).toEqual([{ from: 3, to: 3, variables: { "--rule-accent": "low" } }]);
    deliver!({
      subscription_id: "sub-custom-race",
      added: [],
      changed: [row("b1", "later")],
      removed: [],
      refreshing: [],
      refreshed: [],
    });
    await flush();
    expect(applied.at(-1)).toEqual([{ from: 3, to: 3, variables: { "--rule-accent": "later" } }]);
    stop();
    expect(deliver).toBeUndefined();
  });

  it("clears styles without reading blocks when no rule applies", async () => {
    const { api } = backend([row("b1", null)]);
    const applied: LineStyles[][] = [];
    const stop = followNoteRuleStyles({
      backend: api,
      path: "Record.md",
      apply: (entries) => applied.push(entries),
      onDelta: () => () => {},
    });
    await flush();
    expect(applied).toEqual([[]]);
    expect(api.noteBlocks).not.toHaveBeenCalled();
    stop();
  });

  it("keeps a block with only style tags and passes them to its line decoration", async () => {
    const taggedRow: QueryRow = {
      ...row("b1", null),
      rules: {
        styles: [{ target: "block", set: { style_tag: ["focus", "callout"] } }],
        diagnostics: [],
      },
    };
    const { api } = backend([taggedRow]);
    const applied: LineStyles[][] = [];
    const stop = followNoteRuleStyles({
      backend: api,
      path: "Record.md",
      apply: (entries) => applied.push(entries),
      onDelta: () => () => {},
    });
    await flush();

    expect(applied.at(-1)).toEqual([{ from: 3, to: 3, variables: {}, styleTags: "focus callout" }]);
    stop();
  });

  it("forwards note-level rule diagnostics even when no rule style applies", async () => {
    const failed: QueryRow = {
      ...row("b1", null),
      rules: {
        styles: [],
        diagnostics: [{
          code: "rule_evaluation_failed",
          message: "Rule 'unknown' did not apply: unknown property 'statuz'",
          severity: "warning",
        }],
      },
    };
    const { api } = backend([failed]);
    const onDiagnostics = vi.fn();
    const stop = followNoteRuleStyles({
      backend: api,
      path: "Record.md",
      apply: () => {},
      onDiagnostics,
      onDelta: () => () => {},
    });
    await flush();

    expect(onDiagnostics).toHaveBeenLastCalledWith([failed.rules!.diagnostics[0]]);
    stop();
    expect(onDiagnostics).toHaveBeenLastCalledWith([]);
  });
});

describe("liveBlockEnd", () => {
  it("finds the end of a multi-line task item the index calls a task", () => {
    const doc = Text.of(["- [ ] Alpha", "  more", "", "Bravo"]);
    // The live parse (core's live.rs) reports the task item as a list item.
    const parse = { blocks: [{ kind: "list_item", from: 0, to: 18 }] };
    expect(liveBlockEnd(parse, doc, 1, "task")).toBe(2);
  });
});
