// How the palette matches what is typed, and which commands were used last on this device.

const RECENT = "notes.palette.recent";
const KEPT = 8;

/** How well a command matches the typed text, lower is better, or null for no match. */
export function rank(title: string, id: string, term: string): number | null {
  if (!term) return 0;
  const name = title.toLocaleLowerCase();
  if (name.startsWith(term)) return 0;
  const words = name.split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  // Each typed word starts a word of the title, in order: "sho pro" finds "Show problems".
  let from = 0;
  const starts = term.split(/\s+/).every((typed) => {
    const found = words.findIndex((word, index) => index >= from && word.startsWith(typed));
    from = found + 1;
    return found >= 0;
  });
  if (starts) return 1;
  // First letters: "sp" also finds "Show problems".
  if (term.length > 1 && words.map((word) => word[0]).join("").includes(term)) return 2;
  return `${name} ${id}`.includes(term) ? 3 : null;
}

export function recentCommands(): string[] {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(RECENT) ?? "[]");
    return Array.isArray(stored) ? stored.filter((id) => typeof id === "string") : [];
  } catch {
    return [];
  }
}

export function commandUsed(id: string): void {
  localStorage.setItem(RECENT, JSON.stringify([id, ...recentCommands().filter((other) => other !== id)].slice(0, KEPT)));
}

/** The commands that match, best first; among equals the one used last, then the listed order. */
export function matching<T extends { id: string; title: string }>(commands: readonly T[], typed: string): T[] {
  const term = typed.trim().toLocaleLowerCase();
  const recent = recentCommands();
  const age = (id: string) => (recent.includes(id) ? recent.indexOf(id) : recent.length);
  return commands
    .map((command, order) => ({ command, order, score: rank(command.title, command.id, term) }))
    .filter((found): found is typeof found & { score: number } => found.score !== null)
    .sort((a, b) => a.score - b.score || age(a.command.id) - age(b.command.id) || a.order - b.order)
    .map((found) => found.command);
}
