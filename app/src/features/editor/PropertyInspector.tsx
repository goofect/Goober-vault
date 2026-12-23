import { createEffect, createMemo, createResource, createSignal, For, type JSX, on, onCleanup, Show } from "solid-js";
import { errorText, host, type AppPropertyState, type EffectiveProperty, type LinkSuggestion, type PropertyInspector as PropertyInspectorData, type PropertyMoveOutcome, type PropertyMoveRequest, type PropertyPatch, type PropertyPatchEntry, type PropertyTarget } from "../../host";
import { collectPaneDiagnostics, diagnosticSeverityLabel, type PaneDiagnostic } from "./paneDiagnostics";
import { AddPropertyForm } from "./AddPropertyForm";
import { plainLinks } from "./properties";
import { CloseIcon, PlusIcon } from "../icons";
import type { AppPart } from "./session";

interface Props {
  path: string;
  line: number | null;
  target?: PropertyTarget;
  indexVersion: number;
  disabled: () => boolean;
  onDiagnostics?: (diagnostics: PaneDiagnostic[]) => void;
  onEditInSource?: () => void;
  /** The keys in the order the note holds them. Rows that no type declares follow it. */
  keyOrder?: () => string[];
  /** In a note: what comes from elsewhere starts folded. */
  compact?: boolean;
  /** What to show until a note's properties are first read. */
  waiting?: () => JSX.Element;
  /** Opens "Define a relation"; absent where definitions cannot be written. */
  onDefineRelation?: (name: string) => void;
  applyMarkdownPatch: (
    target: PropertyTarget,
    key: string,
    patch: PropertyPatch,
    expectedRevision: PropertyInspectorData["revision"],
  ) => Promise<boolean>;
  /** Puts an app-value write into the open note's undo history as one step (D98). */
  recordAppStep?: (part: AppPart) => void;
  /** Runs a promote or demote through the open note's session, as one undo step (D98). */
  moveProperty?: (request: PropertyMoveRequest) => Promise<PropertyMoveOutcome>;
}

type AppWrite = { key: string; before: AppPropertyState; value: unknown; written: AppPropertyState | undefined };

/** Keeps the last reply's object for each item that did not change, so `For` keeps its element. */
function kept<T>(items: () => T[]) {
  return createMemo<T[]>((previous) => {
    const old = new Map(previous.map((item) => [JSON.stringify(item), item]));
    return items().map((item) => old.get(JSON.stringify(item)) ?? item);
  }, []);
}

const targetId = (target: PropertyTarget) => target.scope === "block" ? target.block_id : null;
type DirectInspectorRow = {
  field: PropertyInspectorData["fields"][number];
  value?: EffectiveProperty;
  slot: boolean;
  readonly?: boolean;
};
type TransitionListItem = { draftKey: string; originalIndex: number | null; value: unknown };
type TransitionListDraft = { items: TransitionListItem[]; confirmed: boolean; adding: boolean; nextId: number };

function propertyLinkInputId(field: string, item?: string): string {
  const idSegment = (value: string) => Array.from(value, (character) =>
    character.codePointAt(0)!.toString(16).padStart(6, "0"),
  ).join("");
  return `property-link-${idSegment(field)}${item === undefined ? "" : `-${idSegment(item)}`}`;
}

function textValue(value: unknown): string {
  if (value == null) return "";
  if (Array.isArray(value)) return value.map(String).join(", ");
  if (typeof value === "object") return JSON.stringify(value);
  return String(value);
}

function directAt(property: EffectiveProperty, target: PropertyTarget): boolean {
  if (property.origin === "default" || property.origin === "virtual") return false;
  return target.scope === "file"
    ? property.source_block_id === null
    : property.source_block_id === target.block_id;
}

function fieldPlacementFits(field: PropertyInspectorData["fields"][number], target: PropertyTarget): boolean {
  return !(target.scope === "block" && field.placement === "frontmatter")
    && !(target.scope === "file" && field.placement === "inline");
}

/** The control description for a key that no schema declares (D43). */
function untypedField(property: EffectiveProperty): PropertyInspectorData["fields"][number] {
  return {
    key: property.key,
    value_type: property.value_type,
    enum_values: [],
    minimum: null,
    maximum: null,
    storage: "markdown",
    placement: null,
    widget: null,
    required: false,
    prompt: false,
    computed: false,
  };
}

function sourceLabel(property: EffectiveProperty, data: PropertyInspectorData): string {
  if (property.origin === "default") return "Default";
  if (property.origin === "virtual") return "Computed";
  if (property.origin === "catalog") return "App";
  if (property.source_block_id === null) return "File";
  return data.breadcrumb.find((crumb) => targetId(crumb.target) === property.source_block_id)?.label ?? "Parent scope";
}

/** Whether the value links to notes, which makes its key a relation. */
function holdsLink(value: EffectiveProperty | undefined): boolean {
  if (!value || value.value === null) return false;
  if (value.value_type === "link") return true;
  const items = Array.isArray(value.value) ? value.value : [value.value];
  return items.some((item) => typeof item === "string" && /^\[\[[^\]]+\]\]$/.test(item.trim()));
}

type ListItemControlSpec = {
  kind: "text" | "number" | "integer" | "boolean" | "date" | "link" | "enum";
  enumValues?: unknown[];
  minimum?: number;
  maximum?: number;
};

function listItemControlSpec(field: PropertyInspectorData["fields"][number]): ListItemControlSpec | null {
  if (!field.items || typeof field.items !== "object" || Array.isArray(field.items)) return null;
  const schema = field.items as Record<string, unknown>;
  if (["oneOf", "anyOf", "allOf", "$ref"].some((key) => key in schema)) return null;
  const type = schema.type;
  if (type !== "string" && type !== "number" && type !== "integer" && type !== "boolean") return null;
  const notes = schema["x-notes"];
  if (notes !== undefined && (notes === null || typeof notes !== "object" || Array.isArray(notes))) return null;
  const noteOptions = notes as Record<string, unknown> | undefined;
  const noteKind = noteOptions?.kind;
  if (noteKind !== undefined && noteKind !== "link") return null;
  const format = schema.format;
  if (format !== undefined && (type !== "string" || (format !== "date" && format !== "date-time"))) return null;
  const widget = noteOptions?.widget;
  if (widget !== undefined && widget !== null && widget !== "rating") return null;
  const enumValues = schema.enum;
  if (enumValues !== undefined && (!Array.isArray(enumValues) || enumValues.length === 0
    || enumValues.some((value) => {
      if (type === "string") return typeof value !== "string";
      if (type === "boolean") return typeof value !== "boolean";
      if (type === "integer") return typeof value !== "number" || !Number.isSafeInteger(value);
      return typeof value !== "number" || !Number.isFinite(value);
    }))) {
    return null;
  }
  if (noteKind === "link") return type === "string" ? { kind: "link" } : null;
  if (enumValues !== undefined) {
    return { kind: "enum", enumValues };
  }
  if (format === "date") return { kind: "date" };
  const minimum = typeof schema.minimum === "number" ? schema.minimum : undefined;
  const maximum = typeof schema.maximum === "number" ? schema.maximum : undefined;
  if (type === "number") return { kind: "number", minimum, maximum };
  if (type === "integer") return { kind: "integer", minimum, maximum };
  if (type === "boolean") return { kind: "boolean" };
  return { kind: "text" };
}

/** The control for a list whose items no schema describes: by what the list holds, when that is one kind. */
function undeclaredItemSpec(field: PropertyInspectorData["fields"][number], items: unknown[]): ListItemControlSpec | null {
  if (field.items != null) return null;
  const kinds: ListItemControlSpec["kind"][] = ["link", "text", "number", "boolean"];
  if (items.length === 0) return { kind: "text" };
  return kinds.map((kind) => ({ kind })).find((spec) => items.every((item) => listItemMatches(spec, item))) ?? null;
}

function listItemMatches(spec: ListItemControlSpec, value: unknown): boolean {
  if (spec.kind === "enum") return spec.enumValues?.some((option) => JSON.stringify(option) === JSON.stringify(value)) ?? false;
  if (spec.kind === "number") return typeof value === "number" && Number.isFinite(value);
  if (spec.kind === "integer") return typeof value === "number" && Number.isSafeInteger(value);
  if (spec.kind === "boolean") return typeof value === "boolean";
  if (typeof value !== "string") return false;
  if (spec.kind === "link") return /^\[\[[^\]\r\n]+\]\]$/.test(value);
  if (spec.kind === "date") return /^\d{4}-\d{2}-\d{2}$/.test(value);
  return true;
}

