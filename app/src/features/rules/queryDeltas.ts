// Routes live-query deltas from the vault event stream to whoever started the query.
// Deltas arriving during subscription setup are buffered; otherwise unlistened queries drop.

import type { QueryDelta, QueryRow } from "../../host";

const listeners = new Map<string, (delta: QueryDelta) => void>();
const captures = new Set<symbol>();
// Current row state by entity, coalesced while one or more subscriptions are pending.
const pending = new Map<string, Map<string, QueryRow | null>>();

function buffer(delta: QueryDelta): void {
  let rows = pending.get(delta.subscription_id);
  if (!rows) {
    rows = new Map();
    pending.set(delta.subscription_id, rows);
  }
  for (const row of [...delta.added, ...delta.changed]) rows.set(row.entity_id, row);
  for (const id of delta.removed) rows.set(id, null);
}

/** Captures deltas delivered while the host is creating a subscription. The response
 *  carries its ID, so the caller can attach the matching listener and replay that query's
 *  latest row state after it installs the initial page. */
export function captureQueryDeltas() {
  const token = Symbol("query-delta-capture");
  captures.add(token);
  let active = true;

  const release = (preservePending = false) => {
    if (!active) return;
    active = false;
    captures.delete(token);
    if (captures.size === 0 && !preservePending) pending.clear();
  };

  return {
    attach(
      subscriptionId: string,
      listener: (delta: QueryDelta) => void,
      register: (subscriptionId: string, listener: (delta: QueryDelta) => void) => () => void = onQueryDelta,
    ): () => void {
      if (!active) return () => {};
      release(true);
      const stop = register(subscriptionId, listener);
      const rows = pending.get(subscriptionId);
      pending.delete(subscriptionId);
      if (captures.size === 0) pending.clear();
      if (rows?.size) {
        const added: QueryRow[] = [];
        const removed: string[] = [];
        for (const [entityId, row] of rows) {
          if (row) added.push(row);
          else removed.push(entityId);
        }
        listener({
          subscription_id: subscriptionId,
          added,
          changed: [],
          removed,
          refreshing: [],
          refreshed: [],
        });
      }
      return stop;
    },
    cancel: release,
  };
}

/** Calls `listener` with each delta of one live query until the returned function runs. */
export function onQueryDelta(subscriptionId: string, listener: (delta: QueryDelta) => void): () => void {
  listeners.set(subscriptionId, listener);
  return () => {
    if (listeners.get(subscriptionId) === listener) listeners.delete(subscriptionId);
  };
}

/** Hands one `query_updated` event to its query's listener. */
export function deliverQueryDelta(delta: QueryDelta): void {
  const listener = listeners.get(delta.subscription_id);
  if (listener) {
    listener(delta);
  } else if (captures.size > 0) {
    buffer(delta);
  }
}
