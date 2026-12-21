/** The palette lists commands, or, for "Go to note", the folder's notes. */
export type PaletteMode = "commands" | "notes";

let paletteOpener: ((mode: PaletteMode) => void) | null = null;

export function registerPaletteOpener(opener: (mode: PaletteMode) => void): () => void {
  paletteOpener = opener;
  return () => {
    if (paletteOpener === opener) paletteOpener = null;
  };
}

export function openCommandPalette(mode: PaletteMode = "commands"): void {
  paletteOpener?.(mode);
}
