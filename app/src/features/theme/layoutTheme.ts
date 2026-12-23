// The theme the layout in use names, so switching layouts can switch the whole design (REQ-WRK-44).

import { createEffect, createMemo, on } from "solid-js";
import { activeLayout } from "../workspace/layoutSetting";
import { drawWithTheme } from "./apply";

export function followLayoutTheme(): void {
  const theme = createMemo(() => activeLayout()?.spec.theme ?? null);
  createEffect(on(theme, (id) => void drawWithTheme(id), { defer: true }));
}
