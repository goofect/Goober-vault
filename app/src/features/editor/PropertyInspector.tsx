import { createEffect, createResource, createSignal, For, on, Show } from "solid-js";
import { errorText, host, type EffectiveProperty, type PropertyInspector as PropertyInspectorData, type PropertyPatch, type PropertyTarget } from "../../host";
import { collectPaneDiagnostics, diagnosticSeverityLabel, type PaneDiagnostic } from "./paneDiagnostics";

interface Props {
  path: string;
  line: number | null;
  indexVersion: number;
  disabled: () => boolean;
  onDiagnostics?: (diagnostics: PaneDiagnostic[]) => void;
  applyMarkdownPatch: (
    target: PropertyTarget,
    key: string,
    patch: PropertyPatch,
    expectedRevision: PropertyInspectorData["revision"],
  ) => Promise<boolean>;
}

const targetId = (target: PropertyTarget) => target.scope === "block" ? target.block_id : null;
type DirectInspectorRow = {
  field: PropertyInspectorData["fields"][number];
  value?: EffectiveProperty;
  slot: boolean;
};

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

function sourceLabel(property: EffectiveProperty, data: PropertyInspectorData): string {
  if (property.origin === "default") return "Default";
  if (property.origin === "virtual") return "Computed";
  if (property.origin === "catalog") return "App";
  if (property.source_block_id === null) return "File";
  return data.breadcrumb.find((crumb) => targetId(crumb.target) === property.source_block_id)?.label ?? "Parent scope";
}

