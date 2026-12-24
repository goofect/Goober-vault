import { createMemo } from "solid-js";
import type { AppPropertyState, EffectiveProperty, PropertyInspector as PropertyInspectorData, PropertyTarget } from "../../../host";

export type AppWrite = { key: string; before: AppPropertyState; value: unknown; written: AppPropertyState | undefined };

/** Keeps the last reply's object for each item that did not change, so `For` keeps its element. */
export function kept<T>(items: () => T[]) {
  return createMemo<T[]>((previous) => {
    const old = new Map(previous.map((item) => [JSON.stringify(item), item]));
    return items().map((item) => old.get(JSON.stringify(item)) ?? item);
  }, []);
}

export const targetId = (target: PropertyTarget) => target.scope === "block" ? target.block_id : null;
export type DirectInspectorRow = {
  field: PropertyInspectorData["fields"][number];
  value?: EffectiveProperty;
  slot: boolean;
  readonly?: boolean;
};
export type TransitionListItem = { draftKey: string; originalIndex: number | null; value: unknown };
export type TransitionListDraft = { items: TransitionListItem[]; confirmed: boolean; adding: boolean; nextId: number };

export function propertyLinkInputId(field: string, item?: string): string {
  const idSegment = (value: string) => Array.from(value, (character) =>
    character.codePointAt(0)!.toString(16).padStart(6, "0"),
  ).join("");
  return `property-link-${idSegment(field)}${item === undefined ? "" : `-${idSegment(item)}`}`;
}

export function textValue(value: unknown): string {
  if (value == null) return "";
  if (Array.isArray(value)) return value.map(String).join(", ");
  if (typeof value === "object") return JSON.stringify(value);
  return String(value);
}

export function directAt(property: EffectiveProperty, target: PropertyTarget): boolean {
  if (property.origin === "default" || property.origin === "virtual") return false;
  return target.scope === "file"
    ? property.source_block_id === null
    : property.source_block_id === target.block_id;
}

export function fieldPlacementFits(field: PropertyInspectorData["fields"][number], target: PropertyTarget): boolean {
  return !(target.scope === "block" && field.placement === "frontmatter")
    && !(target.scope === "file" && field.placement === "inline");
}

/** The control description for a key that no schema declares (D43). */
export function untypedField(property: EffectiveProperty): PropertyInspectorData["fields"][number] {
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

export function sourceLabel(property: EffectiveProperty, data: PropertyInspectorData): string {
  if (property.origin === "default") return "Default";
  if (property.origin === "virtual") return "Computed";
  if (property.origin === "catalog") return "App";
  if (property.source_block_id === null) return "File";
  return data.breadcrumb.find((crumb) => targetId(crumb.target) === property.source_block_id)?.label ?? "Parent scope";
}

/** Whether the value links to notes, which makes its key a relation. */
export function holdsLink(value: EffectiveProperty | undefined): boolean {
  if (!value || value.value === null) return false;
  if (value.value_type === "link") return true;
  const items = Array.isArray(value.value) ? value.value : [value.value];
  return items.some((item) => typeof item === "string" && /^\[\[[^\]]+\]\]$/.test(item.trim()));
}

export type ListItemControlSpec = {
  kind: "text" | "number" | "integer" | "boolean" | "date" | "link" | "enum";
  enumValues?: unknown[];
  minimum?: number;
  maximum?: number;
};

export function listItemControlSpec(field: PropertyInspectorData["fields"][number]): ListItemControlSpec | null {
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
export function undeclaredItemSpec(field: PropertyInspectorData["fields"][number], items: unknown[]): ListItemControlSpec | null {
  if (field.items != null) return null;
  const kinds: ListItemControlSpec["kind"][] = ["link", "text", "number", "boolean"];
  if (items.length === 0) return { kind: "text" };
  return kinds.map((kind) => ({ kind })).find((spec) => items.every((item) => listItemMatches(spec, item))) ?? null;
}

/** A one-line box drops line breaks, so such a value is only edited as YAML. */
export const severalLines = (value: unknown): boolean => typeof value === "string" && /[\r\n]/.test(value);

export function listItemMatches(spec: ListItemControlSpec, value: unknown): boolean {
  if (spec.kind === "enum") return spec.enumValues?.some((option) => JSON.stringify(option) === JSON.stringify(value)) ?? false;
  if (spec.kind === "number") return typeof value === "number" && Number.isFinite(value);
  if (spec.kind === "integer") return typeof value === "number" && Number.isSafeInteger(value);
  if (spec.kind === "boolean") return typeof value === "boolean";
  if (typeof value !== "string") return false;
  if (spec.kind === "link") return /^\[\[[^\]\r\n]+\]\]$/.test(value);
  if (spec.kind === "date") return /^\d{4}-\d{2}-\d{2}$/.test(value);
  return !severalLines(value);
}

/** Tooltip for a property key: the key, plus why its value is conflicted when it is. */
export function conflictTitle(key: string, value: EffectiveProperty | undefined) {
  if (!value?.conflicted) return key;
  const why = value.conflict_kind === "duplicate" ? "set more than once in this scope"
    : value.conflict_kind === "storage" ? "set in both the note and the app"
    : value.conflict_kind === "catalog_heads" ? "app values from different devices disagree"
    : "in conflict";
  return `${key} (conflict: ${why})`;
}

export const localValue = (snapshot: PropertyInspectorData, key: string) =>
  snapshot.local?.find((property) => property.key === key);
export const combined = (snapshot: PropertyInspectorData, property: EffectiveProperty) => {
  const local = localValue(snapshot, property.key);
  return local !== undefined && JSON.stringify(local.value) !== JSON.stringify(property.value);
};
