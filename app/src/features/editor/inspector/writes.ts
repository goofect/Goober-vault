import { createEffect, createRoot, createSignal, onCleanup } from "solid-js";
import { errorText, host, type EffectiveProperty, type PropertyInspector as PropertyInspectorData, type PropertyPatch, type PropertyTarget } from "../../../host";
import { setState } from "../../../state/vault";
import { directAt, fieldPlacementFits, listItemMatches, localValue, targetId, untypedField, type AppWrite, type ListItemControlSpec } from "./model";
import type { Inspector } from "./types";

/** The writes the inspector makes: to the note through its editor, or to the app's values. */
export function createWrites({ props, data, busy, setBusy, setMessage }: Inspector) {
  /** One inspector action's app writes become one undo step on the open note (D98). */
  function recordApp(path: string, entity: string, writes: AppWrite[]) {
    // The history reached from here is that of the note on screen; another note's step stays out.
    if (props.path !== path) return;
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

  const [gone, setGone] = createSignal(false);
  onCleanup(() => setGone(true));
  const [patient, setPatient] = createSignal(true);
  const waits = () => {
    const snapshot = data();
    return !gone() && (busy() || (patient() && !!snapshot && props.behind?.(snapshot.revision) === true));
  };

  /** One write at a time, each against rows that show the one saved before it. With nothing to wait
   *  for it starts at once, while the note it is for is still on screen. */
  async function inTurn(key: string, write: () => Promise<boolean>): Promise<boolean> {
    if (!waits()) return write();
    const path = props.path;
    // Rows that never catch up refuse the write themselves, in their own words.
    const limit = setTimeout(() => setPatient(false), 5000);
    while (waits()) {
      await new Promise<void>((done) => createRoot((dispose) => createEffect(() => {
        if (waits()) return;
        done();
        queueMicrotask(dispose);
      })));
    }
    clearTimeout(limit);
    setPatient(true);
    if (gone() || props.path !== path) {
      setState("notice", `${key} was not saved in ${path}: the note was left while it was being written.`);
      return false;
    }
    if (!data() || props.disabled()) {
      setMessage(`${key} was not saved: the note cannot be changed now.`);
      return false;
    }
    return write();
  }

  /** What the note's draft holds and these rows do not show until it is saved and read back: the keys
   *  added, and the lists as they are now. */
  let unread = { of: "", added: new Set<string>(), lists: new Map<string, unknown[]>() };
  function sinceRead(target: PropertyTarget) {
    const of = JSON.stringify([props.path, data()?.revision.hash, target]);
    if (unread.of !== of) unread = { of, added: new Set(), lists: new Map() };
    return unread;
  }

  function currentList(target: PropertyTarget, key: string): unknown[] {
    const snapshot = data();
    // As its row reads it.
    const read = snapshot && (localValue(snapshot, key) ?? snapshot.properties.find((property) => property.key === key))?.value;
    return sinceRead(target).lists.get(key) ?? (Array.isArray(read) ? read : []);
  }

  /** Where item `index` of the list on screen is in `now`. An item after the last one goes last. */
  function placeIn(now: unknown[], shown: unknown[], index: number): number {
    if (index === shown.length) return now.length;
    if (JSON.stringify(now[index]) !== JSON.stringify(shown[index])) throw new Error("The list changed while this item was being edited.");
    return index;
  }

  const writeField = (
    field: PropertyInspectorData["fields"][number],
    current: EffectiveProperty | undefined,
    next: unknown,
    target: PropertyTarget,
  ) => inTurn(field.key, () => writeFieldNow(field, current, next, target));

  async function writeFieldNow(
    field: PropertyInspectorData["fields"][number],
    current: EffectiveProperty | undefined,
    next: unknown,
    target: PropertyTarget,
  ): Promise<boolean> {
    // No snapshot means the note changed and this field is on its way out.
    if (!data() || props.disabled() || busy()) return false;
    setBusy(true);
    setMessage("");
    const path = props.path;
    try {
      if (field.storage === "app") {
        const entity = targetId(target) ?? path;
        const state = await host.appProperty(entity, field.key);
        if (state.conflicted) throw new Error("Resolve the competing app values before editing this field.");
        if (state.present && (!current || current.origin === "default")) {
          const source = current?.origin === "default" ? "default" : "empty slot";
          throw new Error(`The app value changed while this ${source} was open. Review it and try again.`);
        }
        const written = await host.setAppProperty(entity, field.key, next, state.heads);
        recordApp(path, entity, [{ key: field.key, before: state, value: next, written }]);
        return true;
      } else {
        const { added, lists } = sinceRead(target);
        // The box for a list's first item stays until the rows are read again: a second item goes after it.
        if (!current && Array.isArray(next)) next = [...lists.get(field.key) ?? [], ...next];
        const patch: PropertyPatch = current && directAt(current, target) || added.has(field.key)
          ? { kind: "set", value: next }
          : { kind: "add", value: next };
        const applied = await props.applyMarkdownPatch(target, field.key, patch, data()!.revision);
        if (applied) {
          added.add(field.key);
          if (Array.isArray(next)) lists.set(field.key, next);
        }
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

  async function writeListItem(
    field: PropertyInspectorData["fields"][number],
    index: number,
    next: unknown,
    target: PropertyTarget,
    spec: ListItemControlSpec | null,
    shown: unknown[],
  ): Promise<boolean> {
    if (!spec || !listItemMatches(spec, next)) {
      setMessage("This value does not match the declared list item type.");
      return false;
    }
    return inTurn(field.key, () => writeListItemNow(field, index, next, target, shown));
  }

  async function writeListItemNow(
    field: PropertyInspectorData["fields"][number],
    index: number,
    next: unknown,
    target: PropertyTarget,
    shown: unknown[],
  ): Promise<boolean> {
    // No snapshot means the note changed and this field is on its way out.
    if (!data() || props.disabled() || busy()) return false;
    setBusy(true);
    setMessage("");
    const path = props.path;
    try {
      if (field.storage === "app") {
        const entity = targetId(target) ?? path;
        const state = await host.appProperty(entity, field.key);
        if (state.conflicted) throw new Error("Resolve the competing app values before editing this field.");
        if (!Array.isArray(state.value) || index > state.value.length) {
          throw new Error("The list changed while this item was being edited.");
        }
        const updated = [...state.value];
        updated[placeIn(updated, shown, index)] = next;
        const written = await host.setAppProperty(entity, field.key, updated, state.heads);
        recordApp(path, entity, [{ key: field.key, before: state, value: updated, written }]);
        return true;
      }
      const updated = [...currentList(target, field.key)];
      const place = placeIn(updated, shown, index);
      const patch: PropertyPatch = { kind: "set_list_item", value: { index: place, value: next } };
      const applied = await props.applyMarkdownPatch(target, field.key, patch, data()!.revision);
      if (applied) {
        updated[place] = next;
        sinceRead(target).lists.set(field.key, updated);
      }
      if (!applied) setMessage("The note or its draft changed while this edit was prepared. Try the edit again.");
      return applied;
    } catch (error) {
      setMessage(errorText(error));
      return false;
    } finally {
      setBusy(false);
    }
  }

  const removeListItem = (field: PropertyInspectorData["fields"][number], index: number, target: PropertyTarget, shown: unknown[]) =>
    inTurn(field.key, () => removeListItemNow(field, index, target, shown));

  async function removeListItemNow(
    field: PropertyInspectorData["fields"][number],
    index: number,
    target: PropertyTarget,
    shown: unknown[],
  ): Promise<boolean> {
    // No snapshot means the note changed and this field is on its way out.
    if (!data() || props.disabled() || busy()) return false;
    setBusy(true);
    setMessage("");
    const path = props.path;
    try {
      if (field.storage === "app") {
        const entity = targetId(target) ?? path;
        const state = await host.appProperty(entity, field.key);
        if (state.conflicted) throw new Error("Resolve the competing app values before editing this field.");
        if (!Array.isArray(state.value) || index >= state.value.length) {
          throw new Error("The list changed while this item was being removed.");
        }
        const updated = [...state.value];
        updated.splice(placeIn(updated, shown, index), 1);
        const written = await host.setAppProperty(entity, field.key, updated, state.heads);
        recordApp(path, entity, [{ key: field.key, before: state, value: updated, written }]);
        return true;
      }
      const updated = [...currentList(target, field.key)];
      updated.splice(placeIn(updated, shown, index), 1);
      const patch: PropertyPatch = { kind: "remove_list_item", value: index };
      const applied = await props.applyMarkdownPatch(target, field.key, patch, data()!.revision);
      if (applied) sinceRead(target).lists.set(field.key, updated);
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

  return { recordApp, writeField, writeListItem, removeListItem, addField, addAnyProperty, transferField, overrideField };
}

export type Writes = ReturnType<typeof createWrites>;
