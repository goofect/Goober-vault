// Declared migrations (REQ-EXT-09): list, plan (the dry run), and apply the plan the person reviewed.
// Not spread into `host`: only the migration sheet calls these, and it loads on demand,
// so they stay out of the entry bundle.

import { invoke } from "@tauri-apps/api/core";
import { generation, read } from "../transport";
import type { MigrationReport, MigrationSummary } from "../types";

export const migrationsApi = {
  migrationsList: () => read<MigrationSummary[]>("migrations_list"),
  /** Writes nothing: the exact patches, app-value changes and skipped files. */
  migrationPlan: (id: string) => read<MigrationReport>("migration_plan", { id }),
  /** Writes only if a fresh plan equals `reviewed`; otherwise fails with `stale_plan`. */
  migrationApply: (reviewed: MigrationReport) =>
    invoke<MigrationReport>("migration_apply", { reviewed, generation }),
};