interface NoteLinkPickerProps {
  path: string;
  field: string;
  value: string;
  label: string;
  inputId: string;
  disabled: boolean;
  openOnEmpty?: boolean;
  suggestionLimit?: number;
  onChoose: (value: string) => unknown;
}

function NoteLinkPicker(props: NoteLinkPickerProps) {
  const [query, setQuery] = createSignal<string | null>(null);
  const [selected, setSelected] = createSignal<string | null>(null);
  const [choosing, setChoosing] = createSignal(false);
  const [suggestions] = createResource(
    () => [props.path, props.field, query()?.trim() ?? "", props.openOnEmpty === true && query() !== null] as const,
    ([path, field, search, open]) => search || open
      ? (props.openOnEmpty
        ? host.linkSuggestForProperty(path, field, search, props.suggestionLimit ?? 12)
        : host.linkSuggestForNote(path, field, search, props.suggestionLimit ?? 12)).catch(() => [] as LinkSuggestion[])
      : Promise.resolve([] as LinkSuggestion[]),
    { initialValue: [] as LinkSuggestion[] },
  );
  // `.latest` never suspends; reading the resource itself would take the workspace off the page.
  const matches = () => suggestions.latest;
  createEffect(on(() => props.value, () => setSelected(null), { defer: true }));
  const listId = `property-link-options-${props.inputId}`;

  function wikilink(suggestion: LinkSuggestion, matches: LinkSuggestion[]): string {
    if (suggestion.concept) return `[[${suggestion.concept}|${suggestion.alias ?? suggestion.title}]]`;
    const sameTitle = matches.filter((match) => match.title.toLocaleLowerCase() === suggestion.title.toLocaleLowerCase()).length;
    const name = props.openOnEmpty || sameTitle > 1 ? suggestion.path.replace(/\.md$/i, "") : suggestion.title;
    return `[[${name}${suggestion.alias ? `|${suggestion.alias}` : ""}]]`;
  }

  async function choose(suggestion: LinkSuggestion) {
    if (props.disabled || choosing()) return;
    const link = wikilink(suggestion, matches());
    setSelected(link);
    setQuery(null);
    setChoosing(true);
    try {
      if (await props.onChoose(link) === false) setSelected(null);
    } finally {
      setChoosing(false);
    }
  }

  return (
    <div class="property-inspector-link-picker">
      <input
        id={props.inputId}
        class="property-inspector-control"
        type="text"
        role="combobox"
        aria-label={props.label}
        aria-autocomplete="list"
        aria-expanded={matches().length > 0}
        aria-controls={listId}
        data-empty-slot={props.openOnEmpty ? "true" : undefined}
        value={query() ?? plainLinks(selected() ?? props.value)}
        title={plainLinks(props.value) === props.value ? undefined : props.value}
        disabled={props.disabled || choosing()}
        onFocus={() => {
          if (props.openOnEmpty && query() === null && props.value === "") setQuery("");
        }}
        onInput={(event) => {
          setSelected(null);
          setQuery(event.currentTarget.value);
        }}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown") {
            event.preventDefault();
            document.getElementById(listId)?.querySelector<HTMLButtonElement>("button")?.focus();
          } else if (event.key === "Enter" && !suggestions.loading && matches()[0]) {
            event.preventDefault();
            choose(matches()[0]);
          } else if (event.key === "Escape") {
            setQuery(null);
          }
        }}
      />
      <Show when={matches().length > 0}>
        <ul class="property-inspector-link-options" id={listId} role="listbox" aria-label={`${props.label} suggestions`}>
          <For each={matches()}>{(suggestion) => (
            <li>
              <button
                type="button"
                role="option"
                tabIndex={-1}
                disabled={props.disabled || choosing()}
                aria-selected="false"
                onMouseDown={(event) => event.preventDefault()}
                onKeyDown={(event) => {
                  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
                  event.preventDefault();
                  const options = [...(document.getElementById(listId)?.querySelectorAll<HTMLButtonElement>('[role="option"]') ?? [])];
                  const index = options.indexOf(event.currentTarget);
                  if (event.key === "ArrowUp" && index === 0) {
                    document.getElementById(props.inputId)?.focus();
                    return;
                  }
                  options[Math.max(0, Math.min(index + (event.key === "ArrowDown" ? 1 : -1), options.length - 1))]?.focus();
                }}
                onClick={() => choose(suggestion)}
              >
                <span>{suggestion.concept ? suggestion.alias ?? suggestion.title : suggestion.label ?? suggestion.alias ?? suggestion.title}</span>
                {suggestion.concept
                  ? <span class="property-inspector-muted">{suggestion.label}</span>
                  : props.openOnEmpty
                  ? suggestion.alias
                    ? <span class="property-inspector-muted">{suggestion.label ? suggestion.path : suggestion.title}</span>
                    : suggestion.path.includes("/")
                      ? <span class="property-inspector-muted">{suggestion.path.slice(0, suggestion.path.lastIndexOf("/"))}</span>
                      : null
                  : <span class="property-inspector-muted">{suggestion.path}</span>}
              </button>
            </li>
          )}</For>
        </ul>
      </Show>
    </div>
  );
}

