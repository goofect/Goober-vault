// Follows one note's block styles through live query deltas. Each update is mapped to the
// block's current lines before CodeMirror receives fixed custom properties and style tags.

import type { FormulaDiagnostic, NoteBlocks, QueryDelta, QueryRequest, QueryRow, QuerySubscription } from "../../host";
import { ruleStyleTags, ruleStyleVariables } from "./styleTokens";
import type { LineStyles } from "./lineStyles";
import { captureQueryDeltas, onQueryDelta } from "./queryDeltas";

export interface RuleStyleBackend {
  querySubscribe(request: Omit<QueryRequest, "today">): Promise<QuerySubscription>;
  queryUnsubscribe(subscriptionId: string): Promise<boolean>;
  noteBlocks(path: string): Promise<NoteBlocks>;
}

export interface FollowOptions {
  backend: RuleStyleBackend;
  path: string;
  apply: (entries: LineStyles[]) => void;
  onDiagnostics?: (diagnostics: FormulaDiagnostic[]) => void;
  blockEnd?: (line: number, kind: string) => number | null;
  onDelta?: (subscriptionId: string, listener: (delta: QueryDelta) => void) => () => void;
}

/** The core returns note-scoped block queries across all pages. */
const PAGE_SIZE = 1000;

export function followNoteRuleStyles(options: FollowOptions): () => void {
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

    const styled = currentRows
      .map((row) => ({
        row,
        variables: ruleStyleVariables(row.rules, "block"),
        styleTags: ruleStyleTags(row.rules, "block"),
      }))
      .filter(({ variables, styleTags }) => Object.keys(variables).length > 0 || Boolean(styleTags));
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
    for (const { row, variables, styleTags } of styled) {
      const block = row.block_id ? lines.get(row.block_id) : undefined;
      if (!block) continue;
      const end = options.blockEnd?.(block.line, block.kind) ?? block.line;
      entries.push({
        from: block.line,
        to: Math.max(block.line, end),
        variables,
        ...(styleTags ? { styleTags } : {}),
      });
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
    .then(() => backend.querySubscribe({
      scope: "blocks",
      filters: [],
      formula_ids: [],
      cursor: null,
      page_size: PAGE_SIZE,
      note: path,
    }))
    .then((subscription) => {
      if (stopped) {
        capture.cancel();
        void backend.queryUnsubscribe(subscription.subscription_id);
        return;
      }
      subscriptionId = subscription.subscription_id;
      for (const row of subscription.initial.rows) rows.set(row.entity_id, row);
      stopDeltas = capture.attach(
        subscriptionId,
        onDelta,
        options.onDelta ?? onQueryDelta,
      );
      void redraw();
    })
    .catch(() => {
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
    options.apply([]);
    if (subscriptionId) void backend.queryUnsubscribe(subscriptionId);
  };
}

/** What rules with `target = "note"` say about one note. */
export interface OwnRuleStyles {
  tags?: string;
  variables: Record<string, string>;
}

/** Follows the rules about the note itself through a live query of its one entry. */
export function followOwnRuleStyles(
  backend: Pick<RuleStyleBackend, "querySubscribe" | "queryUnsubscribe">,
  path: string,
  apply: (styles: OwnRuleStyles) => void,
): () => void {
  let stopped = false;
  let subscriptionId: string | null = null;
  let stopDeltas: (() => void) | null = null;
  const capture = captureQueryDeltas();
  const show = (row: QueryRow | undefined) =>
    apply({ tags: ruleStyleTags(row?.rules, "note"), variables: ruleStyleVariables(row?.rules, "note") });

  void Promise.resolve()
    .then(() => backend.querySubscribe({ scope: "notes", filters: [], formula_ids: [], cursor: null, page_size: 1, note: path }))
    .then((subscription) => {
      if (stopped) {
        void backend.queryUnsubscribe(subscription.subscription_id);
        return;
      }
      subscriptionId = subscription.subscription_id;
      show(subscription.initial.rows[0]);
      stopDeltas = capture.attach(subscriptionId, (delta) => {
        const row = [...delta.added, ...delta.changed].at(-1);
        if (row) show(row);
        else if (delta.removed.length) show(undefined);
      });
    })
    .catch(() => {
      capture.cancel();
      if (!stopped) show(undefined);
    });

  return () => {
    stopped = true;
    capture.cancel();
    stopDeltas?.();
    show(undefined);
    if (subscriptionId) void backend.queryUnsubscribe(subscriptionId);
  };
}

/** The last line of the live-parse block of kind that starts on line, or null when the
 *  live parse has no such block (it may be a revision behind the editor). */
export function liveBlockEnd(
  parse: { blocks: readonly { kind: string; from: number; to: number }[] } | null,
  doc: { lines: number; length: number; line(n: number): { from: number; to: number }; lineAt(pos: number): { number: number } } | undefined,
  line: number,
  kind: string,
): number | null {
  if (!parse || !doc || line < 1 || line > doc.lines) return null;
  const start = doc.line(line);
  // The index calls a task item "task"; the live parse only knows it as a list item.
  const liveKind = kind === "task" ? "list_item" : kind;
  const block = parse.blocks.find((candidate) => candidate.kind === liveKind && candidate.from >= start.from && candidate.from <= start.to);
  if (!block) return null;
  const last = Math.min(Math.max(block.from, block.to - 1), doc.length);
  return doc.lineAt(last).number;
}
