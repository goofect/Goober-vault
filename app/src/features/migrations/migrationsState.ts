// Kept apart from the sheet so the component and its styles load on demand.
import { createSignal } from "solid-js";

export const [migrationsOpen, setMigrationsOpen] = createSignal(false);

/** Opens the migration sheet: pick a declared migration, review its plan, apply it. */
export function openMigrations() {
  setMigrationsOpen(true);
}
