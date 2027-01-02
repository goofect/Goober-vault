// Which part of Settings is open, if any. Small enough for startup: the window loads on demand.

import { createSignal } from "solid-js";

export const SECTIONS = ["Layout", "Appearance", "Status bar", "Relations", "Schemas"] as const;
export type Section = (typeof SECTIONS)[number];

const [settingsSection, setSettingsSection] = createSignal<Section | null>(null);
export { settingsSection, setSettingsSection };
export const settingsOpen = () => settingsSection() !== null;
export const openSettings = (section: Section = "Layout") => setSettingsSection(section);
export const closeSettings = () => setSettingsSection(null);
