import { createMemo, For, Show, type JSX, type Setter } from "solid-js";
import type { EffectiveProperty, PropertyInspector as PropertyInspectorData, PropertyTarget } from "../../../host";
import { CloseIcon, PlusIcon } from "../../icons";
import { plainLinks } from "../properties";
import { isCalendarDate, propertyValue } from "../AddPropertyForm";
import { controlGap, isDateTime, listItemControlSpec, listItemMatches, propertyLinkInputId, severalLines, textValue, undeclaredItemSpec, type ListItemControlSpec } from "./model";
import { NoteLinkPicker } from "./NoteLinkPicker";
import { createKeepPlace } from "./keepPlace";
import type { Inspector } from "./types";
import type { Writes } from "./writes";

/** What a person has typed into a control and not yet saved. */
export interface ControlDrafts {
  slotDrafts: () => Record<string, string>;
  setSlotDrafts: Setter<Record<string, string>>;
  addingListItems: () => Record<string, boolean>;
  setAddingListItems: Setter<Record<string, boolean>>;
  listDraftValues: () => Record<string, string>;
  setListDraftValues: Setter<Record<string, string>>;
}

/** The number in a box, read as the add form reads one. */
export function numberIn(raw: string): number | undefined {
  const read = propertyValue("number", raw);
  return read.ok ? read.value as number : undefined;
}

/** A date box with a part missing reports an empty value, which is not the same as cleared. */
const incomplete = (input: HTMLInputElement) => input.validity?.badInput === true;

type Box = HTMLInputElement | HTMLSelectElement;

/** The box for a property with no value yet: its choices by index, True or False, or a typed one. */
export function emptyControl(field: PropertyInspectorData["fields"][number], box: {
  label: string;
  value: () => string;
  disabled: () => boolean;
  onInput: (raw: string) => void;
  /** Saves what is in the box. It then saves on leaving it and on Enter. */
  save?: (event: { currentTarget: Box }) => void;
}) {
  const slot = box.save ? "true" : undefined;
  /** Enter saves and keeps the focus where it is. */
  const enter = (event: KeyboardEvent & { currentTarget: Box }) => {
    if (event.key !== "Enter" || !box.save) return;
    event.preventDefault();
    box.save(event);
  };
  if (field.enum_values.length || field.value_type === "boolean") {
    return (
      <select
        class="property-inspector-control"
        aria-label={box.label}
        data-empty-slot={slot}
        value={box.value()}
        disabled={box.disabled()}
        onChange={(event) => box.onInput(event.currentTarget.value)}
        onBlur={(event) => box.save?.(event)}
        onKeyDown={enter}
      >
        <option value="">Choose…</option>
        <Show when={field.enum_values.length} fallback={<><option value="true">True</option><option value="false">False</option></>}>
          <For each={field.enum_values}>{(option, index) => <option value={String(index())}>{textValue(option)}</option>}</For>
        </Show>
      </select>
    );
  }
  // A number box hides text it cannot read, so numbers are typed into a text box.
  const type = field.value_type === "date" ? "date" : field.value_type === "datetime" ? "datetime-local" : "text";
  return (
    <input
      class="property-inspector-control"
      type={type}
      inputMode={field.value_type === "number" ? "decimal" : undefined}
      aria-label={box.label}
      data-empty-slot={slot}
      value={box.value()}
      min={field.minimum ?? undefined}
      max={field.maximum ?? undefined}
      disabled={box.disabled()}
      onInput={(event) => box.onInput(event.currentTarget.value)}
      onBlur={(event) => box.save?.(event)}
      onKeyDown={enter}
    />
  );
}

/** What a choice in `emptyControl` stands for, or undefined while none is made. */
export function chosenValue(field: PropertyInspectorData["fields"][number], raw: string): unknown {
  if (raw === "") return undefined;
  return field.enum_values.length ? field.enum_values[Number(raw)] : raw === "true";
}

