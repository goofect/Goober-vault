// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { hostMock } = vi.hoisted(() => ({
  hostMock: {
    constructorSelection: vi.fn(),
    constructorCreate: vi.fn(),
    noteCreate: vi.fn(),
  },
}));
vi.mock("../../host", () => ({ host: hostMock, errorText: (error: unknown) => String(error) }));

import { commands } from "../../commands";
import type { ConstructorSelection } from "../../host";
import { setState, state } from "../../state/vault";
import { ConstructorPicker } from "./ConstructorPicker";
import { openConstructorPicker } from "./pickerState";

const showModalDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "showModal");
const closeDescriptor = Object.getOwnPropertyDescriptor(HTMLDialogElement.prototype, "close");
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const clientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");
let root: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(() => {
  const rect = {
    x: 0, y: 0, top: 0, left: 0, right: 720, bottom: 240, width: 720, height: 240,
    toJSON() {},
  };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 720 });
  root = document.createElement("div");
  document.body.append(root);
  Object.defineProperty(HTMLDialogElement.prototype, "showModal", {
    configurable: true,
    value(this: HTMLDialogElement) { this.setAttribute("open", ""); },
  });
  Object.defineProperty(HTMLDialogElement.prototype, "close", {
    configurable: true,
    value(this: HTMLDialogElement) {
      this.removeAttribute("open");
      this.dispatchEvent(new Event("close"));
    },
  });
  hostMock.constructorSelection.mockReset();
  hostMock.constructorCreate.mockReset();
  hostMock.noteCreate.mockReset();
  setState({ current: null, notice: null, error: null });
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  if (showModalDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "showModal", showModalDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "showModal");
  if (closeDescriptor) Object.defineProperty(HTMLDialogElement.prototype, "close", closeDescriptor);
  else Reflect.deleteProperty(HTMLDialogElement.prototype, "close");
  HTMLElement.prototype.getBoundingClientRect = originalRect;
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
  if (clientWidth) Object.defineProperty(HTMLElement.prototype, "clientWidth", clientWidth);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
  vi.restoreAllMocks();
});

