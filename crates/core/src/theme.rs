//! Reader for the documented flat theme format used by the semantic token sheet.
//!
//! The loader returns only overrides. The existing CSS sheet remains the base layer, so a
//! missing or invalid theme naturally falls back to the shipped tokens without duplicating
//! them here.

use std::collections::{BTreeMap, HashMap};
#[cfg(windows)]
use std::fs::File;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

pub(crate) mod backdrop;
mod edit;
mod parts;
mod values;

pub use backdrop::{BACKDROP_EXTENSIONS, BACKDROP_LIMIT_BYTES};
pub use edit::{ThemeDocument, preview_theme};
pub(crate) use edit::{copy_bytes, empty_bytes, read_document, rewrite, theme_bytes};

const MAX_BINDINGS_BYTES: u64 = 64 * 1024;
const MAX_THEME_BYTES: u64 = 1_048_576;
const MAX_THEME_TOKENS: usize = 2_048;
const CONTRAST_ROUNDING_EPSILON: f64 = 8.0 * f64::EPSILON;
const CONTRAST_ADJUSTMENT_STEPS: u32 = 1024;
const THEME_TEXT_FOREGROUNDS: [&str; 4] =
    ["--text-primary", "--text-secondary", "--danger", "--accent"];
// Keep the inclusive 22.4px / 1.6em boundary exact for decimal token values.
const FIXED_EDITOR_LINE_HEIGHT_TENTHS_PX: u32 = 224;
const LARGEST_HEADING_FACTOR_TENTHS: u32 = 16;
const ROOT_FONT_SIZE_PX: f64 = 16.0;
const MAX_RADIUS_PX: f64 = 48.0;
const MAX_CONTROL_RADIUS_PX: f64 = 999.0;
const MAX_BORDER_WIDTH_PX: f64 = 8.0;
const MAX_BLUR_PX: f64 = 40.0;
const MAX_PRESS_OFFSET_PX: f64 = 4.0;
const MIN_SPACE_PX: f64 = 3.0;
const MAX_SPACE_PX: f64 = 6.0;
const MAX_FRAME_GAP_PX: f64 = 48.0;
const MAX_SHADOW_PX: f64 = 32.0;
const MAX_PANE_GAP_PX: f64 = 32.0;
const MAX_LABEL_TRACKING_EM: f64 = 0.2;
const MIN_DISPLAY_EM: f64 = 1.0;
const MAX_DISPLAY_EM: f64 = 4.0;
/// Alpha of the selection and highlight tints a theme's own colors make.
const SELECTION_ALPHA: f64 = 0.09;
const MARK_ALPHA: f64 = 0.35;
/// Gradients a theme may lay on parts of the window: theme name and page name.
const PAINTS: [(&str, &str); 7] = [
    ("--paint-window", "--surface-window"),
    ("--paint-space", "--space-paint"),
    ("--paint-tab", "--tab-paint"),
    ("--paint-sidebar", "--sidebar-paint"),
    ("--paint-bar", "--bar-paint"),
    ("--paint-menu", "--menu-paint"),
    ("--paint-control", "--control-paint"),
];
/// Shadow lists, which carry colors and so belong to light or dark.
const SHADOWS: [(&str, &str); 5] = [
    ("--shadow-space", "--pane-shadow"),
    ("--shadow-menu", "--shadow"),
    ("--shadow-control", "--control-shadow"),
    ("--shadow-pressed", "--pressed-shadow"),
    ("--heading-glow", "--heading-glow"),
];
/// The shape of the small marks a look draws. `None` draws no mark.
const ORNAMENT_SHAPES: [(&str, Option<&str>); 4] = [
    ("burst", None),
    ("circle", Some("circle(50%)")),
    ("square", Some("inset(20%)")),
    ("none", Some("none")),
];
const SOFT_GLOW: &str = "radial-gradient(70% 45% at 55% 0, var(--surface-elevated), transparent)";
/// The appearances colors are checked against: `false` is light and `true` is dark.
const BOTH_APPEARANCES: &[bool] = &[false, true];
const MAX_TEXT_SIZE_PX: f64 =
    (FIXED_EDITOR_LINE_HEIGHT_TENTHS_PX / LARGEST_HEADING_FACTOR_TENTHS) as f64;
const MAX_TEXT_SIZE_REM: f64 = MAX_TEXT_SIZE_PX / ROOT_FONT_SIZE_PX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ThemeDiagnosticSeverity {
    Info,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ThemeDiagnosticKind {
    MissingBinding,
    InvalidBinding,
    UnknownTheme,
    InvalidTheme,
    MissingReference,
    Cycle,
    UnknownColorSpace,
    UnsupportedColorSpace,
    Contrast,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ThemeDiagnostic {
    /// A vault-relative declaration path, or `workspace-state.json` for the local override.
    pub path: String,
    pub kind: ThemeDiagnosticKind,
    pub severity: ThemeDiagnosticSeverity,
    pub message: String,
}

/// Theme overrides for the semantic CSS variables. Empty overrides mean the base sheet wins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ThemeLoad {
    pub theme_id: Option<String>,
    /// Applied in light and dark alike.
    pub css_variables: BTreeMap<String, String>,
    /// Applied in light only, when the theme has a `dark` part.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub light_css_variables: Option<BTreeMap<String, String>>,
    /// Applied in dark only.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub dark_css_variables: Option<BTreeMap<String, String>>,
    pub diagnostics: Vec<ThemeDiagnostic>,
    /// Native shell selection; intentionally excluded from the Host API and CSS.
    #[serde(skip)]
    #[ts(skip)]
    pub window_material: WindowMaterial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowMaterial {
    None,
    Auto,
    Vibrancy,
    Mica,
    Acrylic,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeBindings {
    default: String,
}

#[derive(Debug)]
struct ThemeError {
    kind: ThemeDiagnosticKind,
    message: String,
}

impl ThemeError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            kind: ThemeDiagnosticKind::InvalidTheme,
            message: message.into(),
        }
    }
}

fn diagnostic(
    path: impl Into<String>,
    kind: ThemeDiagnosticKind,
    severity: ThemeDiagnosticSeverity,
    message: impl Into<String>,
) -> ThemeDiagnostic {
    ThemeDiagnostic {
        path: path.into(),
        kind,
        severity,
        message: message.into(),
    }
}

fn fallback(diagnostics: Vec<ThemeDiagnostic>) -> ThemeLoad {
    ThemeLoad {
        theme_id: None,
        css_variables: BTreeMap::new(),
        light_css_variables: None,
        dark_css_variables: None,
        diagnostics,
        window_material: WindowMaterial::None,
    }
}

/// A theme a person can choose: one whose file loads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct ThemeChoice {
    pub id: String,
    pub name: String,
}

/// What a person can choose from, and what this device chose.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
pub struct ThemeList {
    pub themes: Vec<ThemeChoice>,
    /// This device's choice. Without one, the theme the vault binds applies.
    pub chosen: Option<String>,
}

/// More files than this in the themes folder are not listed.
const MAX_LISTED_THEMES: usize = 200;

/// Why each theme file that does not load is left out of the list.
pub fn unloadable_themes(theme_directory: &Path) -> Vec<ThemeDiagnostic> {
    if theme_directory_problem(theme_directory).is_some() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(theme_directory) else {
        return Vec::new();
    };
    let listed = list_themes(theme_directory);
    let mut ids: Vec<String> = entries
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let id = name.strip_suffix(".tokens.json")?;
            (valid_theme_id(id) && !listed.iter().any(|theme| theme.id == id))
                .then(|| id.to_string())
        })
        .collect();
    ids.sort();
    ids.truncate(MAX_LISTED_THEMES);
    ids.iter()
        .flat_map(|id| load_theme(theme_directory, Some(id)).diagnostics)
        .collect()
}

