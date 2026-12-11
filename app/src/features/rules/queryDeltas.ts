// Routes live-query deltas from the vault event stream to whoever started the query.
// A delta for a query nobody listens to any more is dropped.

import type { QueryDelta } from "../../host";

const listeners = new Map<string, (delta: QueryDelta) => void>();

/** Calls `listener` with each delta of one live query until the returned function runs. */
export function onQueryDelta(subscriptionId: string, listener: (delta: QueryDelta) => void): () => void {
  listeners.set(subscriptionId, listener);
  return () => {
    if (listeners.get(subscriptionId) === listener) listeners.delete(subscriptionId);
  };
}

/** Hands one `query_updated` event to its query's listener. */
export function deliverQueryDelta(delta: QueryDelta): void {
  listeners.get(delta.subscription_id)?.(delta);
}
