// Loaded on demand by the `migration.run` command. The first call mounts the sheet once,
// beside the app, then every call opens it.
import { render } from "solid-js/web";
import { MigrationSheet } from "./MigrationSheet";
import { setMigrationsOpen } from "./migrationsState";

let mounted = false;

/** Opens the migration sheet: pick a declared migration, review its plan, apply it. */
export function openMigrations() {
  if (!mounted) {
    const host = document.createElement("div");
    document.body.append(host);
    render(() => <MigrationSheet />, host);
    mounted = true;
  }
  setMigrationsOpen(true);
}