/// Every theme whose file loads, by name. A file that does not load is left out.
pub fn list_themes(theme_directory: &Path) -> Vec<ThemeChoice> {
    if theme_directory_problem(theme_directory).is_some() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(theme_directory) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = entries
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let id = name.strip_suffix(".tokens.json")?;
            valid_theme_id(id).then(|| id.to_string())
        })
        .collect();
    ids.sort();
    ids.truncate(MAX_LISTED_THEMES);
    let mut themes: Vec<ThemeChoice> = ids
        .into_iter()
        .filter_map(|id| {
            let path = theme_directory.join(format!("{id}.tokens.json"));
            let bytes = read_json_bytes(&path, MAX_THEME_BYTES).ok()??;
            let document = serde_json::from_slice::<Value>(json_payload(&bytes)).ok()?;
            parse_theme(&document, &id).ok()?;
            let name = document.get("name")?.as_str()?.to_string();
            Some(ThemeChoice { id, name })
        })
        .collect();
    themes.sort_by_key(|theme| theme.name.to_lowercase());
    themes
}

/// Loads the selected `.notes-app/themes/<id>.tokens.json` file.
///
/// A valid device-local override wins over `bindings.json`. Any invalid or missing selection
/// returns no overrides, leaving the CSS base token layer in effect.
pub fn load_theme(theme_directory: &Path, active_theme_override: Option<&str>) -> ThemeLoad {
    let mut diagnostics = Vec::new();
    if let Some(message) = theme_directory_problem(theme_directory) {
        diagnostics.push(diagnostic(
            ".notes-app/themes/",
            ThemeDiagnosticKind::InvalidBinding,
            ThemeDiagnosticSeverity::Warning,
            message,
        ));
        return fallback(diagnostics);
    }
    let selected_id = if let Some(override_id) = active_theme_override {
        if !valid_theme_id(override_id) {
            diagnostics.push(diagnostic(
                "workspace-state.json",
                ThemeDiagnosticKind::InvalidBinding,
                ThemeDiagnosticSeverity::Warning,
                "The device-local active theme ID is invalid; base tokens are in use.",
            ));
            return fallback(diagnostics);
        }
        override_id.to_string()
    } else {
        let binding_path = theme_directory.join("bindings.json");
        match read_json_bytes(&binding_path, MAX_BINDINGS_BYTES) {
            Ok(None) => {
                diagnostics.push(diagnostic(
                    ".notes-app/themes/bindings.json",
                    ThemeDiagnosticKind::MissingBinding,
                    ThemeDiagnosticSeverity::Info,
                    "No active theme is declared; base tokens are in use.",
                ));
                return fallback(diagnostics);
            }
            Ok(Some(bytes)) => {
                let binding = serde_json::from_slice::<ThemeBindings>(json_payload(&bytes));
                match binding {
                    Ok(binding) if valid_theme_id(&binding.default) => binding.default,
                    Ok(_) | Err(_) => {
                        diagnostics.push(diagnostic(
                            ".notes-app/themes/bindings.json",
                            ThemeDiagnosticKind::InvalidBinding,
                            ThemeDiagnosticSeverity::Warning,
                            "The active theme binding is invalid; base tokens are in use.",
                        ));
                        return fallback(diagnostics);
                    }
                }
            }
            Err(message) => {
                diagnostics.push(diagnostic(
                    ".notes-app/themes/bindings.json",
                    ThemeDiagnosticKind::InvalidBinding,
                    ThemeDiagnosticSeverity::Warning,
                    message,
                ));
                return fallback(diagnostics);
            }
        }
    };

    let theme_relative = format!(".notes-app/themes/{selected_id}.tokens.json");
    let theme_path = theme_directory.join(format!("{selected_id}.tokens.json"));
    let bytes = match read_json_bytes(&theme_path, MAX_THEME_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            diagnostics.push(diagnostic(
                theme_relative,
                ThemeDiagnosticKind::UnknownTheme,
                ThemeDiagnosticSeverity::Info,
                "The selected theme file is missing; base tokens are in use.",
            ));
            return fallback(diagnostics);
        }
        Err(message) => {
            diagnostics.push(diagnostic(
                theme_relative,
                ThemeDiagnosticKind::InvalidTheme,
                ThemeDiagnosticSeverity::Warning,
                message,
            ));
            return fallback(diagnostics);
        }
    };

    let parsed = serde_json::from_slice::<Value>(json_payload(&bytes)).map_err(|error| {
        ThemeError::invalid(format!("The theme file is not valid JSON: {error}."))
    });
    let (window_material, unknown_window_material) = parsed
        .as_ref()
        .map_or((WindowMaterial::None, false), |document| {
            parse_window_material(document)
        });
    if unknown_window_material {
        diagnostics.push(diagnostic(
            theme_relative.clone(),
            ThemeDiagnosticKind::InvalidTheme,
            ThemeDiagnosticSeverity::Info,
            "The `--window-material` token is unknown; native window materials are disabled.",
        ));
    }
    let result = parsed.and_then(|document| parse_theme(&document, &selected_id));
    match result {
        Ok(variables) => ThemeLoad {
            diagnostics: {
                diagnostics.extend(variables.warnings.into_iter().map(|warning| {
                    diagnostic(
                        theme_relative.clone(),
                        ThemeDiagnosticKind::Contrast,
                        ThemeDiagnosticSeverity::Warning,
                        warning,
                    )
                }));
                diagnostics
            },
            theme_id: Some(selected_id),
            css_variables: variables.shared,
            light_css_variables: variables.light,
            dark_css_variables: variables.dark,
            window_material,
        },
        Err(error) => {
            diagnostics.push(diagnostic(
                theme_relative,
                error.kind,
                ThemeDiagnosticSeverity::Warning,
                format!("{} Base tokens are in use.", error.message),
            ));
            fallback(diagnostics)
        }
    }
}

pub(crate) fn valid_theme_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn parse_window_material(document: &Value) -> (WindowMaterial, bool) {
    let Some(value) = document
        .get("tokens")
        .and_then(Value::as_object)
        .and_then(|tokens| tokens.get("--window-material"))
    else {
        return (WindowMaterial::None, false);
    };
    match value.as_str() {
        Some("none") => (WindowMaterial::None, false),
        Some("auto") => (WindowMaterial::Auto, false),
        Some("vibrancy") => (WindowMaterial::Vibrancy, false),
        Some("mica") => (WindowMaterial::Mica, false),
        Some("acrylic") => (WindowMaterial::Acrylic, false),
        _ => (WindowMaterial::None, true),
    }
}

fn read_json_bytes(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    read_json_bytes_with_availability(path, limit, crate::vault::content_availability)
}