/** The control for each value type, for a property that is set, empty, or a list. */
export function createFieldControls(inspector: Inspector, writes: Writes, drafts: ControlDrafts) {
  const { props, data, setMessage } = inspector;
  const { writeField, writeListItem, removeListItem } = writes;
  const { slotDrafts, setSlotDrafts, addingListItems, setAddingListItems, listDraftValues, setListDraftValues } = drafts;

  const place = createKeepPlace(setListDraftValues);

  const notSaved = (key: string, why: string) => setMessage(`${key} was not saved: ${why}`);
  const notANumber = (key: string, raw: string) => notSaved(key, `“${raw}” is not a number.`);

  function commitSlot(
    field: PropertyInspectorData["fields"][number],
    input: HTMLInputElement,
    target: PropertyTarget,
  ) {
    const raw = input.value;
    if (field.value_type === "list" || props.disabled()) return;
    if (incomplete(input)) return void notSaved(field.key, "the date is not complete.");
    if (raw === "") return;
    const next = field.value_type === "number" ? numberIn(raw) : raw;
    if (next === undefined) return void notANumber(field.key, raw);
    place.commitOnce(input, () => writeField(field, undefined, next, target));
  }

  function slotControl(field: PropertyInspectorData["fields"][number], target: PropertyTarget) {
    if (field.value_type === "list") return listSlotControl(field, target);
    if (field.value_type === "link" || field.relation_cardinality === "one") {
      return (
        <NoteLinkPicker
          path={props.path}
          field={field.key}
          value=""
          label={field.key}
          inputId={propertyLinkInputId(field.key)}
          disabled={props.disabled()}
          openOnEmpty
          onChoose={(value) => writeField(field, undefined, value, target)}
          onUnsaved={(why) => notSaved(field.key, why)}
        />
      );
    }
    return emptyControl(field, {
      label: field.key,
      value: () => slotDrafts()[field.key] ?? "",
      disabled: () => props.disabled(),
      onInput: (raw) => setSlotDrafts((drafts) => ({ ...drafts, [field.key]: raw })),
      save: ({ currentTarget: box }) => {
        if (box instanceof HTMLInputElement) return commitSlot(field, box, target);
        const next = chosenValue(field, box.value);
        if (next !== undefined) place.commitOnce(box, () => writeField(field, undefined, next, target));
      },
    });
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
    const disabled = () => props.disabled() || field.storage === "app" && data()?.properties.find((property) => property.key === field.key)?.conflicted === true;
    const valueKey = draftKeyPrefix ?? `${field.key}:${draft ? "new" : index}`;
    const finishDraft = (saved: boolean) => {
      if (!saved && !draft) setListDraftValues(({ [valueKey]: _refused, ...values }) => values);
      if (!saved || !draft) return;
      if (onDraftSaved) return onDraftSaved();
      // The box for the new item goes, unless the next one is being typed there. The button that opens another takes its focus.
      const box = document.activeElement;
      if (box?.hasAttribute("data-empty-slot") && box.getAttribute("aria-label")?.startsWith(`${field.key} item `)) {
        if (place.unsentItem(box)) return;
        box.closest(".property-inspector-list-editor")?.querySelector<HTMLElement>(".property-inspector-add-item")?.focus();
      }
      setListDraftValues(({ [valueKey]: _saved, ...values }) => values);
      setAddingListItems((values) => ({ ...values, [field.key]: false }));
    };
    const currentText = () => listDraftValues()[valueKey] ?? (draft ? "" : textValue(item));
    const input = (event: InputEvent & { currentTarget: HTMLInputElement }) => {
      place.typing(event.currentTarget, valueKey);
      setListDraftValues((values) => ({ ...values, [valueKey]: event.currentTarget.value }));
    };
    const numeric = spec.kind === "number" || spec.kind === "integer";
    const commitTyped = (box: HTMLInputElement) => {
      const raw = box.value;
      if (incomplete(box)) return void notSaved(field.key, "the date is not complete.");
      if (raw === "") return;
      const next: unknown = numeric ? numberIn(raw) : raw;
      if (!listItemMatches(spec, next)) {
        if (!numeric) return;
        if (next === undefined) notANumber(field.key, raw);
        else notSaved(field.key, `“${raw}” is not a whole number.`);
        // A box for a saved item shows that item again; a box for a new one keeps the text.
        if (draft) return;
        setListDraftValues(({ [valueKey]: _refused, ...values }) => values);
        box.value = textValue(item);
        return;
      }
      if (!draft && JSON.stringify(next) === JSON.stringify(item)) return;
      place.commitOnce(box, () => commit(next).then((saved) => {
        finishDraft(saved);
        return saved;
      }));
    };
    const enter = (event: KeyboardEvent & { currentTarget: HTMLInputElement }) => {
      if (event.key === "Enter") {
        event.preventDefault();
        if (draftKeyPrefix) event.currentTarget.blur();
        else commitTyped(event.currentTarget);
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
          onUnsaved={(why) => notSaved(field.key, why)}
          suggestionLimit={draft ? 200 : undefined}
          onChoose={(next) => commit(next).then((saved) => {
            finishDraft(saved);
            return saved;
          })}
        />
      );
    }

    return (
      <input
        class="property-inspector-control"
        type={spec.kind === "date" ? "date" : "text"}
        inputMode={numeric ? "decimal" : undefined}
        aria-label={label}
        data-empty-slot={draft ? "true" : undefined}
        value={currentText()}
        disabled={disabled()}
        onInput={input}
        onChange={(event) => {
          if (!draft && (numeric || spec.kind === "date")) commitTyped(event.currentTarget);
        }}
        onBlur={(event) => {
          if (draft || spec.kind === "text") commitTyped(event.currentTarget);
          // Left empty, the box for a new item goes away.
          if (draft && !draftKeyPrefix && event.currentTarget.value === "" && !incomplete(event.currentTarget)) setAddingListItems((values) => ({ ...values, [field.key]: false }));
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
      const shown = (item: unknown) => item === null ? "Empty" : typeof item === "object" ? "Unsupported value" : textValue(item);
      // A list field may hold one value, or a block of text, that is not a list at all.
      const single = current !== null && current !== undefined && !Array.isArray(current);
      return (
        <div class="property-inspector-list-readonly" aria-label={`${field.key} read-only list`}>
          <Show when={single} fallback={<ul><For each={items}>{(item) => <li>{shown(item)}</li>}</For></ul>}>
            <span class="property-inspector-multiline">{shown(current)}</span>
            <span>Not a list.</span>
          </Show>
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
              (next) => writeListItem(field, index(), next, target, typedSpec, items),
            )}
            <button
              class="property-inspector-remove-item"
              type="button"
              aria-label={`Remove ${field.key} item ${index() + 1}`}
              disabled={props.disabled()}
              onClick={() => void removeListItem(field, index(), target, items)}
            ><CloseIcon aria-hidden="true" /></button>
          </div>
        )}</For>
        <Show when={addingListItems()[field.key]}>
          {listItemControl(field, typedSpec, null, items.length, true, async (next) =>
            value ? writeListItem(field, items.length, next, target, typedSpec, items)
              : writeField(field, undefined, [next], target))}
        </Show>
        <button
          class="property-inspector-add-item"
          type="button"
          disabled={props.disabled()}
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

  /** Built once per row: `value` is read inside the attributes, so the element stays. */
  function control(field: PropertyInspectorData["fields"][number], value: () => EffectiveProperty | undefined, slot = false) {
    const snapshot = data();
    if (!snapshot) return null;
    if (slot) return slotControl(field, snapshot.target);
    const current = createMemo(() => value()?.value ?? null);
    const disabled = () => props.disabled() || field.storage === "app" && value()?.conflicted === true;
    const change = (next: unknown) => writeField(field, value(), next, snapshot.target);
    /** A refused write must not leave the control showing what was not saved. */
    const save = (next: unknown, restore: () => void) => void change(next).then((saved) => { if (!saved) restore(); });
    const enumIndex = () => String(field.enum_values.findIndex((option) => JSON.stringify(option) === JSON.stringify(current())));
    const label = field.key;

    if (field.value_type === "list") return listControl(field, value(), snapshot.target);

    // A row is rebuilt when its value gains or loses lines (`severalLines` is part of its key).
    if (severalLines(current())) {
      return (
        <div class="property-inspector-list-readonly">
          <span class="property-inspector-multiline">{textValue(current())}</span>
          <span>Text on several lines can only be edited as YAML.</span>
          <button class="property-inspector-transfer" onClick={() => props.onEditInSource?.()}>Edit YAML</button>
        </div>
      );
    }

    // A row is rebuilt when this changes (it is part of the row's key).
    const gap = controlGap(field, current());
    /** The control beside what is wrong with the stored value, which stays until it is changed. */
    const marked = (element: JSX.Element) => gap ? (
      <div class="property-inspector-stored">
        {element}
        <span class="property-inspector-invalid">{gap}</span>
      </div>
    ) : element;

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
          onUnsaved={(why) => notSaved(field.key, why)}
        />
      );
    }

    if (
      gap === null &&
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
      return marked(
        <select
          class="property-inspector-control"
          aria-label={label}
          aria-invalid={gap ? "true" : undefined}
          value={enumIndex()}
          disabled={disabled()}
          onChange={({ currentTarget: select }) => {
            const index = Number(select.value);
            if (index >= 0) save(field.enum_values[index], () => { select.value = enumIndex(); });
          }}
        >
          <option value="-1">{gap ? textValue(current()) : "Choose…"}</option>
          <For each={field.enum_values}>{(option, index) => <option value={String(index())}>{textValue(option)}</option>}</For>
        </select>,
      );
    }

    if (field.value_type === "boolean" && gap) {
      return marked(
        <select
          class="property-inspector-control"
          aria-label={label}
          aria-invalid="true"
          value=""
          disabled={disabled()}
          onChange={({ currentTarget: select }) => {
            if (select.value !== "") save(select.value === "true", () => { select.value = ""; });
          }}
        >
          <option value="">{textValue(current())}</option>
          <option value="true">True</option>
          <option value="false">False</option>
        </select>,
      );
    }

    if (field.value_type === "boolean") {
      return <input class="property-inspector-control" type="checkbox" aria-label={label} checked={current() === true} disabled={disabled()} onChange={({ currentTarget: box }) => save(box.checked, () => { box.checked = current() === true; })} />;
    }

    // What is being typed stays when the value saved before it is read back.
    let typing: HTMLInputElement | undefined;
    const shown = createMemo((before: string) => typing && typing === document.activeElement ? before : textValue(current()), "");
    // A date control given a value it cannot hold shows none, so the value is shown as text.
    const type = gap !== null ? "text" : field.value_type === "date" ? "date" : field.value_type === "datetime" ? "datetime-local" : "text";
    return marked(
      <input
        class="property-inspector-control"
        type={type}
        inputMode={field.value_type === "number" ? "decimal" : undefined}
        aria-label={label}
        aria-invalid={gap ? "true" : undefined}
        value={shown()}
        min={field.minimum ?? undefined}
        max={field.maximum ?? undefined}
        disabled={disabled()}
        onInput={(event) => { typing = event.currentTarget; }}
        onChange={({ currentTarget: input }) => {
          typing = undefined;
          const restore = () => { input.value = textValue(current()); };
          if (incomplete(input)) return void notSaved(field.key, "the date is not complete.");
          // Text typed where a date control could not be used must still be of the type.
          if (type === "text" && gap !== null && input.value.trim() !== "" && field.value_type !== "number") {
            if (field.value_type === "date" && !isCalendarDate(input.value)) {
              notSaved(field.key, `“${input.value}” is not a date (year-month-day).`);
              return restore();
            }
            if (field.value_type === "datetime" && !isDateTime(input.value)) {
              notSaved(field.key, `“${input.value}” is not a date and time.`);
              return restore();
            }
          }
          if (field.value_type !== "number") return save(input.value, restore);
          const next = input.value.trim() === "" ? null : numberIn(input.value);
          if (next !== undefined) return save(next, restore);
          notANumber(field.key, input.value);
          restore();
        }}
      />,
    );
  }

  return { control, listItemControl, place };
}

export type FieldControls = ReturnType<typeof createFieldControls>;
