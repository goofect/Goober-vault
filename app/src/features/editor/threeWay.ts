/** A conservative line based three way comparison. Only overlapping edits require a
 *  choice; separate edits are kept together in the proposed result. */

export type MergeChoice = "draft" | "disk";

export interface MergeHunk {
  index: number;
  base: string;
  draft: string;
  disk: string;
}

export type MergePart =
  | { kind: "text"; text: string }
  | { kind: "conflict"; hunk: MergeHunk };

export interface MergePlan {
  parts: MergePart[];
  conflicts: MergeHunk[];
}

interface Change {
  from: number;
  to: number;
  insert: string[];
}

const MAX_LCS_CELLS = 1_000_000;

function lines(text: string): string[] {
  const result: string[] = [];
  let start = 0;
  for (let at = 0; at < text.length; at++) {
    if (text[at] === "\n") {
      result.push(text.slice(start, at + 1));
      start = at + 1;
    }
  }
  if (start < text.length) result.push(text.slice(start));
  return result;
}

function changesBetween(base: string[], other: string[]): Change[] {
  let prefix = 0;
  while (prefix < base.length && prefix < other.length && base[prefix] === other[prefix]) prefix++;

  let suffix = 0;
  while (
    suffix < base.length - prefix && suffix < other.length - prefix &&
    base[base.length - suffix - 1] === other[other.length - suffix - 1]
  ) suffix++;

  const left = base.slice(prefix, base.length - suffix);
  const right = other.slice(prefix, other.length - suffix);
  if (left.length === 0 && right.length === 0) return [];

  // The fallback is one conflict hunk for this changed span. It keeps the compare safe
  // for very large rewrites without allocating a quadratic table.
  if ((left.length + 1) * (right.length + 1) > MAX_LCS_CELLS) {
    return [{ from: prefix, to: base.length - suffix, insert: right }];
  }

  const width = right.length + 1;
  const table = new Uint32Array((left.length + 1) * width);
  for (let i = left.length - 1; i >= 0; i--) {
    for (let j = right.length - 1; j >= 0; j--) {
      const at = i * width + j;
      table[at] = left[i] === right[j]
        ? table[(i + 1) * width + j + 1] + 1
        : Math.max(table[(i + 1) * width + j], table[at + 1]);
    }
  }

  const changes: Change[] = [];
  let i = 0;
  let j = 0;
  let change: Change | undefined;
  const begin = () => change ??= { from: prefix + i, to: prefix + i, insert: [] };
  const flush = () => {
    if (change) changes.push(change);
    change = undefined;
  };

  while (i < left.length || j < right.length) {
    if (i < left.length && j < right.length && left[i] === right[j]) {
      flush();
      i++;
      j++;
      continue;
    }

    const deleteScore = i < left.length ? table[(i + 1) * width + j] : -1;
    const insertScore = j < right.length ? table[i * width + j + 1] : -1;
    if (j < right.length && (i === left.length || insertScore > deleteScore)) {
      begin().insert.push(right[j++]);
    } else {
      const active = begin();
      i++;
      active.to = prefix + i;
    }
  }
  flush();
  return changes;
}

function renderChanges(base: string[], from: number, to: number, changes: Change[]): string {
  const result: string[] = [];
  let at = from;
  for (const change of changes) {
    result.push(...base.slice(at, change.from), ...change.insert);
    at = change.to;
  }
  result.push(...base.slice(at, to));
  return result.join("");
}

function appendText(parts: MergePart[], text: string) {
  if (text.length === 0) return;
  const previous = parts.at(-1);
  if (previous?.kind === "text") previous.text += text;
  else parts.push({ kind: "text", text });
}

export function threeWayMerge(baseText: string, draftText: string, diskText: string): MergePlan {
  const base = lines(baseText);
  const draftChanges = changesBetween(base, lines(draftText));
  const diskChanges = changesBetween(base, lines(diskText));
  const parts: MergePart[] = [];
  const conflicts: MergeHunk[] = [];
  let draftAt = 0;
  let diskAt = 0;
  let cursor = 0;

  while (draftAt < draftChanges.length || diskAt < diskChanges.length) {
    const first = Math.min(
      draftChanges[draftAt]?.from ?? Number.POSITIVE_INFINITY,
      diskChanges[diskAt]?.from ?? Number.POSITIVE_INFINITY,
    );
    appendText(parts, base.slice(cursor, first).join(""));

    let end = first;
    const draftGroup: Change[] = [];
    const diskGroup: Change[] = [];
    let grew = true;
    while (grew) {
      grew = false;
      while (draftAt < draftChanges.length && draftChanges[draftAt].from <= end) {
        const change = draftChanges[draftAt++];
        draftGroup.push(change);
        end = Math.max(end, change.to);
        grew = true;
      }
      while (diskAt < diskChanges.length && diskChanges[diskAt].from <= end) {
        const change = diskChanges[diskAt++];
        diskGroup.push(change);
        end = Math.max(end, change.to);
        grew = true;
      }
    }

    const basePart = base.slice(first, end).join("");
    const draftPart = draftGroup.length ? renderChanges(base, first, end, draftGroup) : basePart;
    const diskPart = diskGroup.length ? renderChanges(base, first, end, diskGroup) : basePart;
    if (draftGroup.length && diskGroup.length && draftPart !== diskPart) {
      const hunk = { index: conflicts.length, base: basePart, draft: draftPart, disk: diskPart };
      conflicts.push(hunk);
      parts.push({ kind: "conflict", hunk });
    } else {
      appendText(parts, draftGroup.length ? draftPart : diskPart);
    }
    cursor = end;
  }

  appendText(parts, base.slice(cursor).join(""));
  return { parts, conflicts };
}

/** Returns null until every conflict hunk has an explicit choice. */
export function resolveMerge(plan: MergePlan, choices: Readonly<Record<number, MergeChoice>>): string | null {
  if (plan.conflicts.some((hunk) => !choices[hunk.index])) return null;
  return plan.parts.map((part) => {
    if (part.kind === "text") return part.text;
    return choices[part.hunk.index] === "draft" ? part.hunk.draft : part.hunk.disk;
  }).join("");
}
