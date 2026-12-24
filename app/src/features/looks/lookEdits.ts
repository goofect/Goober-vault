// The style maker's changes to looks (REQ-WRK-23, REQ-WRK-30, REQ-WRK-31, REQ-WRK-35): shown at once, written when
// the hand lets go, and undone step by step while the app is open.

import { createEffect, createRoot, createSignal, on } from "solid-js";
import { errorText, host, type LayoutPathSegment, type LookChange, type LookTarget } from "../../host";
import { setState, state } from "../../state/vault";
import { FACETS } from "../workspace/spaceDress";
import { adoptLooks, lookNamed, lookNameOf, looks, looksKeepLines, notesWith, refreshLooks, type Styled } from "./looks";

/** One change and its way back: a look's values, and which look some notes or spaces have. */
interface Step {
  vault: string | null;
  target: LookTarget;
  name: string | null;
  before: LookChange[];
  after: LookChange[];
  things: Styled[];
  from: string | null;
  to: string | null;
}

const MAX_STEPS = 50;
const [undoSteps, setUndoSteps] = createSignal<Step[]>([]);
const [redoSteps, setRedoSteps] = createSignal<Step[]>([]);
/** The last step, if it was made in the vault that is open. */
const last = (steps: Step[]) => (steps.at(-1)?.vault === state.vaultKey ? steps.at(-1) : undefined);
export const canUndoLook = () => last(undoSteps()) !== undefined;
export const canRedoLook = () => last(redoSteps()) !== undefined;

// A step means the same note after a rename.
createRoot(() => createEffect(on(() => state.lastFileRename, (renamed) => {
  if (!renamed) return;
  const moved = (steps: Step[]) => steps.map((step) =>
    ({ ...step, things: step.things.map((thing) => (thing.kind === "note" && thing.path === renamed.from ? { ...thing, path: renamed.to } : thing)) }));
  setUndoSteps(moved);
  setRedoSteps(moved);
}, { defer: true })));

const reversed = (step: Step): Step =>
  ({ ...step, before: step.after, after: step.before, from: step.to, to: step.from });

let sheet: CSSStyleSheet | null = null;

