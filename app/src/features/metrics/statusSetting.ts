// Where the status bar sits and what it shows (REQ-WRK-45). Both come from the layout file;
// changing them from the app writes that file.

import type { LayoutStatus, LayoutStatusItem, LayoutStatusPart, LayoutStatusPlace } from "../../host";
import { LAYOUT_EDITOR } from "../arrange/arrangeState";
import { activeLayout, changeLayout } from "../workspace/layoutSetting";

export const STATUS_PARTS: readonly LayoutStatusPart[] = ["notes", "layout", "arrange", "position"];
/** What shows when the layout says nothing. The layout list and Arrange are in Settings. */
const DEFAULT_ITEMS: readonly LayoutStatusPart[] = ["notes", "position"];
export const PART_NAMES: Record<LayoutStatusPart, string> = {
  notes: "note count",
  layout: "layout list",
  arrange: LAYOUT_EDITOR,
  position: "line and column",
};

export const statusPlace = (): LayoutStatusPlace => activeLayout()?.spec.status?.place ?? "bottom";
export const statusItems = (): readonly LayoutStatusItem[] => activeLayout()?.spec.status?.items ?? DEFAULT_ITEMS;

/** Changes the setting in the layout in use. `null` leaves both place and items to the app. */
export const changeStatus = (change: (now: LayoutStatus) => LayoutStatus | null) => changeLayout((spec) => {
  const status = change(spec?.status ?? { place: "bottom" });
  return { edit: { op: "set_status", status }, members: status ? { status } : null };
}, "This folder is read-only, so the status bar stays as it is.");

export const placeStatus = (place: LayoutStatusPlace) => changeStatus((now) => ({ ...now, place }));
export const resetStatus = () => changeStatus(() => null);

const isPart = (item: LayoutStatusItem, part: LayoutStatusPart) => item === part;

/** Shows the item if it is hidden, or hides it. One shown again goes where the app has it. */
export const toggleStatusPart = (part: LayoutStatusPart) => changeStatus((now) => {
  const items = [...(now.items ?? DEFAULT_ITEMS)];
  const at = items.findIndex((item) => isPart(item, part));
  if (at >= 0) items.splice(at, 1);
  else {
    const before = STATUS_PARTS.slice(0, STATUS_PARTS.indexOf(part));
    const after = items.reduce((last, item, i) => typeof item === "string" && before.includes(item) ? i + 1 : last, 0);
    items.splice(after, 0, part);
  }
  return { ...now, items };
});

/** Moves an item one place along the bar. */
export const moveStatusItem = (index: number, by: 1 | -1) => changeStatus((now) => {
  const items = [...(now.items ?? DEFAULT_ITEMS)];
  const other = index + by;
  if (index < 0 || other < 0 || index >= items.length || other >= items.length) return now;
  [items[index], items[other]] = [items[other]!, items[index]!];
  return { ...now, items };
});
