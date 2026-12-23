//! The vault's free-form stylesheet as this device uses it (REQ-WRK-19 to REQ-WRK-21):
//! the per-device switch, loading through the filter in `css`, and the boot guard. The
//! switch and the guard's record live in the per-vault app data, never in the vault.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::css::{MAX_FREE_FORM_CSS_BYTES, read_free_form_css};
use crate::metadata::{DiagnosticSeverity, WorkspaceProblem};
use crate::{Error, Result};

/// The stylesheet, relative to the vault root.
pub const STYLESHEET_PATH: &str = ".notes-app/themes/free-form.css";
pub const SWITCH_FILE: &str = "free-form-css.json";
pub const BOOT_FILE: &str = "free-form-css-boot.json";
const MAX_STATE_BYTES: u64 = 4 * 1024;

/// What the renderer receives: serialized text only, never the raw file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
pub struct FreeFormCssLoad {
    /// The switch is on for this device, and this is not a safe start.
    pub enabled: bool,
    /// The switch is on, but the app was started with `--safe`, so nothing applies.
    pub safe_start: bool,
    /// The filtered stylesheet, without its layer. Empty when nothing applies.
    pub css: String,
    /// Names this version of the file. Empty when nothing was read.
    pub hash: String,
    /// The file was skipped as a whole, so a stylesheet already applied stays.
    pub keep_previous: bool,
}

/// A load, with what it reports for the diagnostics panel and the command line.
#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub load: FreeFormCssLoad,
    pub problems: Vec<WorkspaceProblem>,
    /// Bytes in the file, when it was read.
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Switch {
    On,
    /// A missing file, or `"enabled": false`.
    Off,
    /// The reason the file cannot be used. The CSS stays off.
    Invalid(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct BootRecord {
    version: u32,
    /// The version of the file this start applied.
    hash: String,
    ready: bool,
    /// Which start of the app wrote the record.
    #[serde(default)]
    run: String,
    #[serde(default)]
    last_good: Option<String>,
    /// The guard turned the CSS off, and nobody turned it on since.
    #[serde(default)]
    disabled: bool,
}

pub fn problem(code: &str, message: String) -> WorkspaceProblem {
    let severity = match code {
        "css.state_invalid" | "css.height_check" => DiagnosticSeverity::Error,
        _ => DiagnosticSeverity::Warning,
    };
    WorkspaceProblem {
        path: STYLESHEET_PATH.to_owned(),
        code: code.to_owned(),
        message,
        severity: Some(severity),
        key: None,
    }
}

/// The device-local folder of the vault at `root`, for a tool that opens no session.
pub fn store_dir(data_dir: &Path, root: &Path) -> Result<PathBuf> {
    let key = crate::read_vault_identity(root)?.ok_or_else(|| {
        Error::InvalidVaultIdentity("this folder has not been opened in the app yet".into())
    })?;
    Ok(crate::identity::store_dir(data_dir, &key))
}

fn io_error(path: &Path) -> impl Fn(std::io::Error) -> Error + '_ {
    |source| Error::Io {
        path: path.to_owned(),
        source,
    }
}

/// Reads at most `limit` bytes, plus one that shows there were more.
pub(crate) fn read_bounded(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn write_state(store: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let path = store.join(name);
    std::fs::create_dir_all(store).map_err(io_error(&path))?;
    let temporary = store.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
    let bytes = serde_json::to_vec(value).expect("plain state serializes");
    std::fs::write(&temporary, bytes)
        .and_then(|()| std::fs::rename(&temporary, &path))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            io_error(&path)(error)
        })
}

pub fn read_switch(store: &Path) -> Switch {
    let bytes = match read_bounded(&store.join(SWITCH_FILE), MAX_STATE_BYTES) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Switch::Off,
        Err(error) => return Switch::Invalid(error.to_string()),
    };
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Switch::Invalid("the file is too large".into());
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Switch::Invalid("it is not valid JSON".into());
    };
    if value.get("version").and_then(serde_json::Value::as_u64) != Some(1) {
        return Switch::Invalid("its version is not 1".into());
    }
    match value.get("enabled").and_then(serde_json::Value::as_bool) {
        Some(true) => Switch::On,
        Some(false) => Switch::Off,
        None => Switch::Invalid("`enabled` is not true or false".into()),
    }
}

/// Turns the CSS on or off for this device. A switch file that cannot be used is replaced:
/// this is how a person repairs it.
pub fn write_switch(store: &Path, enabled: bool) -> Result<()> {
    if enabled && let Some(mut record) = read_boot(store) {
        // Asking for it again is a fresh try, so an earlier failed start no longer counts.
        record.ready = true;
        record.disabled = false;
        write_state(store, BOOT_FILE, &record)?;
    }
    write_state(
        store,
        SWITCH_FILE,
        &serde_json::json!({ "version": 1, "enabled": enabled }),
    )
}

