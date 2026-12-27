import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { followLink } from "../../state/vault";
import { ConceptCardDialog } from "./ConceptCardDialog";
import { setConceptCardRequest } from "./dialogState";
import { flush, restoreDialog, stubDialog } from "./testDialog";

vi.mock("../../state/vault", () => ({ followLink: vi.fn() }));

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

it("shows each match with its direction, and opens a replacement", async () => {
  setConceptCardRequest({
    link: "topics:old",
    title: "Old",
    scheme: "Topics",
    status: "merged",
    labels: [{ label: "Old", lang: "en", kind: "pref", scope_note: null }],
    redirects: [{ term: "topics:alpha", label: "Alpha", opens: true }],
    mappings: [{
      predicate: "skos:closeMatch",
      from_this: false,
      negated: true,
      other: { term: "other:A", label: null, opens: false },
      justification: "semapv:ManualMappingCuration",
      comment: "",
      path: ".notes-app/mappings/own.sssom.tsv",
    }],
    problems: [],
  });
  dispose = render(() => <ConceptCardDialog />, root);
  await flush();

  expect(root.textContent).toContain("topics:old · Topics · merged");
  expect(root.textContent).toContain("other:A not skos:closeMatch Old");
  root.querySelector<HTMLButtonElement>(".definition-term")!.click();
  expect(followLink).toHaveBeenCalledWith("topics:alpha");
});
