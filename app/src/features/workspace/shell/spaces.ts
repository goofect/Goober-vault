import type { DockviewApi } from "dockview";
import { createEffect, createMemo, untrack, type Accessor, type Setter } from "solid-js";
import type { LayoutNode } from "../../../host";
import { state } from "../../../state/vault";
import { lookNamed, spaceLooks } from "../../looks/looks";
import { themeParts } from "../../theme/apply";
import type { Keep } from "../fitSizes";
import type { DockAreaProjection, FloatingProjection } from "../layoutProjection";
import { withoutProblems } from "../problemsDock";
import { fallbackLayoutDocument } from "../fallbackLayout";
import { dressSpaces } from "../spaceDress";
import { SpaceSizes } from "../spaceSizes";
import { STRIP_HEIGHT } from "./constants";
import type { SavedState } from "./savedState";

/** Only its spaces matter here, so the size of its dock does not. */
const BUILT_IN = fallbackLayoutDocument(0);

/** The spaces on screen: their strips and kept sizes, their looks, and each area's dock. */
export function createSpaces(deps: {
  shell: () => HTMLDivElement;
  saved: SavedState;
  areaApis: Accessor<Record<string, DockviewApi>>;
  setAreaApis: Setter<Record<string, DockviewApi>>;
  dockAreas: () => DockAreaProjection[];
  floatingPieces: Accessor<FloatingProjection[]>;
  stripWidth: () => number;
}) {
  const { shell, saved, areaApis, setAreaApis, dockAreas, floatingPieces, stripWidth } = deps;
  const { foldedSpacesByLayout, setFoldedSpacesByLayout, keptSizesByLayout, setKeptSizesByLayout } = saved;
  /** Sizes each area's strips, and its spaces that keep their size. */
  const areaSizes = new Map<string, SpaceSizes>();
  /** The width or height each space of the active layout keeps: this device's own, or the file's. */
  const keptSizes = createMemo<Record<string, Keep>>(() => {
    const document = state.activeLayoutId === null ? BUILT_IN : state.layoutRegistry?.layouts.find((layout) => layout.spec.id === state.activeLayoutId);
    const keeps: Record<string, Keep> = {};
    if (!document) return keeps;
    const own = keptSizesByLayout()[document.spec.id] ?? {};
    const visit = (node: LayoutNode) => {
      if (node.node_type === "split") node.children.forEach((child) => visit(child.node));
      else if (node.node_type === "tabs" && node.keep) keeps[node.id] = { ...node.keep, ...own[node.id] };
    };
    visit(document.spec.root);
    return keeps;
  });
  const setKeptSize = (id: string, keep: Keep) => {
    const layoutId = state.activeLayoutId;
    if (layoutId) setKeptSizesByLayout((current) => ({ ...current, [layoutId]: { ...current[layoutId], [id]: keep } }));
  };
  const foldedSpaces = () => Object.keys(state.activeLayoutId === null ? {} : foldedSpacesByLayout()[state.activeLayoutId] ?? {});
  const applySizes = (sizes: SpaceSizes, rebuilt = false) => sizes.apply(untrack(foldedSpaces), rebuilt);
  const setSpaceFolded = (layoutId: string, groupId: string, folded: boolean) => setFoldedSpacesByLayout((current) => {
    const { [groupId]: was = false, ...others } = current[layoutId] ?? {};
    if (was === folded) return current;
    const { [layoutId]: _before, ...rest } = current;
    const spaces = folded ? { ...others, [groupId]: true } : others;
    return Object.keys(spaces).length ? { ...rest, [layoutId]: spaces } : rest;
  });
  createEffect(() => {
    foldedSpaces();
    keptSizes();
    areaApis();
    untrack(() => areaSizes.forEach((sizes) => applySizes(sizes)));
  });
  /** Each space's look and the lines between them, as the layout file and the stylesheet say. */
  const dress = () => {
    const layoutId = state.activeLayoutId;
    dressSpaces(shell(), Object.values(areaApis()), {
      spec: state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId)?.spec,
      given: layoutId === null ? {} : spaceLooks(layoutId),
      look: lookNamed,
      themed: themeParts(),
    });
  };
  createEffect(() => {
    dockAreas();
    floatingPieces();
    dress();
  });
  /** An area's layout as declared and sized, with no strip and no added Problems panel. */
  const areaPicture = (areaId: string, areaApi: DockviewApi) => withoutProblems(areaSizes.get(areaId)?.picture() ?? areaApi.toJSON());

  const registerAreaApi = (areaId: string, areaApi: DockviewApi | null) => {
    areaSizes.delete(areaId);
    if (areaApi) {
      const sizes = new SpaceSizes(areaApi, {
        strip: () => ({ width: stripWidth(), height: STRIP_HEIGHT }),
        keeps: () => untrack(keptSizes),
        onKept: setKeptSize,
      });
      areaSizes.set(areaId, sizes);
      // Both end with the area itself, when it is disposed.
      areaApi.onDidLayoutFromJSON(() => {
        applySizes(sizes, true);
        queueMicrotask(() => { if (areaSizes.get(areaId) === sizes) untrack(dress); });
      });
      areaApi.onDidAddGroup(() => queueMicrotask(() => { if (areaSizes.get(areaId) === sizes) untrack(dress); }));
      areaApi.onDidRemoveGroup(() => queueMicrotask(() => { if (areaSizes.get(areaId) === sizes) applySizes(sizes); }));
    }
    setAreaApis((current) => {
      const next = { ...current };
      if (areaApi) next[areaId] = areaApi;
      else delete next[areaId];
      return next;
    });
  };

  return { areaSizes, keptSizes, setKeptSize, foldedSpaces, setSpaceFolded, dress, areaPicture, registerAreaApi };
}

export type Spaces = ReturnType<typeof createSpaces>;
