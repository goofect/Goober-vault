// The style maker's changes to looks (REQ-WRK-23, REQ-WRK-30): shown at once, written when
// the hand lets go, and undone step by step while the app is open.

import { createEffect, createRoot, createSignal, on } from "solid-js";
import { errorText, host, type LookChange } from "../../host";
import { setState, state } from "../../state/vault";
import { loadFreeFormCss } from "../theme/freeFormCss";
import { adoptLooks, lookNamed, lookOf, looks, notesWith, refreshLooks } from "./looks";

/** One change and its way back: a look's values, and the look of some notes. */
interface Step {
  vault: string | null;
  name: string | null;
  before: LookChange[];
  after: LookChange[];
  paths: string[];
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
    ({ ...step, paths: step.paths.map((path) => (path === renamed.from ? renamed.to : path)) }));
  setUndoSteps(moved);
  setRedoSteps(moved);
}, { defer: true })));

const reversed = (step: Step): Step =>
  ({ ...step, before: step.after, after: step.before, from: step.to, to: step.from });

let sheet: CSSStyleSheet | null = null;

/** Draws values on the note at `path` before they are written. */
export function previewLook(path: string, changes: readonly LookChange[]): void {
  endPreview();
  const quoted = path.replace(/["\\]/g, "\\$&");
  sheet = new CSSStyleSheet();
  sheet.replaceSync(`@layer user-override { [data-part="editor"][data-note-path="${quoted}"] {} }`);
  const rule = (sheet.cssRules[0] as CSSLayerBlockRule).cssRules[0] as CSSStyleRule;
  // One property at a time, so no value can hold more than itself.
  for (const { property, value } of changes) rule.style.setProperty(property, value);
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
}

export function endPreview(): void {
  document.adoptedStyleSheets = document.adoptedStyleSheets.filter((other) => other !== sheet);
  sheet = null;
}

async function apply(step: Step): Promise<boolean> {
  if (step.paths.length && step.from !== step.to) adoptLooks(await host.noteLookSet(step.paths, step.to));
  if (step.name === null || !step.after.length) return true;
  adoptLooks(await host.noteLookChange(step.name, step.after));
  return loadFreeFormCss();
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
      if (step.from !== step.to) await host.noteLookSet(step.paths, step.from).catch(() => undefined);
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

/** `words` as a name no look has yet. */
export function freeName(words: string): string {
  const base = lookName(words);
  const taken = new Set(looks().map((look) => look.name));
  let name = base;
  for (let count = 2; taken.has(name); count += 1) name = `${base}-${count}`;
  return name;
}

const noteName = (path: string) => path.split("/").at(-1)!.replace(/\.md$/i, "");

/** Changes the look of the note at `path`. A note without one gets its own. */
export function changeLook(path: string, changes: LookChange[]): Promise<boolean> {
  const from = lookOf(path) ?? null;
  const name = from ?? freeName(noteName(path));
  const values = lookNamed(name)?.values ?? [];
  const before = changes.map(({ property }) =>
    ({ property, value: values.find((value) => value.property === property)?.value ?? null }));
  return make({ name, before, after: changes, paths: [path], from, to: name });
}

export function giveLook(path: string, to: string | null): Promise<boolean> {
  return make({ name: null, before: [], after: [], paths: [path], from: lookOf(path) ?? null, to });
}

/** Gives the note a look of its own that starts as a copy of the one it has. */
export function copyLook(path: string, words: string): Promise<boolean> {
  const from = lookOf(path) ?? null;
  const after = (lookNamed(from ?? undefined)?.values ?? []).map(({ property, value }) => ({ property, value }));
  return make({
    name: freeName(words),
    before: after.map(({ property }) => ({ property, value: null })),
    after,
    paths: [path],
    from,
    to: freeName(words),
  });
}

/** Takes a look away from every note that has it, and out of the file. */
export function deleteLook(name: string): Promise<boolean> {
  const before = (lookNamed(name)?.values ?? []).map(({ property, value }) => ({ property, value }));
  return make({
    name,
    before,
    after: before.map(({ property }) => ({ property, value: null })),
    paths: notesWith(name),
    from: name,
    to: null,
  });
}
