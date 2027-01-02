import { For, Show } from "solid-js";
import type { EffectiveProperty, PropertyInspector as PropertyInspectorData } from "../../../host";
import { MinusIcon, PlusIcon } from "../../icons";
import { IconButton } from "../../icons/IconButton";
import { AddPropertyForm } from "../AddPropertyForm";
import { diagnosticSeverityLabel, type PaneDiagnostic } from "../paneDiagnostics";
import { plainLinks } from "../properties";
import { DefineButton } from "./DefineButton";
import { combined, directAt, localValue, sourceLabel, targetId, textValue } from "./model";
import type { Inspector } from "./types";
import type { Writes } from "./writes";

export function ValueDiagnostics(componentProps: { diagnostics: PaneDiagnostic[]; scrolls?: boolean }) {
  return (
      <Show when={componentProps.diagnostics.length > 0}>
        <ul class="property-inspector-diagnostics" aria-label="Property value diagnostics" tabIndex={componentProps.scrolls ? 0 : undefined}>
          <For each={componentProps.diagnostics}>{({ key, diagnostic }) => (
            <li data-severity={diagnostic.severity ?? "unknown"}>
              <span class="property-inspector-severity">{diagnosticSeverityLabel(diagnostic.severity)}</span>
              <span class="property-inspector-key">{key}</span>
              <span>{diagnostic.message}</span>
            </li>
          )}</For>
        </ul>
      </Show>
  );
}

/** The properties that come from elsewhere: a parent scope, a default, a rule. */
export function InheritedSection(componentProps: {
  inspector: Inspector;
  writes: Writes;
  snapshot: PropertyInspectorData;
  indirect: EffectiveProperty[];
  inherited: EffectiveProperty[];
}) {
  const { props, busy } = componentProps.inspector;
  const { writeField, overrideField } = componentProps.writes;
  // What points at a note is listed beside a value of the same name; overriding would replace that value.
  const heldHere = (key: string) => componentProps.snapshot.properties.some((property) =>
    property.key.toLowerCase() === key.toLowerCase() && directAt(property, componentProps.snapshot.target));
  return (
      <Show when={componentProps.indirect.length > 0}>
        <details class="property-inspector-inherited" open={!props.compact && componentProps.inherited.length <= 5}>
          <summary>From elsewhere <span class="property-inspector-count">{componentProps.indirect.length}</span></summary>
          <div class="property-inspector-list-inherited">
          <For each={componentProps.inherited}>{(property) => (
            <div class="property-inspector-row" data-origin={property.origin}>
              <span class="property-inspector-key" title={property.key}>{property.key}</span>
              <span class={`property-inspector-value${property.origin === "default" ? " property-inspector-muted" : ""}`} title={textValue(property.value)}>
                {plainLinks(textValue(property.value))}
              </span>
              <span class="property-inspector-foot">
              <span class="property-inspector-source">
                {combined(componentProps.snapshot, property) ? "Combined" : sourceLabel(property, componentProps.snapshot)}
                {property.inheritance_depth > 0 && `, ${property.inheritance_depth} ${property.inheritance_depth === 1 ? "level" : "levels"} up`}
              </span>
              <Show when={!localValue(componentProps.snapshot, property.key) && !heldHere(property.key) && overrideField(property)}>
                {(field) => (
                  <button
                    class="property-inspector-transfer"
                    aria-label={property.origin === "default" ? `Set ${property.key} value` : `Override ${property.key} here`}
                    disabled={props.disabled() || busy()}
                    onClick={() => void writeField(field(), property, property.value, componentProps.snapshot.target)}
                  >{property.origin === "default" ? "Set value" : "Override here"}</button>
                )}
              </Show>
              </span>
              <DefineButton name={property.key} value={property} onDefineRelation={props.onDefineRelation} />
            </div>
          )}</For>
          </div>
        </details>
      </Show>
  );
}

export function AddPropertySection(componentProps: { inspector: Inspector; writes: Writes; snapshot: PropertyInspectorData }) {
  const { props } = componentProps.inspector;
  const { addField, addAnyProperty } = componentProps.writes;
  const addableFields = () => {
    const snapshot = componentProps.snapshot;
    return snapshot.fields.filter((field) => {
      if (localValue(snapshot, field.key)) return false;
      const value = snapshot.properties.find((property) => property.key === field.key);
      return !value || !directAt(value, snapshot.target);
    });
  };
  return (
      <details
        class="property-inspector-new"
        ref={(details) => details.addEventListener("toggle", () => {
          if (details.open) details.querySelector<HTMLElement>(".property-inspector-add-form input")?.focus();
        })}
      >
        <summary><PlusIcon aria-hidden="true" />Add property</summary>
        <Show when={addableFields().length > 0}>
          <select
            class="property-inspector-add"
            aria-label="Add property"
            value=""
            disabled={props.disabled()}
            onChange={(event) => {
              const key = event.currentTarget.value;
              if (key) void addField(key);
              event.currentTarget.value = "";
            }}
          >
            <option value="">Declared for this note</option>
            <For each={addableFields()}>{(field) => <option value={field.key}>{field.key}</option>}</For>
          </select>
        </Show>
        {/* Keyed, so a half-typed property never carries over to another note or scope. */}
        <Show keyed when={`${props.path}\n${targetId(componentProps.snapshot.target) ?? ""}`}>
          <AddPropertyForm
            existing={[...componentProps.snapshot.fields.map((field) => field.key), ...componentProps.snapshot.properties.map((property) => property.key)]}
            disabled={props.disabled()}
            onAdd={addAnyProperty}
          />
        </Show>
      </details>
  );
}

export function RuleWarnings(componentProps: { failures: { key: string; diagnostic: PaneDiagnostic["diagnostic"] }[] }) {
  return (
      <Show when={componentProps.failures.length > 0}>
        <details class="property-inspector-inherited property-inspector-computed-failures">
          <summary>Computed rule warnings ({componentProps.failures.length})</summary>
          <ul aria-label="Computed rule warnings">
            <For each={componentProps.failures}>{({ key, diagnostic }) => (
              <li data-severity="warning">
                <span class="property-inspector-key">{key}</span>
                <span class="property-inspector-source">{diagnostic.source}</span>
                <span class="property-inspector-severity">Warning</span>
                <span>{diagnostic.message}</span>
              </li>
            )}</For>
          </ul>
        </details>
      </Show>
  );
}

export function NoteDiagnostics(componentProps: { snapshot: PropertyInspectorData; scrolls?: boolean }) {
  return (
      <Show when={componentProps.snapshot.diagnostics.length > 0}>
        <ul class="property-inspector-diagnostics" aria-label="Property diagnostics" tabIndex={componentProps.scrolls ? 0 : undefined}>
          <For each={componentProps.snapshot.diagnostics}>{(diagnostic) => <li>{diagnostic.message}</li>}</For>
        </ul>
      </Show>
  );
}

/** One less, and one more. */
export function StepButtons(props: { disabled: boolean; step: (by: number) => void }) {
  return (
    <span class="property-inspector-steps">
      <IconButton label="One less" icon={MinusIcon} disabled={props.disabled} press={() => props.step(-1)} />
      <IconButton label="One more" icon={PlusIcon} disabled={props.disabled} press={() => props.step(1)} />
    </span>
  );
}