/** Schema-driven controls for the currently selected file or block scope. */
export function PropertyInspector(props: Props) {
  const [selectedTarget, setSelectedTarget] = createSignal<PropertyTarget>();
  const [busy, setBusy] = createSignal(false);
  const [message, setMessage] = createSignal("");
  const [slotDrafts, setSlotDrafts] = createSignal<Record<string, string>>({});
  createEffect(on(() => [props.path, props.line] as const, () => {
    setSelectedTarget(undefined);
    setMessage("");
    setSlotDrafts({});
  }));
  createEffect(on(selectedTarget, () => setSlotDrafts({})));

  const [data] = createResource(
    () => [props.path, props.line, props.indexVersion, selectedTarget()] as const,
    ([path, line, _version, target]) => host.propertyInspector(path, line ?? undefined, target)
      .catch((error: unknown) => {
        setMessage(errorText(error));
        return null;
      }),
  );

  createEffect(on(data, (snapshot) => {
    if (!snapshot) return;
    const valuedKeys = new Set(snapshot.properties
      .filter((property) => property.value !== null && property.value !== undefined)
      .map((property) => property.key));
    setSlotDrafts((drafts) => {
      const remaining = { ...drafts };
      for (const key of valuedKeys) delete remaining[key];
      return remaining;
    });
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
    return snapshot.fields.flatMap<DirectInspectorRow>((field) => {
      const value = snapshot.properties.find((property) => property.key === field.key);
      if (value && directAt(value, snapshot.target)) return [{ field, value, slot: false }];
      const placementFits = !(snapshot.target.scope === "block" && field.placement === "frontmatter")
        && !(snapshot.target.scope === "file" && field.placement === "inline");
      const shouldPrompt = field.required || field.prompt;
      const hasValue = value?.value !== null && value?.value !== undefined;
      if (shouldPrompt && placementFits && !field.computed && !hasValue && !value?.conflicted) {
        return [{ field, value: undefined, slot: true }];
      }
      return [];
    });
  };
  const indirectRows = () => {
    const snapshot = data();
    if (!snapshot) return [];
    return snapshot.properties.filter((property) => !directAt(property, snapshot.target));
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
      const value = snapshot.properties.find((property) => property.key === field.key);
      return !value || !directAt(value, snapshot.target);
    });
  };

  async function writeField(
    field: PropertyInspectorData["fields"][number],
    current: EffectiveProperty | undefined,
    next: unknown,
    target: PropertyTarget,
    revision: PropertyInspectorData["revision"],
  ) {
    if (props.disabled() || busy()) return;
    setBusy(true);
    setMessage("");
    try {
      if (field.storage === "app") {
        const entity = targetId(target) ?? props.path;
        const state = await host.appProperty(entity, field.key);
        if (state.conflicted) throw new Error("Resolve the competing app values before editing this field.");
        await host.setAppProperty(entity, field.key, next, state.heads);
      } else {
        const patch: PropertyPatch = current && directAt(current, target)
          ? { kind: "set", value: next }
          : { kind: "add", value: next };
        const applied = await props.applyMarkdownPatch(target, field.key, patch, revision);
        if (!applied) setMessage("The note or its draft changed while this edit was prepared. Try the edit again.");
      }
    } catch (error) {
      setMessage(errorText(error));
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
    await writeField(field, undefined, initial, snapshot.target, snapshot.revision);
  }

  async function transferField(field: PropertyInspectorData["fields"][number]) {
    const snapshot = data();
    if (!snapshot || props.disabled() || busy()) return;
    const entity = targetId(snapshot.target) ?? props.path;
    setBusy(true);
    setMessage("");
    try {
      const state = await host.appProperty(entity, field.key);
      const outcome = field.storage === "app"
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
    if (!snapshot || property.value === null || property.conflicted || property.origin === "default") return;
    const field = snapshot.fields.find((item) => item.key === property.key);
    if (field || property.origin === "catalog") return field;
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

  function commitSlot(
    field: PropertyInspectorData["fields"][number],
    raw: string,
    target: PropertyTarget,
    revision: PropertyInspectorData["revision"],
  ) {
    if (raw === "" || props.disabled() || busy()) return;
    const next = field.value_type === "number" ? Number(raw)
      : field.value_type === "list" ? raw.split(",").map((item) => item.trim()).filter(Boolean)
        : raw;
    void writeField(field, undefined, next, target, revision);
  }

  function slotControl(field: PropertyInspectorData["fields"][number], target: PropertyTarget, revision: PropertyInspectorData["revision"]) {
    const disabled = () => props.disabled() || busy();
    const draft = () => slotDrafts()[field.key] ?? "";
    const setDraft = (raw: string) => setSlotDrafts((drafts) => ({ ...drafts, [field.key]: raw }));
    const leave = (event: FocusEvent & { currentTarget: HTMLInputElement | HTMLSelectElement }) => {
      commitSlot(field, event.currentTarget.value, target, revision);
    };
    const enter = (event: KeyboardEvent & { currentTarget: HTMLInputElement | HTMLSelectElement }) => {
      if (event.key === "Enter") {
        event.preventDefault();
        event.currentTarget.blur();
      }
    };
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
              void writeField(field, undefined, field.enum_values[index], target, revision);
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
              void writeField(field, undefined, event.currentTarget.value === "true", target, revision);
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

  function control(field: PropertyInspectorData["fields"][number], value: EffectiveProperty | undefined, slot = false) {
    const snapshot = data();
    if (!snapshot) return null;
    if (slot) return slotControl(field, snapshot.target, snapshot.revision);
    const current = value?.value ?? null;
    const disabled = () => props.disabled() || busy() || field.storage === "app" && value?.conflicted === true;
    const change = (next: unknown) => void writeField(field, value, next, snapshot.target, snapshot.revision);
    const label = field.key;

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
            aria-valuetext={current === null ? "Unset" : `${textValue(current)} of ${field.maximum}`}
            value={current === null ? field.minimum : textValue(current)}
            min={field.minimum}
            max={field.maximum}
            step={1}
            disabled={disabled()}
            onChange={(event) => change(Number(event.currentTarget.value))}
          />
          <output aria-label={`${label} value`}>{current === null ? "Unset" : textValue(current)}</output>
        </div>
      );
    }

    if (field.enum_values.length) {
      return (
        <select
          class="property-inspector-control"
          aria-label={label}
          value={String(field.enum_values.findIndex((option) => JSON.stringify(option) === JSON.stringify(current)))}
          disabled={disabled()}
          onChange={(event) => {
            const index = Number(event.currentTarget.value);
            if (index >= 0) change(field.enum_values[index]);
          }}
        >
          <option value="-1">Choose…</option>
          <For each={field.enum_values}>{(option, index) => <option value={String(index())}>{textValue(option)}</option>}</For>
        </select>
      );
    }

    if (field.value_type === "boolean") {
      return <input class="property-inspector-control" type="checkbox" aria-label={label} checked={current === true} disabled={disabled()} onChange={(event) => change(event.currentTarget.checked)} />;
    }

    const type = field.value_type === "number" ? "number" : field.value_type === "date" ? "date" : field.value_type === "datetime" ? "datetime-local" : "text";
    return (
      <input
        class="property-inspector-control"
        type={type}
        aria-label={label}
        value={textValue(current)}
        min={field.minimum ?? undefined}
        max={field.maximum ?? undefined}
        disabled={disabled()}
        onChange={(event) => {
          const raw = event.currentTarget.value;
          const next = field.value_type === "number" ? (raw === "" ? null : Number(raw))
            : field.value_type === "list" ? raw.split(",").map((item) => item.trim()).filter(Boolean)
              : raw;
          change(next);
        }}
      />
    );
  }

  return (
    <section class="property-inspector" aria-label="Property inspector">
      <header class="property-inspector-head">
        <h2>Properties</h2>
        <nav aria-label="Property scope">
          <Show when={data()} fallback={<span class="property-inspector-muted">{data.loading ? "Loading…" : "Unavailable"}</span>}>
            {(snapshot) => (
              <For each={snapshot().breadcrumb}>{(crumb, index) => (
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

      <Show when={data()}>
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
              <For each={directRows()}>{({ field, value, slot }) => (
                <div class="property-inspector-row" data-origin={value?.origin ?? (slot ? "empty" : undefined)}>
                  <span class="property-inspector-key">{field.key}</span>
                  {control(field, value, slot)}
                  <span class="property-inspector-source">{value?.origin === "catalog" ? "App" : slot ? "Empty" : "Direct"}</span>
                  <Show when={!slot && field.storage === "app" && value?.origin === "catalog"}>
                    <button class="property-inspector-transfer" disabled={props.disabled() || busy()} onClick={() => void transferField(field)}>Promote to note</button>
                  </Show>
                  <Show when={!slot && field.storage === "markdown" && value?.origin !== "catalog"}>
                    <button class="property-inspector-transfer" disabled={props.disabled() || busy()} onClick={() => void transferField(field)}>Demote to app</button>
                  </Show>
                </div>
              )}</For>
            </div>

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
              <details class="property-inspector-inherited" open={indirectRows().length <= 5}>
                <summary>Inherited / computed ({indirectRows().length})</summary>
                <For each={indirectRows()}>{(property) => (
                  <div class="property-inspector-row" data-origin={property.origin}>
                    <span class="property-inspector-key">{property.key}</span>
                    <span class="property-inspector-value">{textValue(property.value)}</span>
                    <span class="property-inspector-source">{sourceLabel(property, snapshot())}</span>
                    <Show when={overrideField(property)}>
                      {(field) => (
                        <button
                          class="property-inspector-transfer"
                          aria-label={`Override ${property.key} here`}
                          disabled={props.disabled() || busy()}
                          onClick={() => void writeField(field(), property, property.value, snapshot().target, snapshot().revision)}
                        >Override here</button>
                      )}
                    </Show>
                  </div>
                )}</For>
              </details>
            </Show>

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
                <option value="">Add property</option>
                <For each={addableFields()}>{(field) => <option value={field.key}>{field.key}</option>}</For>
              </select>
            </Show>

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
      <Show when={message()}><p class="property-inspector-message" role="status">{message()}</p></Show>
    </section>
  );
}
