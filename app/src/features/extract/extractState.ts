// Kept apart from the dialog so the component loads on demand (D80).
import { createSignal } from "solid-js";
import type { BlockRef, Revision } from "../../host";

export interface ExtractRequest {
  source: BlockRef;
  expectedSource: Revision;
  /** The heading text or first line of the block; the person may change it. */
  title: string;
  /** Runs after a committed extraction, so the open note can reload what the core wrote. */
  onExtracted?: () => Promise<void> | void;
}

export const [extractRequest, setExtractRequest] = createSignal<ExtractRequest | null>(null);

export function openExtractDialog(request: ExtractRequest) {
  setExtractRequest(request);
}

/** The text a block offers as its note title: a heading's text, otherwise its first line. */
export function suggestedTitle(line: string): string {
  return line
    .replace(/^\s*(?:#{1,6}\s+|(?:>\s*)+|[-*+]\s+(?:\[.\]\s+)?|\d+[.)]\s+)/, "")
    .replace(/\s+\^[A-Za-z0-9-]+\s*$/, "")
    .replace(/[\\/\r\n]+/g, " ")
    .trim()
    .slice(0, 80)
    // A sentence's full stop would double up in the file name.
    .replace(/[.\s]+$/, "");
}