/// An unreadable record is no record: the guard then starts afresh.
fn read_boot(store: &Path) -> Option<BootRecord> {
    let bytes = read_bounded(&store.join(BOOT_FILE), MAX_STATE_BYTES).ok()?;
    serde_json::from_slice::<BootRecord>(&bytes)
        .ok()
        .filter(|record| record.version == 1)
}

/// Records that start `run` is about to apply `hash`. Returns false, with the CSS turned
/// off, when the last start applied a version that never became ready and never worked.
pub fn begin(store: &Path, run: &str, hash: &str) -> Result<bool> {
    let last = read_boot(store).unwrap_or_default();
    if last.run == run && last.hash == hash {
        return Ok(true);
    }
    let failed = last.version == 1
        && last.run != run
        && !last.ready
        && last.last_good.as_deref() != Some(last.hash.as_str());
    if failed {
        write_state(
            store,
            SWITCH_FILE,
            &serde_json::json!({ "version": 1, "enabled": false }),
        )?;
        write_state(
            store,
            BOOT_FILE,
            &BootRecord {
                disabled: true,
                ready: true,
                ..last
            },
        )?;
        return Ok(false);
    }
    write_state(
        store,
        BOOT_FILE,
        &BootRecord {
            version: 1,
            hash: hash.to_owned(),
            ready: false,
            run: run.to_owned(),
            last_good: last.last_good,
            disabled: false,
        },
    )?;
    Ok(true)
}

/// The workbench is usable. `applied` is false when the renderer refused this version.
pub fn ready(store: &Path, hash: &str, applied: bool) -> Result<()> {
    let Some(mut record) = read_boot(store).filter(|record| record.hash == hash) else {
        return Ok(());
    };
    record.ready = true;
    if applied {
        record.last_good = Some(hash.to_owned());
    }
    write_state(store, BOOT_FILE, &record)
}

/// Loads the stylesheet when this device's switch is on. With the switch off the file is
/// not read. A file that cannot be read now is an error and not an empty stylesheet, so
/// the caller keeps what it applied before.
pub fn load(root: &Path, store: Option<&Path>) -> Result<Loaded> {
    let Some(store) = store else {
        return Ok(Loaded::default());
    };
    match read_switch(store) {
        Switch::On => {
            let mut loaded = check(root)?;
            loaded.load.enabled = true;
            Ok(loaded)
        }
        Switch::Off => Ok(Loaded {
            problems: read_boot(store)
                .filter(|record| record.disabled)
                .map(|_| {
                    problem(
                        "css.boot_disabled",
                        "Free-form CSS was turned off, because the app did not finish starting with this file the last time. Correct the file, then turn it on again.".into(),
                    )
                })
                .into_iter()
                .collect(),
            ..Loaded::default()
        }),
        Switch::Invalid(reason) => Ok(Loaded {
            problems: vec![problem(
                "css.state_invalid",
                format!("{SWITCH_FILE} cannot be used, so free-form CSS stays off: {reason}."),
            )],
            ..Loaded::default()
        }),
    }
}

