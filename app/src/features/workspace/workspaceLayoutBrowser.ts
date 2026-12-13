import { createDockview } from "dockview";
import "../../styles/tokens.css";
import "../../styles/workspace.css";
import "../../styles/workspace-vendor.css";
import type { LayoutDocument, LayoutNode, LayoutPanelEntry } from "../../host";
import { projectLayoutToDockview, type LayoutSplitWeights } from "./layoutProjection";
import { captureLayoutWeights } from "./layoutWeights";
import { installSplitKeyboardResize } from "./splitKeyboardResize";

const storageKey = "workspace-layout-browser-check";
const status = document.querySelector<HTMLOutputElement>("#layout-status")!;
const host = document.querySelector<HTMLDivElement>("#layout-root")!;

function panel(id: string): LayoutPanelEntry {
  const raw = { id, name: id, kind: "editor" };
  return { kind: "editor", id, name: id, follow_focus: true, raw };
}

const item = panel("item");
const entry = panel("entry");
const topic = panel("topic");
const root: LayoutNode = {
  node_type: "split",
  id: "root",
  direction: "row",
  children: [
    { weight: 0.5, node: { node_type: "tabs", id: "item-group", panels: [item] } },
    {
      weight: 0.5,
      node: {
        node_type: "split",
        id: "nested",
        direction: "column",
        children: [
          { weight: 0.5, node: { node_type: "tabs", id: "entry-group", panels: [entry] } },
          { weight: 0.5, node: { node_type: "tabs", id: "topic-group", panels: [topic] } },
        ],
      },
    },
  ],
};

const layoutDocument: LayoutDocument = {
  spec: { format: 2, id: "split-check", name: "Split check", root, docks: [] },
  hash: "split-check",
  read_only: false,
  diagnostics: [],
  raw: {
    format: 2,
    id: "split-check",
    root: {
      type: "row",
      weights: [0.5, 0.5],
      children: [
        { tabs: [item.raw] },
        { type: "column", weights: [0.5, 0.5], children: [{ tabs: [entry.raw] }, { tabs: [topic.raw] }] },
      ],
    },
  },
};

const saved = localStorage.getItem(storageKey);
let splitWeights = saved ? JSON.parse(saved) as LayoutSplitWeights : {};
const projection = projectLayoutToDockview(
  layoutDocument,
  window.innerWidth,
  window.innerHeight,
  {},
  new Set(),
  new Set(),
  splitWeights,
);
if (!projection.ok) throw new Error(projection.diagnostic.message);

const api = createDockview(host, {
  proportionalLayout: true,
  theme: { name: "workspace", className: "workspace-theme", gap: 0, dndTabIndicator: "line" },
  createComponent: ({ id }) => {
    const element = document.createElement("div");
    element.textContent = id;
    return { element, init() {}, dispose() {} };
  },
});
const detachSplitKeyboardResize = installSplitKeyboardResize(host);
api.fromJSON(projection.layout, { reuseExistingPanels: false });
api.layout(window.innerWidth, window.innerHeight);
status.value = Object.keys(splitWeights).length === 0 ? "ready" : "restored";

function snapshot() {
  const branch = api.toJSON().grid.root;
  const children = Array.isArray(branch.data) ? branch.data : [];
  return {
    status: status.value,
    rootSizes: branch.type === "branch" ? children.map((child) => child.size ?? 0) : [],
    splitWeights,
  };
}

Object.defineProperty(window, "__workspaceLayoutBrowserCheck", { value: snapshot });

const tagRootSash = () => {
  const sash = host.querySelector<HTMLElement>(".dv-split-view-container.dv-horizontal > .dv-sash-container > .dv-sash");
  if (sash) sash.dataset.workspaceRootSplitter = "";
  else requestAnimationFrame(tagRootSash);
};
requestAnimationFrame(tagRootSash);

document.addEventListener("pointerup", () => {
  window.setTimeout(() => {
    const captured = captureLayoutWeights(layoutDocument, projection.layout, api.toJSON(), "root", splitWeights);
    if (!captured.ok || !captured.changed) return;
    splitWeights = captured.weights;
    localStorage.setItem(storageKey, JSON.stringify(splitWeights));
    status.value = "saved";
  }, 0);
});

window.addEventListener("pagehide", detachSplitKeyboardResize, { once: true });
