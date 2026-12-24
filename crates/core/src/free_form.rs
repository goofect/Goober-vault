//! The vault's free-form stylesheet as this device uses it (REQ-WRK-19 to REQ-WRK-21):
//! the per-device switch, loading through the filter in `css`, and the boot guard. The
//! switch and the guard's record live in the per-vault app data, never in the vault.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::css::{MAX_FREE_FORM_CSS_BYTES, read_free_form_css, with_theme_names};
use crate::metadata::{DiagnosticSeverity, WorkspaceProblem};
use crate::theme::{load_theme, valid_theme_id};
use crate::{Error, Result};

/// The stylesheet, relative to the vault root.
pub const STYLESHEET_PATH: &str = ".notes-app/themes/free-form.css";
pub const SWITCH_FILE: &str = "free-form-css.json";
pub const BOOT_FILE: &str = "free-form-css-boot.json";
const THEMES_DIR: &str = ".notes-app/themes";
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
    /// The chosen theme's own stylesheet, filtered. It goes in a layer under the vault's.
    pub theme_css: String,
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

/// The theme whose own stylesheet applies: the one whose values are in use, so this
/// device's choice or else the one the vault binds.
pub fn chosen_theme(root: &Path, device_choice: Option<&str>) -> Option<String> {
    load_theme(&root.join(THEMES_DIR), device_choice).theme_id
}

/// The stylesheet a theme brings, beside its values. A theme named `free-form` has none
/// of its own, because that file is the vault's.
fn theme_stylesheet_path(theme: &str) -> Option<String> {
    (valid_theme_id(theme) && theme != "free-form").then(|| format!("{THEMES_DIR}/{theme}.css"))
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

/// Loads the stylesheets when this device's switch is on. With the switch off no file is
/// read. A vault file that cannot be read now is an error and not an empty stylesheet, so
/// the caller keeps what it applied before.
pub fn load(root: &Path, store: Option<&Path>, theme: Option<&str>) -> Result<Loaded> {
    let Some(store) = store else {
        return Ok(Loaded::default());
    };
    match read_switch(store) {
        Switch::On => {
            let mut loaded = check(root, theme)?;
            loaded.load.enabled = true;
            loaded.load.css = with_theme_names(loaded.load.css);
            loaded.load.theme_css = with_theme_names(loaded.load.theme_css);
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

/// Reads and filters the stylesheets whether or not the switch is on: the chosen theme's
/// own file and the vault's, each on its own, so that the vault's rules win where both speak.
pub fn check(root: &Path, theme: Option<&str>) -> Result<Loaded> {
    let mut loaded = check_file(root, STYLESHEET_PATH)?;
    let Some(path) = theme.and_then(theme_stylesheet_path) else {
        return Ok(loaded);
    };
    // A theme's file that cannot be used is left out, and the vault's still applies.
    let own = match check_file(root, &path) {
        Ok(own) => own,
        Err(error) => {
            let mut found = problem(
                "css.unreadable",
                format!("The file cannot be read now: {error}"),
            );
            found.path = path;
            loaded.problems.push(found);
            return Ok(loaded);
        }
    };
    if !own.load.css.is_empty() {
        loaded.load.theme_css = own.load.css;
        loaded.load.hash = if loaded.load.hash.is_empty() {
            own.load.hash
        } else {
            let both = own.load.hash + &loaded.load.hash;
            blake3::hash(both.as_bytes()).to_hex().to_string()
        };
    }
    loaded.problems.extend(own.problems);
    Ok(loaded)
}

fn check_file(root: &Path, relative: &str) -> Result<Loaded> {
    let path = root.join(relative);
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
        String::from_utf8(bytes).map_err(|_| Error::InvalidEncoding(relative.into()))?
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
                let message = match found.line {
                    Some(line) => format!("Line {line}: {}", found.message),
                    None => found.message,
                };
                WorkspaceProblem {
                    path: relative.to_owned(),
                    ..problem(&found.code, message)
                }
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
            load(self.vault.path(), Some(self.store()), None).unwrap()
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
        let without_store = load(fixture.vault.path(), None, None).unwrap();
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
        assert!(load(invalid.vault.path(), Some(invalid.store()), None).is_err());
    }

    #[test]
    fn the_chosen_theme_brings_its_own_file_in_front_of_the_vaults() {
        let fixture = Fixture::new(Some(SHEET.as_bytes()));
        let themes = fixture.vault.path().join(THEMES_DIR);
        fs::write(
            themes.join("alpha.tokens.json"),
            r#"{ "id": "alpha", "name": "Alpha", "tokens": { "--radius": "0px" } }"#,
        )
        .unwrap();
        fs::write(themes.join("alpha.css"), ".entry { color: blue; }").unwrap();
        fs::write(themes.join("bindings.json"), r#"{ "default": "alpha" }"#).unwrap();
        write_switch(fixture.store(), true).unwrap();
        let alone = fixture.load().load;

        let root = fixture.vault.path();
        let theme = chosen_theme(root, None);
        assert_eq!(theme.as_deref(), Some("alpha"));
        let both = load(root, Some(fixture.store()), theme.as_deref()).unwrap();
        assert!(both.load.theme_css.contains(".entry") && !both.load.css.contains(".entry"));
        assert!(both.load.css.contains(".item"));
        assert_ne!(both.load.hash, alone.hash);

        // This device's choice wins, and a theme with no values brings nothing.
        assert_eq!(chosen_theme(root, Some("beta")), None);

        // The switch holds the theme's file back too.
        write_switch(fixture.store(), false).unwrap();
        let off = load(root, Some(fixture.store()), Some("alpha")).unwrap();
        assert!(
            off.load.css.is_empty() && off.load.theme_css.is_empty() && off.problems.is_empty()
        );
    }

    #[test]
    fn a_themes_file_is_filtered_reported_by_name_and_never_takes_the_vaults_down() {
        let fixture = Fixture::new(Some(SHEET.as_bytes()));
        let own = fixture.vault.path().join(THEMES_DIR).join("alpha.css");
        write_switch(fixture.store(), true).unwrap();
        let load_it = || load(fixture.vault.path(), Some(fixture.store()), Some("alpha")).unwrap();

        fs::write(
            &own,
            "@import url(\"https://example.test/a.css\");\n.entry { color: blue; }",
        )
        .unwrap();
        let loaded = load_it();
        assert!(!loaded.load.css.contains("example.test"));
        assert_eq!(codes(&loaded), ["css.blocked_at_rule"]);
        assert_eq!(loaded.problems[0].path, ".notes-app/themes/alpha.css");

        for (bytes, code) in [
            (vec![b' '; MAX_FREE_FORM_CSS_BYTES + 1], "css.too_large"),
            (vec![0xff, 0xfe, b'{'], "css.unreadable"),
        ] {
            fs::write(&own, bytes).unwrap();
            let loaded = load_it();
            assert!(loaded.load.css.contains(".item") && !loaded.load.keep_previous);
            assert_eq!(codes(&loaded), [code]);
            assert_eq!(loaded.problems[0].path, ".notes-app/themes/alpha.css");
        }

        // The vault's file is not read a second time as a theme's.
        let same = load(
            fixture.vault.path(),
            Some(fixture.store()),
            Some("free-form"),
        )
        .unwrap();
        assert_eq!(same.load.css.matches(".item").count(), 1);
    }

    #[test]
    fn a_test_designs_stylesheet_passes_the_filter_untouched() {
        let read = read_free_form_css(include_str!("../../../fixtures/designs/themes/glass.css"));
        assert!(read.diagnostics.is_empty() && read.css.contains("@keyframes"));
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
