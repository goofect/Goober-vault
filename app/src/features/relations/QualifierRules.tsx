import { createSignal, For, Show } from "solid-js";
import { PlusIcon, TrashIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { flag, names, numberText, removeRule, rules, set, setRule, text, typedNumber, type Entry } from "./entry";
import { NameList } from "./NameList";

const TYPES = ["text", "number", "boolean", "date", "datetime", "link"];

/** What may or must be said under a statement of the relation. */
export function QualifierRules(props: {
  entry: Entry;
  types: string[];
  relations: string[];
  change: (entry: Entry) => void;
}) {
  const [added, setAdded] = createSignal("");
  const keys = () => rules(props.entry).map(([key]) => key);
  const rule = (key: string) => rules(props.entry).find(([name]) => name === key)?.[1] ?? {};
  const change = (key: string, next: Entry) => props.change(setRule(props.entry, key, next));
  const add = () => {
    const key = added().trim();
    if (!key || keys().includes(key)) return;
    setAdded("");
    change(key, {});
  };
  return (
    <>
      <For each={keys()}>{(key) => (
        <fieldset class="relation-rule">
          <legend>{key}</legend>
          <label class="relation-check">
            <input type="checkbox" checked={flag(rule(key), "required")} onChange={(e) => change(key, set(rule(key), "required", e.currentTarget.checked))} />
            <span>Required</span>
          </label>
          <label class="relation-check">
            <input type="checkbox" checked={flag(rule(key), "single")} onChange={(e) => change(key, set(rule(key), "single", e.currentTarget.checked))} />
            <span>Said once</span>
          </label>
          <label class="relation-field">
            <span>Value type</span>
            <select value={text(rule(key), "type")} onChange={(e) => change(key, set(rule(key), "type", e.currentTarget.value))}>
              <option value="">Any</option>
              <For each={TYPES}>{(type) => <option value={type} selected={text(rule(key), "type") === type}>{type}</option>}</For>
            </select>
          </label>
          <label class="relation-field">
            <span>Allowed values, separated by commas</span>
            <input
              value={Array.isArray(rule(key).values) ? (rule(key).values as unknown[]).join(", ") : ""}
              onChange={(e) => change(key, set(rule(key), "values", e.currentTarget.value.split(",").map((v) => v.trim()).filter(Boolean)))}
            />
          </label>
          <div class="relation-pair">
            <label class="relation-field">
              <span>Lowest number</span>
              <input inputmode="decimal" value={numberText(rule(key), "min")} onChange={(e) => change(key, set(rule(key), "min", typedNumber(e.currentTarget.value)))} />
            </label>
            <label class="relation-field">
              <span>Highest number</span>
              <input inputmode="decimal" value={numberText(rule(key), "max")} onChange={(e) => change(key, set(rule(key), "max", typedNumber(e.currentTarget.value)))} />
            </label>
          </div>
          <NameList label={`Types ${key} may link to`} values={names(rule(key), "range")} options={props.types} change={(v) => change(key, set(rule(key), "range", v))} />
          <label class="relation-field">
            <span>Links like the relation</span>
            <select value={text(rule(key), "relation")} onChange={(e) => change(key, set(rule(key), "relation", e.currentTarget.value))}>
              <option value="">None</option>
              <For each={props.relations}>{(name) => <option value={name} selected={text(rule(key), "relation") === name}>{name}</option>}</For>
            </select>
          </label>
          <label class="relation-field">
            <span>Vocabulary term</span>
            <input value={text(rule(key), "term")} onInput={(e) => change(key, set(rule(key), "term", e.currentTarget.value))} />
          </label>
          <IconButton label={`Remove the qualifier ${key}`} icon={TrashIcon} press={() => props.change(removeRule(props.entry, key))} />
        </fieldset>
      )}</For>
      <div class="relation-add">
        <label class="relation-field">
          <span>New qualifier</span>
          <input
            autocomplete="off"
            value={added()}
            onInput={(e) => setAdded(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key !== "Enter") return;
              e.preventDefault();
              add();
            }}
          />
        </label>
        <IconButton label="Add qualifier" icon={PlusIcon} press={add} />
      </div>
      <Show when={keys().length || flag(props.entry, "closed_qualifiers")}>
        <label class="relation-check">
          <input type="checkbox" checked={flag(props.entry, "closed_qualifiers")} onChange={(e) => props.change(set(props.entry, "closed_qualifiers", e.currentTarget.checked))} />
          <span>Warn about any other qualifier</span>
        </label>
      </Show>
    </>
  );
}
