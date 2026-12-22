// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { hostMock } = vi.hoisted(() => ({
  hostMock: { relationDefinition: vi.fn(), relationDefine: vi.fn(), vaultGeneration: vi.fn() },
}));
vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => (error && typeof error === "object" && "message" in error ? String(error.message) : String(error)),
}));

import { commands, commandsForCurrentWorkspace } from "../../commands";
import { setState } from "../../state/vault";
import { DefineRelationDialog } from "./DefineRelationDialog";
import { defineRelationRequest, openDefineRelation, setDefineRelationRequest } from "./dialogState";
import { flush, restoreDialog, stubDialog } from "./testDialog";

const empty = { inverse: null, symmetric: false, transitive: false, single: false };
const answers = (name: string, draft = {}, file_hash: string | null = null) => ({
  name, declared: file_hash !== null, draft: { ...empty, ...draft }, file_hash,
});

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(() => {
  stubDialog();
  hostMock.relationDefinition.mockReset().mockResolvedValue(answers("linked"));
  hostMock.vaultGeneration.mockReset().mockReturnValue(1);
  hostMock.relationDefine.mockReset().mockResolvedValue(answers("linked", {}, "saved"));
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <DefineRelationDialog />, root);
});
afterEach(() => {
  dispose?.();
  root.remove();
  setDefineRelationRequest(null);
  setState("readOnly", false);
  restoreDialog();
});

const get = <T extends HTMLElement = HTMLInputElement>(label: string) => root.querySelector<T>(`[aria-label="${label}"]`)!;
const inverse = () => get("What is it called from the other note? (optional)");
const symmetric = () => get("Does it mean the same in both directions?");
const transitive = () => get("Does it carry on through a chain?");
const single = () => get("Can a note have only one?");
const dialog = () => root.querySelector<HTMLDialogElement>("dialog")!;
function type(element: HTMLInputElement, value: string) {
  element.value = value;
  element.dispatchEvent(new Event("input", { bubbles: true }));
}
const save = async () => {
  root.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  await flush();
};
const description = (element: Element) => (element.getAttribute("aria-describedby") ?? "")
  .split(" ").map((id) => (id ? root.querySelector(`#${id}`)?.textContent : "")).join(" ").trim();
async function open(name?: string) {
  openDefineRelation(name);
  await flush();
}

