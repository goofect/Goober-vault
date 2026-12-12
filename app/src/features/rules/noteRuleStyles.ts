// Follows one note's block styles through live query deltas. Each update is mapped to the
// block's current lines before CodeMirror receives the fixed custom properties.

import type { NoteBlocks, QueryDelta, QueryRequest, QueryRow, QuerySubscription } from "../../host";
import { ruleStyleVariables } from "./styleTokens";
import type { LineStyles } from "./lineStyles";
import { onQueryDelta } from "./queryDeltas";

export interface RuleStyleBackend {
  querySubscribe(request: Omit<QueryRequest, "today">): Promise<QuerySubscription>;
  queryUnsubscribe(subscriptionId: string): Promise<boolean>;
  noteBlocks(path: string): Promise<NoteBlocks>;
}

export interface FollowOptions {
  backend: RuleStyleBackend;
  path: string;
  apply: (entries: LineStyles[]) => void;
  blockEnd?: (line: number, kind: string) => number | null;
  onDelta?: (subscriptionId: string, listener: (delta: QueryDelta) => void) => () => void;
}

const MAX_BLOCKS = 1000;

export function followNoteRuleStyles(options: FollowOptions): () => void {
  const { backend, path } = options;
  const rows = new Map<string, QueryRow>();
  let stopped = false;
  let subscriptionId: string | null = null;
  let stopDeltas: (() => void) | null = null;
  let generation = 0;

  const redraw = async () => {
    if (stopped) return;
    const mine = ++generation;
    const styled = [...rows.values()]
      .map((row) => ({ row, variables: ruleStyleVariables(row.rules, "block") }))
      .filter(({ variables }) => Object.keys(variables).length > 0);
    if (!styled.length) {
      options.apply([]);
      return;
    }
    let listing: NoteBlocks;
    try {
      listing = await backend.noteBlocks(path);
    } catch {
      return;
    }
    if (stopped || mine !== generation) return;
    const lines = new Map(listing.blocks.map((block) => [block.block.block_id, block]));
    const entries: LineStyles[] = [];
    for (const { row, variables } of styled) {
      const block = row.block_id ? lines.get(row.block_id) : undefined;
      if (!block) continue;
      const end = options.blockEnd?.(block.line, block.kind) ?? block.line;
      entries.push({ from: block.line, to: Math.max(block.line, end), variables });
    }
    entries.sort((a, b) => a.from - b.from);
    options.apply(entries);
  };

  const onDelta = (delta: QueryDelta) => {
    for (const row of [...delta.added, ...delta.changed]) rows.set(row.entity_id, row);
    for (const id of delta.removed) rows.delete(id);
    void redraw();
  };

  void Promise.resolve()
    .then(() => backend.querySubscribe({ scope: "blocks", filters: [], formula_ids: [], cursor: null, page_size: MAX_BLOCKS, note: path }))
    .then((subscription) => {
      if (stopped) {
        void backend.queryUnsubscribe(subscription.subscription_id);
        return;
      }
      subscriptionId = subscription.subscription_id;
      stopDeltas = (options.onDelta ?? onQueryDelta)(subscriptionId, onDelta);
      for (const row of subscription.initial.rows) rows.set(row.entity_id, row);
      void redraw();
    })
    .catch(() => {
      // A read-only or closing vault answers no live query; the editor has no rule styles.
    });

  return () => {
    stopped = true;
    stopDeltas?.();
    if (subscriptionId) void backend.queryUnsubscribe(subscriptionId);
  };
}

export function liveBlockEnd(
  parse: { blocks: readonly { kind: string; from: number; to: number }[] } | null,
  doc: { lines: number; length: number; line(n: number): { from: number; to: number }; lineAt(pos: number): { number: number } } | undefined,
  line: number,
  kind: string,
): number | null {
  if (!parse || !doc || line < 1 || line > doc.lines) return null;
  const start = doc.line(line);
  const block = parse.blocks.find((candidate) => candidate.kind === kind && candidate.from >= start.from && candidate.from <= start.to);
  if (!block) return null;
  const last = Math.min(Math.max(block.from, block.to - 1), doc.length);
  return doc.lineAt(last).number;
}
