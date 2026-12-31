import { onCleanup, onMount, Show } from "solid-js";
import { plainLinks } from "../properties";
import { DefineButton } from "./DefineButton";
import type { FieldControls } from "./fieldControls";
import { conflictTitle, textValue, type DirectInspectorRow } from "./model";
import type { Inspector } from "./types";
import type { Writes } from "./writes";

/** One property of this scope. The row stays while its shape does; its value is read in place. */
export function PropertyRow(componentProps: {
  id: string;
  rows: Map<string, DirectInspectorRow>;
  inspector: Inspector;
  writes: Writes;
  controls: FieldControls;
}) {
  const { props, busy } = componentProps.inspector;
  const { transferField } = componentProps.writes;
  const { control, place } = componentProps.controls;
  const { id } = componentProps;
  let last = componentProps.rows.get(id)!;
  const row = () => (last = componentProps.rows.get(id) ?? last);
  const value = () => row().value;
  const { field, slot, readonly } = last;
  let element!: HTMLDivElement;
  onCleanup(() => {
    // A focused field fires change and blur as it is removed; neither may save.
    for (const type of ["change", "blur"]) element.addEventListener(type, (event) => event.stopPropagation(), true);
    const next = [...componentProps.rows.values()].find((other) => other.field.key === field.key);
    const item = (from: DirectInspectorRow | undefined, index: number) => JSON.stringify((from?.value?.value as unknown[] | undefined)?.[index]);
    place.letGo(element, field.key, (index) => item(last, index) === item(next, index));
  });
  onMount(() => place.takeUp(element, field.key));
  const body = readonly
    ? <span class="property-inspector-value" title={textValue(value()?.value)}>{plainLinks(textValue(value()?.value))}</span>
    : control(field, value, slot);
  return (
    <div ref={element} class="property-inspector-row" data-origin={value()?.origin ?? (slot ? "empty" : undefined)} data-conflict={value()?.conflicted ? (value()!.conflict_kind ?? "unknown") : undefined}>
      <span class="property-inspector-key" title={conflictTitle(field.key, value())}>{field.key}</span>
      {body}
      <DefineButton name={field.key} value={value()} onDefineRelation={props.onDefineRelation} />
      <Show when={!slot && (field.storage === "app" || value()?.origin === "catalog")}>
        <span class="property-inspector-foot">
          <Show when={value()?.origin === "catalog"}>
            <span class="property-inspector-source">Kept in the app</span>
          </Show>
          <Show when={field.storage === "app"}>
            <Show
              when={value()?.origin === "catalog"}
              fallback={<button class="property-inspector-transfer" disabled={props.disabled() || busy()} onClick={() => void transferField(field, "markdown")}>Demote to app</button>}
            >
              <button class="property-inspector-transfer" disabled={props.disabled() || busy()} onClick={() => void transferField(field, "app")}>Promote to note</button>
            </Show>
          </Show>
        </span>
      </Show>
    </div>
  );
}