fn read_json_bytes_with_availability(
    path: &Path,
    limit: u64,
    content_availability: impl Fn(&fs::Metadata) -> crate::vault::ContentAvailability,
) -> Result<Option<Vec<u8>>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("The declaration file could not be read.".into()),
    };
    if !metadata.file_type().is_file() {
        return Err("The declaration path must be a regular file, not a link or folder.".into());
    }
    // Opening a cloud placeholder may start a provider download, so check metadata first.
    if content_availability(&metadata) == crate::vault::ContentAvailability::Unavailable {
        return Err("The declaration file contents are currently unavailable.".into());
    }
    if metadata.len() > limit {
        return Err(format!(
            "The declaration file exceeds the {limit}-byte limit."
        ));
    }
    #[cfg(not(windows))]
    let mut options = OpenOptions::new();
    #[cfg(not(windows))]
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    let file = windows_declaration_file(path)?;
    #[cfg(not(windows))]
    let file = options
        .open(path)
        .map_err(|_| "The declaration file could not be read.")?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "The declaration file could not be read.")?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "The declaration file exceeds the {limit}-byte limit."
        ));
    }
    Ok(Some(bytes))
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowsReadPlan {
    ReadGuardHandle,
    FollowAndVerifyIdentity,
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowsDeclarationKind {
    Regular,
    SymbolicLink,
    CloudFilesPlaceholder,
    OtherReparsePoint,
}

#[cfg(any(windows, test))]
fn windows_read_plan(
    kind: WindowsDeclarationKind,
    availability: crate::vault::ContentAvailability,
) -> Result<WindowsReadPlan, String> {
    match kind {
        WindowsDeclarationKind::SymbolicLink => {
            Err("The declaration path must be a regular file, not a link or folder.".into())
        }
        WindowsDeclarationKind::OtherReparsePoint => {
            Err("The declaration file uses an unsupported reparse point.".into())
        }
        WindowsDeclarationKind::CloudFilesPlaceholder
            if availability == crate::vault::ContentAvailability::Unavailable =>
        {
            Err("The declaration file contents are currently unavailable.".into())
        }
        WindowsDeclarationKind::CloudFilesPlaceholder => {
            Ok(WindowsReadPlan::FollowAndVerifyIdentity)
        }
        WindowsDeclarationKind::Regular
            if availability == crate::vault::ContentAvailability::Unavailable =>
        {
            Err("The declaration file contents are currently unavailable.".into())
        }
        WindowsDeclarationKind::Regular => Ok(WindowsReadPlan::ReadGuardHandle),
    }
}

#[cfg(any(windows, test))]
fn windows_cloud_files_reparse_tag(tag: u32) -> bool {
    // CLOUD through CLOUD_F differ in the four bits masked here.
    tag & 0xFFFF_0FFF == 0x9000_001A
}

#[cfg(windows)]
fn windows_declaration_file(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_ID_INFO_CLASS: i32 = 18;
    #[repr(C)]
    struct FileAttributeTagInfo {
        _file_attributes: u32,
        reparse_tag: u32,
    }
    #[repr(C)]
    struct FileIdInfo {
        volume_serial_number: u64,
        file_id: [u8; 16],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            file: *mut std::ffi::c_void,
            information_class: i32,
            information: *mut std::ffi::c_void,
            buffer_size: u32,
        ) -> i32;
    }

    let mut guarded_options = OpenOptions::new();
    guarded_options
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    let guarded_file = guarded_options
        .open(path)
        .map_err(|_| "The declaration file could not be read.")?;
    let guarded_metadata = guarded_file
        .metadata()
        .map_err(|_| "The declaration file could not be read.")?;
    let reparse_point = guarded_metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    let reparse_tag = if reparse_point {
        let mut info = FileAttributeTagInfo {
            _file_attributes: 0,
            reparse_tag: 0,
        };
        // SAFETY: the guarded handle is live, and `info` is a correctly sized output buffer.
        let succeeded = unsafe {
            GetFileInformationByHandleEx(
                guarded_file.as_raw_handle(),
                9,
                (&mut info as *mut FileAttributeTagInfo).cast(),
                std::mem::size_of::<FileAttributeTagInfo>() as u32,
            )
        };
        if succeeded == 0 {
            return Err("The declaration file could not be inspected.".into());
        }
        info.reparse_tag
    } else {
        0
    };
    let kind = if guarded_metadata.file_type().is_symlink() {
        WindowsDeclarationKind::SymbolicLink
    } else if !reparse_point {
        WindowsDeclarationKind::Regular
    } else if windows_cloud_files_reparse_tag(reparse_tag) {
        WindowsDeclarationKind::CloudFilesPlaceholder
    } else {
        WindowsDeclarationKind::OtherReparsePoint
    };
    let plan = windows_read_plan(kind, crate::vault::content_availability(&guarded_metadata))?;

    match plan {
        WindowsReadPlan::ReadGuardHandle => Ok(guarded_file),
        WindowsReadPlan::FollowAndVerifyIdentity => {
            // Follow an available Cloud Files placeholder so it yields its contents, then
            // compare file IDs to reject a path swap.
            let followed_file = OpenOptions::new()
                .read(true)
                .open(path)
                .map_err(|_| "The declaration file could not be read.")?;
            let mut guarded_id = FileIdInfo {
                volume_serial_number: 0,
                file_id: [0; 16],
            };
            let mut followed_id = FileIdInfo {
                volume_serial_number: 0,
                file_id: [0; 16],
            };
            // SAFETY: both handles are live and each output buffer matches FILE_ID_INFO.
            let identities_read = unsafe {
                GetFileInformationByHandleEx(
                    guarded_file.as_raw_handle(),
                    FILE_ID_INFO_CLASS,
                    (&mut guarded_id as *mut FileIdInfo).cast(),
                    std::mem::size_of::<FileIdInfo>() as u32,
                ) != 0
                    && GetFileInformationByHandleEx(
                        followed_file.as_raw_handle(),
                        FILE_ID_INFO_CLASS,
                        (&mut followed_id as *mut FileIdInfo).cast(),
                        std::mem::size_of::<FileIdInfo>() as u32,
                    ) != 0
            };
            if !identities_read {
                return Err("The declaration file could not be inspected.".into());
            }
            if guarded_id.volume_serial_number != followed_id.volume_serial_number
                || guarded_id.file_id != followed_id.file_id
            {
                return Err("The declaration file could not be read.".into());
            }
            Ok(followed_file)
        }
    }
}

fn json_payload(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

fn theme_directory_problem(path: &Path) -> Option<String> {
    for (directory, name) in [(path.parent(), ".notes-app"), (Some(path), "themes")] {
        let Some(directory) = directory else {
            continue;
        };
        match fs::symlink_metadata(directory) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Some(format!("The {name} directory must not be a symbolic link."));
            }
            Ok(metadata) if !metadata.file_type().is_dir() => {
                return Some(format!("The {name} path must be a directory."));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(_) => return Some(format!("The {name} directory could not be inspected.")),
        }
    }
    None
}

#[derive(Clone)]
struct ThemeColor {
    css: String,
    linear_rgb: [f64; 3],
    alpha: f64,
}

struct ThemeVariables {
    shared: BTreeMap<String, String>,
    light: Option<BTreeMap<String, String>>,
    dark: Option<BTreeMap<String, String>>,
    /// Parts that apply but may be hard to read.
    warnings: Vec<String>,
}

fn parse_theme(document: &Value, selected_id: &str) -> Result<ThemeVariables, ThemeError> {
    let root = document
        .as_object()
        .ok_or_else(|| ThemeError::invalid("A theme file must contain a JSON object."))?;
    parse_flat_theme(root, selected_id)
}