/** Schema-driven controls for the currently selected file or block scope. */
export function PropertyInspector(props: Props) {
  const [selectedTarget, setSelectedTarget] = createSignal<PropertyTarget>();
  const [busy, setBusy] = createSignal(false);
  const [message, setMessage] = createSignal("");
  const [slotDrafts, setSlotDrafts] = createSignal<Record<string, string>>({});
  const [transitionDrafts, setTransitionDrafts] = createSignal<Record<string, string>>({});
  const [transitionListDrafts, setTransitionListDrafts] = createSignal<Record<string, TransitionListDraft>>({});
  const [addingListItems, setAddingListItems] = createSignal<Record<string, boolean>>({});
  const [listDraftValues, setListDraftValues] = createSignal<Record<string, string>>({});
  createEffect(on(() => [props.path, props.line] as const, () => {
    setSelectedTarget(props.target);
    setMessage("");
    setSlotDrafts({});
    setTransitionDrafts({});
    setTransitionListDrafts({});
    setAddingListItems({});
    setListDraftValues({});
  }));
  createEffect(on(() => props.target, (target) => {
    if (target) setSelectedTarget(target);
  }));
  createEffect(on(selectedTarget, () => {
    setSlotDrafts({});
    setTransitionDrafts({});
    setTransitionListDrafts({});
    setAddingListItems({});
    setListDraftValues({});
  }));

  type Loaded = { path: string; snapshot: PropertyInspectorData | null; error?: string };
  const [loaded] = createResource(
    () => [props.path, props.line, props.indexVersion, selectedTarget()] as const,
    ([path, line, _version, target]): Promise<Loaded | null> => host.propertyInspector(path, line ?? undefined, target)
      .then((snapshot) => ({ path, snapshot }))
      .catch((error: unknown) => {
        // A temporary block reference expires when the note is saved: follow the cursor again.
        if (target?.scope === "block" && target.block_id.startsWith("provisional:")) {
          setSelectedTarget(undefined);
          return null;
        }
        // Kept with the reply, not in `message`: the next good load then clears it.
        return { path, snapshot: null, error: errorText(error) };
      }),
    { initialValue: null as Loaded | null },
  );
  // `.latest` keeps the rows on screen, and focus with them, while the same note is read
  // again. Another note's rows are dropped: an edit made in them would go to this note.
  const reply = () => loaded.latest?.path === props.path ? loaded.latest : undefined;
  const data = createMemo(() => reply()?.snapshot);

  createEffect(on(data, (snapshot) => {
    if (!snapshot) return;
    setTransitionDrafts({});
    setTransitionListDrafts({});
    const valuedKeys = new Set(snapshot.properties
      .filter((property) => property.value !== null && property.value !== undefined)
      .map((property) => property.key));
    setSlotDrafts((drafts) => {
      const remaining = { ...drafts };
      for (const key of valuedKeys) delete remaining[key];
      return remaining;
    });
    // Transition draft keys are JSON arrays. A row's own drafts go when the row does.
    setListDraftValues((values) => Object.fromEntries(Object.entries(values).filter(([key]) => !key.startsWith("["))));
  }));

  createEffect(() => props.onDiagnostics?.(collectPaneDiagnostics(data()?.properties ?? [])));

  const propertyDiagnostics = () => {
    const snapshot = data();
    if (!snapshot) return [];
    return collectPaneDiagnostics(snapshot.properties).filter(({ diagnostic }) =>
      !(diagnostic.source?.startsWith("rule:") && diagnostic.severity === "warning"),
    );
  };

  const localValue = (snapshot: PropertyInspectorData, key: string) =>
    snapshot.local?.find((property) => property.key === key);
  const combined = (snapshot: PropertyInspectorData, property: EffectiveProperty) => {
    const local = localValue(snapshot, property.key);
    return local !== undefined && JSON.stringify(local.value) !== JSON.stringify(property.value);
  };
  const directRows = () => {
    const snapshot = data();
    if (!snapshot) return [];
    const declared = new Set(snapshot.fields.map((field) => field.key));
    const order = props.keyOrder?.() ?? [];
    const place = (key: string) => (order.includes(key) ? order.indexOf(key) : order.length);
    const untyped = snapshot.properties
      .filter((property) => !declared.has(property.key) && directAt(property, snapshot.target))
      .sort((left, right) => place(left.key) - place(right.key))
      .map<DirectInspectorRow>((value) => ({
        field: untypedField(value),
        value,
        slot: false,
        // App values need a declaration, and a text box would flatten a map or a conflict.
        readonly: value.origin === "catalog" || value.conflicted
          || (value.value !== null && typeof value.value === "object" && !Array.isArray(value.value)),
      }));
    return snapshot.fields.flatMap<DirectInspectorRow>((field) => {
      // A combining field is edited against this scope's own value, never the combined one.
      const value = localValue(snapshot, field.key)
        ?? snapshot.properties.find((property) => property.key === field.key);
      if (value && directAt(value, snapshot.target)) return [{ field, value, slot: false }];
      const placementFits = fieldPlacementFits(field, snapshot.target);
      const shouldPrompt = field.required || field.prompt;
      const hasValue = value?.origin === "default"
        || (value?.value !== null && value?.value !== undefined);
      if (shouldPrompt && placementFits && !field.computed && !hasValue && !value?.conflicted) {
        return [{ field, value: undefined, slot: true }];
      }
      return [];
    }).concat(untyped);
  };
  // A row is rebuilt only when its shape changes; a list row, also when its items do.
  const rows = createMemo(() => new Map(directRows().map((row) => [
    JSON.stringify([row.field, row.slot, row.readonly, data()?.target, row.field.value_type === "list" ? row.value?.value : null]),
    row,
  ])));
  const availableTransitions = (snapshot: PropertyInspectorData) => {
    if (snapshot.target.scope !== "file") return [];
    return (snapshot.transitions ?? []).filter((transition) => {
      const field = snapshot.fields.find((item) => item.key === transition.field);
      const value = snapshot.properties.find((property) => property.key === transition.field);
      return field !== undefined && !field.computed && !value?.conflicted
        && value?.source_block_id == null
        && JSON.stringify(value?.value ?? null) === JSON.stringify(transition.from);
    });
  };
  const transitionDraftKey = (transition: PropertyInspectorData["transitions"][number], key: string) =>
    `${JSON.stringify([transition.schema_id, transition.field, transition.from, transition.to])}:${key}`;
  function transitionListDraft(
    transition: PropertyInspectorData["transitions"][number],
    field: PropertyInspectorData["fields"][number],
    snapshot: PropertyInspectorData,
  ): TransitionListDraft {
    const id = transitionDraftKey(transition, field.key);
    const existing = transitionListDrafts()[id];
    if (existing) return existing;
    const property = snapshot.properties.find((item) => item.key === field.key);
    const values = property && directAt(property, snapshot.target) && Array.isArray(property.value)
      ? property.value
      : [];
    return {
      items: values.map((value, index) => ({ draftKey: `${id}:original:${index}`, originalIndex: index, value })),
      confirmed: false,
      adding: false,
      nextId: 0,
    };
  }
  function updateTransitionListDraft(
    transition: PropertyInspectorData["transitions"][number],
    field: PropertyInspectorData["fields"][number],
    snapshot: PropertyInspectorData,
    update: (draft: TransitionListDraft) => TransitionListDraft,
  ) {
    const id = transitionDraftKey(transition, field.key);
    const initial = transitionListDraft(transition, field, snapshot);
    setTransitionListDrafts((drafts) => ({ ...drafts, [id]: update(drafts[id] ?? initial) }));
  }
  function transitionListOperations(
    transition: PropertyInspectorData["transitions"][number],
    field: PropertyInspectorData["fields"][number],
    snapshot: PropertyInspectorData,
  ): PropertyPatchEntry[] | undefined {
    const draft = transitionListDraft(transition, field, snapshot);
    if (!draft.confirmed) return undefined;
    const property = snapshot.properties.find((item) => item.key === field.key);
    const direct = property && directAt(property, snapshot.target);
    if (!direct) {
      return [{
        key: field.key,
        operation: { kind: "add", value: draft.items.map((item) => item.value) },
      }];
    }
    if (!Array.isArray(property.value)) return undefined;
    const originalLength = property.value.length;
    const keptOriginal = new Set(draft.items
      .flatMap((item) => item.originalIndex === null ? [] : [item.originalIndex]));
    const entries: PropertyPatchEntry[] = [];
    for (const item of draft.items) {
      if (item.originalIndex !== null) {
        entries.push({
          key: field.key,
          operation: {
            kind: "set_list_item",
            value: { index: item.originalIndex, value: item.value },
          },
        });
      }
    }
    let nextIndex = originalLength;
    for (const item of draft.items.filter((candidate) => candidate.originalIndex === null)) {
      entries.push({
        key: field.key,
        operation: {
          kind: "set_list_item",
          value: { index: nextIndex, value: item.value },
        },
      });
      nextIndex += 1;
    }
    const removed = Array.from({ length: originalLength }, (_, index) => index)
      .filter((index) => !keptOriginal.has(index))
      .sort((left, right) => right - left);
    for (const index of removed) {
      entries.push({ key: field.key, operation: { kind: "remove_list_item", value: index } });
    }
    return entries;
  }
  function TransitionListInput(componentProps: {
    transition: PropertyInspectorData["transitions"][number];
    field: PropertyInspectorData["fields"][number];
    snapshot: PropertyInspectorData;
  }) {
    const { transition, field, snapshot } = componentProps;
    const spec = listItemControlSpec(field);
    if (!spec) {
      return (
        <div class="property-inspector-list-readonly">
          <span>This list can only be edited as YAML.</span>
          <button type="button" class="property-inspector-transfer" onClick={() => props.onEditInSource?.()}>Edit YAML</button>
        </div>
      );
    }
    const id = transitionDraftKey(transition, field.key);
    const draft = () => transitionListDraft(transition, field, snapshot);
    const pendingKey = `${id}:pending:${draft().nextId}`;
    return (
      <div class="property-inspector-list-editor" aria-label={`${field.key} transition list items`}>
        <For each={draft().items}>{(item, index) => (
          <div class="property-inspector-list-item" data-text={plainLinks(textValue(item.value))}>
            {listItemControl(
              field,
              spec,
              item.value,
              item.originalIndex ?? index(),
              false,
              async (value) => {
                updateTransitionListDraft(transition, field, snapshot, (current) => ({
                  ...current,
                  confirmed: true,
                  items: current.items.map((candidate) => candidate.draftKey === item.draftKey
                    ? { ...candidate, value }
                    : candidate),
                }));
                return true;
              },
              item.draftKey,
            )}
            <button
              type="button"
              class="property-inspector-remove-item"
              aria-label={`Remove ${field.key} transition input item ${index() + 1}`}
              onClick={() => {
                updateTransitionListDraft(transition, field, snapshot, (current) => ({
                  ...current,
                  confirmed: true,
                  items: current.items.filter((candidate) => candidate.draftKey !== item.draftKey),
                }));
                setListDraftValues((values) => Object.fromEntries(
                  Object.entries(values).filter(([key]) => key !== item.draftKey && !key.startsWith(`${item.draftKey}:`)),
                ));
              }}
            ><CloseIcon aria-hidden="true" /></button>
          </div>
        )}</For>
        <Show when={draft().adding}>
          {listItemControl(
            field,
            spec,
            null,
            draft().items.length,
            true,
            async (value) => {
              updateTransitionListDraft(transition, field, snapshot, (current) => ({
                ...current,
                confirmed: true,
                adding: false,
                nextId: current.nextId + 1,
                items: [...current.items, {
                  draftKey: `${id}:new:${current.nextId}`,
                  originalIndex: null,
                  value,
                }],
              }));
              return true;
            },
            pendingKey,
            () => setListDraftValues((values) => Object.fromEntries(
              Object.entries(values).filter(([key]) => key !== pendingKey),
            )),
          )}
        </Show>
        <button
          type="button"
          class="property-inspector-add-item"
          aria-label={`Add to ${field.key} transition input`}
          title={`Add to ${field.key}`}
          onClick={() => updateTransitionListDraft(transition, field, snapshot, (current) => ({ ...current, adding: true }))}
        ><PlusIcon aria-hidden="true" /></button>
        <Show when={!draft().confirmed}>
          <button
            type="button"
            class="property-inspector-transfer"
            onClick={() => updateTransitionListDraft(transition, field, snapshot, (current) => ({ ...current, confirmed: true }))}
          >{draft().items.length > 0 ? "Use this list" : "Use empty list"}</button>
        </Show>
      </div>
    );
  }
  function TransitionInputControl(componentProps: {
    transition: PropertyInspectorData["transitions"][number];
    field: PropertyInspectorData["fields"][number];
    snapshot: PropertyInspectorData;
  }) {
    const { transition, field, snapshot } = componentProps;
    const id = transitionDraftKey(transition, field.key);
    const draft = () => transitionDrafts()[id] ?? "";
    const disabled = props.disabled() || busy();
    if (field.value_type === "list") {
      return <TransitionListInput transition={transition} field={field} snapshot={snapshot} />;
    }
    if (field.value_type === "enum" && field.enum_values.length === 0) {
      return <span class="property-inspector-muted">This enum has no available choices.</span>;
    }
    if (field.value_type === "link" || field.relation_cardinality === "one") {
      return (
        <NoteLinkPicker
          path={props.path}
          field={field.key}
          value={draft()}
          label={`${field.key} transition input`}
          inputId={`property-transition-${id.replace(/[^a-zA-Z0-9_-]/g, "-")}`}
          disabled={disabled}
          onChoose={(value) => setTransitionDrafts((values) => ({ ...values, [id]: value }))}
        />
      );
    }
    if (field.enum_values.length > 0) {
      return (
        <select
          class="property-inspector-control"
          aria-label={`${field.key} transition input`}
          value={draft()}
          disabled={disabled}
          onChange={(event) => setTransitionDrafts((values) => ({ ...values, [id]: event.currentTarget.value }))}
        >
          <option value="">Choose…</option>
          <For each={field.enum_values}>{(option, index) => <option value={String(index())}>{textValue(option)}</option>}</For>
        </select>
      );
    }
    if (field.value_type === "boolean") {
      return (
        <select
          class="property-inspector-control"
          aria-label={`${field.key} transition input`}
          value={draft()}
          disabled={disabled}
          onChange={(event) => setTransitionDrafts((values) => ({ ...values, [id]: event.currentTarget.value }))}
        >
          <option value="">Choose…</option>
          <option value="true">True</option>
          <option value="false">False</option>
        </select>
      );
    }
    const type = field.value_type === "number" ? "number"
      : field.value_type === "date" ? "date"
        : field.value_type === "datetime" ? "datetime-local" : "text";
    return (
      <input
        class="property-inspector-control"
        type={type}
        aria-label={`${field.key} transition input`}
        min={field.minimum ?? undefined}
        max={field.maximum ?? undefined}
        value={draft()}
        disabled={disabled}
        onInput={(event) => setTransitionDrafts((values) => ({ ...values, [id]: event.currentTarget.value }))}
      />
    );
  }
  function transitionInputValue(
    transition: PropertyInspectorData["transitions"][number],
    field: PropertyInspectorData["fields"][number],
  ): unknown | undefined {
    const raw = transitionDrafts()[transitionDraftKey(transition, field.key)];
    if (raw === undefined || raw === "" || field.value_type === "list") return undefined;
    if (field.value_type === "number") {
      const value = Number(raw);
      return Number.isFinite(value) ? value : undefined;
    }
    if (field.value_type === "boolean") return raw === "true" ? true : raw === "false" ? false : undefined;
    if (field.value_type === "enum" || field.enum_values.length > 0) {
      const index = Number(raw);
      return Number.isInteger(index) && index >= 0 ? field.enum_values[index] : undefined;
    }
    return raw;
  }
  function transitionIssue(
    transition: PropertyInspectorData["transitions"][number],
    snapshot: PropertyInspectorData,
  ): string | undefined {
    if (!transition.enabled) return transition.disabled_reason ?? "This transition is disabled.";
    const transitionField = snapshot.fields.find((field) => field.key === transition.field);
    if (!transitionField || transitionField.computed) return "The transition field is unavailable for editing.";
    if (new Set(transition.require_input).size !== transition.require_input.length
      || transition.require_input.includes(transition.field)) {
      return "The transition schema repeats a field in its required inputs.";
    }
    const inputFields = transition.require_input.map((key) => snapshot.fields.find((field) => field.key === key));
    if (inputFields.some((field) => !field || field.computed)) {
      const missing = transition.require_input.find((_, index) => !inputFields[index] || inputFields[index]?.computed);
      return `The declared input ${missing ?? "field"} is unavailable for editing.`;
    }
    const participants = [transitionField, ...inputFields.filter((field): field is NonNullable<typeof field> => field !== undefined)];
    if (participants.some((field) => field.storage !== transitionField.storage)) {
      return `This transition spans different storage for: ${participants.map((field) => field.key).join(", ")}.`;
    }
    if (transitionField.storage === "markdown" && transitionField.placement === "inline") {
      return "The transition field cannot be written at file scope with its declared placement.";
    }
    if (transition.require_input.length === 0) return undefined;
    for (const key of transition.require_input) {
      const field = snapshot.fields.find((item) => item.key === key);
      if (!field) return `The declared input ${key} is unavailable for editing.`;
      if (field.storage === "markdown" && field.placement === "inline") return `${key} cannot be written at file scope with its declared placement.`;
      const property = snapshot.properties.find((item) => item.key === key);
      if (property?.conflicted) return `Resolve the conflict on ${key} before applying this transition.`;
      if (field.value_type === "list") {
        const spec = listItemControlSpec(field);
        if (!spec) return `${key} has a list item schema that cannot be edited here.`;
        if (property && directAt(property, snapshot.target)
          && (!Array.isArray(property.value) || property.value.some((item) => !listItemMatches(spec, item)))) {
          return `${key} has list values that cannot be edited with its declared item schema.`;
        }
        if (!transitionListDraft(transition, field, snapshot).confirmed) return `Review and confirm a value for ${key}.`;
        continue;
      }
      if (field.value_type === "enum" && field.enum_values.length === 0) return `${key} has no declared choices to collect.`;
      if (transitionInputValue(transition, field) === undefined) return `Enter a value for ${key}.`;
    }
    return undefined;
  }
  const indirectRows = () => {
    const snapshot = data();
    if (!snapshot) return [];
    return snapshot.properties.filter((property) => !directAt(property, snapshot.target) || combined(snapshot, property));
  };
  const ruleFailures = () => {
    const snapshot = data();
    if (!snapshot) return [];
    return snapshot.properties.flatMap((property) => property.diagnostics
      .filter((diagnostic) => diagnostic.source?.startsWith("rule:") && diagnostic.severity === "warning")
      .map((diagnostic) => ({ key: property.key, diagnostic })));
  };
  const addableFields = () => {
    const snapshot = data();
    if (!snapshot) return [];
    return snapshot.fields.filter((field) => {
      if (localValue(snapshot, field.key)) return false;
      const value = snapshot.properties.find((property) => property.key === field.key);
      return !value || !directAt(value, snapshot.target);
    });
  };

  /** One inspector action's app writes become one undo step on the open note (D98). */
  function recordApp(entity: string, writes: AppWrite[]) {
    props.recordAppStep?.({
      entity,
      keys: writes.map((write) => ({
        key: write.key,
        before: { present: write.before.present ?? write.before.value !== null, value: write.before.value ?? null },
        after: { present: true, value: write.value },
        heads: write.written?.heads ?? [],
      })),
    });
  }

  async function writeField(
    field: PropertyInspectorData["fields"][number],
    current: EffectiveProperty | undefined,
    next: unknown,
    target: PropertyTarget,
  ): Promise<boolean> {
    // No snapshot means the note changed and this field is on its way out.
    if (!data() || props.disabled() || busy()) return false;
    setBusy(true);
    setMessage("");
    try {
      if (field.storage === "app") {
        const entity = targetId(target) ?? props.path;
        const state = await host.appProperty(entity, field.key);
        if (state.conflicted) throw new Error("Resolve the competing app values before editing this field.");
        if (state.present && (!current || current.origin === "default")) {
          const source = current?.origin === "default" ? "default" : "empty slot";
          throw new Error(`The app value changed while this ${source} was open. Review it and try again.`);
        }
        const written = await host.setAppProperty(entity, field.key, next, state.heads);
        recordApp(entity, [{ key: field.key, before: state, value: next, written }]);
        return true;
      } else {
        const patch: PropertyPatch = current && directAt(current, target)
          ? { kind: "set", value: next }
          : { kind: "add", value: next };
        const applied = await props.applyMarkdownPatch(target, field.key, patch, data()!.revision);
        if (!applied) setMessage("The note or its draft changed while this edit was prepared. Try the edit again.");
        return applied;
      }
    } catch (error) {
      setMessage(errorText(error));
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function applyTransition(
    transition: PropertyInspectorData["transitions"][number],
    snapshot: PropertyInspectorData,
  ) {
    if (!transition.enabled || props.disabled() || busy()) return;
    const field = snapshot.fields.find((item) => item.key === transition.field);
    const current = snapshot.properties.find((property) => property.key === transition.field);
    if (!field || field.computed || current?.conflicted
      || JSON.stringify(current?.value ?? null) !== JSON.stringify(transition.from)) return;
    if (transition.require_input.length > 0) {
      if (transitionIssue(transition, snapshot)) return;
      const entries: PropertyPatchEntry[] = [{
        key: field.key,
        operation: !current || !directAt(current, snapshot.target)
          ? { kind: "add", value: transition.to }
          : { kind: "set", value: transition.to },
      }];
      for (const key of transition.require_input) {
        const input = snapshot.fields.find((item) => item.key === key);
        if (!input) return;
        if (input.value_type === "list") {
          const operations = transitionListOperations(transition, input, snapshot);
          if (!operations) return;
          entries.push(...operations);
          continue;
        }
        const property = snapshot.properties.find((item) => item.key === key);
        const value = transitionInputValue(transition, input);
        if (value === undefined) return;
        entries.push({
          key,
          operation: !property || !directAt(property, snapshot.target)
            ? { kind: "add", value }
            : { kind: "set", value },
        });
      }
      setBusy(true);
      setMessage("");
      try {
        if (field.storage === "markdown") {
          const applied = await props.applyMarkdownPatch(
            snapshot.target,
            field.key,
            { kind: "batch", value: entries },
            snapshot.revision,
          );
          if (!applied) setMessage("The note or its draft changed while this transition was prepared. Try it again.");
        } else {
          const entity = targetId(snapshot.target) ?? props.path;
          const keys = [field.key, ...transition.require_input];
          const states = await Promise.all(keys.map((key) => host.appProperty(entity, key)));
          const stateByKey = new Map(keys.map((key, index) => [key, states[index]]));
          for (const key of keys) {
            if (stateByKey.get(key)?.conflicted) {
              throw new Error(`Resolve the competing app values for ${key} before applying this transition.`);
            }
          }
          const primary = stateByKey.get(field.key);
          if (!primary || JSON.stringify(primary.value ?? null) !== JSON.stringify(transition.from)) {
            setMessage("The app value changed while this transition was open. Review it and try again.");
            return;
          }
          const writes = [{ key: field.key, value: transition.to, expected_heads: primary.heads }];
          for (const key of transition.require_input) {
            const input = snapshot.fields.find((item) => item.key === key);
            const state = stateByKey.get(key);
            if (!input || !state) return;
            if (input.value_type === "list") {
              const original = snapshot.properties.find((property) => property.key === key);
              const originalValue = original?.origin === "catalog" ? original.value ?? null : null;
              if (JSON.stringify(state.value ?? null) !== JSON.stringify(originalValue)) {
                setMessage(`The app value for ${key} changed while this transition was open. Review it and try again.`);
                return;
              }
              const draft = transitionListDraft(transition, input, snapshot);
              writes.push({ key, value: draft.items.map((item) => item.value), expected_heads: state.heads });
              continue;
            }
            const value = transitionInputValue(transition, input);
            if (value === undefined) return;
            writes.push({ key, value, expected_heads: state.heads });
          }
          const written = await host.setAppProperties(entity, writes);
          recordApp(entity, writes.map((write, index) => ({
            key: write.key,
            before: stateByKey.get(write.key)!,
            value: write.value,
            written: written?.[index],
          })));
        }
      } catch (error) {
        setMessage(errorText(error));
      } finally {
        setBusy(false);
      }
      return;
    }
    if (field.storage === "app") {
      if (props.disabled() || busy()) return;
      setBusy(true);
      setMessage("");
      try {
        const entity = targetId(snapshot.target) ?? props.path;
        const state = await host.appProperty(entity, field.key);
        if (state.conflicted) {
          throw new Error("Resolve the competing app values before applying this transition.");
        }
        if (JSON.stringify(state.value ?? null) !== JSON.stringify(transition.from)) {
          setMessage("The app value changed while this transition was open. Review it and try again.");
          return;
        }
        const written = await host.setAppProperty(entity, field.key, transition.to, state.heads);
        recordApp(entity, [{ key: field.key, before: state, value: transition.to, written }]);
      } catch (error) {
        setMessage(errorText(error));
      } finally {
        setBusy(false);
      }
      return;
    }
    await writeField(field, current, transition.to, snapshot.target);
  }

  async function writeListItem(
    field: PropertyInspectorData["fields"][number],
    index: number,
    next: unknown,
    target: PropertyTarget,
    spec: ListItemControlSpec | null,
  ): Promise<boolean> {
    if (!spec || !listItemMatches(spec, next)) {
      setMessage("This value does not match the declared list item type.");
      return false;
    }
    // No snapshot means the note changed and this field is on its way out.
    if (!data() || props.disabled() || busy()) return false;
    setBusy(true);
    setMessage("");
    try {
      if (field.storage === "app") {
        const entity = targetId(target) ?? props.path;
        const state = await host.appProperty(entity, field.key);
        if (state.conflicted) throw new Error("Resolve the competing app values before editing this field.");
        if (!Array.isArray(state.value) || index > state.value.length) {
          throw new Error("The list changed while this item was being edited.");
        }
        const updated = [...state.value];
        if (index === updated.length) updated.push(next);
        else updated[index] = next;
        const written = await host.setAppProperty(entity, field.key, updated, state.heads);
        recordApp(entity, [{ key: field.key, before: state, value: updated, written }]);
        return true;
      }
      const patch: PropertyPatch = { kind: "set_list_item", value: { index, value: next } };
      const applied = await props.applyMarkdownPatch(target, field.key, patch, data()!.revision);
      if (!applied) setMessage("The note or its draft changed while this edit was prepared. Try the edit again.");
      return applied;
    } catch (error) {
      setMessage(errorText(error));
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function removeListItem(
    field: PropertyInspectorData["fields"][number],
    index: number,
    target: PropertyTarget,
  ): Promise<boolean> {
    // No snapshot means the note changed and this field is on its way out.
    if (!data() || props.disabled() || busy()) return false;
    setBusy(true);
    setMessage("");
    try {
      if (field.storage === "app") {
        const entity = targetId(target) ?? props.path;
        const state = await host.appProperty(entity, field.key);
        if (state.conflicted) throw new Error("Resolve the competing app values before editing this field.");
        if (!Array.isArray(state.value) || index >= state.value.length) {
          throw new Error("The list changed while this item was being removed.");
        }
        const updated = [...state.value];
        updated.splice(index, 1);
        const written = await host.setAppProperty(entity, field.key, updated, state.heads);
        recordApp(entity, [{ key: field.key, before: state, value: updated, written }]);
        return true;
      }
      const patch: PropertyPatch = { kind: "remove_list_item", value: index };
      const applied = await props.applyMarkdownPatch(target, field.key, patch, data()!.revision);
      if (!applied) setMessage("The note or its draft changed while this edit was prepared. Try the edit again.");
      return applied;
    } catch (error) {
      setMessage(errorText(error));
      return false;
    } finally {
      setBusy(false);
    }
  }

  async function addField(key: string) {
    const snapshot = data();
    const field = snapshot?.fields.find((item) => item.key === key);
    if (!snapshot || !field) return;
    const inherited = snapshot.properties.find((property) => property.key === key);
    const initial = inherited?.value ?? (field.value_type === "list" ? [] : null);
    await writeField(field, undefined, initial, snapshot.target);
  }

  /** Adds a key that no type declares. The value already has the type the person chose in the form. */
  async function addAnyProperty(key: string, value: unknown): Promise<boolean> {
    const snapshot = data();
    if (!snapshot) return false;
    const field = untypedField({ key } as EffectiveProperty);
    return writeField(field, undefined, value, snapshot.target);
  }

  async function transferField(field: PropertyInspectorData["fields"][number], from: "app" | "markdown") {
    const snapshot = data();
    if (!snapshot || props.disabled() || busy()) return;
    const entity = targetId(snapshot.target) ?? props.path;
    setBusy(true);
    setMessage("");
    try {
      const state = await host.appProperty(entity, field.key);
      const outcome = props.moveProperty
        ? await props.moveProperty({
          source_path: props.path,
          source_revision: snapshot.revision,
          source_target: snapshot.target,
          source_storage: from,
          source_app_revision: from === "app" ? state.heads : null,
          destination_path: props.path,
          destination_revision: snapshot.revision,
          destination_target: snapshot.target,
          destination_storage: from === "app" ? "markdown" : "app",
          destination_app_revision: from === "app" ? null : state.heads,
          key: field.key,
        })
        : from === "app"
          ? await host.propertyPromote(props.path, snapshot.revision, snapshot.target, field.key, state.heads)
          : await host.propertyDemote(props.path, snapshot.revision, snapshot.target, field.key, state.heads);
      if (outcome.outcome === "conflict") setMessage("The note changed on disk. Reload it before moving this property.");
    } catch (error) {
      setMessage(errorText(error));
    } finally {
      setBusy(false);
    }
  }

  function overrideField(property: EffectiveProperty): PropertyInspectorData["fields"][number] | undefined {
    const snapshot = data();
    if (!snapshot || (property.value === null && property.origin !== "default") || property.conflicted) return;
    const field = snapshot.fields.find((item) => item.key === property.key);
    if (property.origin === "default" && field && !fieldPlacementFits(field, snapshot.target)) return;
    if (field || property.origin === "catalog") return field;
    return untypedField(property);
  }

  function commitSlot(
    field: PropertyInspectorData["fields"][number],
    raw: string,
    target: PropertyTarget,
  ) {
    if (raw === "" || field.value_type === "list" || props.disabled() || busy()) return;
    const next = field.value_type === "number" ? Number(raw) : raw;
    void writeField(field, undefined, next, target);
  }

  function slotControl(field: PropertyInspectorData["fields"][number], target: PropertyTarget) {
    if (field.value_type === "list") return listSlotControl(field, target);
    const disabled = () => props.disabled() || busy();
    const draft = () => slotDrafts()[field.key] ?? "";
    const setDraft = (raw: string) => setSlotDrafts((drafts) => ({ ...drafts, [field.key]: raw }));
    const leave = (event: FocusEvent & { currentTarget: HTMLInputElement | HTMLSelectElement }) => {
      commitSlot(field, event.currentTarget.value, target);
    };
    const enter = (event: KeyboardEvent & { currentTarget: HTMLInputElement | HTMLSelectElement }) => {
      if (event.key === "Enter") {
        event.preventDefault();
        event.currentTarget.blur();
      }
    };
    if (field.value_type === "link" || field.relation_cardinality === "one") {
      return (
        <NoteLinkPicker
          path={props.path}
          field={field.key}
          value=""
          label={field.key}
          inputId={propertyLinkInputId(field.key)}
          disabled={disabled()}
          openOnEmpty
          onChoose={(value) => writeField(field, undefined, value, target)}
        />
      );
    }
    if (field.enum_values.length) {
      return (
        <select
          class="property-inspector-control"
          aria-label={field.key}
          data-empty-slot="true"
          value={draft()}
          disabled={disabled()}
          onChange={(event) => setDraft(event.currentTarget.value)}
          onBlur={(event) => {
            const index = Number(event.currentTarget.value);
            if (event.currentTarget.value !== "" && Number.isInteger(index) && field.enum_values[index] !== undefined) {
              void writeField(field, undefined, field.enum_values[index], target);
            }
          }}
          onKeyDown={enter}
        >
          <option value="">Choose…</option>
          <For each={field.enum_values}>{(option, index) => <option value={String(index())}>{textValue(option)}</option>}</For>
        </select>
      );
    }
    if (field.value_type === "boolean") {
      return (
        <select
          class="property-inspector-control"
          aria-label={field.key}
          data-empty-slot="true"
          value={draft()}
          disabled={disabled()}
          onChange={(event) => setDraft(event.currentTarget.value)}
          onBlur={(event) => {
            if (event.currentTarget.value !== "") {
              void writeField(field, undefined, event.currentTarget.value === "true", target);
            }
          }}
          onKeyDown={enter}
        >
          <option value="">Choose…</option>
          <option value="true">True</option>
          <option value="false">False</option>
        </select>
      );
    }
    const type = field.value_type === "number" ? "number" : field.value_type === "date" ? "date" : field.value_type === "datetime" ? "datetime-local" : "text";
    return (
      <input
        class="property-inspector-control"
        type={type}
        aria-label={field.key}
        data-empty-slot="true"
        value={draft()}
        min={field.minimum ?? undefined}
        max={field.maximum ?? undefined}
        disabled={disabled()}
        onInput={(event) => setDraft(event.currentTarget.value)}
        onBlur={leave}
        onKeyDown={enter}
      />
    );
  }

  function listItemControl(
    field: PropertyInspectorData["fields"][number],
    spec: ListItemControlSpec,
    item: unknown,
    index: number,
    draft: boolean,
    commit: (value: unknown) => Promise<boolean>,
    draftKeyPrefix?: string,
    onDraftSaved?: () => void,
  ) {
    const label = `${field.key}${draftKeyPrefix ? " transition input" : ""} item ${index + 1}`;
    const disabled = () => props.disabled() || busy() || field.storage === "app" && data()?.properties.find((property) => property.key === field.key)?.conflicted === true;
    const valueKey = draftKeyPrefix ?? `${field.key}:${index}`;
    const finishDraft = (saved: boolean) => {
      if (!saved && !draft) setListDraftValues(({ [valueKey]: _refused, ...values }) => values);
      if (!saved || !draft) return;
      if (onDraftSaved) onDraftSaved();
      else setAddingListItems((values) => ({ ...values, [field.key]: false }));
    };
    const currentText = () => listDraftValues()[valueKey] ?? (draft ? "" : textValue(item));
    const input = (event: InputEvent & { currentTarget: HTMLInputElement }) => {
      setListDraftValues((values) => ({ ...values, [valueKey]: event.currentTarget.value }));
    };
    const commitTyped = (raw: string) => {
      if (raw === "") return;
      const next: unknown = spec.kind === "number" || spec.kind === "integer" ? Number(raw) : raw;
      if (!listItemMatches(spec, next)) return;
      if (!draft && JSON.stringify(next) === JSON.stringify(item)) return;
      void commit(next).then(finishDraft);
    };
    const enter = (event: KeyboardEvent & { currentTarget: HTMLInputElement }) => {
      if (event.key === "Enter") {
        event.preventDefault();
        event.currentTarget.blur();
      }
    };

    if (spec.kind === "enum") {
      return (
        <select
          class="property-inspector-control"
          aria-label={label}
          data-empty-slot={draft ? "true" : undefined}
          value={draft ? "" : String(spec.enumValues?.findIndex((option) => JSON.stringify(option) === JSON.stringify(item)) ?? -1)}
          disabled={disabled()}
          onChange={(event) => {
            const selected = Number(event.currentTarget.value);
            const next = spec.enumValues?.[selected];
            if (event.currentTarget.value === "" || next === undefined) return;
            void commit(next).then(finishDraft);
          }}
        >
          <Show when={draft}><option value="">Choose…</option></Show>
          <For each={spec.enumValues}>{(option, optionIndex) => <option value={String(optionIndex())}>{textValue(option)}</option>}</For>
        </select>
      );
    }

    if (spec.kind === "boolean") {
      if (draft) {
        return (
          <select
            class="property-inspector-control"
            aria-label={label}
            data-empty-slot="true"
            value=""
            disabled={disabled()}
            onChange={(event) => {
              if (event.currentTarget.value === "") return;
              void commit(event.currentTarget.value === "true").then(finishDraft);
            }}
          >
            <option value="">Choose…</option>
            <option value="true">True</option>
            <option value="false">False</option>
          </select>
        );
      }
      return (
        <input
          class="property-inspector-control"
          type="checkbox"
          aria-label={label}
          checked={item === true}
          disabled={disabled()}
          onChange={(event) => void commit(event.currentTarget.checked)}
        />
      );
    }

    if (spec.kind === "link") {
      return (
        <NoteLinkPicker
          path={props.path}
          field={field.key}
          value={draft ? "" : typeof item === "string" ? item : ""}
          label={label}
          inputId={propertyLinkInputId(field.key, draftKeyPrefix ?? String(index))}
          disabled={disabled()}
          openOnEmpty={draft}
          suggestionLimit={draft ? 200 : undefined}
          onChoose={(next) => commit(next).then((saved) => {
            finishDraft(saved);
            return saved;
          })}
        />
      );
    }

    const type = spec.kind === "date" ? "date"
      : spec.kind === "number" || spec.kind === "integer" ? "number"
        : "text";
    return (
      <input
        class="property-inspector-control"
        type={type}
        aria-label={label}
        data-empty-slot={draft ? "true" : undefined}
        value={currentText()}
        min={spec.minimum}
        max={spec.maximum}
        step={spec.kind === "integer" ? 1 : spec.kind === "number" ? "any" : undefined}
        disabled={disabled()}
        onInput={input}
        onChange={(event) => {
          if (!draft && (spec.kind === "number" || spec.kind === "integer" || spec.kind === "date")) {
            commitTyped(event.currentTarget.value);
          }
        }}
        onBlur={(event) => {
          if (draft || spec.kind === "text") commitTyped(event.currentTarget.value);
          // Left empty, the box for a new item goes away.
          if (draft && !draftKeyPrefix && event.currentTarget.value === "") setAddingListItems((values) => ({ ...values, [field.key]: false }));
        }}
        onKeyDown={enter}
      />
    );
  }

  function listSlotControl(field: PropertyInspectorData["fields"][number], target: PropertyTarget) {
    const spec = listItemControlSpec(field) ?? undeclaredItemSpec(field, []);
    if (!spec) {
      return (
        <div class="property-inspector-list-readonly">
          <span>This list can only be edited as YAML.</span>
          <button class="property-inspector-transfer" onClick={() => props.onEditInSource?.()}>Edit YAML</button>
        </div>
      );
    }
    return listItemControl(field, spec, null, 0, true, async (next) =>
      writeField(field, undefined, [next], target));
  }

  function listControl(
    field: PropertyInspectorData["fields"][number],
    value: EffectiveProperty | undefined,
    target: PropertyTarget,
  ) {
    const current = value?.value;
    const items = Array.isArray(current) ? current : [];
    const spec = listItemControlSpec(field) ?? undeclaredItemSpec(field, items);
    const readOnly = !spec || !Array.isArray(current) || items.some((item) => !listItemMatches(spec, item));
    if (readOnly) {
      return (
        <div class="property-inspector-list-readonly" aria-label={`${field.key} read-only list`}>
          <ul>
            <For each={items}>{(item) => <li>{item === null ? "Empty" : typeof item === "object" ? "Unsupported value" : textValue(item)}</li>}</For>
          </ul>
          <span>This list can only be edited as YAML.</span>
          <button class="property-inspector-transfer" onClick={() => props.onEditInSource?.()}>Edit YAML</button>
        </div>
      );
    }
    const typedSpec = spec!;
    return (
      <div class="property-inspector-list-editor" aria-label={`${field.key} list items`}>
        <For each={items}>{(item, index) => (
          <div
            class="property-inspector-list-item"
            data-text={plainLinks(textValue(item))}
            onInput={({ currentTarget: tag, target: input }) => { tag.dataset.text = (input as HTMLInputElement).value; }}
          >
            {listItemControl(
              field,
              typedSpec,
              item,
              index(),
              false,
              (next) => writeListItem(field, index(), next, target, typedSpec),
            )}
            <button
              class="property-inspector-remove-item"
              type="button"
              aria-label={`Remove ${field.key} item ${index() + 1}`}
              disabled={props.disabled() || busy()}
              onClick={() => void removeListItem(field, index(), target)}
            ><CloseIcon aria-hidden="true" /></button>
          </div>
        )}</For>
        <Show when={addingListItems()[field.key]}>
          {listItemControl(field, typedSpec, null, items.length, true, async (next) =>
            value ? writeListItem(field, items.length, next, target, typedSpec)
              : writeField(field, undefined, [next], target))}
        </Show>
        <button
          class="property-inspector-add-item"
          type="button"
          disabled={props.disabled() || busy()}
          aria-label={`Add to ${field.key}`}
          title={`Add to ${field.key}`}
          onClick={({ currentTarget: button }) => {
            setAddingListItems((values) => ({ ...values, [field.key]: true }));
            button.parentElement?.querySelector<HTMLElement>('[data-empty-slot="true"]')?.focus();
          }}
        ><PlusIcon aria-hidden="true" /></button>
      </div>
    );
  }

  /** Tooltip for a property key: the key, plus why its value is conflicted when it is. */
  function conflictTitle(key: string, value: EffectiveProperty | undefined) {
    if (!value?.conflicted) return key;
    const why = value.conflict_kind === "duplicate" ? "set more than once in this scope"
      : value.conflict_kind === "storage" ? "set in both the note and the app"
      : value.conflict_kind === "catalog_heads" ? "app values from different devices disagree"
      : "in conflict";
    return `${key} (conflict: ${why})`;
  }

  /** Built once per row: `value` is read inside the attributes, so the element stays. */
  function control(field: PropertyInspectorData["fields"][number], value: () => EffectiveProperty | undefined, slot = false) {
    const snapshot = data();
    if (!snapshot) return null;
    if (slot) return slotControl(field, snapshot.target);
    const current = createMemo(() => value()?.value ?? null);
    const disabled = () => props.disabled() || busy() || field.storage === "app" && value()?.conflicted === true;
    const change = (next: unknown) => writeField(field, value(), next, snapshot.target);
    /** A refused write must not leave the control showing what was not saved. */
    const save = (next: unknown, restore: () => void) => void change(next).then((saved) => { if (!saved) restore(); });
    const enumIndex = () => String(field.enum_values.findIndex((option) => JSON.stringify(option) === JSON.stringify(current())));
    const label = field.key;

    if (field.value_type === "list") return listControl(field, value(), snapshot.target);

    if (field.value_type === "link" || field.relation_cardinality === "one") {
      return (
        <NoteLinkPicker
          path={props.path}
          field={field.key}
          value={textValue(current())}
          label={field.key}
          inputId={propertyLinkInputId(field.key)}
          disabled={disabled()}
          onChoose={change}
        />
      );
    }

    if (
      field.widget === "rating" &&
      field.value_type === "number" &&
      field.minimum !== null &&
      field.maximum !== null &&
      Number.isSafeInteger(field.minimum) &&
      Number.isSafeInteger(field.maximum) &&
      field.maximum > field.minimum
    ) {
      return (
        <div class="property-inspector-rating">
          <input
            class="property-inspector-control"
            type="range"
            aria-label={label}
            aria-valuetext={current() === null ? "Unset" : `${textValue(current())} of ${field.maximum}`}
            value={current() === null ? field.minimum! : textValue(current())}
            min={field.minimum}
            max={field.maximum}
            step={1}
            disabled={disabled()}
            onChange={({ currentTarget: input }) => save(Number(input.value), () => { input.value = textValue(current() ?? field.minimum); })}
          />
          <output aria-label={`${label} value`}>{current() === null ? "Unset" : textValue(current())}</output>
        </div>
      );
    }

    if (field.enum_values.length) {
      return (
        <select
          class="property-inspector-control"
          aria-label={label}
          value={enumIndex()}
          disabled={disabled()}
          onChange={({ currentTarget: select }) => {
            const index = Number(select.value);
            if (index >= 0) save(field.enum_values[index], () => { select.value = enumIndex(); });
          }}
        >
          <option value="-1">Choose…</option>
          <For each={field.enum_values}>{(option, index) => <option value={String(index())}>{textValue(option)}</option>}</For>
        </select>
      );
    }

    if (field.value_type === "boolean") {
      return <input class="property-inspector-control" type="checkbox" aria-label={label} checked={current() === true} disabled={disabled()} onChange={({ currentTarget: box }) => save(box.checked, () => { box.checked = current() === true; })} />;
    }

    const type = field.value_type === "number" ? "number" : field.value_type === "date" ? "date" : field.value_type === "datetime" ? "datetime-local" : "text";
    return (
      <input
        class="property-inspector-control"
        type={type}
        aria-label={label}
        value={textValue(current())}
        min={field.minimum ?? undefined}
        max={field.maximum ?? undefined}
        disabled={disabled()}
        onChange={({ currentTarget: input }) => {
          const next = field.value_type === "number" ? (input.value === "" ? null : Number(input.value)) : input.value;
          save(next, () => { input.value = textValue(current()); });
        }}
      />
    );
  }

  const crumbs = kept(() => data()?.breadcrumb ?? []);
  const inherited = kept(indirectRows);

  const DefineButton = (rowProps: { name: string; value: EffectiveProperty | undefined }) => (
    <Show when={props.onDefineRelation && holdsLink(rowProps.value)}>
      <button
        type="button"
        class="property-inspector-transfer property-inspector-define"
        aria-label={`Define ${rowProps.name}`}
        onClick={() => props.onDefineRelation?.(rowProps.name)}
      >Define</button>
    </Show>
  );

  return (
    <section class="property-inspector" aria-label="Property inspector">
      <header class="property-inspector-head">
        <nav aria-label="Property scope">
          <Show when={data()} fallback={<span class="property-inspector-muted">{loaded.loading ? "Loading…" : "Unavailable"}</span>}>
            {(snapshot) => (
              <For each={crumbs()}>{(crumb, index) => (
                <>
                  {index() > 0 && <span aria-hidden="true"> / </span>}
                  <button
                    class="property-inspector-crumb"
                    aria-current={JSON.stringify(crumb.target) === JSON.stringify(snapshot().target) ? "location" : undefined}
                    onClick={() => setSelectedTarget(crumb.target)}
                  >{crumb.label}</button>
                </>
              )}</For>
            )}
          </Show>
        </nav>
      </header>

      <Show when={data()} fallback={loaded.loading ? props.waiting?.() : undefined}>
        {(snapshot) => (
          <>
            <Show when={directRows().some((row) => row.slot)}>
              <button
                class="property-inspector-fill"
                aria-label="Fill in properties"
                onClick={(event) => event.currentTarget.closest(".property-inspector")?.querySelector<HTMLElement>('[data-empty-slot="true"]')?.focus()}
              >Fill in properties</button>
            </Show>
            <div class="property-inspector-list">
              <For each={[...rows().keys()]}>{(id) => {
                let last = rows().get(id)!;
                const row = () => (last = rows().get(id) ?? last);
                const value = () => row().value;
                const { field, slot, readonly } = last;
                let element!: HTMLDivElement;
                onCleanup(() => {
                  // A focused field fires change and blur as it is removed; neither may save.
                  for (const type of ["change", "blur"]) element.addEventListener(type, (event) => event.stopPropagation(), true);
                  setListDraftValues((values) => Object.fromEntries(Object.entries(values).filter(([key]) => !key.startsWith(`${field.key}:`))));
                });
                const body = readonly
                  ? <span class="property-inspector-value" title={textValue(value()?.value)}>{plainLinks(textValue(value()?.value))}</span>
                  : control(field, value, slot);
                return (
                  <div ref={element} class="property-inspector-row" data-origin={value()?.origin ?? (slot ? "empty" : undefined)} data-conflict={value()?.conflicted ? (value()!.conflict_kind ?? "unknown") : undefined}>
                    <span class="property-inspector-key" title={conflictTitle(field.key, value())}>{field.key}</span>
                    {body}
                    <DefineButton name={field.key} value={value()} />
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
              }}</For>
            </div>

            <Show when={availableTransitions(snapshot()).length > 0}>
              <section class="property-inspector-transitions" aria-label="Property transitions">
                <h3>Transitions</h3>
                <For each={availableTransitions(snapshot())}>{(transition, index) => (
                  <div class="property-inspector-transition">
                    <button
                      type="button"
                      class="property-inspector-transition-action"
                      aria-label={`Set ${transition.field} to ${textValue(transition.to)}`}
                      disabled={props.disabled() || busy() || transitionIssue(transition, snapshot()) !== undefined}
                      aria-describedby={transitionIssue(transition, snapshot()) !== undefined
                        ? `property-transition-note-${index()}` : undefined}
                      onClick={() => void applyTransition(transition, snapshot())}
                    >{transition.field}: {textValue(transition.from)} → {textValue(transition.to)}</button>
                    <For each={transition.require_input}>{(key) => {
                      const field = snapshot().fields.find((item) => item.key === key);
                      return field ? (
                        <label class="property-inspector-transition-input">
                          <span>{field.key}</span>
                          <TransitionInputControl transition={transition} field={field} snapshot={snapshot()} />
                        </label>
                      ) : null;
                    }}</For>
                    <Show when={transitionIssue(transition, snapshot())}>
                      <span id={`property-transition-note-${index()}`} role="status">
                        {transitionIssue(transition, snapshot())}
                      </span>
                    </Show>
                  </div>
                )}</For>
              </section>
            </Show>

            <Show when={propertyDiagnostics().length > 0}>
              <ul class="property-inspector-diagnostics" aria-label="Property value diagnostics">
                <For each={propertyDiagnostics()}>{({ key, diagnostic }) => (
                  <li data-severity={diagnostic.severity ?? "unknown"}>
                    <span class="property-inspector-severity">{diagnosticSeverityLabel(diagnostic.severity)}</span>
                    <span class="property-inspector-key">{key}</span>
                    <span>{diagnostic.message}</span>
                  </li>
                )}</For>
              </ul>
            </Show>

            <Show when={indirectRows().length > 0}>
              <details class="property-inspector-inherited" open={!props.compact && inherited().length <= 5}>
                <summary>From elsewhere <span class="property-inspector-count">{indirectRows().length}</span></summary>
                <div class="property-inspector-list-inherited">
                <For each={inherited()}>{(property) => (
                  <div class="property-inspector-row" data-origin={property.origin}>
                    <span class="property-inspector-key" title={property.key}>{property.key}</span>
                    <span class={`property-inspector-value${property.origin === "default" ? " property-inspector-muted" : ""}`} title={textValue(property.value)}>
                      {plainLinks(textValue(property.value))}
                    </span>
                    <span class="property-inspector-foot">
                    <span class="property-inspector-source">
                      {combined(snapshot(), property) ? "Combined" : sourceLabel(property, snapshot())}
                      {property.inheritance_depth > 0 && `, ${property.inheritance_depth} ${property.inheritance_depth === 1 ? "level" : "levels"} up`}
                    </span>
                    <Show when={!localValue(snapshot(), property.key) && overrideField(property)}>
                      {(field) => (
                        <button
                          class="property-inspector-transfer"
                          aria-label={property.origin === "default" ? `Set ${property.key} value` : `Override ${property.key} here`}
                          disabled={props.disabled() || busy()}
                          onClick={() => void writeField(field(), property, property.value, snapshot().target)}
                        >{property.origin === "default" ? "Set value" : "Override here"}</button>
                      )}
                    </Show>
                    </span>
                    <DefineButton name={property.key} value={property} />
                  </div>
                )}</For>
                </div>
              </details>
            </Show>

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
                  disabled={props.disabled() || busy()}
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
              <Show keyed when={`${props.path}\n${targetId(snapshot().target) ?? ""}`}>
                <AddPropertyForm
                  existing={[...snapshot().fields.map((field) => field.key), ...snapshot().properties.map((property) => property.key)]}
                  disabled={props.disabled() || busy()}
                  onAdd={addAnyProperty}
                />
              </Show>
            </details>

            <Show when={ruleFailures().length > 0}>
              <details class="property-inspector-inherited property-inspector-computed-failures">
                <summary>Computed rule warnings ({ruleFailures().length})</summary>
                <ul aria-label="Computed rule warnings">
                  <For each={ruleFailures()}>{({ key, diagnostic }) => (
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

            <Show when={snapshot().diagnostics.length > 0}>
              <ul class="property-inspector-diagnostics" aria-label="Property diagnostics">
                <For each={snapshot().diagnostics}>{(diagnostic) => <li>{diagnostic.message}</li>}</For>
              </ul>
            </Show>
          </>
        )}
      </Show>
      <Show when={reply()?.error || message()}>{(text) => <p class="property-inspector-message" role="status">{text()}</p>}</Show>
    </section>
  );
}
