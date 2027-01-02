// A text in the parts that move one after another (REQ-WRK-71).

import type { LayoutMotionParts } from "../../host";

/** A row of parts that stay on one line, or the white space between two such rows. */
export type Run = { space: string } | { parts: string[] };

/** Scripts whose letters change shape beside each other, or carry marks. Those move by the word. */
const JOINED = /[\p{Script=Arabic}\p{Script=Syriac}\p{Script=Mongolian}\p{Script=Devanagari}\p{Script=Bengali}\p{Script=Tamil}\p{Script=Telugu}\p{Script=Kannada}\p{Script=Malayalam}\p{Script=Gujarati}\p{Script=Gurmukhi}\p{Script=Khmer}\p{Script=Myanmar}\p{Script=Sinhala}]/u;

const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });
const letters = (word: string) => JOINED.test(word) ? [word] : [...graphemes.segment(word)].map(({ segment }) => segment);

export function split(text: string, by: LayoutMotionParts = "whole"): Run[] {
  if (by === "whole") return text ? [{ parts: [text] }] : [];
  return text.split(by === "lines" ? /(\n+)/ : /(\s+)/).filter(Boolean)
    .map((piece) => !piece.trim() ? { space: piece } : { parts: by === "letters" ? letters(piece) : [piece] });
}

export const partsOf = (runs: readonly Run[]): string[] => runs.flatMap((run) => "parts" in run ? run.parts : []);