fn parse_flat_theme(
    root: &Map<String, Value>,
    selected_id: &str,
) -> Result<ThemeVariables, ThemeError> {
    if root
        .keys()
        .any(|key| !matches!(key.as_str(), "id" | "name" | "tokens" | "dark"))
    {
        return Err(ThemeError::invalid(
            "A flat theme may contain only `id`, `name`, `tokens`, and `dark`.",
        ));
    }
    if root.get("id").and_then(Value::as_str) != Some(selected_id) {
        return Err(ThemeError::invalid(
            "The theme file ID does not match its selected theme ID.",
        ));
    }
    root.get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty() && name.len() <= 128)
        .ok_or_else(|| ThemeError::invalid("A flat theme must have a short, non-empty name."))?;
    let tokens = root
        .get("tokens")
        .and_then(Value::as_object)
        .ok_or_else(|| ThemeError::invalid("A flat theme must contain a `tokens` object."))?;
    let dark = match root.get("dark") {
        None => None,
        Some(Value::Object(dark)) => Some(dark),
        Some(_) => {
            return Err(ThemeError::invalid(
                "A theme's `dark` part must be an object.",
            ));
        }
    };
    if tokens.len() + dark.map_or(0, Map::len) > MAX_THEME_TOKENS {
        return Err(ThemeError::invalid(format!(
            "The theme contains more than {MAX_THEME_TOKENS} tokens."
        )));
    }

    let mut shared = BTreeMap::new();
    let mut colors = Vec::new();
    let mut shadow_size = None;
    let mut hard_shadow = false;
    for (name, value) in tokens {
        if name == "--window-material" {
            continue;
        }
        match name.as_str() {
            "--text-size" => {
                shared.insert(name.clone(), flat_dimension_css(value)?);
            }
            "--font-text" => {
                let family = flat_font_family_css(value)?;
                // One typeface chosen for a note's text is for its headings too.
                if !tokens.contains_key("--font-heading") {
                    shared.insert("--font-heading".into(), family.clone());
                }
                shared.insert(name.clone(), family);
            }
            "--font-ui" | "--font-heading" | "--font-code" => {
                shared.insert(name.clone(), flat_font_family_css(value)?);
            }
            "--radius" => {
                let radius = flat_pixels(name, value, 0.0, MAX_RADIUS_PX)?;
                shared.insert(name.clone(), format!("{radius}px"));
                shared
                    .entry("--radius-small".into())
                    .or_insert_with(|| format!("{}px", radius / 2.0));
            }
            "--radius-small" => {
                let radius = flat_pixels(name, value, 0.0, MAX_RADIUS_PX)?;
                shared.insert(name.clone(), format!("{radius}px"));
            }
            "--row-height" | "--bar-height" => {
                let (min, max) = if name == "--row-height" {
                    (22.0, 44.0)
                } else {
                    (32.0, 72.0)
                };
                let height = flat_pixels(name, value, min, max)?;
                shared.insert(
                    name.clone(),
                    format!("calc({height}px * var(--density-scale))"),
                );
            }
            // Words the window reads as they are (themeMaterials.css).
            "--lines" => {
                let word = flat_word(name, value, &["none", "ruled"])?;
                shared.insert(name.clone(), word.into());
            }
            "--chosen-mark" => {
                let word = flat_word(name, value, &["fill", "underline"])?;
                shared.insert(name.clone(), word.into());
            }
            "--link-style" => {
                let word = flat_word(name, value, &["accent", "text"])?;
                shared.insert(name.clone(), word.into());
            }
            "--border-width" => {
                let width = flat_pixels(name, value, 0.0, MAX_BORDER_WIDTH_PX)?;
                shared.insert(name.clone(), format!("{width}px"));
            }
            "--frame-gap" => {
                let gap = flat_pixels(name, value, 0.0, MAX_FRAME_GAP_PX)?;
                shared.insert(name.clone(), format!("{gap}px"));
            }
            "--space-unit" => {
                let space = flat_pixels(name, value, MIN_SPACE_PX, MAX_SPACE_PX)?;
                shared.insert(
                    "--space".into(),
                    format!("calc({space}px * var(--density-scale))"),
                );
            }
            "--shadow-size" => {
                shadow_size = Some(flat_pixels(name, value, 0.0, MAX_SHADOW_PX)?);
            }
            "--shadow-style" => hard_shadow = flat_word(name, value, &["soft", "hard"])? == "hard",
            "--control-radius" => {
                let radius = flat_pixels(name, value, 0.0, MAX_CONTROL_RADIUS_PX)?;
                shared.insert(name.clone(), format!("{radius}px"));
            }
            "--blur" => {
                let blur = flat_pixels(name, value, 0.0, MAX_BLUR_PX)?;
                shared.insert(name.clone(), format!("blur({blur}px)"));
            }
            "--press-offset" => {
                let offset = flat_pixels(name, value, 0.0, MAX_PRESS_OFFSET_PX)?;
                shared.insert(name.clone(), format!("{offset}px"));
            }
            "--pane-gap" => {
                let gap = flat_pixels(name, value, 0.0, MAX_PANE_GAP_PX)?;
                shared.insert(name.clone(), format!("{gap}px"));
            }
            "--note-glow" => {
                let glow = match flat_word(name, value, &["soft", "none"])? {
                    "soft" => SOFT_GLOW,
                    _ => "none",
                };
                shared.insert(name.clone(), glow.into());
            }
            "--pane-style" => {
                let shadow = match flat_word(name, value, &["flat", "raised"])? {
                    "raised" => "var(--shadow)",
                    _ => "none",
                };
                shared.insert("--pane-shadow".into(), shadow.into());
            }
            "--heading-weight" => {
                let weight = flat_word(name, value, &["400", "500", "600", "700"])?;
                shared.insert(name.clone(), weight.into());
            }
            "--heading-case" | "--label-case" => {
                let case = flat_word(name, value, &["none", "uppercase"])?;
                let css_name = name.replace("case", "transform");
                shared.insert(css_name, case.into());
            }
            "--label-tracking" => {
                let tracking = flat_amount(name, value, "em", 0.0, MAX_LABEL_TRACKING_EM)?;
                shared.insert("--label-spacing".into(), format!("{tracking}em"));
            }
            "--display-size" => {
                let size = flat_amount(name, value, "em", MIN_DISPLAY_EM, MAX_DISPLAY_EM)?;
                shared.insert(name.clone(), format!("{size}em"));
            }
            "--ornament-shape" => {
                let (shape, clip) = ORNAMENT_SHAPES
                    .into_iter()
                    .find(|(shape, _)| value.as_str() == Some(shape))
                    .ok_or_else(|| {
                        ThemeError::invalid(
                            "`--ornament-shape` must be `burst`, `circle`, `square`, or `none`.",
                        )
                    })?;
                if let Some(clip) = clip {
                    shared.insert("--burst".into(), clip.into());
                }
                if shape != "none" {
                    // A theme that draws a mark gets it even where the base draws none.
                    shared.insert("--ornament-mark".into(), "var(--ornament)".into());
                    shared.insert("--ornament-icon".into(), "none".into());
                    shared.insert("--ornament-lead".into(), "block".into());
                    shared.insert("--ornament-clip".into(), "var(--burst)".into());
                } else {
                    shared.insert("--ornament-mark".into(), "transparent".into());
                    // The open note's own icon comes back, and no space is kept for a mark.
                    shared.insert("--ornament-icon".into(), "inline".into());
                    shared.insert("--ornament-lead".into(), "none".into());
                    shared.insert("--ornament-clip".into(), "none".into());
                }
            }
            _ => match parts::setting(name, value)?.or(backdrop::setting(name, value)?) {
                Some(css) => {
                    shared.insert(name.clone(), css);
                }
                None => colors.push((name, value)),
            },
        }
    }
    if let Some(size) = shadow_size {
        let shadow = if size == 0.0 {
            "none".into()
        } else if hard_shadow {
            // A hard shadow is a solid offset in the text color, so it follows light and dark.
            format!("{size}px {size}px 0 var(--text-primary)")
        } else {
            format!("0 {}px {size}px rgb(0 0 0 / 0.18)", size / 3.0)
        };
        shared.insert("--shadow".into(), shadow);
    }

    let mut warnings = Vec::new();
    let (light, dark) = match dark {
        None => {
            shared.extend(parse_colors(&colors, BOTH_APPEARANCES, &mut warnings)?);
            (None, None)
        }
        Some(dark) => {
            let dark: Vec<_> = dark.iter().collect();
            (
                Some(parse_colors(&colors, &[false], &mut warnings)?),
                Some(parse_colors(&dark, &[true], &mut warnings)?),
            )
        }
    };
    let sets_nothing = shared.is_empty()
        && light.as_ref().is_none_or(BTreeMap::is_empty)
        && dark.as_ref().is_none_or(BTreeMap::is_empty);
    // An empty theme is the plain look, which is where a new one starts (REQ-WRK-55).
    if sets_nothing && !tokens.is_empty() && !tokens.contains_key("--window-material") {
        return Err(ThemeError::invalid(
            "The token file does not define any supported semantic theme tokens.",
        ));
    }
    Ok(ThemeVariables {
        shared,
        light,
        dark,
        warnings,
    })
}

