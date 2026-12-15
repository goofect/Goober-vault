// Kept apart from the sheet so the component and its styles load on demand.
import { createSignal } from "solid-js";

export const [migrationsOpen, setMigrationsOpen] = createSignal(false);
