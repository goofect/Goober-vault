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
let root: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(() => {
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
  vi.restoreAllMocks();
});

const schemaSelect = () => root.querySelector<HTMLSelectElement>("select")!;
const chooseSchema = (schemaId: string) => {
  schemaSelect().value = schemaId;
  schemaSelect().dispatchEvent(new Event("change", { bubbles: true }));
};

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
    expect(dialog.open).toBe(true);
    expect(schemaSelect().value).toBe("Bravo");
    chooseSchema("Alpha");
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
    expect(root.querySelector<HTMLButtonElement>("[data-constructor-create]")!.disabled).toBe(true);
    chooseSchema("Bravo");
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
    expect([...schemaSelect().options].map((option) => option.text)).toEqual(["Bravo"]);
    expect(schemaSelect().value).toBe("Bravo");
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
    await vi.waitFor(() => expect(schemaSelect().value).toBe("newer"));
    resolveFirst({ schema_ids: ["older"], selected_schema_id: null });
    await Promise.resolve();

    expect([...schemaSelect().options].map((option) => option.text)).toEqual(["newer"]);
  });

  it("still offers a plain note for an unresolved link when constructors are declared", async () => {
    hostMock.constructorSelection.mockResolvedValue({ schema_ids: ["Alpha", "Bravo"], selected_schema_id: null });
    const onCreate = vi.fn(async () => {});
    const onCreatePlainNote = vi.fn(async () => {});
    dispose = render(() => <ConstructorPicker />, root);

    openConstructorPicker({ title: "Alpha item", onCreate, onCreatePlainNote });

    await vi.waitFor(() => expect(schemaSelect().value).toBe(""));
    expect([...schemaSelect().options].map((option) => option.text)).toEqual(["None (plain note)", "Alpha", "Bravo"]);
    root.querySelector<HTMLButtonElement>("[data-constructor-create]")!.click();

    await vi.waitFor(() => expect(onCreatePlainNote).toHaveBeenCalledOnce());
    expect(onCreate).not.toHaveBeenCalled();
  });
});
