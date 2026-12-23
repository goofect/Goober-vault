import type { DockviewApi } from "dockview";
import { untrack, type Accessor } from "solid-js";
import { errorText, host } from "../../../host";
import { setState, state } from "../../../state/vault";
import { filledSpace } from "../filledSpace";
import { captureLayoutPanelMoves } from "../layoutMovement";
import { projectLayoutAreas, type DockAreaProjection } from "../layoutProjection";
import { captureLayoutWeights } from "../layoutWeights";
import type { ActivePanels } from "./activePanels";
import type { Applied, Timing } from "./applied";
import type { SavedState } from "./savedState";
import type { Spaces } from "./spaces";

type PendingLayoutWrite = {
  dock: DockviewApi;
  cause: "resize" | "move";
  areaId: string | null;
  layoutId: string;
  vaultKey: string;
};

/** Writes a person's resizes and panel moves back to this device or to the layout file. */
export function createLayoutWrites(deps: {
  saved: SavedState;
  spaces: Spaces;
  panels: ActivePanels;
  applied: Applied;
  timing: Timing;
  areaApis: Accessor<Record<string, DockviewApi>>;
  declaredDockAreas: Accessor<DockAreaProjection[]>;
  shellDimensions: Accessor<{ width: number; height: number }>;
  shapeOf: (raw: unknown) => Applied["shape"] & {};
}) {
  const { applied, timing, areaApis, declaredDockAreas, shellDimensions, shapeOf } = deps;
  const { activeTabsByLayout, dockSizesByLayout, splitWeightsByLayout, setSplitWeightsByLayout } = deps.saved;
  const { areaPicture } = deps.spaces;
  const { rememberActivePanels } = deps.panels;
  let layoutWriteTimer: ReturnType<typeof setTimeout> | undefined;
  let layoutWriteMove: PendingLayoutWrite | undefined;
  let layoutWriteResize: PendingLayoutWrite | undefined;
  let layoutWriteQueue: Promise<void> = Promise.resolve();

  const cancelLayoutWrite = () => {
    if (layoutWriteTimer !== undefined) clearTimeout(layoutWriteTimer);
    layoutWriteTimer = undefined;
    layoutWriteMove = undefined;
    layoutWriteResize = undefined;
  };

  const enqueueLayoutWrite = (write: PendingLayoutWrite) => {
    const { dock, cause: writeCause, areaId: writeAreaId, layoutId, vaultKey } = write;
    layoutWriteQueue = layoutWriteQueue.catch(() => undefined).then(async () => {
      if (
        state.vaultKey !== vaultKey ||
        state.activeLayoutId !== layoutId ||
        (state.readOnly && writeCause === "move")
      ) return;
      const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
      if (!document || applied.key !== `layout:${layoutId}` || document.hash !== applied.hash) return;

      if (writeCause === "resize" && writeAreaId === null) {
        for (const [areaId, areaApi] of Object.entries(areaApis())) {
          const expected = areaId === "root"
            ? applied.projection
            : declaredDockAreas().find((area) => area.dock.id === areaId)?.layout ?? null;
          if (!expected) continue;
          const capture = captureLayoutWeights(
            document,
            expected,
            areaPicture(areaId, areaApi),
            areaId,
            untrack(splitWeightsByLayout)[layoutId] ?? {},
          );
          if (!capture.ok) {
            setState("notice", capture.diagnostic.message);
            continue;
          }
          if (capture.changed) {
            setSplitWeightsByLayout((current) => ({ ...current, [layoutId]: capture.weights }));
          }
        }
        return;
      }

      const areaId = writeAreaId ?? "root";
      const expected = areaId === "root"
        ? applied.projection
        : declaredDockAreas().find((area) => area.dock.id === areaId)?.layout ?? null;
      if (!expected) return;
      const snapshot = areaPicture(areaId, dock);
      if (writeCause === "resize") {
        const capture = captureLayoutWeights(
          document,
          expected,
          snapshot,
          areaId,
          untrack(splitWeightsByLayout)[layoutId] ?? {},
        );
        if (!capture.ok) {
          setState("notice", capture.diagnostic.message);
          return;
        }
        if (capture.changed) {
          setSplitWeightsByLayout((current) => ({ ...current, [layoutId]: capture.weights }));
        }
        return;
      }

      if (state.readOnly || document.read_only) return;

      const capture = captureLayoutPanelMoves(document, expected, snapshot, areaId);
      if (!capture.ok) {
        setState("notice", capture.diagnostic.message);
        const restored = projectLayoutAreas(
          document,
          shellDimensions().width,
          shellDimensions().height,
          untrack(activeTabsByLayout)[layoutId] ?? {},
          untrack(splitWeightsByLayout)[layoutId] ?? {},
          untrack(dockSizesByLayout)[layoutId] ?? {},
        );
        if (restored.ok) {
          const areaLayout = areaId === "root"
            ? restored.main
            : restored.docks.find((area) => area.dock.id === areaId)?.layout;
          if (areaLayout) {
            dock.fromJSON(areaLayout, { reuseExistingPanels: false });
            if (areaId === "root") {
              rememberActivePanels(dock);
              applied.projection = areaLayout;
            }
          }
        }
        return;
      }
      if (!capture.changed) return;

      try {
        const saved = await host.layoutSave({
          id: document.spec.id,
          raw: capture.raw,
          expected_hash: document.hash,
        });
        if (state.vaultKey !== vaultKey || state.activeLayoutId !== layoutId) return;
        const current = state.layoutRegistry;
        const currentDocument = current?.layouts.find((layout) => layout.spec.id === layoutId);
        if (!current || !currentDocument || currentDocument.hash !== document.hash) return;
        applied.hash = saved.hash;
        applied.shape = shapeOf(saved.raw);
        if (areaId === "root") applied.projection = snapshot;
        setState("layoutRegistry", {
          ...current,
          layouts: current.layouts.map((layout) => layout.spec.id === layoutId ? saved : layout),
        });
      } catch (error: unknown) {
        if (state.vaultKey === vaultKey && state.activeLayoutId === layoutId) {
          setState("notice", `The layout changed before its panel move could be saved: ${errorText(error)}`);
        }
      }
    });
  };

  const scheduleLayoutWrite = (dock: DockviewApi, cause: "resize" | "move" = "resize", areaId = "root") => {
    const layoutId = state.activeLayoutId;
    const vaultKey = state.vaultKey;
    if (!layoutId || !vaultKey || (state.readOnly && cause === "move")) {
      return;
    }
    // Filling the window stretches spaces for now only. Those are not sizes the person chose.
    if (cause === "resize" && (untrack(filledSpace) || performance.now() < timing.sizesSettleAt)) return;

    const write: PendingLayoutWrite = { dock, cause, areaId, layoutId, vaultKey };
    if (cause === "move") {
      layoutWriteMove = write;
    } else if (layoutWriteResize) {
      layoutWriteResize = {
        ...write,
        areaId: layoutWriteResize.areaId === areaId ? areaId : null,
      };
    } else {
      layoutWriteResize = write;
    }
    if (layoutWriteTimer !== undefined) clearTimeout(layoutWriteTimer);
    layoutWriteTimer = setTimeout(() => {
      layoutWriteTimer = undefined;
      const move = layoutWriteMove;
      const resize = layoutWriteResize;
      layoutWriteMove = undefined;
      layoutWriteResize = undefined;
      if (move) enqueueLayoutWrite(move);
      if (resize) enqueueLayoutWrite(resize);
    }, 220);
  };

  return { cancelLayoutWrite, scheduleLayoutWrite };
}

export type LayoutWrites = ReturnType<typeof createLayoutWrites>;
