// Every field of one relation's declaration, grouped by what it says.

import { For, Show, type JSX } from "solid-js";
import { flag, maxText, names, numberText, set, setMax, setTransitive, text, typedNumber, type Entry } from "./entry";
import { NameList } from "./NameList";
import { QualifierRules } from "./QualifierRules";

export function RelationFields(props: {
  entry: Entry;
  /** The other relations, for the fields that name one. */
  relations: string[];
  types: string[];
  change: (entry: Entry) => void;
}) {
  const put = (key: string, value: unknown) => props.change(set(props.entry, key, value));
  const line = (label: string, key: string) => (
    <label class="relation-field">
      <span>{label}</span>
      <input autocomplete="off" value={text(props.entry, key)} onInput={(e) => put(key, e.currentTarget.value)} />
    </label>
  );
  const check = (label: string, key: string, change = (on: boolean) => put(key, on)) => (
    <label class="relation-check">
      <input type="checkbox" checked={flag(props.entry, key)} onChange={(e) => change(e.currentTarget.checked)} />
      <span>{label}</span>
    </label>
  );
  const whole = (label: string, value: () => string, change: (raw: string) => void) => (
    <label class="relation-field">
      <span>{label}</span>
      <input type="number" min="1" step="1" value={value()} onChange={(e) => change(e.currentTarget.value)} />
    </label>
  );
  const list = (label: string, key: string, options: () => string[]) => (
    <NameList label={label} values={names(props.entry, key)} options={options()} change={(v) => put(key, v)} />
  );
  const choose = (label: string, key: string, none: string, options: () => string[]) => (
    <label class="relation-field">
      <span>{label}</span>
      <select value={text(props.entry, key)} onChange={(e) => put(key, e.currentTarget.value)}>
        <option value="">{none}</option>
        <For each={options()}>{(name) => <option value={name} selected={text(props.entry, key) === name}>{name}</option>}</For>
      </select>
    </label>
  );
  const group = (title: string, children: JSX.Element, keys: string[] = []) => (
    <details class="relation-group" open={keys.length === 0 || keys.some((key) => props.entry[key] !== undefined)}>
      <summary>{title}</summary>
      {children}
    </details>
  );
  return (
    <>
      {group("Meaning", <>
        {line("Label", "label")}
        <label class="relation-field">
          <span>Description</span>
          <textarea rows="2" value={text(props.entry, "description")} onInput={(e) => put("description", e.currentTarget.value)} />
        </label>
        {line("Vocabulary term (IRI or prefix:name)", "term")}
        {line("Named graph", "graph")}
      </>)}
      {group("Direction", <>
        {line("Name seen from the other note", "inverse")}
        {check("Means the same both ways", "symmetric")}
        {check("Carries through a chain", "transitive", (on) => props.change(setTransitive(props.entry, on)))}
        <Show when={flag(props.entry, "transitive")}>
          {whole("Longest chain", () => numberText(props.entry, "max_depth"), (raw) => put("max_depth", typedNumber(raw)))}
        </Show>
      </>)}
      {group("Ends", <>
        {list("Subject types (domain)", "domain", () => props.types)}
        {list("Object types (range)", "range", () => props.types)}
      </>)}
      {group("Counts", <>
        {whole("Most targets per note", () => maxText(props.entry), (raw) => props.change(setMax(props.entry, raw)))}
        {whole("Fewest targets per note in the domain", () => numberText(props.entry, "min"), (raw) => put("min", typedNumber(raw)))}
        {whole("Most notes per target", () => numberText(props.entry, "target_max"), (raw) => put("target_max", typedNumber(raw)))}
      </>)}
      {group("Qualifiers", <QualifierRules entry={props.entry} types={props.types} relations={props.relations} change={props.change} />)}
      {group("Logic", <>
        {check("Never both ways between two notes", "asymmetric")}
        {check("Never from a note to itself", "irreflexive")}
        <label class="relation-field">
          <span>Loops</span>
          <select value={text(props.entry, "cycle_policy")} onChange={(e) => put("cycle_policy", e.currentTarget.value)}>
            <option value="">Warn</option>
            <For each={[["ignore", "Ignore"], ["error", "Report as an error"]]}>{([value, label]) => (
              <option value={value} selected={text(props.entry, "cycle_policy") === value}>{label}</option>
            )}</For>
          </select>
        </label>
        {list("Never together with", "disjoint_with", () => props.relations)}
      </>, ["asymmetric", "irreflexive", "acyclic", "cycle_policy", "disjoint_with"])}
      {group("Reuse", <>
        {list("Extends", "extends", () => props.relations)}
        {list("Also states (broader relations)", "sub_property_of", () => props.relations)}
        {check("Only there to be extended", "abstract")}
      </>, ["extends", "sub_property_of", "abstract"])}
      {group("Life cycle", <>
        {check("Deprecated", "deprecated")}
        {choose("Replaced by", "replaced_by", "Nothing", () => props.relations)}
      </>, ["deprecated", "replaced_by"])}
    </>
  );
}
