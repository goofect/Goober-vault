import { Text } from "@codemirror/state";
import { readFrontMatter } from "../editor/properties";
import { createEffect, createMemo, createSignal, For, on, onCleanup, Show } from "solid-js";
import { host, type EffectiveProperty, type PropertyType, type TypeMatch } from "../../host";
import { setState } from "../../state/vault";
import { defineTypeRequest, setDefineTypeRequest } from "./dialogState";
import { dialogError, errorCode } from "./dialogText";
import "./definitions.css";

const TYPE_LABELS: Record<PropertyType, string> = {
  text: "Text",
  number: "Number",
  boolean: "Yes or no",
  date: "Date",
  datetime: "Date and time",
  link: "Link",
  enum: "Choice",
  list: "List",
};

/** The same rule the core checks: the name is also the type's file name. */
const TYPE_NAME = /^[a-z0-9][a-z0-9-]{0,63}$/;

/** The core refuses some folders the dialog lets through, in these words. */
const FOLDER_FAULT = "Name a folder inside the vault.";

type Fault = "name" | "value" | "folder" | "save";

const authored = (property: EffectiveProperty) =>
  property.source_block_id === null && !["default", "virtual", "catalog"].includes(property.origin);

/** Only a property with a text value can mark which notes are of a type. */
const canMark = (property: EffectiveProperty) => typeof property.value === "string" && property.value.trim() !== "";

const countText = (count: number | null) => count === null ? ""
  : count === 0 ? "No note matches now."
  : count === 1 ? "1 note matches now."
  : `${count} notes match now. All of them get this type.`;

/** How many notes each rule takes now. Null when that cannot be told, as for a folder still being typed. */
const countNotes = (rules: TypeMatch[]) => host.typeMatchCounts(rules).catch(() => null);

