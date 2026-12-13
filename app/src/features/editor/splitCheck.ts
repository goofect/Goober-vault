import { EditorState } from "@codemirror/state";
import { fromSession } from "./session";

interface ComrakWasm {
  default(): Promise<unknown>;
  is_single_block(text: string, listItem: boolean): boolean;
}

let validator: ComrakWasm["is_single_block"] | null = null;
let loading: Promise<boolean> | null = null;
let loadFailed = false;

/** Load Comrak once during startup. Once ready, every slice change check is synchronous. */
export function loadSplitCheck(): Promise<boolean> {
  if (validator) return Promise.resolve(true);
  if (loadFailed) return Promise.resolve(false);
  if (!loading) {
    loading = (async () => {
      try {
        const url = new URL("generated/comrak-wasm/stage4_comrak.js", `${location.origin}/`).href;
        const module = await import(/* @vite-ignore */ url) as ComrakWasm;
        await module.default();
        validator = module.is_single_block;
        return true;
      } catch (error) {
        loadFailed = true;
        console.error("Comrak slice validation could not start:", error);
        return false;
      }
    })().finally(() => { loading = null; });
  }
  return loading;
}

/** `null` means the validator is not available, so an editable slice must stay read-only. */
export function acceptsSliceText(text: string, listItem = false): boolean | null {
  return validator ? validator(text, listItem) : null;
}

export function allowsSliceChange(text: string, check: (text: string) => boolean | null): boolean {
  return check(text) === true;
}

/** Synchronous CodeMirror filter used by a single-block mirror. */
export function singleBlockChangeFilter(
  check: (text: string) => boolean | null,
  onReject?: () => void,
) {
  return EditorState.changeFilter.of((transaction) => {
    // Only the person's edits in this mirror are checked. Changes the session sends (from
    // another view, a reload, or a split made in the source note, which is allowed) must
    // always apply, or the mirror's text would fall behind its bounds.
    if (!transaction.docChanged || transaction.annotation(fromSession)) return true;
    const allowed = allowsSliceChange(transaction.newDoc.toString(), check);
    if (!allowed) onReject?.();
    return allowed;
  });
}
