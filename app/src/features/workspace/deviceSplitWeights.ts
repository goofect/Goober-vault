// Device-local split sizes of the open workbench, by layout ID, split ID and child key (D100).
// The workbench publishes them; the layout maker reads them for "Save current sizes to the
// layout". Neither is written to the layout file until the user asks.

import { createSignal } from "solid-js";
import type { LayoutSplitWeights } from "./layoutProjection";

const [weights, setWeights] = createSignal<Record<string, LayoutSplitWeights>>({});

export const deviceSplitWeights = weights;
export const publishDeviceSplitWeights = setWeights;
