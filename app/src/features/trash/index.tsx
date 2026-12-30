// Loaded on demand by the `show-trash` command: the layout's Trash panel when it has one, or else
// the same panel in a sheet over the window.

import { render } from "solid-js/web";
import { CloseIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { bringPanelForward } from "../workspace/panelsOnScreen";
import TrashPanel from "./TrashPanel";

let sheet: HTMLDialogElement | null = null;

export function showTrash() {
  if (sheet || bringPanelForward("trash")) return;
  const dialog = document.createElement("dialog");
  dialog.dataset.layer = "overlay";
  dialog.dataset.dialog = "trash";
  dialog.setAttribute("aria-label", "Trash");
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  document.body.append(dialog);
  const dispose = render(() => (
    <>
      <div class="trash-head">
        <h2>Trash</h2>
        <IconButton label="Close" icon={CloseIcon} press={() => dialog.close()} />
      </div>
      <TrashPanel />
    </>
  ), dialog);
  dialog.addEventListener("close", () => {
    dispose();
    dialog.remove();
    sheet = null;
    if (opener?.isConnected) opener.focus();
  });
  sheet = dialog;
  dialog.showModal();
}