/// Reads and filters the file whatever the switch says.
pub fn check(root: &Path) -> Result<Loaded> {
    let path = root.join(STYLESHEET_PATH);
    let bytes = match read_bounded(&path, MAX_FREE_FORM_CSS_BYTES as u64) {
        Ok(bytes) => bytes,
        // No file means nothing to apply and nothing to report.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Loaded::default()),
        Err(error) => return Err(io_error(&path)(error)),
    };
    let size = std::fs::metadata(&path).map_or(bytes.len() as u64, |meta| meta.len());
    let keep_previous = bytes.len() > MAX_FREE_FORM_CSS_BYTES;
    // An oversized file is cut inside `read_bounded`, maybe within a character.
    let source = if keep_previous {
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        String::from_utf8(bytes).map_err(|_| Error::InvalidEncoding(STYLESHEET_PATH.into()))?
    };
    let read = read_free_form_css(&source);
    Ok(Loaded {
        load: FreeFormCssLoad {
            hash: blake3::hash(source.as_bytes()).to_hex().to_string(),
            css: read.css,
            keep_previous,
            ..FreeFormCssLoad::default()
        },
        problems: read
            .diagnostics
            .into_iter()
            .map(|found| {
                problem(
                    &found.code,
                    match found.line {
                        Some(line) => format!("Line {line}: {}", found.message),
                        None => found.message,
                    },
                )
            })
            .collect(),
        size: Some(size),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const SHEET: &str = ".item { color: red; }";

    struct Fixture {
        vault: tempfile::TempDir,
        store: tempfile::TempDir,
    }

    impl Fixture {
        fn new(sheet: Option<&[u8]>) -> Self {
            let fixture = Self {
                vault: tempfile::tempdir().unwrap(),
                store: tempfile::tempdir().unwrap(),
            };
            if let Some(sheet) = sheet {
                let path = fixture.vault.path().join(STYLESHEET_PATH);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, sheet).unwrap();
            }
            fixture
        }
        fn store(&self) -> &Path {
            self.store.path()
        }
        fn load(&self) -> Loaded {
            load(self.vault.path(), Some(self.store())).unwrap()
        }
    }

    fn codes(loaded: &Loaded) -> Vec<&str> {
        loaded
            .problems
            .iter()
            .map(|issue| issue.code.as_str())
            .collect()
    }

    #[test]
    fn a_missing_or_off_switch_applies_nothing_whatever_the_file_holds() {
        let fixture = Fixture::new(Some(SHEET.as_bytes()));
        assert_eq!(fixture.load().load, FreeFormCssLoad::default());
        write_switch(fixture.store(), false).unwrap();
        assert_eq!(fixture.load().load, FreeFormCssLoad::default());
        assert!(fixture.load().problems.is_empty());
        let without_store = load(fixture.vault.path(), None).unwrap();
        assert_eq!(without_store.load, FreeFormCssLoad::default());
    }

    #[test]
    fn an_invalid_switch_keeps_the_css_off_and_can_be_repaired() {
        let fixture = Fixture::new(Some(SHEET.as_bytes()));
        for text in [
            "not json",
            "[]",
            r#"{ "enabled": true }"#,
            r#"{ "version": 2, "enabled": true }"#,
            r#"{ "version": 1, "enabled": "yes" }"#,
        ] {
            fs::write(fixture.store().join(SWITCH_FILE), text).unwrap();
            let loaded = fixture.load();
            assert_eq!(loaded.load, FreeFormCssLoad::default(), "{text}");
            assert_eq!(codes(&loaded), ["css.state_invalid"], "{text}");
        }
        write_switch(fixture.store(), true).unwrap();
        assert!(fixture.load().load.enabled);
        // No temporary file is left behind.
        assert_eq!(fs::read_dir(fixture.store()).unwrap().count(), 1);
    }

    #[test]
    fn an_on_switch_loads_the_filtered_file_and_an_absent_file_is_silent() {
        let fixture = Fixture::new(Some(
            b"@import url(\"https://example.test/a.css\");\n.item { color: red; }",
        ));
        write_switch(fixture.store(), true).unwrap();
        let loaded = fixture.load();
        assert!(loaded.load.enabled && loaded.load.css.contains(".item"));
        assert!(!loaded.load.css.contains("example.test"));
        assert_eq!(codes(&loaded), ["css.blocked_at_rule"]);
        assert!(loaded.problems[0].message.starts_with("Line 1: "));

        let empty = Fixture::new(None);
        write_switch(empty.store(), true).unwrap();
        let loaded = empty.load();
        assert!(loaded.load.enabled && loaded.load.css.is_empty() && loaded.problems.is_empty());
    }

    #[test]
    fn an_oversized_or_unreadable_file_never_replaces_what_is_applied() {
        let fixture = Fixture::new(Some(&vec![b' '; MAX_FREE_FORM_CSS_BYTES + 1]));
        write_switch(fixture.store(), true).unwrap();
        let loaded = fixture.load();
        assert!(loaded.load.keep_previous && loaded.load.css.is_empty());
        assert_eq!(codes(&loaded), ["css.too_large"]);

        let invalid = Fixture::new(Some(&[0xff, 0xfe, b'{']));
        write_switch(invalid.store(), true).unwrap();
        assert!(load(invalid.vault.path(), Some(invalid.store())).is_err());
    }

    #[test]
    fn a_start_that_never_became_ready_turns_the_css_off() {
        let fixture = Fixture::new(Some(SHEET.as_bytes()));
        let store = fixture.store();
        write_switch(store, true).unwrap();
        assert!(begin(store, "one", "a").unwrap());
        // A reload in the same start is not a failed start.
        assert!(begin(store, "one", "b").unwrap());
        assert!(!begin(store, "two", "b").unwrap());
        assert_eq!(read_switch(store), Switch::Off);
        assert_eq!(codes(&fixture.load()), ["css.boot_disabled"]);

        // Turning it on again clears the report and gives the file another try.
        write_switch(store, true).unwrap();
        assert!(fixture.load().problems.is_empty());
        assert!(begin(store, "three", "b").unwrap());
    }

    #[test]
    fn a_failed_start_with_a_version_that_worked_before_changes_nothing() {
        let fixture = Fixture::new(Some(SHEET.as_bytes()));
        let store = fixture.store();
        write_switch(store, true).unwrap();
        assert!(begin(store, "one", "a").unwrap());
        ready(store, "a", true).unwrap();
        assert!(begin(store, "two", "a").unwrap());
        assert!(begin(store, "three", "a").unwrap());
        assert_eq!(read_switch(store), Switch::On);

        // A refused version is no failed start, and it is not a good version either.
        assert!(begin(store, "three", "b").unwrap());
        ready(store, "b", false).unwrap();
        assert!(begin(store, "four", "b").unwrap());
        assert!(!begin(store, "five", "b").unwrap());
    }
}
