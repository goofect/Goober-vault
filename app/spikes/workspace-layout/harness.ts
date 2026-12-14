// The checks of layout.test.ts in a real WebView, where the containers have real boxes. Not shipped.
import { createDockview, type SerializedDockview } from "dockview";
import type { LayoutDocument, LayoutNode, LayoutPanelEntry } from "../../src/host";
import { projectLayoutToDockview } from "../../src/features/workspace/layoutProjection";
import "../../src/styles/tokens.css";
import "../../src/styles/workspace.css";
import "../../src/styles/workspace-vendor.css";

const output = document.querySelector<HTMLElement>("#result")!;

function container(width: number, height: number) {
  const element = document.createElement("div");
  element.style.cssText = `width:${width}px;height:${height}px`;
  document.body.append(element);
  return element;
}

const make = (root: HTMLElement) => createDockview(root, {
  proportionalLayout: true,
  createComponent: () => ({ element: document.createElement("div"), init() {}, update() {}, dispose() {} }),
});

const rootSizes = (api: { toJSON(): SerializedDockview }) =>
  (api.toJSON().grid.root.data as { size?: number }[]).map((node) => node.size);

function proportions() {
  const first = container(1000, 600);
  const second = container(1200, 800);
  const original = make(first);
  const restored = make(second);
  original.addPanel({ id: "item", component: "fixture", title: "item" });
  original.addPanel({ id: "entry", component: "fixture", title: "entry", position: { referencePanel: "item", direction: "right" } });
  original.layout(1000, 600);
  original.getPanel("entry")!.group.api.setSize({ width: 350 });
  const saved = original.toJSON();
  const initial = rootSizes(original);
  first.style.width = "1400px";
  original.layout(1400, 600);
  const resized = rootSizes(original);
  restored.fromJSON(saved, { reuseExistingPanels: false });
  restored.layout(1200, 800);
  const result = { initial_1000: initial, resized_1400: resized, restored_1200: rootSizes(restored) };
  original.dispose();
  restored.dispose();
  first.remove();
  second.remove();
  return result;
}

function panel(id: string): LayoutPanelEntry {
  return { kind: "editor", id, name: id, follow_focus: true, raw: { id, name: id, kind: "editor" } };
}

function manyPanelLayout(): LayoutDocument {
  let next = 0;
  const columns: LayoutNode[] = Array.from({ length: 5 }, (_, column) => ({
    node_type: "split",
    id: `group-column-${column}`,
    direction: "column",
    children: Array.from({ length: 8 }, (_, row) => {
      const panels = [panel(`item-${next++}`), panel(`entry-${next++}`)];
      return { weight: 1, node: { node_type: "tabs", id: `group-${column * 8 + row}`, panels } };
    }),
  }));
  const root: LayoutNode = { node_type: "split", id: "group-root", direction: "row", children: columns.map((node) => ({ weight: 1, node })) };
  return { spec: { format: 1, id: "layout-restore-measurement", name: null, root }, hash: "measurement", read_only: false, diagnostics: [], raw: {} };
}

// Each sample forces style and layout before the clock stops; paint is not measured.
function restoreTiming() {
  const layout = manyPanelLayout();
  const samples: number[] = [];
  let panels = 0;
  for (let index = 0; index < 95; index++) {
    const root = container(1200, 800);
    const started = performance.now();
    const projection = projectLayoutToDockview(layout, 1200, 800);
    if (!projection.ok) throw new Error("projection failed");
    const api = make(root);
    api.fromJSON(projection.layout, { reuseExistingPanels: false });
    api.layout(1200, 800);
    void root.offsetHeight;
    if (index >= 5) samples.push(performance.now() - started);
    panels = Object.keys(api.toJSON().panels).length;
    api.dispose();
    root.remove();
  }
  const sorted = samples.sort((left, right) => left - right);
  return { panels, samples: sorted.length, median_ms: (sorted[44]! + sorted[45]!) / 2, p95_ms: sorted[Math.ceil(sorted.length * 0.95) - 1], max_ms: sorted.at(-1) };
}

async function run() {
  try {
    output.textContent = JSON.stringify({ userAgent: navigator.userAgent, proportions: proportions(), restore: restoreTiming() }, null, 2);
  } catch (error) {
    output.textContent = String(error);
  }
  // Served by spikes/stage-4/vite.config.ts; any other server ignores it.
  await fetch("/__spike/results?name=workspace-layout", { method: "POST", body: output.textContent });
}

void run();