const quoted = (text: string) => text.replace(/["\\]/g, "\\$&");
export const selectorOf = (styled: Styled): string => styled.kind === "note"
  ? `[data-part="editor"][data-note-path="${quoted(styled.path)}"]`
  : `[data-part="space"][data-space-id="${quoted(styled.id)}"]`;

/** Draws values on a note or on spaces before they are written. */
export function previewLook(styled: Styled, changes: readonly LookChange[]): void {
  endPreview();
  sheet = new CSSStyleSheet();
  sheet.replaceSync(`@layer looks { ${selectorOf(styled)} {} }`);
  const rule = (sheet.cssRules[0] as CSSLayerBlockRule).cssRules[0] as CSSStyleRule;
  // One property at a time, so no value can hold more than itself.
  // Over what the look already draws, whose selectors are no more exact than this one.
  for (const { property, value } of changes) rule.style.setProperty(property, value, value === null ? "" : "important");
  if (styled.kind !== "note") {
    const surface = changes.find(({ property }) => property === "background-color")?.value;
    // Over the variable that the space's own look set on the element.
    if (surface) rule.style.setProperty("--space-surface", surface, "important");
    for (const [attribute, properties] of FACETS) {
      if (!changes.some(({ property }) => (properties as readonly string[]).includes(property))) continue;
      document.querySelectorAll(selectorOf(styled)).forEach((space) => space.setAttribute(attribute, ""));
    }
  }
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
}

export function endPreview(): void {
  document.adoptedStyleSheets = document.adoptedStyleSheets.filter((other) => other !== sheet);
  sheet = null;
}

/** Writes a space's look to its layout file, as that file is now. */
async function giveSpace({ layout, id }: Extract<Styled, { kind: "space" }>, look: string | null): Promise<void> {
  const file = await host.layoutReadText(layout);
  const node_path: LayoutPathSegment[] = id.slice(layout.length + 2).split("/").map((part) => (/^\d+$/.test(part) ? Number(part) : part));
  const { document } = await host.layoutMakerEdit({
    id: layout, edit: { op: "set_look", node_path, look }, expected_hash: file.hash, base_json: file.text,
  });
  setState("layoutRegistry", "layouts", (each) => each.spec.id === layout, document);
}

async function give(things: readonly Styled[], look: string | null): Promise<void> {
  const paths = things.flatMap((thing) => (thing.kind === "note" ? [thing.path] : []));
  if (paths.length) adoptLooks(await host.noteLookSet(paths, look));
  for (const thing of things) if (thing.kind === "space") await giveSpace(thing, look);
}

async function apply(step: Step): Promise<boolean> {
  if (step.from !== step.to) await give(step.things, step.to);
  if (step.name === null || !step.after.length) return true;
  adoptLooks(await host.noteLookChange(step.target, step.name, step.after));
  return looksKeepLines();
}

let queue: Promise<unknown> = Promise.resolve();

/** Runs one step after the ones before it. A step that fails or is refused is taken back. */
function run(step: Step): Promise<boolean> {
  const result = queue.then(async () => {
    try {
      if (await apply(step)) return true;
      await apply(reversed(step));
      setState("notice", "Line heights changed when the cursor moved, so this change was not kept.");
    } catch (error) {
      setState("error", `The look could not be changed: ${errorText(error)}`);
      if (step.from !== step.to) await give(step.things, step.from).catch(() => undefined);
      await refreshLooks();
    } finally {
      endPreview();
    }
    return false;
  });
  queue = result;
  return result;
}

async function make(change: Omit<Step, "vault">): Promise<boolean> {
  const step = { ...change, vault: state.vaultKey };
  const kept = await run(step);
  if (kept) {
    setUndoSteps((steps) => [...steps, step].slice(-MAX_STEPS));
    setRedoSteps([]);
  }
  return kept;
}

export async function undoLook(): Promise<void> {
  const step = last(undoSteps());
  if (!step) return;
  setUndoSteps((steps) => steps.slice(0, -1));
  if (await run(reversed(step))) setRedoSteps((steps) => [...steps, step]);
}

export async function redoLook(): Promise<void> {
  const step = last(redoSteps());
  if (!step) return;
  setRedoSteps((steps) => steps.slice(0, -1));
  if (await run(step)) setUndoSteps((steps) => [...steps, step]);
}

/** Turns typed words into a look's name: lowercase letters, digits and hyphens. */
export function lookName(words: string): string {
  const name = words.normalize("NFKD").replace(/\p{M}/gu, "").toLowerCase()
    .replace(/[^a-z0-9]+/g, "-").replace(/^[^a-z]+/, "").slice(0, 28).replace(/-+$/, "");
  return name || "look";
}

/** `words` as a name no look of this kind has yet. */
export function freeName(words: string, target: LookTarget = "note"): string {
  const base = lookName(words);
  const taken = new Set(looks().filter((look) => look.target === target).map((look) => look.name));
  let name = base;
  for (let count = 2; taken.has(name); count += 1) name = `${base}-${count}`;
  return name;
}

/** What a look holds for `property`, in light or in dark. */
const valueIn = (name: string | null, target: LookTarget, property: string, dark: boolean) => {
  const look = lookNamed(name ?? undefined, target);
  return (dark ? look?.dark : look?.values)?.find((value) => value.property === property)?.value ?? null;
};

/** Changes the look of something. A note or space without one gets its own, named after `title`. */
export function changeLook(styled: Styled, title: string, changes: LookChange[]): Promise<boolean> {
  const target = styled.kind;
  const from = lookNameOf(styled) ?? null;
  const name = from ?? freeName(title, target);
  const before = changes.map(({ property, dark }) => ({ property, value: valueIn(name, target, property, dark), dark }));
  return make({ target, name, before, after: changes, things: [styled], from, to: name });
}

export function giveLook(styled: Styled, to: string | null): Promise<boolean> {
  return make({ target: styled.kind, name: null, before: [], after: [], things: [styled], from: lookNameOf(styled) ?? null, to });
}

/** Everything a look holds, as the changes that would make it. */
const valuesOf = (name: string | null, target: LookTarget): LookChange[] => {
  const look = lookNamed(name ?? undefined, target);
  return [
    ...(look?.values ?? []).map(({ property, value }) => ({ property, value, dark: false })),
    ...(look?.dark ?? []).map(({ property, value }) => ({ property, value, dark: true })),
  ];
};
const without = (changes: LookChange[]): LookChange[] => changes.map((change) => ({ ...change, value: null }));

/** Gives a note or space a look of its own that starts as a copy of the one it has. */
export function copyLook(styled: Styled, words: string): Promise<boolean> {
  const from = lookNameOf(styled) ?? null;
  const after = valuesOf(from, styled.kind);
  const name = freeName(words, styled.kind);
  return make({ target: styled.kind, name, before: without(after), after, things: [styled], from, to: name });
}

/** Takes a look away from every note that has it, or from this space, and out of the file. */
export function deleteLook(styled: Styled, name: string): Promise<boolean> {
  const before = valuesOf(name, styled.kind);
  const things: Styled[] = styled.kind === "note" ? notesWith(name).map((path) => ({ kind: "note", path })) : [styled];
  return make({ target: styled.kind, name, before, after: without(before), things, from: name, to: null });
}
