// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setState } from "../../state/vault";

vi.mock("../../state/vault", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../state/vault")>()),
  refreshMetrics: vi.fn(async () => {}),
}));

import { StatusBar } from "./StatusBar";

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  setState({ error: null, notice: null });
});

describe("status bar live regions", () => {
  it("does not make the whole bar live, so the cursor position is never announced", () => {
    const root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <StatusBar />, root);
    expect(root.querySelector("footer")?.hasAttribute("aria-live")).toBe(false);
  });

  it("announces a notice politely and an error assertively", () => {
    setState({ notice: "Moved Alpha.", error: null });
    const root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <StatusBar />, root);
    expect(root.querySelector("[role='status']")?.textContent).toBe("Moved Alpha.");
    setState({ error: "Could not open Beta." });
    expect(root.querySelector("[role='alert']")?.textContent).toBe("Could not open Beta.");
    expect(root.querySelector("[role='status']")).toBeNull();
  });
});
