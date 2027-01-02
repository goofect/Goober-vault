import { onMount, Show } from "solid-js";
import { host, type SavedViewKind, type SavedViewSort, type ViewBlockResult } from "../../host";
import { openNote, state } from "../../state/vault";
import { LAYOUT_EDITOR } from "../arrange/arrangeState";
import { ViewBlock } from "../views/ViewBlock";
import { CanvasPanel } from "./CanvasPanel";
import { setShownCanvas } from "./shownCanvas";

/** A saved view or an imported canvas, shown over the window, so no layout has to hold a panel for it first. */
export function CanvasDialog(props: { viewId: string; name: string; kind?: SavedViewKind }) {
  let dialog!: HTMLDialogElement;
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  onMount(() => dialog.showModal());
  const rowsKind = () => props.kind === "graph" ? undefined : props.kind;
  const note = state.current;

  /** The view's rows in the form a view block draws. */
  async function load(cursor: string | null, sort: SavedViewSort[] | null): Promise<ViewBlockResult> {
    const { view } = await host.savedViewRead(props.viewId);
    const result = await host.savedViewRun({
      id: props.viewId, focused_note: note, cursor, page_size: 100,
      ...(sort ? { overrides: { fields: view.fields, sort } } : {}),
    });
    return { status: "ready", body: props.viewId, caption: null, inline: false, view, result, diagnostics: [] };
  }

  return (
    <dialog
      ref={dialog}
      data-layer="overlay"
      data-dialog="canvas"
      aria-label={`${rowsKind() ? "View" : "Canvas"} ${props.name}`}
      onClose={() => {
        setShownCanvas(null);
        if (opener?.isConnected) opener.focus();
      }}
    >
      <header>
        <h2>{props.name}</h2>
        <button type="button" class="link-button" onClick={() => dialog.close()}>Close</button>
      </header>
      <p>To keep it on screen, add a {rowsKind() ?? "canvas"} panel for the view {props.viewId} in the {LAYOUT_EDITOR}.</p>
      <Show when={rowsKind()} fallback={<CanvasPanel viewId={props.viewId} vaultKey={state.vaultKey ?? ""} vaultRoot={state.info?.root ?? ""} />}>
        <ViewBlock
          mode="live"
          body={props.viewId}
          path={note ?? ""}
          load={load}
          noRowMenu
          onOpenEntry={(row) => {
            dialog.close();
            void openNote(row.note);
          }}
        />
      </Show>
    </dialog>
  );
}
