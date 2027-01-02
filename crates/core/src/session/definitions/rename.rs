//! Renaming a relation everywhere it is written (REQ-ONT-42): the preview the Relations panel
//! shows, and the run of the reviewed one. The writing is the declared migration's
//! `rename_predicate` (REQ-EXT-09), so it is journaled and checks each file's revision.

use std::collections::BTreeSet;

use serde::Deserialize;

use super::relations::{naming_files, quotes};
use super::*;
use crate::migrate::MigrationReport;

const ID_PREFIX: &str = "rename-relation-";
const MAX_LINES: usize = 200;
const MAX_LINE_CHARS: usize = 200;

/// One line of a note as it is now and as it would be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RenameLine {
    pub path: String,
    pub line: u32,
    pub before: String,
    pub after: String,
}

/// What renaming a relation would do. Nothing is written until it is handed back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct RelationRename {
    pub from: String,
    pub to: String,
    pub plan: MigrationReport,
    /// The note lines that change, the first 200 of them.
    pub lines: Vec<RenameLine>,
    /// How many changed lines `lines` leaves out.
    pub more_lines: u32,
    /// Declaration files that would still name `from`, to change by hand.
    pub by_hand: Vec<String>,
}

/// What a new name may hold, so that it can be written as a link, a property and a key.
fn new_name_problem(name: &str) -> Option<&'static str> {
    let fits = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | ' ');
    (name.is_empty() || name.trim() != name || !name.chars().all(fits))
        .then_some("A new name can use letters, digits, spaces, - and _.")
}

fn is_interop_key(name: &str) -> bool {
    ["tags", "aliases"]
        .iter()
        .any(|key| name.eq_ignore_ascii_case(key))
}

fn shown(line: &str) -> String {
    let line = line.trim_end_matches('\r');
    match line.char_indices().nth(MAX_LINE_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_string(),
    }
}

/// The spec is rebuilt from the reviewed plan, so the same input must give the same bytes.
fn spec_bytes(id: &str, from: &str, to: &str) -> Result<Vec<u8>> {
    serde_json::to_vec_pretty(&serde_json::json!({
        "id": id,
        "description": format!("Rename the relation '{from}' to '{to}'"),
        "steps": [{ "rename_predicate": { "from": from, "to": to } }],
    }))
    .map_err(|error| Error::Catalog(format!("could not encode the rename: {error}")))
}

impl VaultSession {
    /// Refuses a rename that cannot be written, or that would merge two relations.
    fn check_rename(&self, from: &str, to: &str) -> Result<()> {
        let refuse = |message: String| Err(Error::InvalidQuery(message));
        if let Some(problem) = new_name_problem(to) {
            return refuse(problem.into());
        }
        if from == to {
            return refuse("The new name is the same as the old one.".into());
        }
        if is_interop_key(from) || is_interop_key(to) {
            return refuse("`tags` and `aliases` keep their names.".into());
        }
        let path = self.shared.root.join(".notes-app/predicates.json");
        let file = read_definition_file(&path)?;
        let registry = PredicateRegistry::load(&self.shared.root)
            .map_err(|source| Error::Io { path, source })?;
        let declared = file
            .entries
            .keys()
            .chain(registry.definitions.keys())
            .collect::<BTreeSet<_>>();
        let used = self.shared.reader.lock().unwrap().relation_usage()?;
        let is_declared = |name: &str| declared.iter().any(|one| one.eq_ignore_ascii_case(name));
        if !declared.iter().any(|one| *one == from) && !used.contains_key(from) {
            return refuse(format!("No relation is named '{from}'."));
        }
        if declared
            .iter()
            .any(|one| *one != from && one.eq_ignore_ascii_case(from))
        {
            return refuse(format!(
                "Another relation differs from '{from}' only in capitals. Delete one first."
            ));
        }
        // A name only notes write has nothing to merge, so it may join a declared one.
        if !from.eq_ignore_ascii_case(to)
            && declared.iter().any(|one| *one == from)
            && (is_declared(to) || used.keys().any(|one| one.eq_ignore_ascii_case(to)))
        {
            return refuse(format!(
                "'{to}' is already in use. Two relations cannot be merged."
            ));
        }
        Ok(())
    }