/** Makes a type out of one note's properties, so nobody has to write the schema file by hand. */
export function DefineTypeDialog() {
  let dialog!: HTMLDialogElement;
  let opener: HTMLElement | null = null;
  let loadVersion = 0;
  let openedIn = 0;
  const [properties, setProperties] = createSignal<EffectiveProperty[] | null>(null);
  const [typeName, setTypeName] = createSignal("");
  const [required, setRequired] = createSignal<ReadonlySet<string>>(new Set<string>());
  const [mode, setMode] = createSignal<"property" | "folder">("folder");
  const [markKey, setMarkKey] = createSignal("");
  const [markValue, setMarkValue] = createSignal("");
  const [folder, setFolder] = createSignal("");
  const [error, setError] = createSignal("");
  /** What the error is about: the control it describes. */
  const [fault, setFault] = createSignal<Fault>("save");
  const describedBy = (at: Fault) => (error() && fault() === at ? "define-type-error" : undefined);
  const invalid = (at: Fault) => (describedBy(at) ? true : undefined);
  const fail = (message: string, at: Fault = "save") => {
    setFault(at);
    setError(message);
  };
  const [saving, setSaving] = createSignal(false);
  const markers = createMemo(() => (properties() ?? []).filter(canMark));

  const [count, setCount] = createSignal<number | null>(null);

  const choose = (key: string) => {
    setMarkKey(key);
    setMarkValue(String(markers().find((property) => property.key === key)?.value ?? ""));
  };

  /** The rule as the dialog has it now, or null while it says nothing. */
  const rule = createMemo((): TypeMatch | null => {
    if (mode() === "folder") return folder().trim() ? { kind: "folder", value: folder().trim() } : null;
    return markValue().trim() ? { kind: "property", value: { key: markKey(), value: markValue() } } : null;
  });

  let countVersion = 0;
  createEffect(on([rule, properties], ([current, own]) => {
    const version = ++countVersion;
    if (!current || !own) return void setCount(null);
    void countNotes([current]).then((counts) => {
      if (version === countVersion) setCount(counts?.[0] ?? null);
    });
  }));

  /** The rule to start from: one that takes this note alone, if there is one, so that saving at once
   *  changes no other note. */
  async function firstRule(own: EffectiveProperty[]): Promise<TypeMatch | undefined> {
    const rules = own.filter(canMark).map((property): TypeMatch =>
      ({ kind: "property", value: { key: property.key, value: String(property.value) } }));
    if (folder()) rules.push({ kind: "folder", value: folder() });
    const counts = rules.length ? await countNotes(rules) : null;
    return rules[Math.max(counts?.findIndex((notes) => notes <= 1) ?? -1, 0)];
  }

  async function load(path: string) {
    const version = ++loadVersion;
    try {
      const [inspector, note] = await Promise.all([
        host.propertyInspector(path, undefined, { scope: "file" }),
        host.noteRead(path).catch(() => null),
      ]);
      if (version !== loadVersion) return;
      // In the order the note writes them; the host lists them by name.
      const written = note ? readFrontMatter(Text.of(note.text.split(/\r?\n/)))?.properties.map((property) => property.key) ?? [] : [];
      const place = (key: string) => (written.indexOf(key) + 1) || written.length + 1;
      const own = inspector.properties.filter(authored).sort((a, b) => place(a.key) - place(b.key));
      const first = await firstRule(own);
      if (version !== loadVersion) return;
      setProperties(own);
      if (first?.kind === "property") {
        setMode("property");
        choose(first.value.key);
      }
      queueMicrotask(() => dialog.querySelector<HTMLInputElement>("input")?.focus());
    } catch (cause) {
      if (version === loadVersion) fail(dialogError(cause));
    }
  }

  createEffect(on(defineTypeRequest, (request) => {
    if (!request) return;
    loadVersion += 1;
    openedIn = host.vaultGeneration();
    setProperties(null);
    setTypeName("");
    setRequired(new Set<string>());
    setMode("folder");
    setMarkKey("");
    setMarkValue("");
    setFolder(request.path.includes("/") ? request.path.slice(0, request.path.lastIndexOf("/")) : "");
    setError("");
    if (!dialog.open) {
      opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dialog.showModal();
    }
    void load(request.path);
  }));

  onCleanup(() => {
    loadVersion += 1;
  });

  const close = () => {
    if (!saving() && dialog.open) dialog.close();
  };

  async function submit(event: Event) {
    event.preventDefault();
    const own = properties();
    if (!own || saving()) return;
    const id = typeName().trim().toLowerCase().replace(/\s+/g, "-");
    if (!TYPE_NAME.test(id)) {
      fail("Name the type with lowercase letters, digits and hyphens, starting with a letter or digit.", "name");
      return;
    }
    const matches = rule();
    if (!matches) {
      if (mode() === "property") fail("Enter the value that marks this type.", "value");
      else fail(FOLDER_FAULT, "folder");
      return;
    }
    setSaving(true);
    setError("");
    const version = loadVersion;
    try {
      await host.typeDefine({
        id,
        matches,
        fields: own.map((property) => ({
          key: property.key,
          value_type: property.value_type,
          required: required().has(property.key),
        })),
      }, openedIn);
      setState("notice", `Saved the type “${id}”.`);
      // A newer request owns the dialog now; this answer must not close it.
      if (version !== loadVersion) return;
      setSaving(false);
      close();
    } catch (cause) {
      if (version !== loadVersion) return;
      const message = dialogError(cause);
      // A stale plan here means the name is taken: a type is never replaced.
      fail(message, errorCode(cause) === "stale_plan" ? "name" : message === FOLDER_FAULT ? "folder" : "save");
    } finally {
      setSaving(false);
    }
  }

  const toggleRequired = (key: string, value: boolean) => {
    const next = new Set(required());
    if (value) next.add(key);
    else next.delete(key);
    setRequired(next);
  };

  return (
    <dialog
      data-layer="overlay"
      data-dialog="definition"
      aria-labelledby="define-type-title"
      onCancel={(event) => { if (saving()) event.preventDefault(); }}
      onClose={() => {
        const previous = opener;
        const active = document.activeElement;
        const inside = active === document.body || active === dialog || dialog.contains(active);
        opener = null;
        loadVersion += 1;
        setDefineTypeRequest(null);
        if (previous?.isConnected && inside) previous.focus();
      }}
      ref={dialog}
    >
      <h2 id="define-type-title">Make a type from this note</h2>
      <form onSubmit={(event) => void submit(event)}>
        <Show when={properties()}>
          {(own) => (
            <>
              <label class="definition-field">
                <span>Type name</span>
                <input aria-label="Type name" autocomplete="off" aria-invalid={invalid("name")} aria-describedby={describedBy("name")} value={typeName()} disabled={saving()} onInput={(event) => setTypeName(event.currentTarget.value)} />
              </label>

              <fieldset class="definition-match" disabled={saving()} aria-describedby="define-type-count">
                <legend>Which notes are of this type?</legend>
                <label class="definition-check">
                  <input type="radio" name="type-match" aria-label="Notes where a property has a value" checked={mode() === "property"} disabled={!markers().length} aria-describedby={markers().length ? undefined : "define-type-no-mark"} onChange={() => setMode("property")} />
                  <span>Notes where a property has a value</span>
                  <Show when={!markers().length}>
                    <span class="definition-help" id="define-type-no-mark">No property of this note has a text value.</span>
                  </Show>
                </label>
                <Show when={mode() === "property"}>
                  <div class="definition-pair">
                    <select aria-label="Property" value={markKey()} onChange={(event) => choose(event.currentTarget.value)}>
                      <For each={markers()}>{(property) => <option value={property.key}>{property.key}</option>}</For>
                    </select>
                    <span>is</span>
                    <input aria-label="Value" autocomplete="off" aria-invalid={invalid("value")} aria-describedby={describedBy("value")} value={markValue()} onInput={(event) => setMarkValue(event.currentTarget.value)} />
                  </div>
                </Show>
                <label class="definition-check">
                  <input type="radio" name="type-match" aria-label="Notes in a folder" checked={mode() === "folder"} onChange={() => setMode("folder")} />
                  <span>Notes in a folder</span>
                </label>
                <Show when={mode() === "folder"}>
                  <div class="definition-pair">
                    <input aria-label="Folder" autocomplete="off" aria-invalid={invalid("folder")} aria-describedby={describedBy("folder")} value={folder()} onInput={(event) => setFolder(event.currentTarget.value)} />
                  </div>
                </Show>
                <p class="definition-count" id="define-type-count" role="status">{countText(count())}</p>
              </fieldset>

              <Show when={own().length} fallback={<p>This note has no properties, so the type starts with none.</p>}>
                <ul class="definition-fields" aria-label="Properties of the type">
                  <For each={own()}>{(property) => (
                    <li>
                      <span class="definition-key">{property.key}</span>
                      <span class="definition-help">{TYPE_LABELS[property.value_type]}</span>
                      <label>
                        <input type="checkbox" aria-label={`Require ${property.key}`} checked={required().has(property.key)} disabled={saving()} onChange={(event) => toggleRequired(property.key, event.currentTarget.checked)} />
                        <span>Required</span>
                      </label>
                    </li>
                  )}</For>
                </ul>
              </Show>
            </>
          )}
        </Show>
        <Show when={error()}><p class="definition-error" id="define-type-error" role="alert">{error()}</p></Show>
        <div class="definition-actions">
          <button type="button" disabled={saving()} onClick={close}>Cancel</button>
          <Show when={properties()}><button type="submit" disabled={saving()} aria-describedby={describedBy("save")}>Save type</button></Show>
        </div>
      </form>
    </dialog>
  );
}
