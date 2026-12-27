// Loaded on demand by the `show-relations` command: the layout's Relations panel when it has one,
// or else the same panel in a sheet over the window.

import { render } from "solid-js/web";
import { CloseIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { bringPanelForward } from "../workspace/panelsOnScreen";
import RelationsPanel from "./RelationsPanel";
import { showRelation } from "./state";

let sheet: HTMLDialogElement | null = null;

export function openRelations(name?: string) {
  if (name) showRelation(name);
  if (bringPanelForward("relations")) return;
  if (sheet) return;
  const dialog = document.createElement("dialog");
  dialog.dataset.layer = "overlay";
  dialog.dataset.dialog = "relations";
  dialog.setAttribute("aria-label", "Relations");
  const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  document.body.append(dialog);
  const dispose = render(() => (
    <>
      <div class="relations-head">
        <h2>Relations</h2>
        <IconButton label="Close" icon={CloseIcon} press={() => dialog.close()} />
      </div>
      <RelationsPanel />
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
  dialog.querySelector<HTMLInputElement>(".relation-add input")?.focus();
}
