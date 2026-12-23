import type { SerializedDockview } from "dockview";

/** What the root dock shows now, shared by the parts that draw it and write it back. */
export type Applied = {
  key: string;
  hash: string | null;
  shape: { whole: string; plain: string } | null;
  projection: SerializedDockview | null;
  /** The code fallback's arrangement, kept to return to. */
  fallback: SerializedDockview | null;
};

/** Until when resizes are the spaces returning to their places, not somebody resizing them. */
export type Timing = { sizesSettleAt: number };
