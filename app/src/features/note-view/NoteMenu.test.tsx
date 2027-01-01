// @vitest-environment jsdom
import { render } from "solid-js/web";
import { expect, it, vi } from "vitest";
import { commands } from "../../commands";
import { setState, state } from "../../state/vault";
import { ContextMenu } from "../file-tree/ContextMenu";
import { NoteMenu } from "./NoteMenu";

it("acts on its own note, wherever the file list is", async () => {
  const at: (string | null)[] = [];
  const trash = commands.find(({ id }) => id === "trash")!;
  vi.spyOn(trash, "run").mockImplementation(() => { at.push(state.cursor); });
  setState({
    info: { name: "Vault", root: "/v", note_count: 2, scan_ms: 0 } as never, vaultKey: "v", current: "Alpha.md", cursor: "Beta.md",
    entries: [{ path: "Alpha.md", is_dir: false }, { path: "Beta.md", is_dir: false }] as never,
  });
  const root = document.body.appendChild(document.createElement("div"));
  const dispose = render(() => <><div class="editor"><div class="cm-content" tabindex="0" /><NoteMenu path="Alpha.md" /></div><ContextMenu /></>, root);
  root.querySelector<HTMLButtonElement>("[aria-label='Note menu']")!.click();
  const entry = () => [...root.querySelectorAll<HTMLElement>("[data-part=menu-item]")].find((each) => each.textContent === "Move to trash");
  await vi.waitFor(() => expect(entry()).toBeDefined());
  entry()!.click();
  expect(at).toEqual(["Alpha.md"]);
  expect(document.activeElement).toBe(root.querySelector(".cm-content"));
  dispose();
});

it("is not there when the layout gives it nothing", () => {
  const root = document.createElement("div");
  const dispose = render(() => <NoteMenu path="Alpha.md" entries={[]} />, root);
  expect(root.querySelector("button")).toBeNull();
  dispose();
});
