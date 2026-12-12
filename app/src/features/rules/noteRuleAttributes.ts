// Follows the rule attributes of one note's blocks through a live query (W3.3). The core
// sends a row delta when an edit, a rules file change or local midnight changes what
// applies; each delta redraws the attributes on the blocks' current lines.

import type { FormulaDiagnostic, NoteBlocks, QueryDelta, QueryRequest, QueryRow, QuerySubscription } from "../../host";
import { ruleAttributes } from "./attributes";
import type { LineAttributes } from "./lineAttributes";
import { captureQueryDeltas } from "./queryDeltas";

export interface RuleAttributeBackend {
  querySubscribe(request: Omit<QueryRequest, "today">): Promise<QuerySubscription>;
  queryUnsubscribe(subscriptionId: string): Promise<boolean>;
  noteBlocks(path: string): Promise<NoteBlocks>;
}

export interface FollowOptions {
  backend: RuleAttributeBackend;
  path: string;
  /** Receives every block's attributes whenever they change. */
  apply: (entries: LineAttributes[]) => void;
  /** Receives the current note's de-duplicated rule evaluation diagnostics. */
  onDiagnostics?: (diagnostics: FormulaDiagnostic[]) => void;
  /** The last line of the block of `kind` that starts on `line`, when the editor knows it. */
  blockEnd?: (line: number, kind: string) => number | null;
  /** Live deltas for a subscription; the vault event router by default. */
  onDelta?: (subscriptionId: string, listener: (delta: QueryDelta) => void) => () => void;
}

/** The core's largest query page; note-scoped subscriptions follow all pages. */
const PAGE_SIZE = 1000;

/** Starts following and returns the function that stops it. */
export function followNoteRuleAttributes(options: FollowOptions): () => void {
  const { backend, path } = options;
  const rows = new Map<string, QueryRow>();
  let stopped = false;
  let subscriptionId: string | null = null;
  let stopDeltas: (() => void) | null = null;
  let generation = 0;
  const capture = captureQueryDeltas();

  const redraw = async () => {
    if (stopped) return;
    const mine = ++generation;
    const currentRows = [...rows.values()];
    const diagnostics = new Map<string, FormulaDiagnostic>();
    for (const row of currentRows) {
      for (const diagnostic of row.rules?.diagnostics ?? []) {
        diagnostics.set(
          JSON.stringify([diagnostic.code, diagnostic.severity, diagnostic.message]),
          diagnostic,
        );
      }
    }
    options.onDiagnostics?.([...diagnostics.values()]);
    const attributed = currentRows
      .map((row) => ({ row, attributes: ruleAttributes(row.rules, "block") }))
      .filter(({ attributes }) => Object.keys(attributes).length > 0);
    if (!attributed.length) {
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
    const entries: LineAttributes[] = [];
    for (const { row, attributes } of attributed) {
      const block = row.block_id ? lines.get(row.block_id) : undefined;
      if (!block) continue;
      const end = options.blockEnd?.(block.line, block.kind) ?? block.line;
      entries.push({ from: block.line, to: Math.max(block.line, end), attributes });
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
    .then(() => backend.querySubscribe({ scope: "blocks", filters: [], formula_ids: [], cursor: null, page_size: PAGE_SIZE, note: path }))
    .then((subscription) => {
      if (stopped) {
        capture.cancel();
        void backend.queryUnsubscribe(subscription.subscription_id);
        return;
      }
      subscriptionId = subscription.subscription_id;
      for (const row of subscription.initial.rows) rows.set(row.entity_id, row);
      stopDeltas = capture.attach(subscriptionId, onDelta, options.onDelta);
      void redraw();
    })
    .catch(() => {
      // A read-only or closing vault answers no live query; the note simply has no rule attributes.
      if (stopped) return;
      capture.cancel();
      options.onDiagnostics?.([]);
      options.apply([]);
    });

  return () => {
    stopped = true;
    capture.cancel();
    stopDeltas?.();
    options.onDiagnostics?.([]);
    if (subscriptionId) void backend.queryUnsubscribe(subscriptionId);
  };
}

/** The last line of the live-parse block of `kind` that starts on `line`, or null when the
 *  live parse has no such block (it may be a revision behind the editor). */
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
