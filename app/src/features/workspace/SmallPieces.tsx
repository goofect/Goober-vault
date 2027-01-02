// The small pieces of a layout that show one thing of the folder or of the open note (REQ-WRK-73):
// a label, one property, where the note is, and the search box alone.

import { createEffect, createMemo, createResource, createSignal, For, lazy, Show, Suspense } from "solid-js";
import { host, type LayoutLabelValue, type LayoutMotion, type LayoutPieceForm } from "../../host";
import { setExpanded, setState, state } from "../../state/vault";
import { LAYOUT_EDITOR } from "../arrange/arrangeState";
import { textValue } from "../editor/inspector/model";
import { followedNote } from "../editor/followed";
import { RecordPanel } from "../record/RecordPanel";
import { SearchField, SearchResults } from "../search/Search";
import { fileName, folderName } from "../views/viewField";
import { bringPanelForward, markPanelOnScreen, panelOnScreen } from "./panelsOnScreen";

const Moving = lazy(() => import("../motion/Moving"));

const counted = (count: number, one: string) => `${count.toLocaleString()} ${count === 1 ? one : `${one}s`}`;

/** `{}` in the text stands for the value alone. Without a text, the value says itself what it is. */
export function LabelPiece(props: { text: string; value?: LayoutLabelValue; property?: string; badge: boolean; motion?: LayoutMotion }) {
  const [read] = createResource(
    () => props.value === "property" && props.property && followedNote() ? [followedNote()!, props.property, state.indexVersion] as const : null,
    ([path, key]) => host.propertyInspector(path).then(({ properties }) => textValue(properties.find((each) => each.key === key)?.value)).catch(() => ""),
  );
  /** The value, and the value with its own words. */
  const told = (): readonly [string, string] => {
    const path = followedNote() ?? "";
    switch (props.value) {
      case "notes": { const count = state.info?.note_count ?? 0; return [count.toLocaleString(), counted(count, "note")]; }
      case "problems": { const count = state.diagnostics.filter(({ kind }) => kind !== "downloading").length; return [count.toLocaleString(), counted(count, "problem")]; }
      case "note": { const name = path && fileName(path); return [name, name]; }
      case "folder": { const name = path && folderName(path); return [name, name]; }
      case "property": { const value = read.latest ?? ""; return [value, value]; }
      default: return ["", ""];
    }
  };
  const text = createMemo(() => props.text ? props.text.replaceAll("{}", told()[0]) : told()[1]);
  return (
    <p data-part="label" data-badge={props.badge ? "" : undefined}>
      <Show when={text()}>
        <span>{props.motion ? <Suspense><Moving motion={props.motion} text={text()} /></Suspense> : text()}</span>
      </Show>
    </p>
  );
}

/** One property of the open note, in the same box as in the list of them all. */
export function PropertyPiece(props: { property: string; form?: LayoutPieceForm; options?: readonly string[] }) {
  const only = createMemo(() => ({ key: props.property, form: props.form, options: props.options ?? [] }));
  return (
    <Show when={props.property} fallback={<p data-part="piece-problem">Name a property in the {LAYOUT_EDITOR}.</p>}>
      <RecordPanel only={only()} />
    </Show>
  );
}

/** The folders the open note is in, and its name. A folder is shown in the Files panel, where the
 *  layout has one. */
export function PathPiece() {
  const folders = () => (folderName(followedNote() ?? "") || "").split("/").filter(Boolean);
  const show = (to: number) => {
    const path = folders().slice(0, to + 1).join("/");
    path.split("/").forEach((_, at, all) => setExpanded(all.slice(0, at + 1).join("/"), true));
    setState("cursor", path);
    bringPanelForward("file_tree");
    document.querySelector<HTMLElement>(".tree")?.focus();
  };
  return (
    <nav data-part="path" aria-label="Where this note is">
      <Show when={followedNote()} fallback={<span>No note open.</span>}>
        {(path) => (
          <ol>
            <For each={folders()}>
              {(folder, at) => <li><Show when={panelOnScreen("file_tree")} fallback={folder}><button type="button" onClick={() => show(at())}>{folder}</button></Show></li>}
            </For>
            <li aria-current="page">{fileName(path())}</li>
          </ol>
        )}
      </Show>
    </nav>
  );
}

/** The search box alone. What it finds shows over the window while the box or a result is in use. */
export function SearchBoxPiece() {
  let whole!: HTMLElement;
  let found!: HTMLDivElement;
  const [used, setUsed] = createSignal(false);
  markPanelOnScreen("search");
  const showing = () => used() && state.query.trim() !== "";
  const place = () => {
    const box = whole.getBoundingClientRect();
    const under = innerHeight - box.bottom;
    const width = Math.max(box.width, 320);
    found.style.left = `${Math.max(8, Math.min(box.left, innerWidth - width - 8))}px`;
    found.style.width = `${width}px`;
    found.style.maxHeight = `${Math.max(under, box.top) - 16}px`;
    found.style.top = under >= box.top ? `${box.bottom + 4}px` : "auto";
    found.style.bottom = under >= box.top ? "auto" : `${innerHeight - box.top + 4}px`;
  };
  // In the top layer, so that the edge of a small piece does not cut it off.
  createEffect(() => {
    if (!showing()) return found.hidePopover?.();
    place();
    found.showPopover?.();
  });
  return (
    <section
      ref={whole}
      class="side-panel"
      data-part="search-box"
      data-side-panel="search"
      aria-label="Search"
      onFocusIn={() => setUsed(true)}
      onFocusOut={(event) => { if (!whole.contains(event.relatedTarget as Node | null)) setUsed(false); }}
    >
      <SearchField />
      <div ref={found} popover="manual" data-part="search-found">
        <Show when={showing()}><SearchResults /></Show>
      </div>
    </section>
  );
}
