let paletteOpener: (() => void) | null = null;

export function registerPaletteOpener(opener: () => void): () => void {
  paletteOpener = opener;
  return () => {
    if (paletteOpener === opener) paletteOpener = null;
  };
}

export function openCommandPalette(): void {
  paletteOpener?.();
}