/// Reads color tokens and keeps their text readable in each of the `appearances`.
fn parse_colors(
    tokens: &[(&String, &Value)],
    appearances: &[bool],
    warnings: &mut Vec<String>,
) -> Result<BTreeMap<String, String>, ThemeError> {
    let mut css_variables = BTreeMap::new();
    let mut paints = Vec::new();
    let mut color_values = BTreeMap::new();
    let mut ornament = None;
    for &(name, value) in tokens {
        if let Some(&(_, css_name)) = PAINTS.iter().find(|(theme, _)| theme == name) {
            let (text, colors) = value
                .as_str()
                .and_then(|text| Some((text, values::paint(text)?)))
                .ok_or_else(|| {
                    ThemeError::invalid(format!(
                        "Flat theme token `{name}` must be colors or gradients."
                    ))
                })?;
            css_variables.insert(css_name.to_string(), text.to_string());
            paints.push((name.as_str(), colors));
            continue;
        }
        if let Some(&(_, css_name)) = SHADOWS.iter().find(|(theme, _)| theme == name) {
            let text = value
                .as_str()
                .filter(|text| values::shadows(text))
                .ok_or_else(|| {
                    ThemeError::invalid(format!(
                        "Flat theme token `{name}` must be a list of shadows."
                    ))
                })?;
            css_variables.insert(css_name.to_string(), text.to_string());
            continue;
        }
        let css_names: &[&str] = match name.as_str() {
            "--surface-canvas" => &["--surface-base", "--surface-overlay", "--code-bg"],
            "--surface-menu" => &["--surface-overlay"],
            "--surface-code" => &["--code-bg"],
            "--border-control" => &["--border-control"],
            // Behind the frame and between spaces. No text is set on it.
            "--surface-backdrop" => &["--surface-window"],
            "--color-highlight" => &["--mark"],
            "--surface-sidebar" => &["--surface-elevated"],
            "--ink-primary" => &["--text-primary"],
            "--ink-muted" => &["--text-secondary"],
            "--border-subtle" => &["--border-subtle"],
            "--color-accent" => &["--accent"],
            "--color-ornament" => &[],
            // Each of these is made from the accent when a theme leaves it out.
            "--color-selection" => &["--selection"],
            "--color-link-hover" => &["--accent-strong"],
            "--color-on-accent" => &["--accent-contrast"],
            _ if parts::color(name).is_some() => {
                std::slice::from_ref(parts::color(name).expect("just checked"))
            }
            _ => {
                return Err(ThemeError::invalid(format!(
                    "Flat theme token `{name}` is not a supported semantic token there."
                )));
            }
        };
        let hex = value.as_str().ok_or_else(|| {
            ThemeError::invalid(format!("Flat theme token `{name}` must be a hex color."))
        })?;
        // Lines, edges and washes behind text may be see-through; text colors may not.
        let wash = matches!(name.as_str(), "--color-selection" | "--color-highlight");
        let see_through = wash
            || matches!(name.as_str(), "--border-subtle" | "--border-control")
            || name.ends_with("-border-color");
        let (linear_rgb, alpha) = if see_through {
            hex.strip_prefix('#')
                .and_then(values::hex)
                .map(|color| (color.srgb.map(srgb_to_linear), color.alpha))
        } else {
            hex_to_linear_srgb(hex).map(|linear| (linear, 1.0))
        }
        .ok_or_else(|| {
            ThemeError::invalid(format!(
                "Flat theme token `{name}` must be a six-digit hex color."
            ))
        })?;
        if name == "--color-ornament" {
            ornament = Some(hex.to_string());
        }
        let color = ThemeColor {
            css: hex.to_string(),
            linear_rgb,
            alpha: if wash { alpha } else { 1.0 },
        };
        for &css_name in css_names {
            // A surface named on its own wins over the canvas, whichever comes first.
            let from_canvas = name == "--surface-canvas" && css_name != "--surface-base";
            if from_canvas && css_variables.contains_key(css_name) {
                continue;
            }
            if css_name == "--mark" {
                continue;
            }
            css_variables.insert(css_name.to_string(), hex.to_string());
            color_values.insert(css_name.to_string(), color.clone());
        }
        if name == "--color-highlight" && color.alpha < 1.0 {
            css_variables.insert("--mark".into(), color.css.clone());
            color_values.insert("--mark".into(), color.clone());
        } else if name == "--color-highlight" {
            tint(
                &mut css_variables,
                &mut color_values,
                "--mark",
                &color,
                MARK_ALPHA,
            );
        }
    }
    // The base selection is made from the base accent, so a new accent brings its own.
    if !color_values.contains_key("--selection")
        && let Some(accent) = color_values.get("--accent").cloned()
    {
        tint(
            &mut css_variables,
            &mut color_values,
            "--selection",
            &accent,
            SELECTION_ALPHA,
        );
    }

    adjust_theme_text_contrast(&mut color_values, appearances)?;
    for foreground in THEME_TEXT_FOREGROUNDS {
        if let Some(color) = color_values.get(foreground) {
            css_variables.insert(foreground.to_string(), color.css.clone());
        }
    }

    // The flat example omits a text-on-accent token, so derive the readable black or white value.
    if color_values.contains_key("--accent") {
        if !color_values.contains_key("--accent-contrast") {
            let accent_contrast = best_accent_contrast(&color_values, appearances)?;
            css_variables.insert("--accent-contrast".into(), accent_contrast.css.clone());
            color_values.insert("--accent-contrast".into(), accent_contrast);
        }
        // The app's marks and drawings take the theme's accent, so none keeps the default red.
        css_variables.insert("--ornament".into(), css_variables["--accent"].clone());
        // The color of a link under the pointer follows the accent too.
        if !color_values.contains_key("--accent-strong") {
            css_variables.insert(
                "--accent-strong".into(),
                format!(
                    "color-mix(in srgb, {} 75%, var(--text-primary))",
                    css_variables["--accent"]
                ),
            );
        }
    }
    if let Some(ornament) = ornament {
        css_variables.insert("--ornament".into(), ornament);
    }
    check_contrast(&color_values, appearances)?;
    for &dark in appearances {
        warnings.extend(paint_warnings(&paints, &color_values, dark));
        warnings.extend(parts::warnings(&color_values, dark));
    }
    Ok(css_variables)
}

/// Text over a gradient or a see-through paint is checked against each of its colors. A low
/// result is reported and the theme still applies, because the person chose those colors.
fn paint_warnings(
    paints: &[(&str, Vec<values::Rgba>)],
    colors: &BTreeMap<String, ThemeColor>,
    dark: bool,
) -> Vec<String> {
    let mut palette = base_palette(dark);
    palette.extend(
        colors
            .iter()
            .map(|(name, color)| (name.clone(), color.clone())),
    );
    let (Some(text), Some(base)) = (palette.get("--text-primary"), palette.get("--surface-base"))
    else {
        return Vec::new();
    };
    let over = |stop: &values::Rgba, under: &ThemeColor| {
        let color = ThemeColor {
            css: String::new(),
            linear_rgb: stop.srgb.map(srgb_to_linear),
            alpha: stop.alpha,
        };
        ThemeColor {
            linear_rgb: composite(&color, under),
            alpha: 1.0,
            css: String::new(),
        }
    };
    // What shows through a see-through part: the window's paint, or else the paper.
    let backdrops: Vec<ThemeColor> = paints
        .iter()
        .find(|(name, _)| *name == "--paint-window")
        .map_or_else(
            || vec![base.clone()],
            |(_, stops)| stops.iter().map(|stop| over(stop, base)).collect(),
        );
    let mode = if dark { "dark" } else { "light" };
    paints
        .iter()
        .filter(|(name, _)| *name != "--paint-window")
        .filter_map(|(name, stops)| {
            let lowest = stops
                .iter()
                .flat_map(|stop| backdrops.iter().map(|under| over(stop, under)))
                .map(|background| contrast_ratio(text, &background))
                .fold(f64::INFINITY, f64::min);
            (lowest + CONTRAST_ROUNDING_EPSILON < 4.5).then(|| {
                format!(
                    "Text on `{name}` may be hard to read in {mode} appearance (lowest contrast {lowest:.1}:1). The theme is applied."
                )
            })
        })
        .collect()
}

