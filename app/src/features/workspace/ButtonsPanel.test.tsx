// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import { commands } from "../../commands";
import type { LayoutDocument } from "../../host";
import { setState, state } from "../../state/vault";
import { closeArrange, toggleArrange } from "../arrange/arrangeState";
import { ButtonsPanel } from "./ButtonsPanel";

let root: HTMLElement;
let dispose: () => void;
afterEach(() => { dispose(); root.remove(); setState({ layoutRegistry: null, activeLayoutId: null }); });

describe("buttons in a layout", () => {
  it("run a command, go to a layout, and say when there is nothing to do", () => {
    const command = commands.find(({ id }) => id === "toggle-density")!;
    const run = vi.spyOn(command, "run").mockImplementation(() => {});
    setState({ activeLayoutId: null, layoutRegistry: { layouts: [{ spec: { id: "alpha", name: "Alpha", docks: [] } } as unknown as LayoutDocument], diagnostics: [] } });
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <ButtonsPanel items={[
      { command: "toggle-density" }, { label: "Home", layout: "alpha" }, { command: "gone" }, { layout: "gone" },
    ]} />, root);
    const [density, home, gone, away] = root.querySelectorAll("button");
    expect(density.textContent).toBe(command.title);
    density.click();
    expect(run).toHaveBeenCalledOnce();
    expect(home.textContent).toBe("Home");
    home.click();
    expect(state.activeLayoutId).toBe("alpha");
    expect(home.getAttribute("aria-pressed")).toBe("true");
    expect(gone.disabled).toBe(true);
    expect(gone.title).toBe('There is no command "gone" here.');
    expect(away.title).toBe('There is no layout "gone".');
  });

  it("cannot be pressed while Arrange is open", () => {
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <ButtonsPanel items={[{ command: "toggle-density" }]} />, root);
    toggleArrange();
    expect(root.querySelector("button")!.disabled).toBe(true);
    closeArrange();
    expect(root.querySelector("button")!.disabled).toBe(false);
  });

  it("leave the focus where it is", () => {
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <ButtonsPanel items={[{ command: "toggle-density" }]} />, root);
    const press = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    root.querySelector("button")!.dispatchEvent(press);
    expect(press.defaultPrevented).toBe(true);
  });
});
