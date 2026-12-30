// Whether Settings is open. Small enough for startup: the window loads on demand.

import { createSignal } from "solid-js";

const [settingsOpen, setSettingsOpen] = createSignal(false);
export { settingsOpen };
export const openSettings = () => setSettingsOpen(true);
export const closeSettings = () => setSettingsOpen(false);
