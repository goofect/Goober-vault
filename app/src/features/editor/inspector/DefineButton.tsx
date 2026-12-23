import { Show } from "solid-js";
import type { EffectiveProperty } from "../../../host";
import { holdsLink } from "./model";

export const DefineButton = (rowProps: { name: string; value: EffectiveProperty | undefined; onDefineRelation?: (name: string) => void }) => (
  <Show when={rowProps.onDefineRelation && holdsLink(rowProps.value)}>
    <button
      type="button"
      class="property-inspector-transfer property-inspector-define"
      aria-label={`Define ${rowProps.name}`}
      onClick={() => rowProps.onDefineRelation?.(rowProps.name)}
    >Define</button>
  </Show>
);