describe("Define a relation", () => {
  it("fills in the answers already in the file", async () => {
    hostMock.relationDefinition.mockResolvedValue(answers("linked", { inverse: "linked_from", transitive: true, single: true }, "read"));
    await open("linked");
    expect(dialog().hasAttribute("open")).toBe(true);
    expect(hostMock.relationDefinition).toHaveBeenCalledWith("linked");
    expect(inverse().value).toBe("linked_from");
    expect(symmetric().checked).toBe(false);
    expect(transitive().checked).toBe(true);
    expect(single().checked).toBe(true);
    expect(dialog().textContent).toContain("If Alpha links to Bravo and Bravo links to Charlie, Alpha also links to Charlie.");
  });

  it("saves into the folder it was opened in, never one opened meanwhile", async () => {
    await open("linked");
    hostMock.vaultGeneration.mockReturnValue(2);
    await save();
    expect(hostMock.relationDefine.mock.calls[0][3]).toBe(1);
  });

  it("is not closed by the answer to a save that an earlier request sent", async () => {
    let finish!: (value: unknown) => void;
    hostMock.relationDefine.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open("linked");
    await save();
    setDefineRelationRequest(null);
    await open("linked");
    finish(answers("linked", {}, "saved"));
    await flush();
    expect(dialog().hasAttribute("open")).toBe(true);
    expect(defineRelationRequest()).toEqual({ name: "linked" });
  });

  it("saves the answers against the revision it read, then closes", async () => {
    hostMock.relationDefinition.mockResolvedValue(answers("linked", {}, "read"));
    await open("linked");
    type(inverse(), " linked_from ");
    transitive().click();
    await save();
    expect(hostMock.relationDefine).toHaveBeenCalledWith("linked", { ...empty, inverse: "linked_from", transitive: true }, "read", 1);
    expect(dialog().hasAttribute("open")).toBe(false);
    expect(defineRelationRequest()).toBeNull();
  });

  it("clears and disables the first question for both directions", async () => {
    await open("linked");
    type(inverse(), "linked_from");
    symmetric().click();
    expect(inverse().value).toBe("");
    expect(inverse().disabled).toBe(true);
    await save();
    expect(hostMock.relationDefine).toHaveBeenCalledWith("linked", { ...empty, symmetric: true }, null, 1);
  });

  it("keeps the answers when the file changed meanwhile, and saves over only after another try", async () => {
    hostMock.relationDefinition.mockResolvedValueOnce(answers("linked", {}, "read"))
      .mockResolvedValue(answers("linked", { single: true }, "edited"));
    hostMock.relationDefine.mockRejectedValueOnce({ code: "stale_plan", message: "the relation definitions changed" });
    await open("linked");
    type(inverse(), "linked_from");
    await save();
    expect(root.querySelector('[role="alert"]')!.textContent).toContain("This file changed since you opened it. Review it and try again");
    expect(inverse().value).toBe("linked_from");
    expect(dialog().hasAttribute("open")).toBe(true);

    // The file's own answers can be looked at before trying again.
    [...root.querySelectorAll("button")].find((button) => button.textContent === "Show the file's answers")!.click();
    expect(inverse().value).toBe("");
    expect(single().checked).toBe(true);
    await save();
    expect(hostMock.relationDefine).toHaveBeenLastCalledWith("linked", { ...empty, single: true }, "edited", 1);
  });

  it("explains a file it cannot read and offers no save", async () => {
    hostMock.relationDefinition.mockRejectedValue({ code: "unsafe_patch", message: "property patch rejected: .notes-app/predicates.json cannot be read, so it was left as it is: expected value" });
    await open("linked");
    const alert = root.querySelector('[role="alert"]')!.textContent!;
    expect(alert).toContain("cannot be read, so it was left as it is");
    expect(alert).not.toContain("property patch rejected");
    expect(root.querySelector('button[type="submit"]')).toBeNull();
  });

  it("shows why answers were refused, in interface words", async () => {
    hostMock.relationDefine.mockRejectedValue({ code: "invalid_query", message: "invalid query: Relation 'Predicate' is both symmetric and asymmetric." });
    await open("linked");
    symmetric().click();
    await save();
    expect(root.querySelector('[role="alert"]')!.textContent).toBe("Relation 'Predicate' is both symmetric and asymmetric.");
  });

  it("ties the example to its question, and the reason to the box it disables", async () => {
    await open("linked");
    expect(description(transitive())).toBe("If Alpha links to Bravo and Bravo links to Charlie, Alpha also links to Charlie.");
    expect(description(inverse())).toBe("");
    symmetric().click();
    expect(inverse().disabled).toBe(true);
    expect(description(inverse())).toBe("Not needed when it means the same in both directions.");
    symmetric().click();
    expect(description(inverse())).toBe("");
  });

  it("ties a refusal to the other name when that is at fault, and otherwise to Save", async () => {
    const save_ = () => root.querySelector<HTMLButtonElement>(".definition-actions button[type=submit]")!;
    const refuse = (message: string) => hostMock.relationDefine.mockRejectedValueOnce({ code: "invalid_query", message: `invalid query: ${message}` });
    await open("linked");
    type(inverse(), "linked");
    refuse("The name from the other note must differ. If it means the same in both directions, say so instead.");
    await save();
    expect(description(inverse())).toContain("must differ");
    expect(inverse().getAttribute("aria-invalid")).toBe("true");
    expect(description(save_())).toBe("");

    type(inverse(), "a:b");
    refuse("A relation name cannot contain a colon, square brackets, or a line break.");
    await save();
    expect(description(inverse())).toContain("cannot contain a colon");

    refuse("Predicate 'linked' is both symmetric and asymmetric.");
    await save();
    expect(description(inverse())).toBe("");
    expect(inverse().hasAttribute("aria-invalid")).toBe(false);
    expect(description(save_())).toContain("both symmetric and asymmetric");
  });

  it("asks which relation when opened without a name", async () => {
    await open();
    expect(hostMock.relationDefinition).not.toHaveBeenCalled();
    type(get("Relation name"), "linked");
    await save();
    expect(hostMock.relationDefinition).toHaveBeenCalledWith("linked");
    expect(single()).not.toBeNull();
  });

  it("returns focus to where it was opened from", async () => {
    const button = document.createElement("button");
    document.body.append(button);
    button.focus();
    await open("linked");
    [...root.querySelectorAll("button")].find((item) => item.textContent === "Cancel")!.click();
    expect(document.activeElement).toBe(button);
    button.remove();
  });
});

describe("relation.define command", () => {
  afterEach(() => setState("readOnly", false));

  it("opens the dialog", () => {
    const command = commands.find((item) => item.id === "relation.define")!;
    expect(command.title).toBe("Define a relation");
    command.run();
    expect(defineRelationRequest()).toEqual({ name: null });
  });

  it("is not offered in a read-only vault", () => {
    expect(commandsForCurrentWorkspace().some((item) => item.id === "relation.define")).toBe(true);
    setState("readOnly", true);
    expect(commandsForCurrentWorkspace().some((item) => item.id === "relation.define")).toBe(false);
  });
});
