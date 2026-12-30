// @vitest-environment jsdom
// The named parts a person's own CSS may rely on (REQ-WRK-22). Panes, docks and tabs are
// checked where they are drawn: Workspace.test.tsx and DockArea.test.tsx.
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("./features/workspace/Workspace", () => ({ Workspace: () => <div data-part="shell" /> }));

import { App } from "./App";
import { Sidebar } from "./features/sidebar/Sidebar";
import { ContextMenu, openMenu } from "./features/file-tree/ContextMenu";
import { Editor } from "./features/editor/Editor";
import { installTooltips } from "./features/icons/tooltip";
import { StartActions } from "./features/start/StartActions";
import { setState } from "./state/vault";

Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList; // jsdom has no layout

let root: HTMLElement;
let dispose: (() => void) | undefined;
beforeEach(() => {
  root = document.body.appendChild(document.createElement("div"));
  setState({ info: { name: "Alpha", root: "/a", note_count: 0, scan_ms: 0 } as never });
});
afterEach(() => {
  dispose?.();
  document.body.replaceChildren();
  setState({ info: null });
});

it.each([
  ["workbench", "[data-part=workbench]", () => <App />],
  ["statusbar", "[data-part=statusbar]", () => <App />],
  ["palette", "dialog[data-dialog]", () => <App />],
  ["sidebar", "nav.sidebar", () => <Sidebar />],
  ["editor", ".editor", () => <Editor path="Alpha.md" backend={{} as never} vaultKey="alpha" scope="/a" />],
  ["titlebar", ".editor-bar", () => <Editor path="Alpha.md" backend={{} as never} vaultKey="alpha" scope="/a" />],
] as const)("names the %s", (part, selector, view) => {
  dispose = render(view, root);
  expect(root.querySelectorAll(`[data-part="${part}"]`)).toHaveLength(1);
  expect(root.querySelector(selector)!.getAttribute("data-part")).toBe(part);
});

it("names the menu", () => {
  dispose = render(() => <ContextMenu />, root);
  openMenu(0, 0, [{ label: "Item", run: () => {} }]);
  expect(root.querySelector("[role='menu']")!.getAttribute("data-part")).toBe("menu");
});

it("names the start buttons", () => {
  dispose = render(() => <StartActions commands={["palette.open"]} />, root);
  expect(root.querySelector(".start-actions")!.getAttribute("data-part")).toBe("start");
});

it("names the tooltip", async () => {
  dispose = installTooltips();
  const button = root.appendChild(document.createElement("button"));
  button.dataset.tip = "Alpha";
  button.focus();
  await vi.waitFor(() => expect(document.querySelector("#app-tooltip")!.getAttribute("data-part")).toBe("tooltip"));
});
