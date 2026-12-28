import { onMount } from "solid-js";
import { state } from "../../state/vault";
import { CanvasPanel } from "./CanvasPanel";
import { setShownCanvas } from "./shownCanvas";

/** An imported canvas, shown over the window, so no layout has to hold a panel for it first. */
export function CanvasDialog(props: { viewId: string; name: string }) {
  let dialog!: HTMLDialogElement;
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  onMount(() => dialog.showModal());

  return (
    <dialog
      ref={dialog}
      data-layer="overlay"
      data-dialog="canvas"
      aria-label={`Canvas ${props.name}`}
      onClose={() => {
        setShownCanvas(null);
        if (opener?.isConnected) opener.focus();
      }}
    >
      <header>
        <h2>{props.name}</h2>
        <button type="button" class="link-button" onClick={() => dialog.close()}>Close</button>
      </header>
      <p>To keep it on screen, add a canvas panel for the view {props.viewId} in the layout editor.</p>
      <CanvasPanel viewId={props.viewId} vaultKey={state.vaultKey ?? ""} vaultRoot={state.info?.root ?? ""} />
    </dialog>
  );
}