/// Sets `name` to `color` at `alpha`, both for the page and for the contrast checks.
fn tint(
    css_variables: &mut BTreeMap<String, String>,
    color_values: &mut BTreeMap<String, ThemeColor>,
    name: &str,
    color: &ThemeColor,
    alpha: f64,
) {
    let [red, green, blue] = color
        .linear_rgb
        .map(|channel| (linear_to_srgb(channel) * 255.0).round());
    let css = format!("rgb({red} {green} {blue} / {alpha})");
    css_variables.insert(name.to_string(), css.clone());
    color_values.insert(
        name.to_string(),
        ThemeColor {
            css,
            linear_rgb: color.linear_rgb,
            alpha,
        },
    );
}

fn flat_pixels(name: &str, value: &Value, minimum: f64, maximum: f64) -> Result<f64, ThemeError> {
    flat_amount(name, value, "px", minimum, maximum)
}

fn flat_amount(
    name: &str,
    value: &Value,
    unit: &str,
    minimum: f64,
    maximum: f64,
) -> Result<f64, ThemeError> {
    value
        .as_str()
        .and_then(|value| value.strip_suffix(unit))
        .and_then(|amount| amount.parse::<f64>().ok())
        .filter(|amount| (minimum..=maximum).contains(amount))
        .ok_or_else(|| {
            ThemeError::invalid(format!(
                "Flat theme token `{name}` must be a {unit} string from {minimum} to {maximum}."
            ))
        })
}

fn flat_word<'a>(name: &str, value: &Value, words: &[&'a str]) -> Result<&'a str, ThemeError> {
    words
        .iter()
        .copied()
        .find(|word| value.as_str() == Some(word))
        .ok_or_else(|| {
            ThemeError::invalid(format!(
                "Flat theme token `{name}` must be one of {}.",
                words.join(", ")
            ))
        })
}

fn flat_dimension_css(value: &Value) -> Result<String, ThemeError> {
    let value = value
        .as_str()
        .ok_or_else(|| ThemeError::invalid("A text size must be a px or rem string."))?;
    let (amount, unit, maximum) = if let Some(amount) = value.strip_suffix("px") {
        (amount, "px", MAX_TEXT_SIZE_PX)
    } else if let Some(amount) = value.strip_suffix("rem") {
        (amount, "rem", MAX_TEXT_SIZE_REM)
    } else {
        return Err(ThemeError::invalid(
            "A text size unit must be `px` or `rem`.",
        ));
    };
    let amount = amount
        .parse::<f64>()
        .ok()
        .filter(|amount| amount.is_finite() && *amount > 0.0 && *amount <= maximum)
        .ok_or_else(|| {
            ThemeError::invalid("A text size must fit within the fixed 22.4px editor line height.")
        })?;
    Ok(format!("{amount}{unit}"))
}

fn flat_font_family_css(value: &Value) -> Result<String, ThemeError> {
    value
        .as_str()
        .filter(|family| {
            !family.trim().is_empty()
                && family.len() <= 256
                && family.chars().all(|character| {
                    !character.is_control() && !matches!(character, ';' | '{' | '}')
                })
                && valid_css_font_family_list(family.trim())
        })
        .map(str::trim)
        .map(str::to_string)
        .ok_or_else(|| {
            ThemeError::invalid(
                "A text font family must be a non-empty CSS family list of at most 256 bytes.",
            )
        })
}

fn valid_css_font_family_list(value: &str) -> bool {
    let mut index = 0;
    loop {
        skip_css_whitespace(value, &mut index);
        if index == value.len() {
            return false;
        }

        match value[index..].chars().next() {
            Some(quote @ ('\'' | '"')) => {
                index += quote.len_utf8();
                if !consume_css_string(value, &mut index, quote) {
                    return false;
                }
            }
            Some(_) => loop {
                let Some(identifier) = consume_css_identifier(value, &mut index) else {
                    return false;
                };
                if matches!(
                    identifier.to_ascii_lowercase().as_str(),
                    "initial" | "inherit" | "unset" | "revert" | "revert-layer" | "default"
                ) {
                    return false;
                }

                let before_whitespace = index;
                skip_css_whitespace(value, &mut index);
                if index == value.len() || value.as_bytes()[index] == b',' {
                    break;
                }
                if index == before_whitespace {
                    return false;
                }
            },
            None => return false,
        }

        skip_css_whitespace(value, &mut index);
        if index == value.len() {
            return true;
        }
        if value.as_bytes()[index] != b',' {
            return false;
        }
        index += 1;
        skip_css_whitespace(value, &mut index);
        if index == value.len() {
            return false;
        }
    }
}

fn consume_css_string(value: &str, index: &mut usize, quote: char) -> bool {
    while let Some(character) = value[*index..].chars().next() {
        if character == quote {
            *index += quote.len_utf8();
            return true;
        }
        if character == '\\' {
            if consume_css_escape(value, index).is_none() {
                return false;
            }
        } else if matches!(character, '\n' | '\r' | '\u{c}') {
            return false;
        } else {
            *index += character.len_utf8();
        }
    }
    false
}

fn consume_css_identifier(value: &str, index: &mut usize) -> Option<String> {
    let mut cursor = *index;
    let mut identifier = String::new();
    let first = value[cursor..].chars().next()?;
    match first {
        '\\' => identifier.push(consume_css_escape(value, &mut cursor)?),
        '-' => {
            identifier.push(first);
            cursor += first.len_utf8();
            let next = value[cursor..].chars().next()?;
            if next == '-' || is_css_name_start(next) {
                identifier.push(next);
                cursor += next.len_utf8();
            } else if next == '\\' {
                identifier.push(consume_css_escape(value, &mut cursor)?);
            } else {
                return None;
            }
        }
        character if is_css_name_start(character) => {
            identifier.push(character);
            cursor += character.len_utf8();
        }
        _ => return None,
    }

    while let Some(character) = value[cursor..].chars().next() {
        if is_css_name_char(character) {
            identifier.push(character);
            cursor += character.len_utf8();
        } else if character == '\\' {
            identifier.push(consume_css_escape(value, &mut cursor)?);
        } else {
            break;
        }
    }
    *index = cursor;
    Some(identifier)
}

fn consume_css_escape(value: &str, index: &mut usize) -> Option<char> {
    if value.as_bytes().get(*index) != Some(&b'\\') {
        return None;
    }
    let mut cursor = *index + 1;
    let first = value[cursor..].chars().next()?;
    let escaped = if first.is_ascii_hexdigit() {
        let mut code_point = 0;
        let mut digits = 0;
        while digits < 6 {
            let Some(character) = value[cursor..].chars().next() else {
                break;
            };
            let Some(digit) = character.to_digit(16) else {
                break;
            };
            code_point = (code_point << 4) | digit;
            cursor += character.len_utf8();
            digits += 1;
        }
        if let Some(character) = value[cursor..]
            .chars()
            .next()
            .filter(|c| is_css_whitespace(*c))
        {
            cursor += character.len_utf8();
            if character == '\r' && value[cursor..].starts_with('\n') {
                cursor += 1;
            }
        }
        char::from_u32(code_point)
            .filter(|character| *character != '\0')
            .unwrap_or('\u{fffd}')
    } else {
        if matches!(first, '\n' | '\r' | '\u{c}') {
            return None;
        }
        cursor += first.len_utf8();
        first
    };
    *index = cursor;
    Some(escaped)
}

fn skip_css_whitespace(value: &str, index: &mut usize) {
    while let Some(character) = value[*index..].chars().next() {
        if !is_css_whitespace(character) {
            break;
        }
        *index += character.len_utf8();
    }
}

