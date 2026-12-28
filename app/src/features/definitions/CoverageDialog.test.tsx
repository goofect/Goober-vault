import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it } from "vitest";
import { CoverageDialog } from "./CoverageDialog";
import { coverageRequest, setCoverageRequest } from "./dialogState";
import { flush, restoreDialog, stubDialog } from "./testDialog";

let root: HTMLElement;
let dispose: () => void;

beforeEach(() => {
  stubDialog();
  root = document.body.appendChild(document.createElement("div"));
});

afterEach(() => {
  dispose();
  root.remove();
  restoreDialog();
});

it("shows each group's gaps and what is left out", async () => {
  setCoverageRequest({
    types: { total: 2, missing: [{ name: "entry", count: 3, problem: null }] },
    properties: { total: 2, missing: [] },
    relations: { total: 1, missing: [{ name: "related", count: 1, problem: "'nope:x' is not an IRI." }] },
    left_out: ["Block properties are never exported."],
  });
  dispose = render(() => <CoverageDialog />, root);
  await flush();

  // Focus on the title, so a long report opens at its start and not at Close.
  expect(document.activeElement?.id).toBe("coverage-title");
  expect(root.textContent).toContain("Types without a class 1 of 2");
  expect(root.textContent).toContain("entry (3 notes)");
  expect(root.textContent).toContain("Properties without a term 0 of 2");
  expect(root.textContent).toContain("related (1 statement)");
  expect(root.textContent).toContain("'nope:x' is not an IRI.");
  expect(root.textContent).toContain("Block properties are never exported.");
  [...root.querySelectorAll("button")].find((button) => button.textContent === "Close")!.click();
  await flush();
  expect(coverageRequest()).toBeNull();
});
