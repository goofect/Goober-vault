//! W4 in the desktop app (D128): discovery, the device-local enabled set, and the three
//! entrypoint kinds. An extension's code runs only after it is enabled on this device.

use crate::picked::Picked;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use notes_core::metadata::{PropertyPatch, PropertyTarget, WorkspaceProblem};
use notes_core::source_offset::apply_editor_batches;
use notes_core::{Revision, SaveOutcome, VaultSession};
use notes_ext::{
    Entrypoint, EntrypointKind, EntrypointResult, ExporterResult, ExtensionDiagnostic,
    ExtensionManifest, ExtensionRuntime, PlannedImport, SessionHost, apply_importer_plan,
    load_manifest, plan_importer, read_importer_payload, write_exports,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::State;
use tauri::async_runtime::spawn_blocking;
use ts_rs::TS;

use crate::drafts::DraftStore;
use crate::{AppState, HostError, HostResult, require_current_generation};

/// The enabled set, beside the vault's other device-local stores and never in the vault.
const ENABLED_FILE: &str = "extensions-enabled.json";
/// A module is read and compiled whole; a larger one is refused before either.
const MAX_MODULE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, TS)]
pub struct ExtensionInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub capabilities: Vec<String>,
    pub entrypoints: Vec<ExtensionEntrypoint>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ExtensionEntrypoint {
    pub name: String,
    /// `command`, `importer` or `exporter`.
    pub kind: String,
    pub title: String,
    pub category: Option<String>,
    pub when: Option<String>,
    pub accepts: Vec<String>,
}

