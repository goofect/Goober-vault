// What one schema says, in the order a person asks it: which notes it is for, what they hold, and
// what a new one starts with. Anything rarer is in the file itself, below this form.

import { createSignal, For, Index, Show, type JSX } from "solid-js";
import { CloseIcon, DownIcon, PlusIcon, TrashIcon, UpIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { TYPE_LABELS } from "../definitions/typeNames";
import { NameList } from "../relations/NameList";
import { numberText, set, text, typedNumber, type Entry } from "../relations/entry";
import {
  choices, extended, field, fields, fieldType, matches, moveField, newRule, notes, object, removeField, required,
  ruleKind, setChoices, setExtended, setField, setFieldType, setNotes, setRequired, type FieldType, type RuleKind,
} from "./schema";

const RULES: Record<RuleKind, string> = { property: "Property", tag: "Tag", folder: "Folder" };
const TYPES: Record<FieldType, string> = { ...TYPE_LABELS, links: "List of links" };

const defaultText = (entry: Entry) => (["string", "number", "boolean"].includes(typeof entry.default) ? String(entry.default) : "");

/** A default as the property's type writes it. */
function setDefault(entry: Entry, raw: string): Entry {
  const { default: _, ...rest } = entry;
  if (!raw) return rest;
  const type = fieldType(entry);
  const value = type === "boolean" ? raw === "true"
    : type === "number" ? typedNumber(raw)
    : type === "enum" ? (entry.enum as unknown[]).find((choice) => String(choice) === raw) ?? raw
    : raw;
  return value === undefined ? rest : { ...rest, default: value };
}

export function SchemaFields(props: {
  schema: Entry;
  /** The other schemas, for the field that names some. */
  schemas: string[];
  change: (schema: Entry) => void;
}) {
  const [added, setAdded] = createSignal("");
  const rules = () => matches(props.schema);
  const setRules = (next: Entry[]) => props.change(setNotes(props.schema, "match", next));
  const setRule = (at: number, rule: Entry) => setRules(rules()!.map((old, index) => (index === at ? rule : old)));

  const recipe = () => object(notes(props.schema).constructor);
  const setRecipe = (key: string, value: string) =>
    props.change(setNotes(props.schema, "constructor", set(recipe(), key, value)));

  const addField = () => {
    const key = added().trim();
    if (!key || fields(props.schema).includes(key)) return;
    setAdded("");
    props.change(setField(props.schema, key, { type: "string" }));
  };

  const group = (title: string, children: JSX.Element, open = true) => (
    <details class="relation-group" open={open}>
      <summary>{title}</summary>
      {children}
    </details>
  );

  const input = (label: string, value: () => string, change: (raw: string) => void, number = false) => (
    <label class="relation-field">
      <span>{label}</span>
      <input
        autocomplete="off"
        inputmode={number ? "decimal" : undefined}
        value={value()}
        // A number is read once it is whole, so "1." can be typed on the way to "1.5".
        onInput={(event) => { if (!number) change(event.currentTarget.value); }}
        onChange={(event) => { if (number) change(event.currentTarget.value); }}
      />
    </label>
  );

  return (
    <>
      {group("Which notes", <>
        <Show when={rules()} fallback={<p class="relation-meta">Written in an older form. Change it in the file itself, below.</p>}>
          {(list) => (
            <>
              <Show when={list().length !== 1}>
                <p class="relation-meta">{list().length ? "Notes that fit any of these rules." : "No rule yet, so it is for no note."}</p>
              </Show>
              <ul class="schema-rules" aria-label="Rules">
                <Index each={list()}>{(rule, at) => (
                  <li>
                    <Show when={ruleKind(rule())} fallback={<code>{JSON.stringify(rule())}</code>}>
                      {(kind) => (
                        <>
                          <select
                            aria-label={`Rule ${at + 1}`}
                            value={kind()}
                            onChange={(event) => setRule(at, newRule(event.currentTarget.value as RuleKind))}
                          >
                            <For each={Object.entries(RULES)}>{([value, label]) => <option value={value} selected={kind() === value}>{label}</option>}</For>
                          </select>
                          <Show
                            when={kind() === "property"}
                            fallback={
                              <input
                                aria-label={RULES[kind()]}
                                autocomplete="off"
                                value={text(rule(), kind())}
                                onInput={(event) => setRule(at, { [kind()]: event.currentTarget.value })}
                              />
                            }
                          >
                            <input
                              aria-label="Property name"
                              placeholder="name"
                              autocomplete="off"
                              value={text(rule(), "property")}
                              onInput={(event) => setRule(at, { ...rule(), property: event.currentTarget.value })}
                            />
                            <span>is</span>
                            <input
                              aria-label="Property value"
                              placeholder="value"
                              autocomplete="off"
                              value={text(rule(), "equals")}
                              onInput={(event) => setRule(at, { ...rule(), equals: event.currentTarget.value })}
                            />
                          </Show>
                        </>
                      )}
                    </Show>
                    <IconButton label={`Remove rule ${at + 1}`} icon={CloseIcon} press={() => setRules(list().filter((_, index) => index !== at))} />
                  </li>
                )}</Index>
              </ul>
              <button type="button" class="button" onClick={() => setRules([...list(), newRule("property")])}>Add rule</button>
            </>
          )}
        </Show>
      </>)}

      {group("Properties", <>
        <ul class="schema-fields" aria-label="Properties">
          <For each={fields(props.schema)}>{(key) => {
            const entry = () => field(props.schema, key);
            const type = () => fieldType(entry());
            const change = (next: Entry) => props.change(setField(props.schema, key, next));
            const last = () => fields(props.schema).at(-1) === key;
            return (
              <li>
                <details>
                  <summary>
                    <span class="relation-name">{key}</span>
                    <span class="relation-meta">
                      {type() ? TYPES[type()!] : "As written in the file"}{required(props.schema, key) ? ", required" : ""}
                    </span>
                  </summary>
                  <div class="schema-field">
                    <label class="relation-field">
                      <span>Type</span>
                      <select value={type() ?? ""} onChange={(event) => change(setFieldType(entry(), event.currentTarget.value as FieldType))}>
                        <Show when={!type()}><option value="" selected disabled>As written in the file</option></Show>
                        <For each={Object.entries(TYPES)}>{([value, label]) => <option value={value} selected={type() === value}>{label}</option>}</For>
                      </select>
                    </label>
                    <label class="relation-check">
                      <input type="checkbox" checked={required(props.schema, key)} onChange={(event) => props.change(setRequired(props.schema, key, event.currentTarget.checked))} />
                      <span>Required</span>
                    </label>
                    <Show when={type() === "enum"}>
                      <NameList label="Choices" values={choices(entry())} options={[]} change={(next) => change(setChoices(entry(), next))} />
                    </Show>
                    <Show when={type() === "number"}>
                      <div class="relation-pair">
                        {input("Lowest", () => numberText(entry(), "minimum"), (raw) => change(set(entry(), "minimum", typedNumber(raw))), true)}
                        {input("Highest", () => numberText(entry(), "maximum"), (raw) => change(set(entry(), "maximum", typedNumber(raw))), true)}
                      </div>
                    </Show>
                    <Show when={type() && !["list", "links", "boolean", "enum"].includes(type()!)}>
                      {input("Value when a note has none", () => defaultText(entry()), (raw) => change(setDefault(entry(), raw)), type() === "number")}
                    </Show>
                    <Show when={type() === "boolean" || type() === "enum"}>
                      <label class="relation-field">
                        <span>Value when a note has none</span>
                        <select value={defaultText(entry())} onChange={(event) => change(setDefault(entry(), event.currentTarget.value))}>
                          <option value="">None</option>
                          <For each={type() === "enum" ? choices(entry()).map((name) => [name, name]) : [["true", "Yes"], ["false", "No"]]}>{([value, label]) => (
                            <option value={value} selected={defaultText(entry()) === value}>{label}</option>
                          )}</For>
                        </select>
                      </label>
                    </Show>
                    {input("Description", () => text(entry(), "description"), (raw) => change(set(entry(), "description", raw)))}
                    {input("Formula that works it out", () => text(notes(entry()), "formula"), (raw) => change(setNotes(entry(), "formula", raw)))}
                    <div class="schema-order">
                      <IconButton label={`Move ${key} up`} icon={UpIcon} disabled={fields(props.schema)[0] === key} press={() => props.change(moveField(props.schema, key, -1))} />
                      <IconButton label={`Move ${key} down`} icon={DownIcon} disabled={last()} press={() => props.change(moveField(props.schema, key, 1))} />
                      <IconButton label={`Remove ${key} from the schema`} icon={TrashIcon} press={() => props.change(removeField(props.schema, key))} />
                    </div>
                  </div>
                </details>
              </li>
            );
          }}</For>
        </ul>
        <div class="relation-add">
          <label class="relation-field">
            <span>New property</span>
            <input
              autocomplete="off"
              value={added()}
              onInput={(event) => setAdded(event.currentTarget.value)}
              onKeyDown={(event) => {
                if (event.key !== "Enter") return;
                event.preventDefault();
                addField();
              }}
            />
          </label>
          <IconButton label="Add property" icon={PlusIcon} press={addField} />
        </div>
      </>)}

      {group("New notes", <>
        {input("File name, such as Entries/{{slug}}.md", () => text(recipe(), "path"), (raw) => setRecipe("path", raw))}
        <label class="relation-field">
          <span>Text it starts with</span>
          <textarea rows="4" value={text(recipe(), "body")} onInput={(event) => setRecipe("body", event.currentTarget.value)} />
        </label>
      </>, false)}

      {group("More", <>
        {input("Title", () => text(props.schema, "title"), (raw) => props.change(set(props.schema, "title", raw)))}
        {input("Description", () => text(props.schema, "description"), (raw) => props.change(set(props.schema, "description", raw)))}
        <NameList label="Also has the properties of" values={extended(props.schema)} options={props.schemas} change={(next) => props.change(setExtended(props.schema, next))} />
        <label class="relation-field">
          <span>Describes</span>
          <select
            value={text(notes(props.schema), "applies_to") || "note"}
            onChange={(event) => props.change(setNotes(props.schema, "applies_to", event.currentTarget.value === "note" ? undefined : event.currentTarget.value))}
          >
            <For each={[["note", "Notes"], ["block", "Blocks in a note"], ["both", "Notes and blocks"]]}>{([value, label]) => (
              <option value={value} selected={(text(notes(props.schema), "applies_to") || "note") === value}>{label}</option>
            )}</For>
          </select>
        </label>
      </>, false)}
    </>
  );
}