fn is_css_whitespace(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

fn is_css_name_start(character: char) -> bool {
    character == '_' || character.is_ascii_alphabetic() || character >= '\u{80}'
}

fn is_css_name_char(character: char) -> bool {
    is_css_name_start(character) || character == '-' || character.is_ascii_digit()
}

fn adjust_theme_text_contrast(
    colors: &mut BTreeMap<String, ThemeColor>,
    appearances: &[bool],
) -> Result<(), ThemeError> {
    for foreground in THEME_TEXT_FOREGROUNDS {
        let Some(original) = colors.get(foreground).cloned() else {
            continue;
        };
        if theme_text_foreground_passes(foreground, &original, colors, appearances) {
            continue;
        }

        let mut adjusted = None;
        'steps: for step in 1..=CONTRAST_ADJUSTMENT_STEPS {
            for target in [0.0, 1.0] {
                let candidate = adjusted_srgb_color(&original, target, step);
                if theme_text_foreground_passes(foreground, &candidate, colors, appearances) {
                    adjusted = Some(candidate);
                    break 'steps;
                }
            }
        }
        let Some(adjusted) = adjusted else {
            return Err(ThemeError {
                kind: ThemeDiagnosticKind::Contrast,
                message: format!(
                    "Theme text color `{foreground}` cannot be adjusted to 4.5:1 contrast within {CONTRAST_ADJUSTMENT_STEPS} sRGB steps."
                ),
            });
        };
        colors.insert(foreground.to_string(), adjusted);
    }
    Ok(())
}

