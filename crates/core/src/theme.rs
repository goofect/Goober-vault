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
    pub css_variables: BTreeMap<String, String>,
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
        diagnostics,
        window_material: WindowMaterial::None,
    }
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
        Ok(css_variables) => ThemeLoad {
            theme_id: Some(selected_id),
            css_variables,
            diagnostics,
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

fn valid_theme_id(id: &str) -> bool {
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
            let followed_metadata = followed_file
                .metadata()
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

fn parse_theme(
    document: &Value,
    selected_id: &str,
) -> Result<BTreeMap<String, String>, ThemeError> {
    let root = document
        .as_object()
        .ok_or_else(|| ThemeError::invalid("A theme file must contain a JSON object."))?;
    parse_flat_theme(root, selected_id)
}

fn parse_flat_theme(
    root: &Map<String, Value>,
    selected_id: &str,
) -> Result<BTreeMap<String, String>, ThemeError> {
    if root
        .keys()
        .any(|key| !matches!(key.as_str(), "id" | "name" | "tokens"))
    {
        return Err(ThemeError::invalid(
            "A flat theme may contain only `id`, `name`, and `tokens`.",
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
    if tokens.len() > MAX_THEME_TOKENS {
        return Err(ThemeError::invalid(format!(
            "The theme contains more than {MAX_THEME_TOKENS} tokens."
        )));
    }

    let mut css_variables = BTreeMap::new();
    let mut color_values = BTreeMap::new();
    for (name, value) in tokens {
        if name == "--window-material" {
            continue;
        }
        if name == "--text-size" {
            css_variables.insert(name.clone(), flat_dimension_css(value)?);
            continue;
        }
        if name == "--font-text" {
            css_variables.insert(name.clone(), flat_font_family_css(value)?);
            continue;
        }
        let css_names: &[&str] = match name.as_str() {
            "--surface-canvas" => &["--surface-base", "--surface-overlay", "--code-bg"],
            "--surface-sidebar" => &["--surface-elevated"],
            "--ink-primary" => &["--text-primary"],
            "--ink-muted" => &["--text-secondary"],
            "--border-subtle" => &["--border-subtle"],
            "--color-accent" => &["--accent"],
            _ => {
                return Err(ThemeError::invalid(format!(
                    "Flat theme token `{name}` is not a supported semantic token."
                )));
            }
        };
        let hex = value.as_str().ok_or_else(|| {
            ThemeError::invalid(format!("Flat theme token `{name}` must be a hex color."))
        })?;
        let linear_rgb = hex_to_linear_srgb(hex).ok_or_else(|| {
            ThemeError::invalid(format!(
                "Flat theme token `{name}` must be a six-digit hex color."
            ))
        })?;
        let color = ThemeColor {
            css: hex.to_string(),
            linear_rgb,
            alpha: 1.0,
        };
        for css_name in css_names {
            css_variables.insert((*css_name).to_string(), hex.to_string());
            color_values.insert((*css_name).to_string(), color.clone());
        }
    }
    if css_variables.is_empty() && !tokens.contains_key("--window-material") {
        return Err(ThemeError::invalid(
            "The token file does not define any supported semantic theme tokens.",
        ));
    }

    adjust_theme_text_contrast(&mut color_values)?;
    for foreground in THEME_TEXT_FOREGROUNDS {
        if let Some(color) = color_values.get(foreground) {
            css_variables.insert(foreground.to_string(), color.css.clone());
        }
    }

    // The flat example omits a text-on-accent token, so derive the readable black or white value.
    if color_values.contains_key("--accent") {
        let accent_contrast = best_accent_contrast(&color_values)?;
        css_variables.insert("--accent-contrast".into(), accent_contrast.css.clone());
        color_values.insert("--accent-contrast".into(), accent_contrast);
    }
    check_contrast(&color_values)?;
    Ok(css_variables)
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

fn adjust_theme_text_contrast(colors: &mut BTreeMap<String, ThemeColor>) -> Result<(), ThemeError> {
    for foreground in THEME_TEXT_FOREGROUNDS {
        let Some(original) = colors.get(foreground).cloned() else {
            continue;
        };
        if theme_text_foreground_passes(foreground, &original, colors) {
            continue;
        }

        let mut adjusted = None;
        'steps: for step in 1..=CONTRAST_ADJUSTMENT_STEPS {
            for target in [0.0, 1.0] {
                let candidate = adjusted_srgb_color(&original, target, step);
                if theme_text_foreground_passes(foreground, &candidate, colors) {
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
) -> bool {
    for dark in [false, true] {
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

fn best_accent_contrast(colors: &BTreeMap<String, ThemeColor>) -> Result<ThemeColor, ThemeError> {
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
            for dark in [false, true] {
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

fn check_contrast(colors: &BTreeMap<String, ThemeColor>) -> Result<(), ThemeError> {
    for name in ["--surface-base", "--surface-elevated", "--surface-overlay"] {
        if colors.get(name).is_some_and(|color| color.alpha != 1.0) {
            return Err(ThemeError {
                kind: ThemeDiagnosticKind::Contrast,
                message: format!("Theme surface `{name}` must be opaque to preserve contrast."),
            });
        }
    }

    for dark in [false, true] {
        let mut palette = base_palette(dark);
        palette.extend(
            colors
                .iter()
                .map(|(name, color)| (name.clone(), color.clone())),
        );
        let text_foregrounds = ["--text-primary", "--text-secondary", "--accent", "--danger"];
        for foreground in text_foregrounds {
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
                            "Theme contrast between `{foreground}` and `{background}` is {ratio:.2}:1; at least 4.5:1 is required in both light and dark appearances."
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
                    "Theme contrast between `--danger-contrast` and `--danger-bg` is {danger_ratio:.2}:1; at least 4.5:1 is required in both light and dark appearances."
                ),
            });
        }

        let selection = palette
            .get("--selection")
            .expect("base palette contains selection");
        for foreground in text_foregrounds {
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
                            "Theme contrast between `{foreground}` and `--selection` over `{background}` is {selected_ratio:.2}:1; at least 4.5:1 is required in both light and dark appearances."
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
                        "Theme contrast between `--text-primary` and `--mark` over `{surface}` is {ratio:.2}:1; at least 4.5:1 is required in both light and dark appearances."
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
                        "Theme contrast between `--accent-contrast` and `--accent` on `{surface}` is {ratio:.2}:1; at least 4.5:1 is required in both light and dark appearances."
                    ),
                });
            }
        }
    }
    Ok(())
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
            ("--surface-base", "#161616"),
            ("--surface-elevated", "#1e1e1e"),
            ("--surface-overlay", "#242424"),
            ("--text-primary", "#e8e8e6"),
            ("--text-secondary", "#a0a09b"),
            ("--danger", "#ff8a80"),
            ("--danger-bg", "#3a1d1b"),
            ("--danger-contrast", "#ffffff"),
            ("--accent", "#8fadf5"),
            ("--accent-contrast", "#161616"),
            ("--code-bg", "#232323"),
        ]
    } else {
        [
            ("--surface-base", "#fbfbfa"),
            ("--surface-elevated", "#f3f3f1"),
            ("--surface-overlay", "#ffffff"),
            ("--text-primary", "#1d1d1b"),
            ("--text-secondary", "#66665f"),
            ("--danger", "#b42318"),
            ("--danger-bg", "#fdecea"),
            ("--danger-contrast", "#1d1d1b"),
            ("--accent", "#2f5fd0"),
            ("--accent-contrast", "#ffffff"),
            ("--code-bg", "#ededea"),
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
        ("#8fadf5", 0.14258, "rgb(143 173 245 / 0.14258)")
    } else {
        ("#2f5fd0", 0.09966, "rgb(47 95 208 / 0.09966)")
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
        ("#f0c850", 0.28, "rgb(240 200 80 / 0.28)")
    } else {
        ("#f0c850", 0.45, "rgb(240 200 80 / 0.45)")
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
mod tests {
    use std::collections::BTreeMap;

    use super::{
        MAX_BINDINGS_BYTES, MAX_THEME_BYTES, MAX_THEME_TOKENS, ThemeColor, ThemeDiagnosticKind,
        ThemeDiagnosticSeverity, WindowMaterial, WindowsDeclarationKind, WindowsReadPlan,
        check_contrast, load_theme, read_json_bytes_with_availability,
        windows_cloud_files_reparse_tag, windows_read_plan,
    };

    #[cfg(windows)]
    use super::read_json_bytes;

    const VALID_THEME: &str = r##"{
      "id": "Alpha",
      "name": "Alpha Theme",
      "tokens": {
        "--border-subtle": "#dedbd6",
        "--text-size": "14px"
      }
    }"##;

    const DTCG_THEME: &str = r##"{
      "$schema": "https://www.designtokens.org/schemas/2025.10/format.json",
      "palette": {
        "$type": "color",
        "border-color": { "$value": { "colorSpace": "oklch", "components": [0.89, 0.006, 90] } }
      },
      "border": {
        "$type": "color",
        "subtle": { "$value": "{palette.border-color}" }
      },
      "color": {
        "$type": "color",
        "danger": { "$value": { "colorSpace": "oklch", "components": [0.49, 0.12, 30] } }
      }
    }"##;

    const APPENDIX_B_PAPER_THEME: &str = r##"{
      "id": "paper",
      "name": "Warm Paper",
      "tokens": {
        "--surface-canvas": "#faf8f5",
        "--surface-sidebar": "#f2efe9",
        "--ink-primary": "#1f1d1a",
        "--ink-muted": "#6e6960",
        "--color-accent": "#2b5b84",
        "--color-danger": "#b83a2d"
      }
    }"##;

    const PAPER_THEME: &str = r##"{
      "id": "paper",
      "name": "Warm Paper",
      "tokens": {
        "--border-subtle": "#e2e2de",
        "--text-size": "14px"
      }
    }"##;

    fn themes(files: &[(&str, &str)], override_id: Option<&str>) -> super::ThemeLoad {
        let directory = tempfile::tempdir().expect("temporary theme directory");
        for (name, text) in files {
            std::fs::write(directory.path().join(name), text).expect("theme fixture writes");
        }
        load_theme(directory.path(), override_id)
    }

    fn write_binding(default: &str) -> String {
        format!(r#"{{"default":"{default}"}}"#)
    }

    fn contrast_colors(surface_luminance: f64) -> BTreeMap<String, ThemeColor> {
        let surface = ThemeColor {
            css: String::new(),
            linear_rgb: [surface_luminance; 3],
            alpha: 1.0,
        };
        let black = ThemeColor {
            css: String::new(),
            linear_rgb: [0.0; 3],
            alpha: 1.0,
        };
        BTreeMap::from([
            ("--code-bg".into(), surface.clone()),
            ("--surface-base".into(), surface.clone()),
            ("--surface-elevated".into(), surface.clone()),
            ("--surface-overlay".into(), surface),
            ("--text-primary".into(), black.clone()),
            ("--text-secondary".into(), black.clone()),
            ("--danger".into(), black.clone()),
            (
                "--accent".into(),
                ThemeColor {
                    css: "#000000".into(),
                    linear_rgb: [0.0; 3],
                    alpha: 1.0,
                },
            ),
            (
                "--accent-contrast".into(),
                ThemeColor {
                    css: "#ffffff".into(),
                    linear_rgb: [1.0; 3],
                    alpha: 1.0,
                },
            ),
            (
                "--danger-bg".into(),
                ThemeColor {
                    css: "#ffffff".into(),
                    linear_rgb: [1.0; 3],
                    alpha: 1.0,
                },
            ),
            ("--danger-contrast".into(), black.clone()),
        ])
    }

    #[test]
    fn text_foreground_adjustment_reports_unrepairable_contrast() {
        let mut colors = BTreeMap::from([(
            "--text-primary".into(),
            ThemeColor {
                css: "#ffffff".into(),
                linear_rgb: [1.0; 3],
                alpha: 1.0,
            },
        )]);

        let error = super::adjust_theme_text_contrast(&mut colors).unwrap_err();

        assert_eq!(error.kind, ThemeDiagnosticKind::Contrast);
        assert!(error.message.contains("--text-primary"));
        assert!(error.message.contains("1024 sRGB steps"));
    }

    #[test]
    fn loads_documented_flat_theme_tokens_from_the_bound_theme() {
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", VALID_THEME),
            ],
            None,
        );

        assert_eq!(loaded.theme_id.as_deref(), Some("Alpha"));
        assert!(loaded.diagnostics.is_empty());
        assert_eq!(
            loaded.css_variables,
            BTreeMap::from([
                ("--border-subtle".into(), "#dedbd6".into()),
                ("--text-size".into(), "14px".into()),
            ])
        );
        assert_eq!(loaded.window_material, WindowMaterial::None);
        assert!(
            serde_json::to_value(&loaded)
                .unwrap()
                .get("window_material")
                .is_none()
        );
    }

    #[test]
    fn window_material_tokens_are_shell_only_and_device_override_wins() {
        let values = [
            ("none", WindowMaterial::None),
            ("auto", WindowMaterial::Auto),
            ("vibrancy", WindowMaterial::Vibrancy),
            ("mica", WindowMaterial::Mica),
            ("acrylic", WindowMaterial::Acrylic),
        ];
        let alpha = r##"{"id":"Alpha","name":"Alpha","tokens":{"--window-material":"none"}}"##;
        let beta = r##"{"id":"Beta","name":"Beta","tokens":{"--window-material":"mica"}}"##;
        let selected = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", alpha),
                ("Beta.tokens.json", beta),
            ],
            Some("Beta"),
        );
        assert_eq!(selected.theme_id.as_deref(), Some("Beta"));
        assert_eq!(selected.window_material, WindowMaterial::Mica);
        assert!(selected.css_variables.is_empty());

        for (value, expected) in values {
            let document = format!(
                r##"{{"id":"Alpha","name":"Alpha","tokens":{{"--window-material":"{value}"}}}}"##
            );
            let loaded = themes(&[("Alpha.tokens.json", &document)], Some("Alpha"));
            assert_eq!(loaded.window_material, expected, "value {value}");
            assert!(
                loaded.css_variables.is_empty(),
                "value {value} is shell-only"
            );
            assert!(loaded.diagnostics.is_empty(), "value {value}");
        }
    }

    #[test]
    fn window_material_token_parses_after_bom_and_with_crlf_and_unicode() {
        let document = VALID_THEME
            .replace("Alpha Theme", "Café 🧭")
            .replace(
                "\"--text-size\": \"14px\"",
                "\"--text-size\": \"14px\",\n        \"--window-material\": \"vibrancy\"",
            )
            .replace('\n', "\r\n");
        let document = format!("\u{feff}{document}");
        let loaded = themes(&[("Alpha.tokens.json", &document)], Some("Alpha"));

        assert_eq!(loaded.theme_id.as_deref(), Some("Alpha"));
        assert_eq!(loaded.window_material, WindowMaterial::Vibrancy);
        assert_eq!(
            loaded.css_variables.get("--text-size").map(String::as_str),
            Some("14px")
        );
        assert!(!loaded.css_variables.contains_key("--window-material"));
        assert!(loaded.diagnostics.is_empty());
    }

    #[test]
    fn malformed_window_material_values_report_info_and_disable_the_effect() {
        for value in ["null", "false", "0", "[]", "{}", "\"\"", "\"Mica\""] {
            let document = format!(
                r##"{{"id":"Alpha","name":"Café 🧭","tokens":{{"--window-material":{value},"--border-subtle":"#e2e2de"}}}}"##
            );
            let loaded = themes(&[("Alpha.tokens.json", &document)], Some("Alpha"));

            assert_eq!(loaded.theme_id.as_deref(), Some("Alpha"), "{value}");
            assert_eq!(loaded.window_material, WindowMaterial::None, "{value}");
            assert_eq!(loaded.diagnostics.len(), 1, "{value}");
            assert_eq!(
                loaded.diagnostics[0].severity,
                ThemeDiagnosticSeverity::Info,
                "{value}"
            );
            assert!(!loaded.css_variables.contains_key("--window-material"));
            assert_eq!(
                loaded
                    .css_variables
                    .get("--border-subtle")
                    .map(String::as_str),
                Some("#e2e2de"),
                "{value}"
            );
        }
    }

    #[test]
    fn unknown_window_material_reports_info_and_falls_back_to_none() {
        let document = r##"{
          "id": "Alpha",
          "name": "Alpha",
          "tokens": {
            "--window-material": "blur",
            "--border-subtle": "#e2e2de"
          }
        }"##;
        let loaded = themes(&[("Alpha.tokens.json", document)], Some("Alpha"));

        assert_eq!(loaded.theme_id.as_deref(), Some("Alpha"));
        assert_eq!(loaded.window_material, WindowMaterial::None);
        assert_eq!(
            loaded
                .css_variables
                .get("--border-subtle")
                .map(String::as_str),
            Some("#e2e2de")
        );
        assert_eq!(loaded.diagnostics.len(), 1);
        assert_eq!(
            loaded.diagnostics[0].path,
            ".notes-app/themes/Alpha.tokens.json"
        );
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );
        assert_eq!(
            loaded.diagnostics[0].severity,
            ThemeDiagnosticSeverity::Info
        );
    }

    #[test]
    fn a_muted_color_below_contrast_is_repaired() {
        let mut colors = contrast_colors(0.95);
        colors.insert(
            "--text-secondary".into(),
            ThemeColor {
                css: "#808080".into(),
                linear_rgb: super::hex_to_linear_srgb("#808080").unwrap(),
                alpha: 1.0,
            },
        );

        super::adjust_theme_text_contrast(&mut colors).unwrap();

        assert_ne!(colors["--text-secondary"].css, "#808080");
        check_contrast(&colors).expect("repaired muted text passes contrast checks");
    }

    #[test]
    fn a_font_only_theme_uses_the_readable_shipped_base_palette() {
        let tokens = r##"{
          "id": "paper",
          "name": "Paper",
          "tokens": { "--font-text": "\"Avenir Next\", sans-serif" }
        }"##;
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("paper")),
                ("paper.tokens.json", tokens),
            ],
            None,
        );

        assert_eq!(loaded.theme_id.as_deref(), Some("paper"));
        assert!(loaded.diagnostics.is_empty());
        assert_eq!(
            loaded.css_variables.get("--font-text").map(String::as_str),
            Some("\"Avenir Next\", sans-serif")
        );
    }

    #[test]
    fn accepts_utf8_bom_and_crlf_declarations() {
        let binding = "\u{feff}{\r\n  \"default\": \"Alpha\"\r\n}";
        let theme = format!("\u{feff}{}", VALID_THEME.replace('\n', "\r\n"));
        let loaded = themes(
            &[("bindings.json", binding), ("Alpha.tokens.json", &theme)],
            None,
        );

        assert_eq!(loaded.theme_id.as_deref(), Some("Alpha"));
        assert!(loaded.diagnostics.is_empty());
        assert_eq!(
            loaded.css_variables.get("--text-size").map(String::as_str),
            Some("14px")
        );
    }

    #[test]
    fn invalid_utf8_declarations_fall_back_with_diagnostics() {
        let directory = tempfile::tempdir().expect("temporary theme directory");
        std::fs::write(directory.path().join("bindings.json"), [0xff])
            .expect("invalid UTF-8 binding");
        let binding = load_theme(directory.path(), None);
        assert_eq!(binding.theme_id, None);
        assert!(binding.css_variables.is_empty());
        assert_eq!(
            binding.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );

        std::fs::write(
            directory.path().join("bindings.json"),
            write_binding("Alpha"),
        )
        .expect("valid binding");
        std::fs::write(directory.path().join("Alpha.tokens.json"), [0xff])
            .expect("invalid UTF-8 theme");
        let theme = load_theme(directory.path(), None);
        assert_eq!(theme.theme_id, None);
        assert!(theme.css_variables.is_empty());
        assert_eq!(theme.diagnostics[0].kind, ThemeDiagnosticKind::InvalidTheme);
    }

    #[test]
    fn evicted_declarations_are_not_opened_for_reading() {
        let directory = tempfile::tempdir().expect("temporary theme directory");
        let path = directory.path().join("Alpha.tokens.json");
        std::fs::write(&path, VALID_THEME).expect("theme fixture");

        let result = read_json_bytes_with_availability(&path, MAX_THEME_BYTES, |_| {
            crate::vault::ContentAvailability::Unavailable
        });

        assert_eq!(
            result.unwrap_err(),
            "The declaration file contents are currently unavailable."
        );
    }

    #[test]
    fn windows_available_and_evicted_cloud_placeholders_use_distinct_read_plans() {
        let available = windows_read_plan(
            WindowsDeclarationKind::CloudFilesPlaceholder,
            crate::vault::ContentAvailability::Available,
        )
        .expect("an available cloud placeholder can be followed");
        assert_eq!(available, WindowsReadPlan::FollowAndVerifyIdentity);

        let evicted = windows_read_plan(
            WindowsDeclarationKind::CloudFilesPlaceholder,
            crate::vault::ContentAvailability::Unavailable,
        );
        assert_eq!(
            evicted.unwrap_err(),
            "The declaration file contents are currently unavailable."
        );

        let symbolic_link = windows_read_plan(
            WindowsDeclarationKind::SymbolicLink,
            crate::vault::ContentAvailability::Available,
        );
        assert!(symbolic_link.unwrap_err().contains("not a link"));

        assert!(windows_cloud_files_reparse_tag(0x9000_001A));
        assert!(windows_cloud_files_reparse_tag(0x9000_F01A));
        assert!(!windows_cloud_files_reparse_tag(0xA000_000C));
        assert_eq!(
            windows_read_plan(
                WindowsDeclarationKind::Regular,
                crate::vault::ContentAvailability::Available,
            )
            .unwrap(),
            WindowsReadPlan::ReadGuardHandle
        );
        assert_eq!(
            windows_read_plan(
                WindowsDeclarationKind::OtherReparsePoint,
                crate::vault::ContentAvailability::Available,
            )
            .unwrap_err(),
            "The declaration file uses an unsupported reparse point."
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_cloud_placeholders_are_read_only_while_available() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;

        let directory = tempfile::tempdir().expect("temporary cloud sync root parent");
        let root = directory.path().join("sync-root");
        std::fs::create_dir(&root).expect("cloud sync root directory");
        let sync_root = cloud_files_test::RegisteredSyncRoot::register(&root);
        let path = root.join("Alpha.tokens.json");
        let payload = VALID_THEME.as_bytes();
        std::fs::write(&path, payload).expect("hydrated theme fixture");

        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .expect("hydrated file handle");
        let identity = b"theme-loader-test";
        let converted = unsafe {
            cloud_files_test::CfConvertToPlaceholder(
                file.as_raw_handle(),
                identity.as_ptr().cast(),
                identity.len() as u32,
                cloud_files_test::CONVERT_FLAG_MARK_IN_SYNC,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        assert_eq!(converted, 0, "convert fixture to a cloud placeholder");
        drop(file);

        assert_eq!(
            read_json_bytes(&path, MAX_THEME_BYTES).expect("available placeholder read"),
            Some(payload.to_vec()),
            "the production read path follows and verifies an available Cloud Files placeholder"
        );

        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).share_mode(0);
        let file = options.open(&path).expect("exclusive placeholder handle");
        let dehydrated = unsafe {
            cloud_files_test::CfDehydratePlaceholder(
                file.as_raw_handle(),
                0,
                -1,
                cloud_files_test::DEHYDRATE_FLAG_NONE,
                std::ptr::null_mut(),
            )
        };
        assert_eq!(dehydrated, 0, "dehydrate fixture cloud placeholder");
        drop(file);

        assert_eq!(
            read_json_bytes(&path, MAX_THEME_BYTES).unwrap_err(),
            "The declaration file contents are currently unavailable.",
            "the production read path rejects an evicted placeholder before opening it"
        );
        assert_eq!(sync_root.unregister(), 0, "unregister temporary sync root");
    }

    #[cfg(windows)]
    mod cloud_files_test {
        use std::os::windows::ffi::OsStrExt;
        use std::path::Path;

        pub const CONVERT_FLAG_MARK_IN_SYNC: u32 = 0x0000_0001;
        pub const DEHYDRATE_FLAG_NONE: u32 = 0;

        #[repr(C)]
        struct Guid {
            data1: u32,
            data2: u16,
            data3: u16,
            data4: [u8; 8],
        }

        #[repr(C)]
        struct SyncRegistration {
            struct_size: u32,
            provider_name: *const u16,
            provider_version: *const u16,
            sync_root_identity: *const std::ffi::c_void,
            sync_root_identity_length: u32,
            file_identity: *const std::ffi::c_void,
            file_identity_length: u32,
            provider_id: Guid,
        }

        #[repr(C)]
        struct HydrationPolicy {
            primary: u16,
            modifier: u16,
        }

        #[repr(C)]
        struct PopulationPolicy {
            primary: u16,
            modifier: u16,
        }

        #[repr(C)]
        struct SyncPolicies {
            struct_size: u32,
            hydration: HydrationPolicy,
            population: PopulationPolicy,
            in_sync: u32,
            hard_link: u32,
            placeholder_management: u32,
        }

        #[link(name = "CldApi")]
        unsafe extern "system" {
            fn CfRegisterSyncRoot(
                path: *const u16,
                registration: *const SyncRegistration,
                policies: *const SyncPolicies,
                flags: u32,
            ) -> i32;
            fn CfUnregisterSyncRoot(path: *const u16) -> i32;
            pub(super) fn CfConvertToPlaceholder(
                file: *mut std::ffi::c_void,
                identity: *const std::ffi::c_void,
                identity_length: u32,
                flags: u32,
                usn: *mut i64,
                overlapped: *mut std::ffi::c_void,
            ) -> i32;
            pub(super) fn CfDehydratePlaceholder(
                file: *mut std::ffi::c_void,
                starting_offset: i64,
                length: i64,
                flags: u32,
                overlapped: *mut std::ffi::c_void,
            ) -> i32;
        }

        pub struct RegisteredSyncRoot {
            path: Vec<u16>,
            registered: bool,
        }

        impl RegisteredSyncRoot {
            pub fn register(path: &Path) -> Self {
                let path = path
                    .as_os_str()
                    .encode_wide()
                    .chain([0])
                    .collect::<Vec<_>>();
                let provider_name = "Notes Core theme test"
                    .encode_utf16()
                    .chain([0])
                    .collect::<Vec<_>>();
                let provider_version = "1".encode_utf16().chain([0]).collect::<Vec<_>>();
                let registration = SyncRegistration {
                    struct_size: std::mem::size_of::<SyncRegistration>() as u32,
                    provider_name: provider_name.as_ptr(),
                    provider_version: provider_version.as_ptr(),
                    sync_root_identity: std::ptr::null(),
                    sync_root_identity_length: 0,
                    file_identity: std::ptr::null(),
                    file_identity_length: 0,
                    provider_id: Guid {
                        data1: 0,
                        data2: 0,
                        data3: 0,
                        data4: [0; 8],
                    },
                };
                let policies = SyncPolicies {
                    struct_size: std::mem::size_of::<SyncPolicies>() as u32,
                    hydration: HydrationPolicy {
                        primary: 2,  // CF_HYDRATION_POLICY_FULL
                        modifier: 4, // CF_HYDRATION_POLICY_MODIFIER_AUTO_DEHYDRATION_ALLOWED
                    },
                    population: PopulationPolicy {
                        primary: 0, // CF_POPULATION_POLICY_ALWAYS_FULL
                        modifier: 0,
                    },
                    in_sync: 0,
                    hard_link: 0,
                    placeholder_management: 0,
                };
                let result =
                    unsafe { CfRegisterSyncRoot(path.as_ptr(), &registration, &policies, 0) };
                assert_eq!(result, 0, "register temporary Cloud Files sync root");
                Self {
                    path,
                    registered: true,
                }
            }

            pub fn unregister(mut self) -> i32 {
                let result = unsafe { CfUnregisterSyncRoot(self.path.as_ptr()) };
                self.registered = false;
                result
            }
        }

        impl Drop for RegisteredSyncRoot {
            fn drop(&mut self) {
                if self.registered {
                    let _ = unsafe { CfUnregisterSyncRoot(self.path.as_ptr()) };
                }
            }
        }
    }

    #[test]
    fn accepts_unicode_theme_names_and_rejects_unicode_color_bytes_without_panicking() {
        let unicode_name = VALID_THEME.replace("Alpha Theme", "Café 🧭");
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", &unicode_name),
            ],
            None,
        );
        assert_eq!(loaded.theme_id.as_deref(), Some("Alpha"));
        assert!(loaded.diagnostics.is_empty());

        // This is six UTF-8 bytes, but slicing its color pairs at byte offsets can split `é`.
        let malformed_color = VALID_THEME.replace("#dedbd6", "#1é345");
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", &malformed_color),
            ],
            None,
        );
        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );
    }

    #[test]
    fn empty_and_non_regular_declarations_fall_back_with_diagnostics() {
        let empty_binding = themes(&[("bindings.json", "")], None);
        assert_eq!(empty_binding.theme_id, None);
        assert_eq!(
            empty_binding.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );

        let empty_theme = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", ""),
            ],
            None,
        );
        assert_eq!(empty_theme.theme_id, None);
        assert_eq!(
            empty_theme.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );

        let missing_theme = themes(&[("bindings.json", &write_binding("Alpha"))], None);
        assert_eq!(missing_theme.theme_id, None);
        assert_eq!(
            missing_theme.diagnostics[0].kind,
            ThemeDiagnosticKind::UnknownTheme
        );

        let directory = tempfile::tempdir().expect("temporary theme directory");
        std::fs::create_dir(directory.path().join("bindings.json"))
            .expect("binding path directory");
        let unreadable = load_theme(directory.path(), None);
        assert_eq!(unreadable.theme_id, None);
        assert_eq!(
            unreadable.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_theme_directories_and_declarations_fall_back() {
        use std::os::unix::fs::symlink;

        let vault = tempfile::tempdir().expect("temporary vault");
        let outside = tempfile::tempdir().expect("external declarations");
        let app_directory = vault.path().join(".notes-app");
        std::fs::create_dir(&app_directory).expect("app directory");
        let theme_directory = app_directory.join("themes");
        symlink(outside.path(), &theme_directory).expect("theme directory symlink");

        let loaded = load_theme(&theme_directory, None);
        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );

        std::fs::remove_file(&theme_directory).expect("remove theme directory symlink");
        std::fs::create_dir(&theme_directory).expect("theme directory");
        std::fs::write(outside.path().join("bindings.json"), write_binding("Alpha"))
            .expect("external binding");
        std::fs::write(outside.path().join("Alpha.tokens.json"), VALID_THEME)
            .expect("external theme");

        symlink(
            outside.path().join("bindings.json"),
            theme_directory.join("bindings.json"),
        )
        .expect("binding symlink");
        let loaded = load_theme(&theme_directory, None);
        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );

        std::fs::remove_file(theme_directory.join("bindings.json")).expect("remove binding link");
        std::fs::write(
            theme_directory.join("bindings.json"),
            write_binding("Alpha"),
        )
        .expect("binding");
        symlink(
            outside.path().join("Alpha.tokens.json"),
            theme_directory.join("Alpha.tokens.json"),
        )
        .expect("theme symlink");
        let loaded = load_theme(&theme_directory, None);
        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_regular_declarations_fall_back_with_diagnostics() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().expect("temporary theme directory");
        let binding_path = directory.path().join("bindings.json");
        let theme_path = directory.path().join("Alpha.tokens.json");
        std::fs::write(&binding_path, write_binding("Alpha")).expect("binding");
        std::fs::write(&theme_path, VALID_THEME).expect("theme");

        let mut permissions = std::fs::metadata(&binding_path)
            .expect("binding metadata")
            .permissions();
        permissions.set_mode(0);
        std::fs::set_permissions(&binding_path, permissions).expect("make binding unreadable");
        if std::fs::File::open(&binding_path).is_err() {
            let binding = load_theme(directory.path(), None);
            assert_eq!(binding.theme_id, None);
            assert_eq!(
                binding.diagnostics[0].kind,
                ThemeDiagnosticKind::InvalidBinding
            );
        }
        let mut permissions = std::fs::metadata(&binding_path)
            .expect("binding metadata")
            .permissions();
        permissions.set_mode(0o600);
        std::fs::set_permissions(&binding_path, permissions).expect("restore binding access");

        let mut permissions = std::fs::metadata(&theme_path)
            .expect("theme metadata")
            .permissions();
        permissions.set_mode(0);
        std::fs::set_permissions(&theme_path, permissions).expect("make theme unreadable");
        if std::fs::File::open(&theme_path).is_err() {
            let theme = load_theme(directory.path(), None);
            assert_eq!(theme.theme_id, None);
            assert_eq!(theme.diagnostics[0].kind, ThemeDiagnosticKind::InvalidTheme);
        }
    }

    #[test]
    fn declaration_size_limits_never_apply_partial_tokens() {
        let directory = tempfile::tempdir().expect("temporary theme directory");
        let mut binding = write_binding("Alpha").into_bytes();
        binding.resize(MAX_BINDINGS_BYTES as usize + 1, b' ');
        std::fs::write(directory.path().join("bindings.json"), binding).expect("oversized binding");
        let too_large_binding = load_theme(directory.path(), None);
        assert_eq!(too_large_binding.theme_id, None);
        assert!(too_large_binding.css_variables.is_empty());
        assert_eq!(
            too_large_binding.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );

        std::fs::write(
            directory.path().join("bindings.json"),
            write_binding("Alpha"),
        )
        .expect("valid binding");
        let mut theme = VALID_THEME.as_bytes().to_vec();
        theme.resize(MAX_THEME_BYTES as usize + 1, b' ');
        std::fs::write(directory.path().join("Alpha.tokens.json"), theme).expect("oversized theme");
        let too_large_theme = load_theme(directory.path(), None);
        assert_eq!(too_large_theme.theme_id, None);
        assert!(too_large_theme.css_variables.is_empty());
        assert_eq!(
            too_large_theme.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );
    }

    #[test]
    fn token_count_limit_rejects_the_whole_theme() {
        let mut tokens = serde_json::Map::new();
        for index in 0..=MAX_THEME_TOKENS {
            tokens.insert(format!("--unknown-{index}"), serde_json::json!("#000000"));
        }
        let document = serde_json::json!({
            "id": "Alpha",
            "name": "Alpha Theme",
            "tokens": serde_json::Value::Object(tokens)
        });
        let tokens = document.to_string();
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", &tokens),
            ],
            None,
        );

        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );
        assert!(loaded.diagnostics[0].message.contains("2048 tokens"));
    }

    #[test]
    fn loads_theme_selected_by_spec_bindings_fixture() {
        let loaded = themes(
            &[
                (
                    "bindings.json",
                    include_str!("../../../spec/fixtures/theme-bindings/bindings.json"),
                ),
                ("paper.tokens.json", PAPER_THEME),
            ],
            None,
        );

        assert_eq!(loaded.theme_id.as_deref(), Some("paper"));
        assert!(loaded.diagnostics.is_empty());
        assert_eq!(
            loaded.css_variables,
            BTreeMap::from([
                ("--border-subtle".into(), "#e2e2de".into()),
                ("--text-size".into(), "14px".into()),
            ])
        );
    }

    #[test]
    fn error_banner_foreground_contrast_is_checked_against_its_background() {
        let mut colors = contrast_colors(0.99);
        assert!(super::check_contrast(&colors).is_ok());
        colors.insert(
            "--danger-bg".into(),
            ThemeColor {
                css: "#3a1d1b".into(),
                linear_rgb: [0.01; 3],
                alpha: 1.0,
            },
        );
        colors.insert(
            "--danger-contrast".into(),
            ThemeColor {
                css: "#1f1d1a".into(),
                linear_rgb: [0.01; 3],
                alpha: 1.0,
            },
        );

        let error = super::check_contrast(&colors).unwrap_err();
        assert_eq!(error.kind, ThemeDiagnosticKind::Contrast);
        assert!(error.message.contains("--danger-contrast"));
        assert!(error.message.contains("--danger-bg"));
        for dark in [false, true] {
            let palette = super::base_palette(dark);
            let foreground = palette.get("--danger-contrast").unwrap();
            let background = palette.get("--danger-bg").unwrap();
            assert!(super::contrast_ratio(foreground, background) >= 4.5);
        }
    }

    #[test]
    fn light_surface_theme_loads_with_inherited_status_colors() {
        let document = serde_json::json!({
            "id": "paper",
            "name": "Warm Paper",
            "tokens": {
                "--surface-canvas": "#faf8f5",
                "--surface-sidebar": "#f2efe9",
                "--ink-primary": "#1f1d1a",
                "--ink-muted": "#6e6960",
                "--color-accent": "#2b5b84"
            }
        });
        let tokens = document.to_string();
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("paper")),
                ("paper.tokens.json", &tokens),
            ],
            None,
        );

        assert_eq!(loaded.theme_id.as_deref(), Some("paper"));
        assert_eq!(
            loaded
                .css_variables
                .get("--surface-base")
                .map(String::as_str),
            Some("#faf8f5")
        );
        assert!(loaded.diagnostics.is_empty());
    }

    #[test]
    fn unrepairable_text_foreground_falls_back_without_partial_tokens() {
        let document = serde_json::json!({
            "id": "neutral",
            "name": "Neutral",
            "tokens": {
                "--surface-canvas": "#767676",
                "--surface-sidebar": "#767676",
                "--ink-primary": "#000000",
                "--ink-muted": "#000000",
                "--color-accent": "#000000"
            }
        });
        let tokens = document.to_string();
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("neutral")),
                ("neutral.tokens.json", &tokens),
            ],
            None,
        );

        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(loaded.diagnostics[0].kind, ThemeDiagnosticKind::Contrast);
        assert!(loaded.diagnostics[0].message.contains("cannot be adjusted"));
    }

    #[test]
    fn accent_text_contrast_is_checked_against_dark_base_surfaces() {
        let mut colors = contrast_colors(0.01);
        let white = ThemeColor {
            css: "#ffffff".into(),
            linear_rgb: [1.0; 3],
            alpha: 1.0,
        };
        colors.insert("--text-primary".into(), white.clone());
        colors.insert("--text-secondary".into(), white.clone());
        colors.insert("--danger".into(), white);
        colors.insert(
            "--accent".into(),
            ThemeColor {
                css: "#2b5b84".into(),
                linear_rgb: super::hex_to_linear_srgb("#2b5b84").unwrap(),
                alpha: 1.0,
            },
        );

        let error = check_contrast(&colors).unwrap_err();
        assert_eq!(error.kind, ThemeDiagnosticKind::Contrast);
        assert!(error.message.contains("--accent"));
        assert!(error.message.contains("--surface-base"));
    }

    #[test]
    fn flat_theme_border_and_font_family_tokens_are_loaded() {
        let mut document: serde_json::Value = serde_json::from_str(PAPER_THEME).unwrap();
        let tokens = document["tokens"].as_object_mut().unwrap();
        tokens.insert("--border-subtle".into(), serde_json::json!("#dedbd6"));
        tokens.insert(
            "--font-text".into(),
            serde_json::json!("\"Avenir Next\", sans-serif"),
        );
        let tokens = document.to_string();
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("paper")),
                ("paper.tokens.json", &tokens),
            ],
            None,
        );

        assert_eq!(loaded.theme_id.as_deref(), Some("paper"));
        assert!(loaded.diagnostics.is_empty());
        assert_eq!(
            loaded
                .css_variables
                .get("--border-subtle")
                .map(String::as_str),
            Some("#dedbd6")
        );
        assert_eq!(
            loaded.css_variables.get("--font-text").map(String::as_str),
            Some("\"Avenir Next\", sans-serif")
        );
    }

    #[test]
    fn flat_theme_rejects_malformed_font_family_lists() {
        let mut document: serde_json::Value = serde_json::from_str(PAPER_THEME).unwrap();
        document["tokens"]["--font-text"] = serde_json::json!("Red/Black, sans-serif");
        let tokens = document.to_string();
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("paper")),
                ("paper.tokens.json", &tokens),
            ],
            None,
        );

        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );
    }

    #[test]
    fn contrast_reference_matches_the_shipped_light_and_dark_tokens() {
        let styles = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/src/styles");
        let light = std::fs::read_to_string(styles.join("tokens.css")).unwrap();
        let dark = std::fs::read_to_string(styles.join("tokens-dark.css")).unwrap();
        for (name, light_value, dark_value) in [
            ("--surface-base", "#fbfbfa", "#161616"),
            ("--surface-elevated", "#f3f3f1", "#1e1e1e"),
            ("--surface-overlay", "#ffffff", "#242424"),
            ("--text-primary", "#1d1d1b", "#e8e8e6"),
            ("--text-secondary", "#66665f", "#a0a09b"),
            ("--danger", "#b42318", "#ff8a80"),
            ("--danger-bg", "#fdecea", "#3a1d1b"),
            ("--danger-contrast", "#1d1d1b", "#ffffff"),
            ("--accent", "#2f5fd0", "#8fadf5"),
            ("--accent-contrast", "#ffffff", "#161616"),
            (
                "--selection",
                "rgb(47 95 208 / 0.09966)",
                "rgb(143 173 245 / 0.14258)",
            ),
        ] {
            assert!(light.contains(&format!("{name}: {light_value};")));
            assert!(dark.contains(&format!("{name}: {dark_value};")));
        }
    }

    #[test]
    fn contrast_boundary_accepts_four_point_five_and_rejects_just_below() {
        let selection_srgb = [47.0, 95.0, 208.0].map(|channel| channel / 255.0);
        let decode_srgb = |channel: f64| {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        let mut lower = 0.0;
        let mut upper = 1.0;
        for _ in 0..64 {
            let surface_srgb = (lower + upper) / 2.0;
            let selected_luminance =
                super::relative_luminance(selection_srgb.map(|channel| {
                    decode_srgb(channel * 0.09966 + surface_srgb * (1.0 - 0.09966))
                }));
            if selected_luminance < 0.175 {
                lower = surface_srgb;
            } else {
                upper = surface_srgb;
            }
        }
        let surface_boundary = decode_srgb((lower + upper) / 2.0);
        assert!(check_contrast(&contrast_colors(surface_boundary)).is_ok());

        let below_boundary = decode_srgb((lower + upper) / 2.0 - 0.0001);
        let error = check_contrast(&contrast_colors(below_boundary)).unwrap_err();
        assert_eq!(error.kind, ThemeDiagnosticKind::Contrast);
    }

    #[test]
    fn selection_contrast_uses_css_srgb_compositing() {
        let mut colors = contrast_colors(0.18);
        let gray = super::hex_to_linear_srgb("#767676").unwrap();
        for surface in ["--surface-base", "--surface-elevated", "--surface-overlay"] {
            colors.get_mut(surface).unwrap().linear_rgb = gray;
        }

        let error = check_contrast(&colors).unwrap_err();
        assert_eq!(error.kind, ThemeDiagnosticKind::Contrast);
        assert!(error.message.contains("--selection"));
    }

    #[test]
    fn code_text_contrast_is_checked_against_code_background() {
        let mut colors = contrast_colors(1.0);
        colors.insert(
            "--code-bg".into(),
            ThemeColor {
                css: "#232323".into(),
                linear_rgb: super::hex_to_linear_srgb("#232323").unwrap(),
                alpha: 1.0,
            },
        );

        let error = super::check_contrast(&colors).unwrap_err();
        assert_eq!(error.kind, ThemeDiagnosticKind::Contrast);
        assert!(error.message.contains("--code-bg"));
    }

    #[test]
    fn highlighted_primary_text_contrast_is_checked_against_mark() {
        let mut colors = contrast_colors(1.0);
        colors.insert(
            "--text-primary".into(),
            ThemeColor {
                css: "#696969".into(),
                linear_rgb: super::hex_to_linear_srgb("#696969").unwrap(),
                alpha: 1.0,
            },
        );
        colors.insert(
            "--code-bg".into(),
            ThemeColor {
                css: "#ffffff".into(),
                linear_rgb: [1.0; 3],
                alpha: 1.0,
            },
        );

        let error = check_contrast(&colors).unwrap_err();
        assert_eq!(error.kind, ThemeDiagnosticKind::Contrast);
        assert!(error.message.contains("--mark"));
    }

    #[test]
    fn selected_row_text_contrast_checks_selection_over_every_surface() {
        for surface in ["--surface-base", "--surface-elevated", "--surface-overlay"] {
            let mut colors = contrast_colors(0.2);
            colors
                .get_mut(surface)
                .expect("test palette contains every surface")
                .linear_rgb = [0.18; 3];

            let error = check_contrast(&colors).unwrap_err();
            assert_eq!(error.kind, ThemeDiagnosticKind::Contrast);
            assert!(error.message.contains("--selection"));
            assert!(error.message.contains(surface));
        }
    }

    #[test]
    fn flat_theme_text_size_respects_the_fixed_line_height_boundary() {
        for (size, expected) in [("14px", "14px"), ("0.875rem", "0.875rem")] {
            let mut document: serde_json::Value = serde_json::from_str(PAPER_THEME).unwrap();
            document["tokens"]["--text-size"] = serde_json::json!(size);
            let tokens = document.to_string();
            let loaded = themes(
                &[
                    ("bindings.json", &write_binding("paper")),
                    ("paper.tokens.json", &tokens),
                ],
                None,
            );
            assert_eq!(
                loaded.theme_id.as_deref(),
                Some("paper"),
                "{size}: {:?}",
                loaded.diagnostics
            );
            assert_eq!(
                loaded.css_variables.get("--text-size").map(String::as_str),
                Some(expected)
            );
            assert!(loaded.diagnostics.is_empty());
        }
    }

    #[test]
    fn text_size_above_the_fixed_line_height_boundary_falls_back_with_a_diagnostic() {
        for size in ["14.01px", "0.876rem"] {
            let mut document: serde_json::Value = serde_json::from_str(PAPER_THEME).unwrap();
            document["tokens"]["--text-size"] = serde_json::json!(size);
            let tokens = document.to_string();
            let loaded = themes(
                &[
                    ("bindings.json", &write_binding("paper")),
                    ("paper.tokens.json", &tokens),
                ],
                None,
            );

            assert_eq!(loaded.theme_id, None, "{size} must be rejected");
            assert!(loaded.css_variables.is_empty());
            assert_eq!(
                loaded.diagnostics[0].kind,
                ThemeDiagnosticKind::InvalidTheme
            );
        }
    }

    #[test]
    fn oversized_theme_text_size_falls_back_with_a_diagnostic() {
        let mut document: serde_json::Value = serde_json::from_str(PAPER_THEME).unwrap();
        document["tokens"]["--text-size"] = serde_json::json!("256px");
        let tokens = document.to_string();
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("paper")),
                ("paper.tokens.json", &tokens),
            ],
            None,
        );

        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );
    }

    #[test]
    fn rejects_unapproved_dtcg_theme_format() {
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", DTCG_THEME),
            ],
            None,
        );

        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );
    }

    #[test]
    fn device_local_override_takes_precedence_and_unknown_override_falls_back() {
        let beta_theme = VALID_THEME.replace("\"Alpha\"", "\"Beta\"");
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", VALID_THEME),
                ("Beta.tokens.json", &beta_theme),
            ],
            Some("Beta"),
        );
        assert_eq!(loaded.theme_id.as_deref(), Some("Beta"));

        let missing = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", VALID_THEME),
            ],
            Some("Missing"),
        );
        assert_eq!(missing.theme_id, None);
        assert!(missing.css_variables.is_empty());
        assert_eq!(
            missing.diagnostics[0].kind,
            ThemeDiagnosticKind::UnknownTheme
        );
    }

    #[test]
    fn concurrent_theme_reads_keep_device_overrides_isolated() {
        use std::sync::{Arc, Barrier};

        let directory = tempfile::tempdir().expect("temporary theme directory");
        std::fs::write(directory.path().join("Alpha.tokens.json"), VALID_THEME)
            .expect("alpha theme");
        let beta = VALID_THEME
            .replace("\"Alpha\"", "\"Beta\"")
            .replace("\"14px\"", "\"13px\"");
        std::fs::write(directory.path().join("Beta.tokens.json"), beta).expect("beta theme");

        let start = Arc::new(Barrier::new(3));
        let alpha_directory = directory.path().to_path_buf();
        let alpha_start = Arc::clone(&start);
        let alpha = std::thread::spawn(move || {
            alpha_start.wait();
            load_theme(&alpha_directory, Some("Alpha"))
        });
        let beta_directory = directory.path().to_path_buf();
        let beta_start = Arc::clone(&start);
        let beta = std::thread::spawn(move || {
            beta_start.wait();
            load_theme(&beta_directory, Some("Beta"))
        });
        start.wait();

        let alpha = alpha.join().expect("alpha reader");
        let beta = beta.join().expect("beta reader");
        assert_eq!(alpha.theme_id.as_deref(), Some("Alpha"));
        assert_eq!(beta.theme_id.as_deref(), Some("Beta"));
        assert_eq!(
            alpha.css_variables.get("--text-size").map(String::as_str),
            Some("14px")
        );
        assert_eq!(
            beta.css_variables.get("--text-size").map(String::as_str),
            Some("13px")
        );
    }

    #[test]
    fn a_missing_or_unknown_binding_uses_base_tokens_with_a_diagnostic() {
        let missing = themes(&[], None);
        assert_eq!(missing.theme_id, None);
        assert!(missing.css_variables.is_empty());
        assert_eq!(
            missing.diagnostics[0].kind,
            ThemeDiagnosticKind::MissingBinding
        );

        let unknown = themes(&[("bindings.json", &write_binding("Missing"))], None);
        assert_eq!(unknown.theme_id, None);
        assert_eq!(
            unknown.diagnostics[0].kind,
            ThemeDiagnosticKind::UnknownTheme
        );
    }

    #[test]
    fn invalid_theme_files_never_apply_partial_tokens() {
        let low_contrast_theme = serde_json::json!({
            "id": "Alpha",
            "name": "Alpha Theme",
            "tokens": {
                "--surface-canvas": "#ffffff",
                "--ink-primary": "#ffffff"
            }
        })
        .to_string();
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", &low_contrast_theme),
            ],
            None,
        );

        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(loaded.diagnostics[0].kind, ThemeDiagnosticKind::Contrast);

        let malformed = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", "{not-json"),
            ],
            None,
        );
        assert_eq!(malformed.theme_id, None);
        assert!(malformed.css_variables.is_empty());
        assert_eq!(
            malformed.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );

        let mismatched_id = VALID_THEME.replace("\"Alpha\"", "\"Beta\"");
        let mismatched_id = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", &mismatched_id),
            ],
            None,
        );
        assert_eq!(mismatched_id.theme_id, None);
        assert!(mismatched_id.css_variables.is_empty());
        assert_eq!(
            mismatched_id.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );
    }

    #[test]
    fn rejects_leading_dot_theme_ids_with_an_invalid_binding_diagnostic() {
        let directory = tempfile::tempdir().expect("temporary theme directory");
        std::fs::write(
            directory.path().join("bindings.json"),
            write_binding(".hidden"),
        )
        .expect("binding fixture");
        std::fs::write(
            directory.path().join(".hidden.tokens.json"),
            VALID_THEME.replace("Alpha", ".hidden"),
        )
        .expect("hidden theme fixture");

        let loaded = load_theme(directory.path(), None);

        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );
        assert_eq!(
            loaded.diagnostics[0].path,
            ".notes-app/themes/bindings.json"
        );
    }

    #[test]
    fn rejects_leading_dot_device_local_theme_overrides() {
        let hidden_theme = VALID_THEME.replace("Alpha", ".hidden");
        let loaded = themes(&[(".hidden.tokens.json", &hidden_theme)], Some(".hidden"));

        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );
        assert_eq!(loaded.diagnostics[0].path, "workspace-state.json");
    }

    #[test]
    fn flat_theme_rejects_the_unapproved_danger_color_override() {
        let loaded = themes(
            &[
                ("bindings.json", &write_binding("paper")),
                ("paper.tokens.json", APPENDIX_B_PAPER_THEME),
            ],
            None,
        );

        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme
        );
        assert!(loaded.diagnostics[0].message.contains("--color-danger"));
    }

    #[test]
    fn shipped_base_palette_passes_every_contrast_pair() {
        check_contrast(&BTreeMap::new()).expect("shipped light and dark tokens must be readable");

        let styles = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/src/styles");
        for (dark, file) in [(false, "tokens.css"), (true, "tokens-dark.css")] {
            let stylesheet = std::fs::read_to_string(styles.join(file)).expect("shipped tokens");
            let palette = super::base_palette(dark);
            for (name, color) in palette {
                let declarations: Vec<_> = stylesheet
                    .lines()
                    .filter_map(|line| {
                        let declaration = line.trim().split_once(';')?.0;
                        let (property, value) = declaration.split_once(':')?;
                        (property.trim() == name).then_some(value.trim())
                    })
                    .collect();
                assert!(!declarations.is_empty(), "{file} omits {name}");
                assert!(
                    declarations.iter().all(|value| *value == color.css),
                    "{file} has a {name} value that differs from the contrast-checked palette"
                );
            }
        }
    }

    #[test]
    fn bad_bindings_report_and_fall_back() {
        let binding = themes(&[("bindings.json", r#"{"default":"../outside"}"#)], None);
        assert_eq!(binding.theme_id, None);
        assert_eq!(
            binding.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );

        let obsolete_format = themes(&[("bindings.json", r#"{"active":"Alpha"}"#)], None);
        assert_eq!(obsolete_format.theme_id, None);
        assert_eq!(
            obsolete_format.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );

        let malformed = themes(&[("bindings.json", "{not-json")], None);
        assert_eq!(malformed.theme_id, None);
        assert!(malformed.css_variables.is_empty());
        assert_eq!(
            malformed.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );

        let invalid_override = themes(
            &[
                ("bindings.json", &write_binding("Alpha")),
                ("Alpha.tokens.json", VALID_THEME),
            ],
            Some("../outside"),
        );
        assert_eq!(invalid_override.theme_id, None);
        assert!(invalid_override.css_variables.is_empty());
        assert_eq!(
            invalid_override.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );
        assert_eq!(invalid_override.diagnostics[0].path, "workspace-state.json");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_follow_a_symlinked_notes_app_directory() {
        let vault = tempfile::tempdir().expect("temporary vault");
        let outside = tempfile::tempdir().expect("temporary external directory");
        std::os::unix::fs::symlink(outside.path(), vault.path().join(".notes-app"))
            .expect("temporary symlink");

        let loaded = load_theme(&vault.path().join(".notes-app/themes"), None);
        assert_eq!(loaded.theme_id, None);
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_follow_a_symlinked_themes_directory() {
        let vault = tempfile::tempdir().expect("temporary vault");
        let outside = tempfile::tempdir().expect("temporary external directory");
        std::fs::create_dir(vault.path().join(".notes-app")).expect("app directory");
        std::fs::write(outside.path().join("bindings.json"), write_binding("Alpha"))
            .expect("external binding");
        std::fs::write(outside.path().join("Alpha.tokens.json"), VALID_THEME)
            .expect("external theme");
        std::os::unix::fs::symlink(outside.path(), vault.path().join(".notes-app/themes"))
            .expect("themes symlink");

        let loaded = load_theme(&vault.path().join(".notes-app/themes"), None);
        assert_eq!(loaded.theme_id, None);
        assert!(loaded.css_variables.is_empty());
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_follow_symlinked_binding_and_theme_files() {
        let directory = tempfile::tempdir().expect("temporary theme directory");
        let outside = tempfile::tempdir().expect("temporary external directory");
        std::fs::create_dir(directory.path().join("themes")).expect("theme directory");
        std::fs::write(outside.path().join("bindings.json"), write_binding("Alpha"))
            .expect("external binding");
        std::fs::write(outside.path().join("Alpha.tokens.json"), VALID_THEME)
            .expect("external theme");

        let theme_directory = directory.path().join("themes");
        std::os::unix::fs::symlink(
            outside.path().join("bindings.json"),
            theme_directory.join("bindings.json"),
        )
        .expect("binding symlink");
        let binding = load_theme(&theme_directory, None);
        assert_eq!(binding.theme_id, None);
        assert_eq!(
            binding.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidBinding
        );

        std::fs::remove_file(theme_directory.join("bindings.json")).expect("remove symlink");
        std::fs::write(
            theme_directory.join("bindings.json"),
            write_binding("Alpha"),
        )
        .expect("local binding");
        std::os::unix::fs::symlink(
            outside.path().join("Alpha.tokens.json"),
            theme_directory.join("Alpha.tokens.json"),
        )
        .expect("theme symlink");
        let theme = load_theme(&theme_directory, None);
        assert_eq!(theme.theme_id, None);
        assert_eq!(theme.diagnostics[0].kind, ThemeDiagnosticKind::InvalidTheme);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_declaration_replaced_with_a_symlink_during_read() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().expect("temporary theme directory");
        let outside = tempfile::tempdir().expect("temporary external directory");
        let path = directory.path().join("Alpha.tokens.json");
        let external_path = outside.path().join("external.json");
        std::fs::write(&path, VALID_THEME).expect("theme fixture");
        std::fs::write(&external_path, VALID_THEME).expect("external theme");

        let result = read_json_bytes_with_availability(&path, MAX_THEME_BYTES, |_| {
            std::fs::remove_file(&path).expect("remove checked declaration");
            symlink(&external_path, &path).expect("replace declaration with symlink");
            crate::vault::ContentAvailability::Available
        });

        assert_eq!(
            result.unwrap_err(),
            "The declaration file could not be read."
        );
    }
}