describe("constructor picker", () => {
  it("creates the selected declared note from the palette and returns focus", async () => {
    hostMock.constructorSelection.mockResolvedValue({
      schema_ids: ["Bravo", "Alpha"],
      selected_schema_id: "Bravo",
    });
    hostMock.constructorCreate.mockResolvedValue("Entries/alpha-item.md");
    const opener = document.createElement("button");
    root.append(opener);
    dispose = render(() => <ConstructorPicker />, root);
    opener.focus();

    commands.find((command) => command.id === "constructor.choose")!.run();

    await vi.waitFor(() => expect(hostMock.constructorSelection).toHaveBeenCalledWith([]));
    const dialog = root.querySelector<HTMLDialogElement>("dialog")!;
    const list = root.querySelector<HTMLElement>("[role='listbox']")!;
    expect(dialog.open).toBe(true);
    expect(root.querySelector("[role='option'][aria-selected='true']")?.textContent).toBe("Bravo");
    list.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    list.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    expect(root.querySelector("[role='option'][aria-selected='true']")?.textContent).toBe("Alpha");
    const title = root.querySelector<HTMLInputElement>("[data-constructor-title]")!;
    title.value = "Alpha item";
    title.dispatchEvent(new Event("input", { bubbles: true }));
    root.querySelector<HTMLButtonElement>("[data-constructor-create]")!.click();

    await vi.waitFor(() => expect(hostMock.constructorCreate).toHaveBeenCalledWith("Alpha", "Alpha item"));
    await vi.waitFor(() => expect(dialog.open).toBe(false));
    expect(state.current).toBe("Entries/alpha-item.md");
    expect(document.activeElement).toBe(opener);
  });

  it("shows a clear empty state and disables confirmation when none are declared", async () => {
    hostMock.constructorSelection.mockResolvedValue({ schema_ids: [], selected_schema_id: null });
    dispose = render(() => <ConstructorPicker />, root);

    openConstructorPicker();

    await vi.waitFor(() => expect(root.querySelector("[role='status']")?.textContent).toContain("No constructor"));
    expect(root.querySelector("[data-constructor-create]")).toBeNull();
  });

  it("passes ordered schema hints to the core and creates only after confirmation", async () => {
    hostMock.constructorSelection.mockResolvedValue({
      schema_ids: ["Charlie", "Bravo", "Alpha"],
      selected_schema_id: null,
    });
    const onCreate = vi.fn(async () => {});
    dispose = render(() => <ConstructorPicker />, root);

    openConstructorPicker({ schemaHints: ["Charlie", "Bravo"], title: "Alpha item", onCreate });

    await vi.waitFor(() => expect(hostMock.constructorSelection).toHaveBeenCalledWith(["Charlie", "Bravo"]));
    expect(onCreate).not.toHaveBeenCalled();
    [...root.querySelectorAll<HTMLElement>("[role='option']")]
      .find((option) => option.textContent === "Bravo")!
      .click();
    root.querySelector<HTMLButtonElement>("[data-constructor-create]")!.click();

    await vi.waitFor(() => expect(onCreate).toHaveBeenCalledOnce());
    expect(onCreate).toHaveBeenCalledWith("Bravo", "Alpha item");
  });

  it("uses an explicit /instantiate schema without passing it as a predicate hint", async () => {
    hostMock.constructorSelection.mockResolvedValue({
      schema_ids: ["Alpha", "Bravo"],
      selected_schema_id: null,
    });
    const onCreate = vi.fn(async () => {});
    dispose = render(() => <ConstructorPicker />, root);

    openConstructorPicker({ schemaId: "Bravo", title: "Alpha item", onCreate });

    await vi.waitFor(() => expect(hostMock.constructorSelection).toHaveBeenCalledWith([]));
    expect([...root.querySelectorAll<HTMLElement>("[role='option']")].map((option) => option.textContent)).toEqual(["Bravo"]);
    expect(root.querySelector("[role='option'][aria-selected='true']")?.textContent).toBe("Bravo");
  });

  it("offers plain note creation for an unresolved link when no constructor is declared", async () => {
    hostMock.constructorSelection.mockResolvedValue({ schema_ids: [], selected_schema_id: null });
    const onCreatePlainNote = vi.fn(async () => {});
    dispose = render(() => <ConstructorPicker />, root);

    openConstructorPicker({ onCreatePlainNote });

    await vi.waitFor(() => expect(root.querySelector("[role='status']")?.textContent).toContain("No constructor"));
    root.querySelector<HTMLButtonElement>("[data-create-plain-note]")!.click();

    expect(onCreatePlainNote).toHaveBeenCalledOnce();
  });

  it("names the note a link would create", async () => {
    hostMock.constructorSelection.mockResolvedValue({ schema_ids: [], selected_schema_id: null });
    dispose = render(() => <ConstructorPicker />, root);

    openConstructorPicker({ title: "Alpha item", onCreatePlainNote: vi.fn() });

    await vi.waitFor(() => expect(root.querySelector("[role='status']")?.textContent).toContain("“Alpha item” will be a plain note."));
  });

  it("ignores an earlier response when two picker requests race", async () => {
    let resolveFirst!: (selection: ConstructorSelection) => void;
    let resolveSecond!: (selection: ConstructorSelection) => void;
    const first = new Promise<ConstructorSelection>((resolve) => { resolveFirst = resolve; });
    const second = new Promise<ConstructorSelection>((resolve) => { resolveSecond = resolve; });
    hostMock.constructorSelection.mockReturnValueOnce(first).mockReturnValueOnce(second);
    dispose = render(() => <ConstructorPicker />, root);

    openConstructorPicker({ schemaHints: ["older"] });
    await vi.waitFor(() => expect(hostMock.constructorSelection).toHaveBeenCalledTimes(1));
    openConstructorPicker({ schemaHints: ["newer"] });
    await vi.waitFor(() => expect(hostMock.constructorSelection).toHaveBeenCalledTimes(2));

    resolveSecond({ schema_ids: ["newer"], selected_schema_id: null });
    await vi.waitFor(() => expect(root.querySelector("[role='option']")?.textContent).toBe("newer"));
    resolveFirst({ schema_ids: ["older"], selected_schema_id: null });
    await Promise.resolve();

    expect([...root.querySelectorAll<HTMLElement>("[role='option']")].map((option) => option.textContent)).toEqual(["newer"]);
  });

  it("keeps the rendered option count bounded for a large constructor registry", async () => {
    const schema_ids = Array.from({ length: 10_000 }, (_, index) => `schema-${index}`);
    hostMock.constructorSelection.mockResolvedValue({ schema_ids, selected_schema_id: null });
    dispose = render(() => <ConstructorPicker />, root);

    openConstructorPicker();

    await vi.waitFor(() => {
      const options = root.querySelectorAll("[role='option']");
      const canvas = root.querySelector<HTMLElement>(".constructor-picker-canvas")!;
      expect(options.length).toBeGreaterThan(0);
      expect(options.length).toBeLessThan(100);
      expect(parseFloat(canvas.style.height)).toBeGreaterThan(10_000 * 20);
      expect(options[0]?.getAttribute("aria-setsize")).toBe("10000");
    });
  });
});
