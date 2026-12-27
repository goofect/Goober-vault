import { For, Show, type Setter } from "solid-js";
import { errorText, host, type PropertyInspector as PropertyInspectorData, type PropertyPatchEntry } from "../../../host";
import { CloseIcon, PlusIcon } from "../../icons";
import { plainLinks } from "../properties";
import type { FieldControls } from "./fieldControls";
import { directAt, listItemControlSpec, listItemMatches, targetId, textValue, type TransitionListDraft } from "./model";
import { NoteLinkPicker } from "./NoteLinkPicker";
import type { Inspector } from "./types";
import type { Writes } from "./writes";

/** What a person has entered for a transition's required inputs and not yet applied. */
export interface TransitionDraftState {
  transitionDrafts: () => Record<string, string>;
  setTransitionDrafts: Setter<Record<string, string>>;
  transitionListDrafts: () => Record<string, TransitionListDraft>;
  setTransitionListDrafts: Setter<Record<string, TransitionListDraft>>;
  setListDraftValues: Setter<Record<string, string>>;
}

/** The declared transitions of a note's properties: which apply, what they ask for, and applying one. */
export function createTransitions(inspector: Inspector, writes: Writes, controls: FieldControls, drafts: TransitionDraftState) {
  const { props, busy, setBusy, setMessage } = inspector;
  const { recordApp, writeField } = writes;
  const { listItemControl } = controls;
  const { transitionDrafts, setTransitionDrafts, transitionListDrafts, setTransitionListDrafts, setListDraftValues } = drafts;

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
          onUnsaved={(why) => setMessage(`${field.key} was not saved: ${why}`)}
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
          const path = props.path;
          const entity = targetId(snapshot.target) ?? path;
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
          recordApp(path, entity, writes.map((write, index) => ({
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
        const path = props.path;
        const entity = targetId(snapshot.target) ?? path;
        const state = await host.appProperty(entity, field.key);
        if (state.conflicted) {
          throw new Error("Resolve the competing app values before applying this transition.");
        }
        if (JSON.stringify(state.value ?? null) !== JSON.stringify(transition.from)) {
          setMessage("The app value changed while this transition was open. Review it and try again.");
          return;
        }
        const written = await host.setAppProperty(entity, field.key, transition.to, state.heads);
        recordApp(path, entity, [{ key: field.key, before: state, value: transition.to, written }]);
      } catch (error) {
        setMessage(errorText(error));
      } finally {
        setBusy(false);
      }
      return;
    }
    await writeField(field, current, transition.to, snapshot.target);
  }

  function TransitionSection(componentProps: { snapshot: PropertyInspectorData }) {
    return (
        <Show when={availableTransitions(componentProps.snapshot).length > 0}>
          <section class="property-inspector-transitions" aria-label="Property transitions">
            <h3>Transitions</h3>
            <For each={availableTransitions(componentProps.snapshot)}>{(transition, index) => (
              <div class="property-inspector-transition">
                <button
                  type="button"
                  class="property-inspector-transition-action"
                  aria-label={`Set ${transition.field} to ${textValue(transition.to)}`}
                  disabled={props.disabled() || busy() || transitionIssue(transition, componentProps.snapshot) !== undefined}
                  aria-describedby={transitionIssue(transition, componentProps.snapshot) !== undefined
                    ? `property-transition-note-${index()}` : undefined}
                  onClick={() => void applyTransition(transition, componentProps.snapshot)}
                >{transition.field}: {textValue(transition.from)} → {textValue(transition.to)}</button>
                <For each={transition.require_input}>{(key) => {
                  const field = componentProps.snapshot.fields.find((item) => item.key === key);
                  return field ? (
                    <label class="property-inspector-transition-input">
                      <span>{field.key}</span>
                      <TransitionInputControl transition={transition} field={field} snapshot={componentProps.snapshot} />
                    </label>
                  ) : null;
                }}</For>
                <Show when={transitionIssue(transition, componentProps.snapshot)}>
                  <span id={`property-transition-note-${index()}`} role="status">
                    {transitionIssue(transition, componentProps.snapshot)}
                  </span>
                </Show>
              </div>
            )}</For>
          </section>
        </Show>
    );
  }

  return { TransitionSection };
}