    fn preview_rename(&self, id: &str, from: &str, to: &str) -> Result<RelationRename> {
        self.check_rename(from, to)?;
        let vault = self.fresh_vault()?;
        let (plan, texts) = crate::migrate::preview(
            &vault,
            id,
            &spec_bytes(id, from, to)?,
            &self.shared.storage.data_dir,
        )?;
        let mut lines = Vec::new();
        let mut more_lines = 0;
        // Renaming adds and removes no line in a note.
        for (path, before, after) in texts.iter().filter(|(p, ..)| !p.starts_with(".notes-app/")) {
            for (index, (old, new)) in before.split('\n').zip(after.split('\n')).enumerate() {
                if old == new {
                    continue;
                }
                if lines.len() == MAX_LINES {
                    more_lines += 1;
                    continue;
                }
                lines.push(RenameLine {
                    path: path.clone(),
                    line: u32::try_from(index + 1).unwrap_or(u32::MAX),
                    before: shown(old),
                    after: shown(new),
                });
            }
        }
        let by_hand = naming_files(&self.shared.root)
            .into_iter()
            .filter(|(path, now)| {
                let planned = texts.iter().find(|(known, ..)| known == path);
                quotes(planned.map_or(now.as_str(), |(.., after)| after), from)
            })
            .map(|(path, _)| path)
            .collect();
        Ok(RelationRename {
            from: from.to_string(),
            to: to.to_string(),
            plan,
            lines,
            more_lines,
            by_hand,
        })
    }

    /// The preview of renaming `from` to `to`. Writes nothing.
    pub fn relation_rename_plan(&self, from: &str, to: &str) -> Result<RelationRename> {
        let vault = self.fresh_vault()?;
        let written = crate::migrate::list(&vault)?;
        // A rename's record outlives its file, so both must be free.
        let catalog = crate::catalog::Catalog::open_read_only(vault.root())?;
        let id = (1..)
            .map(|n| format!("{ID_PREFIX}{n}"))
            .find(|id| {
                !written.iter().any(|one| &one.id == id)
                    && catalog.migration_application(id).is_none()
            })
            .expect("an endless range always has a free number");
        self.preview_rename(&id, from, to)
    }

    /// Applies a rename only if a fresh preview still equals the one the person saw. The spec
    /// is written first, so a run that stops part way can be finished from Migrations.
    pub fn relation_rename(&self, reviewed: &RelationRename) -> Result<MigrationReport> {
        self.writable()?;
        let id = &reviewed.plan.id;
        if !id
            .strip_prefix(ID_PREFIX)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(Error::InvalidQuery(
                "That is not a rename's preview.".into(),
            ));
        }
        let current = self.preview_rename(id, &reviewed.from, &reviewed.to)?;
        if current != *reviewed {
            return Err(Error::StalePlan(
                "the rename changed after it was previewed; preview it again".into(),
            ));
        }
        if current.plan.files.is_empty() && current.plan.catalog_changes.is_empty() {
            return Err(Error::InvalidQuery(format!(
                "Nothing that can be changed writes '{}'.",
                reviewed.from
            )));
        }
        let vault = self.fresh_vault()?;
        {
            let _save = self.shared.save_lock.lock().unwrap();
            let directory =
                crate::catalog::ensure_vault_dir(vault.root(), Path::new(".notes-app/migrations"))?;
            write_new_file(
                &directory.join(format!("{id}.json")),
                "the rename",
                &spec_bytes(id, &reviewed.from, &reviewed.to)?,
            )?;
        }
        let applied = crate::migrate::apply(&vault, id, &self.shared.storage.data_dir);
        // As for any migration: a pass indexes the writes and tells open notes.
        self.reconcile();
        applied
    }
}