fn adjusted_srgb_color(color: &ThemeColor, target: f64, step: u32) -> ThemeColor {
    let amount = f64::from(step) / f64::from(CONTRAST_ADJUSTMENT_STEPS);
    let channels = color.linear_rgb.map(|channel| {
        let source = linear_to_srgb(channel);
        ((source + (target - source) * amount) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8
    });
    ThemeColor {
        css: format!("#{:02x}{:02x}{:02x}", channels[0], channels[1], channels[2]),
        linear_rgb: channels.map(|channel| srgb_to_linear(f64::from(channel) / 255.0)),
        alpha: 1.0,
    }
}

fn theme_text_foreground_passes(
    foreground: &str,
    candidate: &ThemeColor,
    colors: &BTreeMap<String, ThemeColor>,
    appearances: &[bool],
) -> bool {
    for &dark in appearances {
        let mut palette = base_palette(dark);
        palette.extend(
            colors
                .iter()
                .map(|(name, color)| (name.clone(), color.clone())),
        );
        palette.insert(foreground.to_string(), candidate.clone());
        let foreground_color = palette
            .get(foreground)
            .expect("theme foreground candidate is present");
        for background in [
            "--surface-base",
            "--surface-elevated",
            "--surface-overlay",
            "--code-bg",
        ] {
            let background_color = palette
                .get(background)
                .expect("base palette contains all text backgrounds");
            if contrast_ratio(foreground_color, background_color) + CONTRAST_ROUNDING_EPSILON < 4.5
            {
                return false;
            }
        }

        let selection = palette
            .get("--selection")
            .expect("base palette contains selection");
        for surface in ["--surface-base", "--surface-elevated", "--surface-overlay"] {
            let background = palette
                .get(surface)
                .expect("base palette contains all surfaces");
            let selected_background = ThemeColor {
                css: format!("--selection over {surface}"),
                linear_rgb: composite(selection, background),
                alpha: 1.0,
            };
            if contrast_ratio(foreground_color, &selected_background) + CONTRAST_ROUNDING_EPSILON
                < 4.5
            {
                return false;
            }

            if foreground == "--text-primary" {
                let mark = palette.get("--mark").expect("base palette contains mark");
                let highlighted_background = ThemeColor {
                    css: format!("--mark over {surface}"),
                    linear_rgb: composite(mark, background),
                    alpha: 1.0,
                };
                if contrast_ratio(foreground_color, &highlighted_background)
                    + CONTRAST_ROUNDING_EPSILON
                    < 4.5
                {
                    return false;
                }
            }
        }
    }
    true
}

fn best_accent_contrast(
    colors: &BTreeMap<String, ThemeColor>,
    appearances: &[bool],
) -> Result<ThemeColor, ThemeError> {
    let candidates = [
        ThemeColor {
            css: "#ffffff".into(),
            linear_rgb: [1.0; 3],
            alpha: 1.0,
        },
        ThemeColor {
            css: "#000000".into(),
            linear_rgb: [0.0; 3],
            alpha: 1.0,
        },
    ];
    let (ratio, best) = candidates
        .into_iter()
        .map(|candidate| {
            let mut minimum = f64::INFINITY;
            for &dark in appearances {
                let mut palette = base_palette(dark);
                palette.extend(
                    colors
                        .iter()
                        .map(|(name, color)| (name.clone(), color.clone())),
                );
                let accent = palette.get("--accent").expect("theme accent is present");
                for surface in ["--surface-base", "--surface-elevated", "--surface-overlay"] {
                    let surface_color = palette.get(surface).expect("base palette has surfaces");
                    let accent_background = ThemeColor {
                        css: accent.css.clone(),
                        linear_rgb: composite(accent, surface_color),
                        alpha: 1.0,
                    };
                    minimum = minimum.min(contrast_ratio(&candidate, &accent_background));
                }
            }
            (minimum, candidate)
        })
        .max_by(|left, right| left.0.total_cmp(&right.0))
        .expect("black and white candidates are present");
    if ratio + CONTRAST_ROUNDING_EPSILON < 4.5 {
        return Err(ThemeError {
            kind: ThemeDiagnosticKind::Contrast,
            message: format!(
                "The theme accent has no readable foreground at 4.5:1 contrast (best is {ratio:.2}:1)."
            ),
        });
    }
    Ok(best)
}

/// Status colors are not themeable and differ by appearance, so one theme surface cannot satisfy
/// both. They are checked against shipped backgrounds only.
fn inherited_status_color(
    foreground: &str,
    background: &str,
    colors: &BTreeMap<String, ThemeColor>,
) -> bool {
    foreground == "--danger" && colors.contains_key(background)
}

fn check_contrast(
    colors: &BTreeMap<String, ThemeColor>,
    appearances: &[bool],
) -> Result<(), ThemeError> {
    for name in ["--surface-base", "--surface-elevated", "--surface-overlay"] {
        if colors.get(name).is_some_and(|color| color.alpha != 1.0) {
            return Err(ThemeError {
                kind: ThemeDiagnosticKind::Contrast,
                message: format!("Theme surface `{name}` must be opaque to preserve contrast."),
            });
        }
    }

    for &dark in appearances {
        let mode = if dark { "dark" } else { "light" };
        let mut palette = base_palette(dark);
        palette.extend(
            colors
                .iter()
                .map(|(name, color)| (name.clone(), color.clone())),
        );
        let mut text_foregrounds =
            vec!["--text-primary", "--text-secondary", "--accent", "--danger"];
        // The base mixes a link's hover color from the accent, so only a named one is checked.
        if colors.contains_key("--accent-strong") {
            text_foregrounds.push("--accent-strong");
        }
        for &foreground in &text_foregrounds {
            let fg = palette
                .get(foreground)
                .expect("base palette contains text roles");
            for background in [
                "--surface-base",
                "--surface-elevated",
                "--surface-overlay",
                "--code-bg",
            ] {
                if inherited_status_color(foreground, background, colors) {
                    continue;
                }
                let bg = palette
                    .get(background)
                    .expect("base palette contains surface roles");
                let ratio = contrast_ratio(fg, bg);
                if ratio + CONTRAST_ROUNDING_EPSILON < 4.5 {
                    return Err(ThemeError {
                        kind: ThemeDiagnosticKind::Contrast,
                        message: format!(
                            "Theme contrast between `{foreground}` and `{background}` is {ratio:.2}:1; at least 4.5:1 is required in {mode} appearance."
                        ),
                    });
                }
            }
        }

        let danger_background = palette
            .get("--danger-bg")
            .expect("base palette contains the error banner background");
        let danger_foreground = palette
            .get("--danger-contrast")
            .expect("base palette contains the error banner foreground");
        let danger_ratio = contrast_ratio(danger_foreground, danger_background);
        if danger_ratio + CONTRAST_ROUNDING_EPSILON < 4.5 {
            return Err(ThemeError {
                kind: ThemeDiagnosticKind::Contrast,
                message: format!(
                    "Theme contrast between `--danger-contrast` and `--danger-bg` is {danger_ratio:.2}:1; at least 4.5:1 is required in {mode} appearance."
                ),
            });
        }

        let selection = palette
            .get("--selection")
            .expect("base palette contains selection");
        for &foreground in &text_foregrounds {
            let fg = palette
                .get(foreground)
                .expect("base palette contains text roles");
            for background in ["--surface-base", "--surface-elevated", "--surface-overlay"] {
                if inherited_status_color(foreground, background, colors) {
                    continue;
                }
                let bg = palette
                    .get(background)
                    .expect("base palette contains surface roles");
                let selected_background = ThemeColor {
                    css: format!("--selection over {background}"),
                    linear_rgb: composite(selection, bg),
                    alpha: 1.0,
                };
                let selected_ratio = contrast_ratio(fg, &selected_background);
                if selected_ratio + CONTRAST_ROUNDING_EPSILON < 4.5 {
                    return Err(ThemeError {
                        kind: ThemeDiagnosticKind::Contrast,
                        message: format!(
                            "Theme contrast between `{foreground}` and `--selection` over `{background}` is {selected_ratio:.2}:1; at least 4.5:1 is required in {mode} appearance."
                        ),
                    });
                }
            }
        }
        let primary_text = palette
            .get("--text-primary")
            .expect("base palette contains primary text");
        let mark = palette.get("--mark").expect("base palette contains mark");
        for surface in ["--surface-base", "--surface-elevated", "--surface-overlay"] {
            let surface_color = palette
                .get(surface)
                .expect("base palette contains surface roles");
            let highlighted_background = ThemeColor {
                css: format!("--mark over {surface}"),
                linear_rgb: composite(mark, surface_color),
                alpha: 1.0,
            };
            let ratio = contrast_ratio(primary_text, &highlighted_background);
            if ratio + CONTRAST_ROUNDING_EPSILON < 4.5 {
                return Err(ThemeError {
                    kind: ThemeDiagnosticKind::Contrast,
                    message: format!(
                        "Theme contrast between `--text-primary` and `--mark` over `{surface}` is {ratio:.2}:1; at least 4.5:1 is required in {mode} appearance."
                    ),
                });
            }
        }
        let accent = palette
            .get("--accent")
            .expect("base palette contains accent");
        let accent_text = palette
            .get("--accent-contrast")
            .expect("base palette contains accent contrast");
        for surface in ["--surface-base", "--surface-elevated", "--surface-overlay"] {
            let surface_color = palette
                .get(surface)
                .expect("base palette contains surface roles");
            let accent_background = ThemeColor {
                css: accent.css.clone(),
                linear_rgb: composite(accent, surface_color),
                alpha: 1.0,
            };
            let ratio = contrast_ratio(accent_text, &accent_background);
            if ratio + CONTRAST_ROUNDING_EPSILON < 4.5 {
                return Err(ThemeError {
                    kind: ThemeDiagnosticKind::Contrast,
                    message: format!(
                        "Theme contrast between `--accent-contrast` and `--accent` on `{surface}` is {ratio:.2}:1; at least 4.5:1 is required in {mode} appearance."
                    ),
                });
            }
        }
    }
    Ok(())
}

/// The contrast of two six-digit hex colors, or nothing for colors written another way.
pub(crate) fn hex_contrast(text: &str, background: &str) -> Option<f64> {
    let color = |hex: &str| {
        Some(ThemeColor {
            css: String::new(),
            linear_rgb: hex_to_linear_srgb(hex)?,
            alpha: 1.0,
        })
    };
    Some(contrast_ratio(&color(text)?, &color(background)?))
}

fn contrast_ratio(foreground: &ThemeColor, background: &ThemeColor) -> f64 {
    let foreground_luminance = relative_luminance(composite(foreground, background));
    let background_luminance = relative_luminance(background.linear_rgb);
    (foreground_luminance.max(background_luminance) + 0.05)
        / (foreground_luminance.min(background_luminance) + 0.05)
}

fn composite(foreground: &ThemeColor, background: &ThemeColor) -> [f64; 3] {
    std::array::from_fn(|index| {
        let foreground_srgb = linear_to_srgb(foreground.linear_rgb[index]);
        let background_srgb = linear_to_srgb(background.linear_rgb[index]);
        srgb_to_linear(
            foreground_srgb * foreground.alpha + background_srgb * (1.0 - foreground.alpha),
        )
    })
}

fn relative_luminance(rgb: [f64; 3]) -> f64 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

fn base_palette(dark: bool) -> HashMap<String, ThemeColor> {
    let colors = if dark {
        [
            ("--surface-base", "#18181b"),
            ("--surface-elevated", "#131316"),
            ("--surface-overlay", "#222226"),
            ("--text-primary", "#ececef"),
            ("--text-secondary", "#9d9da8"),
            ("--danger", "#ffa3b8"),
            ("--danger-bg", "#4a2036"),
            ("--danger-contrast", "#ffffff"),
            ("--accent", "#a5a0ff"),
            ("--accent-contrast", "#14161f"),
            ("--code-bg", "#232327"),
        ]
    } else {
        [
            ("--surface-base", "#ffffff"),
            ("--surface-elevated", "#f7f7f8"),
            ("--surface-overlay", "#ffffff"),
            ("--text-primary", "#1b1b1f"),
            ("--text-secondary", "#65656f"),
            ("--danger", "#9b1440"),
            ("--danger-bg", "#fbe3e6"),
            ("--danger-contrast", "#1f1f23"),
            ("--accent", "#4f46e5"),
            ("--accent-contrast", "#ffffff"),
            ("--code-bg", "#f2f2f4"),
        ]
    };
    let mut palette: HashMap<String, ThemeColor> = colors
        .into_iter()
        .map(|(name, hex)| {
            let rgb =
                hex_to_linear_srgb(hex).expect("fallback token is a valid six-digit hex color");
            (
                name.to_string(),
                ThemeColor {
                    css: hex.to_string(),
                    linear_rgb: rgb,
                    alpha: 1.0,
                },
            )
        })
        .collect();
    let (selection_hex, selection_alpha, selection_css) = if dark {
        ("#ffffff", 0.07, "rgb(255 255 255 / 0.07)")
    } else {
        ("#141423", 0.065, "rgb(20 20 35 / 0.065)")
    };
    palette.insert(
        "--selection".into(),
        ThemeColor {
            css: selection_css.into(),
            linear_rgb: hex_to_linear_srgb(selection_hex)
                .expect("fallback selection color is a valid six-digit hex color"),
            alpha: selection_alpha,
        },
    );
    let (mark_hex, mark_alpha, mark_css) = if dark {
        ("#facc15", 0.26, "rgb(250 204 21 / 0.26)")
    } else {
        ("#facc15", 0.4, "rgb(250 204 21 / 0.4)")
    };
    palette.insert(
        "--mark".into(),
        ThemeColor {
            css: mark_css.into(),
            linear_rgb: hex_to_linear_srgb(mark_hex)
                .expect("fallback mark color is a valid six-digit hex color"),
            alpha: mark_alpha,
        },
    );
    palette
}

fn hex_to_linear_srgb(value: &str) -> Option<[f64; 3]> {
    let value = value.strip_prefix('#')?;
    if value.len() != 6 || !value.is_ascii() {
        return None;
    }
    let channels = [0, 2, 4].map(|start| u8::from_str_radix(&value[start..start + 2], 16).ok());
    let [Some(red), Some(green), Some(blue)] = channels else {
        return None;
    };
    Some([red, green, blue].map(|channel| srgb_to_linear(f64::from(channel) / 255.0)))
}

fn srgb_to_linear(channel: f64) -> f64 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(channel: f64) -> f64 {
    if channel <= 0.0031308 {
        channel * 12.92
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests;
