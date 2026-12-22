// Device-local split sizes of the open workbench, by layout ID, split ID and child key (D100).
// The workbench publishes them; the layout maker reads them for "Save current sizes to the
// layout", and Arrange starts from them. None is written to the layout file until the user asks.

import { createSignal } from "solid-js";
import type { LayoutSplitWeights } from "./layoutProjection";

const [weights, setWeights] = createSignal<Record<string, LayoutSplitWeights>>({});

export const deviceSplitWeights = weights;
export const publishDeviceSplitWeights = setWeights;

const [docks, setDocks] = createSignal<Record<string, Record<string, number>>>({});

/** Device-local dock sizes by layout ID and side, as shares of the window. */
export const deviceDockSizes = docks;
export const publishDeviceDockSizes = setDocks;

/** The file now says every size of this layout, so this device's own sizes for it are dropped. */
export function forgetDeviceSizes(layoutId: string) {
  window.dispatchEvent(new CustomEvent("workspace:forget-sizes", { detail: { layoutId } }));
}
