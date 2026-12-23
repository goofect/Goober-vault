// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, expect, it } from "vitest";
import { setState } from "../../state/vault";
import { StartActions } from "./StartActions";

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  document.body.replaceChildren();
  setState({ readOnly: false, keymapFile: null });
});

const rows = () => [...document.querySelectorAll(".start-action")].map((row) => row.textContent);

it("offers commands with the keys that are in effect, and no writing in a read-only folder", () => {
  setState({ keymapFile: { bindings: [{ chord: "mod+j", command: "note.open", when: null }, { chord: "mod+k", command: null, when: null }], diagnostics: [] } });
  const root = document.body.appendChild(document.createElement("div"));
  dispose = render(() => <StartActions commands={["new-note", "note.open", "no.such"]} />, root);
  expect(rows()).toEqual(["New noteCtrl+N", "Go to noteCtrl+J"]);
  setState({ readOnly: true });
  expect(rows()).toEqual(["Go to noteCtrl+J"]);
});
