import { For } from "solid-js";
import type { LayoutDocument } from "../../host";

/** A runtime selector; the code fallback remains active until a layout is chosen. */
export function ActiveLayoutSelect(props: {
  layouts: readonly LayoutDocument[];
  activeId: string | null;
  onChange: (id: string | null) => void;
}) {
  return (
    <>
      <label class="status-layout-select">
        <span>Layout</span>
        <select
          aria-label="Workspace layout"
          value={props.activeId ?? ""}
          onChange={(event) => props.onChange(event.currentTarget.value || null)}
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
