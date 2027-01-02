// @vitest-environment jsdom
// REQ-STO-10: the title renames the note's file, so a read-only vault does not offer it.
import { render } from "solid-js/web";
import { expect, it, vi } from "vitest";
import type { ThemeLoad, VaultInfo } from "../../host";
import { setState } from "../../state/vault";
import { adoptLooks } from "../looks/looks";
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

// REQ-WRK-30: what the theme's rules select is around that note alone.
it("wears the theme the note's look names while that theme loads", () => {
  setState({ info: { root: "/vault" } as VaultInfo, current: "Alpha.md" });
  const root = document.createElement("div");
  const dispose = render(() => <><NoteView /><NoteView path="Beta.md" /></>, root);
  const worn = () => [...root.querySelectorAll<HTMLElement>(".note-theme")].map((each) => [each.dataset.noteTheme, each.dataset.materials]);
  const looks = (themes: ThemeLoad[]) => adoptLooks({
    looks: [{ target: "note", name: "plain", by_hand: null, dark: [], values: [{ property: "theme", value: "paper" }] }],
    notes: { "Alpha.md": "plain" }, css: "", themes,
  });
  looks([{ theme_id: "paper", css_variables: { "--lines": "ruled" }, diagnostics: [] }]);
  expect(worn()).toEqual([["paper", "lines-ruled"], [undefined, undefined]]);
  looks([]);
  expect(worn()).toEqual([[undefined, undefined], [undefined, undefined]]);
  dispose();
});
