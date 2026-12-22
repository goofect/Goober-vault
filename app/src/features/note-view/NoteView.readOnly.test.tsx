// @vitest-environment jsdom
// REQ-STO-10: the title renames the note's file, so a read-only vault does not offer it.
import { render } from "solid-js/web";
import { expect, it, vi } from "vitest";
import type { VaultInfo } from "../../host";
import { setState } from "../../state/vault";
import { NoteView } from "./NoteView";

const rename = vi.hoisted(() => ({ offered: null as boolean | null }));
vi.mock("../editor/Editor", () => ({
  Editor: (props: { onRename?: unknown }) => <input data-testid="title" readOnly={(rename.offered = !props.onRename)} />,
}));

it("offers renaming from the title only in a writable vault", () => {
  setState({ info: { root: "/vault" } as VaultInfo, current: "Alpha.md", readOnly: true });
  const root = document.createElement("div");
  const dispose = render(() => <NoteView />, root);
  const title = root.querySelector("input")!;
  expect(title.readOnly).toBe(true);
  setState("readOnly", false);
  expect(title.readOnly).toBe(false);
  dispose();
});
