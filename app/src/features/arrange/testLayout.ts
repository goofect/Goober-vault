// Test support: writes an `arrange` edit the way the core does, without its checks.

import type { LayoutArrangedPanel, LayoutArrangement, LayoutEdit } from "../../host";
import type { Path } from "./arrangeTree";

type Json = Record<string, unknown>;

export function applyArrange(file: Json, edit: LayoutEdit): Json {
  if (edit.op !== "arrange") throw new Error(`unexpected ${edit.op}`);
  const at = (path: Path) => path.reduce<unknown>((value, key) => {
    const next = (value as Json | undefined)?.[key as string];
    if (next === undefined) throw new Error(`nothing at ${path.join("/")}`);
    return next;
  }, file);
  const used = new Set<string>();
  const once = (path: Path) => {
    const key = path.join("/");
    if (used.has(key)) throw new Error(`${key} is used twice`);
    used.add(key);
    return at(path) as Json;
  };
  const tabs = (panels: LayoutArrangedPanel[]) => panels.map((panel) => panel.panel === "keep" ? once(panel.from as Path) : panel.value);
  const withKeep = ({ keep: _before, ...rest }: Json, keep: unknown): Json => keep ? { ...rest, keep } : rest;
  const withLine = ({ line: _before, ...rest }: Json, line: unknown): Json => line ? { ...rest, line } : rest;
  const node = (part: LayoutArrangement): Json => {
    if (part.node === "unknown") return once(part.from as Path);
    const kept: Json = part.from ? { ...once(part.from as Path) } : {};
    if (part.from?.[0] === "docks") delete kept.size;
    if (part.from?.[0] === "floating") for (const member of ["x", "y", "width", "height", "anchor", "bare", "group", "locked", "hidden"]) delete kept[member];
    if (part.node === "tabs") return withKeep({ ...kept, tabs: tabs(part.panels) }, part.keep);
    if (part.children.length < 2) throw new Error("a split needs two parts");
    const total = part.weights.reduce((sum, weight) => sum + weight, 0);
    return { ...kept, type: part.direction, weights: part.weights.map((weight) => weight / total), children: part.children.map((child, index) => withLine(node(child), index ? part.lines?.[index - 1] : undefined)) };
  };
  const old = (file.docks ?? {}) as Record<string, Json>;
  const docks = Object.fromEntries(Object.entries(old).filter(([, dock]) => dock.hidden === true));
  for (const dock of edit.docks) docks[dock.side] = withLine(withKeep({ ...old[dock.from ?? dock.side], size: dock.size, tabs: tabs(dock.panels) }, dock.keep), dock.line);
  const root = node(edit.root);
  const floating = (edit.floating ?? []).map(({ from, panels, look, place: { bare, ...place } }) => {
    const { bare: _before, group: _group, locked: _locked, hidden: _hidden, keep: _keep, size: _size, ...kept } = from ? once(from as Path) : {} as Json;
    return { ...kept, tabs: tabs(panels), ...place, ...(bare ? { bare } : {}), ...(!from && look ? { look } : {}) };
  });
  const { floating: _floating, ...rest } = file;
  return { ...rest, root, docks, ...(floating.length ? { floating } : {}) };
}
