//! Declared migrations (REQ-EXT-09) run from the app: list, plan, and apply a reviewed plan.

use super::*;
use crate::migrate::{MigrationReport, MigrationSummary};

impl VaultSession {
    /// Migrations walk the folder as it is on disk now, as `notes migrate` does, rather than
    /// the indexed snapshot, which can trail an external edit by one writer pass.
    pub(super) fn fresh_vault(&self) -> Result<Vault> {
        Vault::open(&self.shared.root)
    }

    /// Lists the vault's declared migrations and whether each was applied. Reads only.
    pub fn migrations(&self) -> Result<Vec<MigrationSummary>> {
        let vault = self.fresh_vault()?;
        crate::migrate::list(&vault)
    }

    /// The dry run (REQ-EXT-09): the exact patches, app-value changes and skipped files, with
    /// nothing written. `notes migrate <id>` prints the same plan.
    pub fn plan_migration(&self, id: &str) -> Result<MigrationReport> {
        let vault = self.fresh_vault()?;
        crate::migrate::plan(&vault, id, &self.shared.storage.data_dir)
    }

    /// Applies a migration only if a fresh plan still equals the one the person reviewed,
    /// so nothing is written that they did not accept. Each file is then patched with a
    /// revision check through the core's journaled run, as `notes migrate --apply` does.
    /// A note with an unsaved draft on this device is skipped and listed, never written.
    pub fn apply_migration(&self, reviewed: &MigrationReport) -> Result<MigrationReport> {
        if self.shared.read_only {
            return Err(Error::ReadOnly);
        }
        let current = self.plan_migration(&reviewed.id)?;
        if current != *reviewed {
            return Err(Error::StalePlan(format!(
                "the plan for migration '{}' changed after it was reviewed; review it again",
                reviewed.id
            )));
        }
        let vault = self.fresh_vault()?;
        let applied = crate::migrate::apply(&vault, &reviewed.id, &self.shared.storage.data_dir);
        // The watcher ignores the app's own writes: a pass indexes them and tells open
        // notes their bytes changed, also after a run that stopped part way.
        self.reconcile();
        applied
    }
}