/// One `note.patch` request a command proposed. Nothing is written until it is confirmed.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ExtensionPatch {
    pub note_id: String,
    pub path: String,
    pub expected_rev: String,
    #[ts(type = "unknown[]")]
    pub ops: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ExtensionCommandRun {
    pub message: Option<String>,
    pub patches: Vec<ExtensionPatch>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct ExtensionPatchOutcome {
    pub path: String,
    pub saved: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ExtensionImportNote {
    pub path: String,
    pub markdown: String,
}

#[derive(Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
enum Op {
    #[serde(rename = "property.value")]
    Value {
        block_id: Option<String>,
        key: String,
        value: Value,
    },
    #[serde(rename = "property.add")]
    Add {
        block_id: Option<String>,
        key: String,
        value: Value,
    },
    #[serde(rename = "property.remove")]
    Remove {
        block_id: Option<String>,
        key: String,
    },
    #[serde(rename = "task.toggle")]
    Toggle { block_id: String },
}

/// The extensions of one open vault.
pub(crate) struct Extensions {
    session: Arc<VaultSession>,
    /// What the last invocation of each extension reported (D128 diagnostics).
    log: Arc<Log>,
}

pub(crate) type Log = Mutex<BTreeMap<String, Vec<ExtensionDiagnostic>>>;

fn refused(diagnostic: ExtensionDiagnostic) -> HostError {
    HostError {
        code: "extension",
        message: format!("{}: {}", diagnostic.code, diagnostic.message),
    }
}

fn invalid(message: impl Into<String>) -> HostError {
    HostError {
        code: "extension",
        message: message.into(),
    }
}

fn kind_name(kind: EntrypointKind) -> &'static str {
    match kind {
        EntrypointKind::Command => "command",
        EntrypointKind::Importer => "importer",
        EntrypointKind::Exporter => "exporter",
    }
}

impl Extensions {
    pub(crate) fn new(session: Arc<VaultSession>, log: Arc<Log>) -> Self {
        Self { session, log }
    }

    fn folder(&self) -> PathBuf {
        self.session
            .vault()
            .root()
            .join(".notes-app")
            .join("extensions")
    }

    /// Every real folder under `.notes-app/extensions/`, with its manifest or why not.
    fn discover(&self) -> Vec<(String, Result<ExtensionManifest, ExtensionDiagnostic>)> {
        let Ok(entries) = fs::read_dir(self.folder()) else {
            return Vec::new();
        };
        let mut found = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                (name, load_manifest(&entry.path()))
            })
            .collect::<Vec<_>>();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    fn enabled_file(&self) -> Option<PathBuf> {
        self.session.store_dir().map(|dir| dir.join(ENABLED_FILE))
    }

    /// Extension ID to the fingerprint of what was agreed to. A missing or unreadable list
    /// enables nothing.
    fn enabled(&self) -> BTreeMap<String, String> {
        self.enabled_file()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub(crate) fn set_enabled(&self, id: &str, enabled: bool) -> HostResult<()> {
        let path = self.enabled_file().ok_or_else(crate::read_only)?;
        let mut set = self.enabled();
        if enabled {
            // A module that cannot load is refused here, where the person is looking.
            let (.., fingerprint) = self.load(id)?;
            set.insert(id.to_string(), fingerprint);
        } else {
            set.remove(id);
        }
        let bytes = serde_json::to_vec(&set).map_err(|error| invalid(error.to_string()))?;
        let next = path.with_extension("json.tmp");
        fs::write(&next, bytes)
            .and_then(|()| fs::rename(&next, &path))
            .map_err(|error| invalid(format!("The enabled list could not be saved: {error}")))
    }

    pub(crate) fn list(&self) -> Vec<ExtensionInfo> {
        let enabled = self.enabled();
        self.discover()
            .into_iter()
            .filter_map(|(_, manifest)| manifest.ok())
            .map(|manifest| ExtensionInfo {
                enabled: enabled.get(&manifest.id).is_some_and(|agreed| {
                    self.read_files(&manifest)
                        .is_ok_and(|(_, fingerprint)| *agreed == fingerprint)
                }),
                capabilities: manifest
                    .capabilities
                    .iter()
                    .map(|capability| capability.as_str().to_string())
                    .collect(),
                entrypoints: manifest
                    .entrypoints
                    .into_iter()
                    .map(|entrypoint| ExtensionEntrypoint {
                        kind: kind_name(entrypoint.kind).into(),
                        name: entrypoint.name,
                        title: entrypoint.title,
                        category: entrypoint.category,
                        when: entrypoint.when,
                        accepts: entrypoint.accepts.unwrap_or_default(),
                    })
                    .collect(),
                id: manifest.id,
                name: manifest.name,
                version: manifest.version,
            })
            .collect()
    }

    /// Load failures and what the last invocations reported, for the diagnostics panel.
    pub(crate) fn problems(&self) -> Vec<WorkspaceProblem> {
        let log = self.log.lock().unwrap();
        self.discover()
            .into_iter()
            .flat_map(|(id, manifest)| {
                let mut found = manifest.err().into_iter().collect::<Vec<_>>();
                found.extend(log.get(&id).into_iter().flatten().cloned());
                found.into_iter().map(move |diagnostic| WorkspaceProblem {
                    path: format!(".notes-app/extensions/{id}/manifest.json"),
                    code: diagnostic.code,
                    message: diagnostic.message,
                    severity: None,
                    key: Some(id.clone()),
                })
            })
            .collect()
    }

    fn report(&self, id: &str, diagnostics: Vec<ExtensionDiagnostic>) {
        self.log.lock().unwrap().insert(id.to_string(), diagnostics);
    }

    /// The module's bytes, and a hash of them with the manifest: a sync or vault update
    /// that changes the code or what it may do needs a new yes.
    fn read_files(&self, manifest: &ExtensionManifest) -> HostResult<(Vec<u8>, String)> {
        let folder = self.folder().join(&manifest.id);
        let read = |path: PathBuf| {
            let unread = |error| invalid(format!("The module could not be read: {error}"));
            if fs::metadata(&path).map_err(unread)?.len() > MAX_MODULE_BYTES {
                return Err(invalid("The module is too large.".to_string()));
            }
            fs::read(&path).map_err(unread)
        };
        let mut both = read(folder.join("manifest.json"))?;
        let wasm = read(folder.join(&manifest.module))?;
        both.push(0);
        both.extend_from_slice(&wasm);
        Ok((wasm, Revision::of(&both, None).hash))
    }

    fn load(&self, id: &str) -> HostResult<(ExtensionManifest, ExtensionRuntime, String)> {
        let manifest = self
            .discover()
            .into_iter()
            .find(|(name, _)| name == id)
            .ok_or_else(|| invalid(format!("Extension '{id}' is not installed.")))?
            .1
            .map_err(refused)?;
        let (wasm, fingerprint) = self.read_files(&manifest)?;
        let runtime = ExtensionRuntime::new(&manifest, &wasm).map_err(|diagnostic| {
            self.report(id, vec![diagnostic.clone()]);
            refused(diagnostic)
        })?;
        Ok((manifest, runtime, fingerprint))
    }

    /// The one gate to running code: the extension must be enabled on this device.
    fn prepare(
        &self,
        id: &str,
        name: &str,
        kind: EntrypointKind,
    ) -> HostResult<(Entrypoint, ExtensionRuntime)> {
        let disabled = || {
            invalid(format!(
                "Extension '{id}' is not enabled on this device. If it changed, enable it again."
            ))
        };
        let agreed = self.enabled().remove(id).ok_or_else(disabled)?;
        let (manifest, runtime, fingerprint) = self.load(id)?;
        if agreed != fingerprint {
            return Err(disabled());
        }
        let entrypoint = manifest
            .entrypoints
            .into_iter()
            .find(|entrypoint| entrypoint.name == name && entrypoint.kind == kind)
            .ok_or_else(|| invalid(format!("Extension '{id}' has no such entrypoint.")))?;
        Ok((entrypoint, runtime))
    }

    fn invoke(
        &self,
        id: &str,
        entrypoint: &str,
        runtime: &ExtensionRuntime,
        payload: &[u8],
        today: &str,
    ) -> HostResult<EntrypointResult> {
        let host = Arc::new(SessionHost::new(self.session.clone(), today));
        let result = runtime.invoke_entrypoint_with_host(entrypoint, payload, host);
        let mut diagnostics = runtime.take_diagnostics();
        if let Err(error) = &result
            && !diagnostics.contains(error)
        {
            diagnostics.push(error.clone());
        }
        self.report(id, diagnostics);
        result.map_err(refused)
    }

    pub(crate) fn run_command(
        &self,
        id: &str,
        name: &str,
        note: Option<&str>,
        today: &str,
    ) -> HostResult<ExtensionCommandRun> {
        let (_, runtime) = self.prepare(id, name, EntrypointKind::Command)?;
        let note_id = match note {
            Some(path) => self.session.note_identity_id(path)?,
            None => None,
        };
        let payload = match note_id {
            Some(note) => json!({ "note": note }),
            None => json!({}),
        };
        let EntrypointResult::Command(result) =
            self.invoke(id, name, &runtime, payload.to_string().as_bytes(), today)?
        else {
            return Err(invalid("The command returned another kind of result."));
        };
        let patches = result
            .patches
            .unwrap_or_default()
            .into_iter()
            .map(|patch| {
                let path = self
                    .session
                    .note_identity_path(&patch.note_id)?
                    .ok_or_else(|| {
                        invalid(format!(
                            "A patch names a note that does not exist: {}",
                            patch.note_id
                        ))
                    })?;
                Ok(ExtensionPatch {
                    note_id: patch.note_id,
                    path,
                    expected_rev: patch.expected_rev,
                    ops: patch.ops,
                })
            })
            .collect::<HostResult<Vec<_>>>()?;
        Ok(ExtensionCommandRun {
            message: result.message,
            patches,
        })
    }

    /// Applies one confirmed patch as a single revision-checked write, or nothing.
    pub(crate) fn apply_patch(
        &self,
        patch: &ExtensionPatch,
        drafts: &DraftStore,
    ) -> ExtensionPatchOutcome {
        let outcome = self.try_patch(patch, drafts);
        ExtensionPatchOutcome {
            path: patch.path.clone(),
            saved: outcome.is_ok(),
            message: outcome.err(),
        }
    }

    fn try_patch(&self, patch: &ExtensionPatch, drafts: &DraftStore) -> Result<(), String> {
        const STALE: &str = "The note changed since the extension read it.";
        let text = |error: notes_core::Error| error.to_string();
        let path = self
            .session
            .note_identity_path(&patch.note_id)
            .map_err(text)?
            .ok_or("The note does not exist.")?;
        if path != patch.path {
            return Err("The note moved after the patch was shown.".into());
        }
        if drafts.read(&path).map_err(|e| e.message)?.is_some() {
            return Err("The note has unsaved edits. Save it first.".into());
        }
        let file = self.session.vault().read_note(&path).map_err(text)?;
        if file.revision.hash != patch.expected_rev {
            return Err(STALE.into());
        }
        let base: Revision = file.revision.clone();
        let mut ops = patch
            .ops
            .iter()
            .map(|op| Op::deserialize(op).map_err(|e| format!("Unsupported patch op: {e}")))
            .collect::<Result<Vec<_>, _>>()?;
        let target =
            |block: Option<String>| block.map_or(PropertyTarget::File, PropertyTarget::Block);
        let property = |op: Op| match op {
            Op::Value {
                block_id,
                key,
                value,
            } => Some((target(block_id), key, PropertyPatch::Set(value))),
            Op::Add {
                block_id,
                key,
                value,
            } => Some((target(block_id), key, PropertyPatch::Add(value))),
            Op::Remove { block_id, key } => Some((target(block_id), key, PropertyPatch::Remove)),
            Op::Toggle { .. } => None,
        };
        let outcome = if ops.len() == 1 {
            match ops.remove(0) {
                Op::Toggle { block_id } => self.session.toggle_task(&path, &base, &block_id),
                op => {
                    let (target, key, change) = property(op).ok_or("Unsupported patch op.")?;
                    self.session
                        .patch_property(&path, &base, target, &key, change)
                }
            }
        } else {
            // shortcut: a task toggle has no preview, so it cannot join other ops in one
            // write; add a preview to the core if an extension needs both at once.
            let mut draft = file
                .text()
                .ok_or("The note is not valid UTF-8.")?
                .to_string();
            for op in ops {
                let (target, key, change) =
                    property(op).ok_or("task.toggle must be the only op in its patch.")?;
                let edits = self
                    .session
                    .preview_property_patch(&path, &base, &draft, target, &key, change)
                    .map_err(text)?
                    .ok_or(STALE)?;
                draft = apply_editor_batches(&draft, &[edits]).map_err(|e| e.to_string())?;
            }
            self.session.save_note(&path, &draft, &base)
        };
        match outcome.map_err(text)? {
            SaveOutcome::Saved { .. } => Ok(()),
            SaveOutcome::Conflict { .. } => Err(STALE.into()),
        }
    }

    pub(crate) fn plan_import(
        &self,
        id: &str,
        name: &str,
        file: &Path,
        today: &str,
    ) -> HostResult<Vec<ExtensionImportNote>> {
        let (entrypoint, runtime) = self.prepare(id, name, EntrypointKind::Importer)?;
        let payload = read_importer_payload(&entrypoint, file).map_err(refused)?;
        let EntrypointResult::Importer(result) =
            self.invoke(id, name, &runtime, &payload, today)?
        else {
            return Err(invalid("The importer returned another kind of result."));
        };
        let plan = plan_importer(self.session.vault().root(), &result).map_err(refused)?;
        Ok(plan
            .into_iter()
            .map(|note| ExtensionImportNote {
                path: note.path,
                markdown: note.markdown,
            })
            .collect())
    }

    /// Creates the confirmed notes; nothing is overwritten.
    pub(crate) fn apply_import(&self, notes: Vec<ExtensionImportNote>) -> HostResult<Vec<String>> {
        let plan = notes
            .into_iter()
            .map(|note| PlannedImport {
                path: note.path,
                markdown: note.markdown,
            })
            .collect::<Vec<_>>();
        apply_importer_plan(self.session.vault().root(), &plan, true).map_err(refused)
    }

    pub(crate) fn export(
        &self,
        id: &str,
        name: &str,
        note: &str,
        folder: &Path,
        today: &str,
    ) -> HostResult<Vec<String>> {
        let (entrypoint, runtime) = self.prepare(id, name, EntrypointKind::Exporter)?;
        let note_id = self
            .session
            .note_identity_id(note)?
            .ok_or_else(|| invalid("This note is not indexed yet."))?;
        let payload = json!({ "note": note_id }).to_string();
        let EntrypointResult::Exporter(result) =
            self.invoke(id, name, &runtime, payload.as_bytes(), today)?
        else {
            return Err(invalid("The exporter returned another kind of result."));
        };
        let extension = entrypoint.produces.as_deref().unwrap_or_default();
        write_exports(self.session.vault().root(), folder, &result, extension).map_err(refused)?;
        let ExporterResult { files } = result;
        Ok(files.into_iter().map(|file| file.name).collect())
    }
}

fn current(state: &AppState, generation: Option<u64>) -> HostResult<Extensions> {
    let active = state.active_vault()?;
    if let Some(generation) = generation {
        require_current_generation(active.generation, generation)?;
    }
    Ok(Extensions::new(active.session, active.extension_log))
}

#[tauri::command]
pub(super) async fn extensions_list(state: State<'_, AppState>) -> HostResult<Vec<ExtensionInfo>> {
    let extensions = current(&state, None)?;
    Ok(spawn_blocking(move || extensions.list()).await?)
}

#[tauri::command]
pub(super) async fn extension_set_enabled(
    id: String,
    enabled: bool,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<()> {
    let extensions = current(&state, Some(generation))?;
    spawn_blocking(move || extensions.set_enabled(&id, enabled)).await?
}

#[tauri::command]
pub(super) async fn extension_run_command(
    id: String,
    entrypoint: String,
    note: Option<String>,
    today: String,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<ExtensionCommandRun> {
    let extensions = current(&state, Some(generation))?;
    spawn_blocking(move || extensions.run_command(&id, &entrypoint, note.as_deref(), &today))
        .await?
}

#[tauri::command]
pub(super) async fn extension_apply_patches(
    patches: Vec<ExtensionPatch>,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<Vec<ExtensionPatchOutcome>> {
    let drafts = state.drafts()?;
    let extensions = current(&state, Some(generation))?;
    Ok(spawn_blocking(move || {
        patches
            .iter()
            .map(|patch| extensions.apply_patch(patch, &drafts))
            .collect()
    })
    .await?)
}

#[tauri::command]
pub(super) async fn extension_import_plan(
    id: String,
    entrypoint: String,
    file: String,
    today: String,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<Vec<ExtensionImportNote>> {
    let extensions = current(&state, Some(generation))?;
    spawn_blocking(move || extensions.plan_import(&id, &entrypoint, Path::new(&file), &today))
        .await?
}

#[tauri::command]
pub(super) async fn extension_import_apply(
    notes: Vec<ExtensionImportNote>,
    generation: u64,
    state: State<'_, AppState>,
) -> HostResult<Vec<String>> {
    // A read-only vault has no draft store and takes no new notes (D66).
    state.drafts()?;
    let extensions = current(&state, Some(generation))?;
    spawn_blocking(move || extensions.apply_import(notes)).await?
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // a command takes its arguments and state one by one
pub(super) async fn extension_export(
    id: String,
    entrypoint: String,
    note: String,
    folder: String,
    today: String,
    generation: u64,
    state: State<'_, AppState>,
    picked: State<'_, Picked>,
) -> HostResult<Vec<String>> {
    picked.require(&folder)?;
    let extensions = current(&state, Some(generation))?;
    spawn_blocking(move || extensions.export(&id, &entrypoint, &note, Path::new(&folder), &today))
        .await?
}

#[cfg(test)]
mod tests {
    use notes_core::SessionStorage;

    use super::*;

    /// A module whose only entrypoint returns `result` whatever it is given.
    fn module(export: &str, result: &str) -> Vec<u8> {
        let data = result.replace('\\', "\\\\").replace('"', "\\\"");
        wat::parse_str(format!(
            r#"(module
              (memory (export "memory") 2)
              (data (i32.const 16) "{data}")
              (func (export "alloc") (param i32) (result i32) (i32.const 65536))
              (func (export "{export}") (param i32 i32) (result i64)
                (i64.or (i64.shl (i64.const 16) (i64.const 32)) (i64.const {len}))))"#,
            len = result.len()
        ))
        .unwrap()
    }

    fn install(vault: &Path, result: &str) {
        let folder = vault.join(".notes-app/extensions/alpha");
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("manifest.json"),
            r#"{"manifest_version":1,"id":"alpha","name":"Alpha","version":"1",
               "module":"m.wasm","capabilities":["register_command","propose_patches"],
               "entrypoints":[{"name":"run","kind":"command","title":"Run"}]}"#,
        )
        .unwrap();
        fs::write(folder.join("m.wasm"), module("run", result)).unwrap();
    }

    fn open(vault: &Path, data: &Path) -> Extensions {
        let storage = SessionStorage {
            data_dir: data.to_path_buf(),
            ..SessionStorage::default()
        };
        let session = VaultSession::open_with(vault, &storage, |_| {}).unwrap();
        Extensions::new(Arc::new(session), Arc::default())
    }

    #[test]
    fn nothing_runs_until_enabled_on_this_device_and_the_choice_stays_outside_the_vault() {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        install(vault.path(), r#"{"message":"Ready"}"#);
        let extensions = open(vault.path(), data.path());

        assert!(!extensions.list()[0].enabled);
        assert!(
            extensions
                .run_command("alpha", "run", None, "2026-01-01")
                .is_err()
        );

        extensions.set_enabled("alpha", true).unwrap();
        assert!(extensions.list()[0].enabled);
        let run = extensions
            .run_command("alpha", "run", None, "2026-01-01")
            .unwrap();
        assert_eq!(run.message.as_deref(), Some("Ready"));
        assert!(!vault.path().join(".notes-app").join(ENABLED_FILE).exists());

        // Another device's data folder has not chosen it.
        let other = tempfile::tempdir().unwrap();
        drop(extensions);
        assert!(!open(vault.path(), other.path()).list()[0].enabled);
    }

    #[test]
    fn an_extension_that_changed_since_it_was_enabled_does_not_run() {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        install(vault.path(), r#"{"message":"Ready"}"#);
        let extensions = open(vault.path(), data.path());
        extensions.set_enabled("alpha", true).unwrap();

        install(vault.path(), r#"{"message":"Changed"}"#);
        assert!(!extensions.list()[0].enabled);
        assert!(
            extensions
                .run_command("alpha", "run", None, "2026-01-01")
                .is_err()
        );
    }

    #[test]
    fn a_broken_extension_is_a_problem_against_its_id_and_cannot_be_enabled() {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        install(vault.path(), "{}");
        fs::write(
            vault.path().join(".notes-app/extensions/alpha/m.wasm"),
            b"not wasm",
        )
        .unwrap();
        let extensions = open(vault.path(), data.path());

        assert!(extensions.set_enabled("alpha", true).is_err());
        assert!(!extensions.list()[0].enabled);
        let problems = extensions.problems();
        assert_eq!(problems[0].code, "extension.bad_module");
        assert_eq!(problems[0].key.as_deref(), Some("alpha"));
    }

    #[test]
    fn confirmed_patches_save_once_and_refuse_stale_or_drafted_notes() {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        fs::write(
            vault.path().join("Item.md"),
            "---\nstatus: open\n---\nEntry.\n",
        )
        .unwrap();
        let extensions = open(vault.path(), data.path());
        let drafts = DraftStore::open(
            &extensions
                .session
                .store_dir()
                .unwrap()
                .join("drafts.sqlite"),
        )
        .unwrap();
        let note_id = extensions
            .session
            .note_identity_id("Item.md")
            .unwrap()
            .unwrap();
        let revision = extensions
            .session
            .vault()
            .read_note("Item.md")
            .unwrap()
            .revision
            .hash;
        let patch = ExtensionPatch {
            note_id,
            path: "Item.md".into(),
            expected_rev: revision,
            ops: vec![
                json!({"kind": "property.value", "key": "status", "value": "done"}),
                json!({"kind": "property.add", "key": "owner", "value": "Alpha"}),
            ],
        };

        drafts.put("Item.md", "unsaved").unwrap();
        assert!(!extensions.apply_patch(&patch, &drafts).saved);
        drafts.delete("Item.md").unwrap();

        let outcome = extensions.apply_patch(&patch, &drafts);
        assert!(outcome.saved, "{:?}", outcome.message);
        let saved = fs::read_to_string(vault.path().join("Item.md")).unwrap();
        assert!(saved.contains("status: done") && saved.contains("owner: Alpha"));

        // The same revision is now stale and writes nothing.
        assert!(!extensions.apply_patch(&patch, &drafts).saved);
        assert_eq!(
            fs::read_to_string(vault.path().join("Item.md")).unwrap(),
            saved
        );
    }

    #[test]
    fn importers_and_exporters_run_through_the_same_gate() {
        let vault = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let picked = tempfile::tempdir().unwrap();
        fs::write(vault.path().join("Item.md"), "Entry.\n").unwrap();
        fs::write(picked.path().join("source.txt"), "raw").unwrap();
        let folder = vault.path().join(".notes-app/extensions/alpha");
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("manifest.json"),
            r#"{"manifest_version":1,"id":"alpha","name":"Alpha","version":"1",
               "module":"m.wasm","capabilities":["register_importer","register_exporter"],
               "entrypoints":[
                 {"name":"take","kind":"importer","title":"Take","accepts":["txt"]},
                 {"name":"give","kind":"exporter","title":"Give","produces":"txt"}]}"#,
        )
        .unwrap();
        let notes = r#"{"notes":[{"path":"Item.md","markdown":"New."}]}"#;
        let files = r#"{"files":[{"name":"item.txt","text":"Out"}]}"#;
        let quoted = |text: &str| text.replace('"', "\\\"");
        fs::write(
            folder.join("m.wasm"),
            wat::parse_str(format!(
                r#"(module
                  (memory (export "memory") 2)
                  (data (i32.const 16) "{}")
                  (data (i32.const 512) "{}")
                  (func (export "alloc") (param i32) (result i32) (i32.const 65536))
                  (func (export "take") (param i32 i32) (result i64)
                    (i64.or (i64.shl (i64.const 16) (i64.const 32)) (i64.const {})))
                  (func (export "give") (param i32 i32) (result i64)
                    (i64.or (i64.shl (i64.const 512) (i64.const 32)) (i64.const {}))))"#,
                quoted(notes),
                quoted(files),
                notes.len(),
                files.len(),
            ))
            .unwrap(),
        )
        .unwrap();
        let extensions = open(vault.path(), data.path());
        let source = picked.path().join("source.txt");
        assert!(
            extensions
                .plan_import("alpha", "take", &source, "2026-01-01")
                .is_err()
        );
        extensions.set_enabled("alpha", true).unwrap();

        // Planning writes nothing, and an existing note is never overwritten.
        let plan = extensions
            .plan_import("alpha", "take", &source, "2026-01-01")
            .unwrap();
        assert_ne!(plan[0].path, "Item.md");
        assert!(!vault.path().join(&plan[0].path).exists());
        let created = extensions.apply_import(plan).unwrap();
        assert_eq!(
            fs::read_to_string(vault.path().join(&created[0])).unwrap(),
            "New."
        );

        let written = extensions
            .export("alpha", "give", "Item.md", picked.path(), "2026-01-01")
            .unwrap();
        assert_eq!(written, ["item.txt"]);
        assert_eq!(
            fs::read_to_string(picked.path().join("item.txt")).unwrap(),
            "Out"
        );
    }
}
