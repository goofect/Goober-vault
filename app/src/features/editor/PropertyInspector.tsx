import { createEffect, createMemo, createResource, createSignal, For, on, Show } from "solid-js";
import { errorText, host, type EffectiveProperty, type PropertyInspector as PropertyInspectorData, type PropertyTarget } from "../../host";
import { collectPaneDiagnostics } from "./paneDiagnostics";
import { createFieldControls } from "./inspector/fieldControls";
import { combined, controlGap, directAt, fieldPlacementFits, kept, localValue, severalLines, untypedField, type DirectInspectorRow, type TransitionListDraft } from "./inspector/model";
import { PropertyRow } from "./inspector/PropertyRow";
import { AddPropertySection, InheritedSection, NoteDiagnostics, RuleWarnings, StepButtons, ValueDiagnostics } from "./inspector/sections";
import { createTransitions } from "./inspector/transitions";
import type { Inspector, Props } from "./inspector/types";
import { createWrites } from "./inspector/writes";

/** Schema-driven controls for the currently selected file or block scope. */
export function PropertyInspector(props: Props) {
  const [selectedTarget, setSelectedTarget] = createSignal<PropertyTarget>();
  const [writing, setBusy] = createSignal(false);
  const busy = () => writing() || props.saving?.() === true;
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
  /** The one property asked for, whether or not the note has it yet. */
  const onlyRow = ({ key, form, options }: NonNullable<Props["only"]>): DirectInspectorRow[] => {
    const snapshot = data();
    if (!snapshot) return [];
    const has = directRows().find((row) => row.field.key === key);
    const declared = snapshot.fields.find((field) => field.key === key);
    if (declared) return [has ?? { field: declared, value: undefined, slot: true, readonly: declared.computed }];
    if (has?.readonly) return [has];
    const kinds = { text: "text", select: "text", number: "number", date: "date", checkbox: "boolean" } as const;
    const value_type = kinds[form as keyof typeof kinds] ?? has?.field.value_type ?? "text";
    const field = { ...untypedField({ key, value_type } as EffectiveProperty), enum_values: form === "select" ? [...options] : [] };
    // An empty box to tick says no, so it needs no "Choose".
    return [{ field, value: has?.value, slot: !has && value_type !== "boolean" }];
  };
  // A row is rebuilt only when its shape changes; a list row, also when its items do.
  const rows = createMemo(() => new Map((props.only ? onlyRow(props.only) : directRows()).map((row) => [
    JSON.stringify([row.field, row.slot, row.readonly, data()?.target, row.field.value_type === "list" ? row.value?.value : [severalLines(row.value?.value), controlGap(row.field, row.value?.value)]]),
    row,
  ])));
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

  const inspector: Inspector = { props, data, busy, setBusy, setMessage };
  const writes = createWrites(inspector);
  const controls = createFieldControls(inspector, writes,
    { slotDrafts, setSlotDrafts, addingListItems, setAddingListItems, listDraftValues, setListDraftValues });
  const { TransitionSection } = createTransitions(inspector, writes, controls,
    { transitionDrafts, setTransitionDrafts, transitionListDrafts, setTransitionListDrafts, setListDraftValues });

  const crumbs = kept(() => data()?.breadcrumb ?? []);
  const inherited = kept(indirectRows);

  return (
    <section class="property-inspector" aria-label="Property inspector">
      <Show when={!props.only}>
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
      </Show>

      <Show when={data()}>
        {(snapshot) => (
          <>
            <Show when={!props.only && directRows().some((row) => row.slot)}>
              <button
                class="property-inspector-fill"
                aria-label="Fill in properties"
                onClick={(event) => event.currentTarget.closest(".property-inspector")?.querySelector<HTMLElement>('[data-empty-slot="true"]')?.focus()}
              >Fill in properties</button>
            </Show>
            <div class="property-inspector-list">
              <For each={[...rows().keys()]}>{(id) => (
                <PropertyRow id={id} rows={rows()} inspector={inspector} writes={writes} controls={controls} />
              )}</For>
            </div>

            <Show when={props.only?.form === "number" && [...rows().values()][0]}>{(row) => (
              <StepButtons disabled={props.disabled()} step={(by) => void writes.writeField(row().field, row().value, (Number(row().value?.value) || 0) + by, snapshot().target)} />
            )}</Show>

            <Show when={props.compact && rows().size === 0}><p class="property-inspector-muted property-inspector-none">No properties yet.</p></Show>

            <Show when={!props.only}>
            <TransitionSection snapshot={snapshot()} />

            <ValueDiagnostics diagnostics={propertyDiagnostics()} scrolls={props.scrolls} />

            <InheritedSection inspector={inspector} writes={writes} snapshot={snapshot()} indirect={indirectRows()} inherited={inherited()} />

            <AddPropertySection inspector={inspector} writes={writes} snapshot={snapshot()} />

            <RuleWarnings failures={ruleFailures()} />

            <NoteDiagnostics snapshot={snapshot()} scrolls={props.scrolls} />
            </Show>
          </>
        )}
      </Show>
      <Show when={reply()?.error || message()}>{(text) => <p class="property-inspector-message" role="status">{text()}</p>}</Show>
    </section>
  );
}
