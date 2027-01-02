// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import { commands } from "../../commands";
import type { LayoutDocument } from "../../host";
import { toggleDensity } from "../../state/appearance";
import { setState, state } from "../../state/vault";
import { closeArrange, toggleArrange } from "../arrange/arrangeState";
import { ContextMenu } from "../file-tree/ContextMenu";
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

  it("is a switch for what a command turns on and off, and a link to a note", () => {
    const run = vi.spyOn(commands.find(({ id }) => id === "toggle-density")!, "run").mockImplementation(toggleDensity);
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <>
      <ButtonsPanel form="switch" items={[{ command: "toggle-density" }, { command: "show-problems" }]} />
      <ButtonsPanel form="toggle" items={[{ command: "toggle-density", label: "Closer" }]} />
      <ButtonsPanel form="link" items={[{ note: "items/Alpha" }, { note: "" }]} />
    </>, root);
    const [compact, plain, closer, link, none] = root.querySelectorAll("button");
    expect([compact.getAttribute("role"), compact.textContent, compact.getAttribute("aria-checked")]).toEqual(["switch", "Compact", "false"]);
    // A command with nothing to be on or off stays a button.
    expect(plain.getAttribute("role")).toBeNull();
    expect([closer.textContent, closer.getAttribute("aria-pressed")]).toEqual(["Closer", "false"]);
    compact.click();
    expect(compact.getAttribute("aria-checked")).toBe("true");
    expect(closer.getAttribute("aria-pressed")).toBe("true");
    compact.click();
    run.mockRestore();
    expect([link.getAttribute("role"), link.textContent, link.disabled]).toEqual(["link", "items/Alpha", false]);
    expect([none.textContent, none.disabled]).toEqual(["Choose a note in the Layout editor.", true]);
  });

  it("shows a picture, and says in words what it is", () => {
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <ButtonsPanel items={[{ command: "toggle-density", icon: "sparkle" }, { command: "toggle-density", icon: "gone" }]} />, root);
    const [pictured, worded] = root.querySelectorAll("button");
    expect(pictured.textContent).toBe("");
    expect(pictured.querySelector("svg")).not.toBeNull();
    expect(pictured.getAttribute("aria-label")).toBe(commands.find(({ id }) => id === "toggle-density")!.title);
    // A picture this version does not know leaves the words.
    expect(worded.textContent).not.toBe("");
  });

  it("opens its menu, where a command that cannot run now is seen and not used", async () => {
    const command = commands.find(({ id }) => id === "toggle-density")!;
    const run = vi.spyOn(command, "run").mockClear().mockImplementation(() => {});
    setState({ info: null, activeLayoutId: null, layoutRegistry: { layouts: [{ spec: { id: "alpha", name: "Alpha", docks: [] } } as unknown as LayoutDocument], diagnostics: [] } });
    root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <><ButtonsPanel items={[{ label: "More", menu: [
      { command: "toggle-density", label: "Closer" }, { command: "note.copy_id", line: true }, { list: "layouts" },
    ] }]} /><ContextMenu /></>, root);
    root.querySelector("button")!.click();
    const entries = () => [...root.querySelectorAll<HTMLElement>("[data-part=menu-item]")];
    await vi.waitFor(() => expect(entries().map((each) => each.textContent)).toEqual(["Closer", "Copy note ID", "Built-in", "Alpha"]));
    expect(root.querySelectorAll("[data-part=menu-separator]")).toHaveLength(1);
    expect(entries()[1].getAttribute("aria-disabled")).toBe("true");
    expect(entries()[2].getAttribute("aria-checked")).toBe("true");
    entries()[0].click();
    expect(run).toHaveBeenCalledOnce();
    root.querySelector("button")!.click();
    await vi.waitFor(() => expect(entries()).toHaveLength(4));
    // A second press closes it.
    const button = root.querySelector("button")!;
    button.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    button.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(entries()).toHaveLength(0);
    button.click();
    await vi.waitFor(() => expect(entries()).toHaveLength(4));
    entries()[3].click();
    expect(state.activeLayoutId).toBe("alpha");
  });

  it("cannot be pressed while the Layout editor is open", () => {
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
