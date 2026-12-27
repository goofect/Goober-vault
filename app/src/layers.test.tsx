// @vitest-environment jsdom
// The window's four layers (REQ-WRK-60). Panels are checked where they are dressed, in
// spaceDress.test.ts, and the CSS that holds the backdrop behind in freeFormProtection.test.mjs.
import { render } from "solid-js/web";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("./features/workspace/Workspace", () => ({ Workspace: () => <div data-part="shell" /> }));

import { App } from "./App";
import { setState } from "./state/vault";

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  document.body.replaceChildren();
  setState({ info: null });
});

it("puts an empty backdrop behind the shell and the overlays", () => {
  setState({ info: { name: "Alpha", root: "/a", note_count: 0, scan_ms: 0 } as never });
  const root = document.body.appendChild(document.createElement("div"));
  dispose = render(() => <App />, root);
  const workbench = root.querySelector('[data-part="workbench"]')!;
  const backdrop = workbench.firstElementChild!;
  expect(backdrop.getAttribute("data-layer")).toBe("backdrop");
  expect(backdrop.getAttribute("aria-hidden")).toBe("true");
  expect(backdrop.childNodes).toHaveLength(0);
  expect(root.querySelector('[data-part="statusbar"]')!.getAttribute("data-layer")).toBe("shell");
  expect(root.querySelector('[data-part="palette"]')!.getAttribute("data-layer")).toBe("overlay");
});
