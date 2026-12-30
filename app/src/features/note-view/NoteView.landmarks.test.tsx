// @vitest-environment jsdom
// The workspace holds the one main landmark; a note pane can appear many times inside it.
import { render } from "solid-js/web";
import { expect, it } from "vitest";
import { NoteView } from "./NoteView";

it("is not a landmark of its own", () => {
  const root = document.createElement("div");
  const dispose = render(() => <NoteView />, root);
  expect(root.querySelector('main, [role="main"]')).toBeNull();
  expect(root.querySelector(".note-pane h1")?.textContent).toBe("No folder open");
  expect([...root.querySelectorAll(".welcome button.button")].map((b) => b.textContent)).toEqual(["Open folder…", "Create folder…"]);
  dispose();
});
