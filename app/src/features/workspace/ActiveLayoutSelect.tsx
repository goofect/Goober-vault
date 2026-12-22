import { createEffect, For, onCleanup } from "solid-js";
import type { LayoutDocument } from "../../host";
import { state } from "../../state/vault";
import { runWorkspaceTransition, skipWorkspaceTransition } from "./workspaceTransition";

/** A runtime selector; the code fallback remains active until a layout is chosen. */
export function ActiveLayoutSelect(props: {
  layouts: readonly LayoutDocument[];
  activeId: string | null;
  onChange: (id: string | null) => void;
}) {
  let select!: HTMLSelectElement;
  let latestSelection = 0;
  let current = true;
  let inputModality: "keyboard" | "pointer" = "pointer";
  let selectionContext = { layouts: props.layouts, activeId: props.activeId, onChange: props.onChange, vaultKey: state.vaultKey };

  createEffect(() => {
    const layouts = props.layouts;
    const activeId = props.activeId;
    const onChange = props.onChange;
    const vaultKey = state.vaultKey;
    if (layouts !== selectionContext.layouts || activeId !== selectionContext.activeId || onChange !== selectionContext.onChange || vaultKey !== selectionContext.vaultKey) {
      selectionContext = { layouts, activeId, onChange, vaultKey };
      latestSelection += 1;
    }
  });

  // Replaced options leave the browser on the first one, so the choice is set again after them.
  createEffect(() => {
    void props.layouts;
    select.value = props.activeId ?? "";
  });

  onCleanup(() => {
    current = false;
    latestSelection += 1;
  });

  return (
    <>
      <label class="status-layout-select" onPointerDown={() => { inputModality = "pointer"; }}>
        <span>Layout</span>
        <select
          ref={select}
          aria-label="Workspace layout"
          onKeyDown={() => { inputModality = "keyboard"; }}
          onChange={(event) => {
            const layoutId = event.currentTarget.value || null;
            const selection = ++latestSelection;
            const vaultKey = state.vaultKey;
            const onChange = props.onChange;
            const update = () => {
              if (current && selection === latestSelection && state.vaultKey === vaultKey) {
                onChange(layoutId);
              }
            };
            if (inputModality === "keyboard") {
              skipWorkspaceTransition();
              update();
            }
            else runWorkspaceTransition(update);
          }}
        >
          <option value="">Fallback</option>
          <For each={props.layouts}>
            {(layout) => <option value={layout.spec.id}>{layout.spec.name || layout.spec.id}</option>}
          </For>
        </select>
      </label>
      {props.layouts.length > 1 && props.activeId === null && (
        <span class="status-layout-prompt" role="status">Choose a layout</span>
      )}
    </>
  );
}
