use std::collections::BTreeMap;

use super::{
    MAX_BINDINGS_BYTES, MAX_THEME_BYTES, MAX_THEME_TOKENS, ThemeColor, ThemeDiagnosticKind,
    ThemeDiagnosticSeverity, WindowMaterial, WindowsDeclarationKind, WindowsReadPlan,
    check_contrast, load_theme, read_json_bytes_with_availability, windows_cloud_files_reparse_tag,
    windows_read_plan,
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

    let error =
        super::adjust_theme_text_contrast(&mut colors, super::BOTH_APPEARANCES).unwrap_err();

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

    super::adjust_theme_text_contrast(&mut colors, super::BOTH_APPEARANCES).unwrap();

    assert_ne!(colors["--text-secondary"].css, "#808080");
    check_contrast(&colors, super::BOTH_APPEARANCES)
        .expect("repaired muted text passes contrast checks");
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
        loaded.css_variables.get("--font-heading"),
        loaded.css_variables.get("--font-text")
    );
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
    std::fs::write(directory.path().join("bindings.json"), [0xff]).expect("invalid UTF-8 binding");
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
            let result = unsafe { CfRegisterSyncRoot(path.as_ptr(), &registration, &policies, 0) };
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
    std::fs::create_dir(directory.path().join("bindings.json")).expect("binding path directory");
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
    std::fs::write(outside.path().join("Alpha.tokens.json"), VALID_THEME).expect("external theme");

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
    permissions.set_mode(0o0);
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
    permissions.set_mode(0o0);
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
                include_str!("../../../../spec/fixtures/theme-bindings/bindings.json"),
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
    assert!(super::check_contrast(&colors, super::BOTH_APPEARANCES).is_ok());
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

    let error = super::check_contrast(&colors, super::BOTH_APPEARANCES).unwrap_err();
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

    let error = check_contrast(&colors, super::BOTH_APPEARANCES).unwrap_err();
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
fn a_font_family_list_is_plain_names_and_closed_strings() {
    let accepted = |family: &str| super::flat_font_family_css(&serde_json::json!(family)).is_ok();
    for family in [
        "Alpha",
        " \"Alpha Beta\", 'Gamma' , sans-serif ",
        "Alpha Beta, -apple-system, _x, --y, Ünïcode",
        r"Alpha\20 Beta, \41 lpha",
        r#""Alpha \"Beta\"""#,
    ] {
        assert!(accepted(family), "{family}");
    }
    for family in [
        "\"Alpha",
        "'Alpha, sans-serif",
        "\"Alpha'",
        r#""Alpha\""#,
        r"Alpha\",
        "Alpha /* note",
        "Alpha,",
        ",Alpha",
        "Alpha,,Beta",
        "\"Alpha\" Beta",
        "Alpha \"Beta\"",
        "1Alpha",
        "-1",
        "-->",
        "Alpha !important",
        "#alpha",
        "Alpha.Beta",
        "inherit",
        "Alpha, INITIAL",
        r"\69nherit",
        "default",
        "var(--font-ui)",
        "url(alpha)",
        "calc(1px)",
        "(Alpha)",
        "[Alpha]",
    ] {
        assert!(!accepted(family), "{family}");
    }
}

#[test]
fn contrast_reference_matches_the_shipped_light_and_dark_tokens() {
    let styles = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/src/styles");
    let light = std::fs::read_to_string(styles.join("tokens.css")).unwrap();
    let dark = std::fs::read_to_string(styles.join("tokens-dark.css")).unwrap();
    for (name, light_value, dark_value) in [
        ("--surface-base", "#ffffff", "#18181b"),
        ("--surface-elevated", "#f7f7f8", "#131316"),
        ("--surface-overlay", "#ffffff", "#222226"),
        ("--text-primary", "#1b1b1f", "#ececef"),
        ("--text-secondary", "#65656f", "#9d9da8"),
        ("--danger", "#9b1440", "#ffa3b8"),
        ("--danger-bg", "#fbe3e6", "#4a2036"),
        ("--danger-contrast", "#1f1f23", "#ffffff"),
        ("--accent", "#4f46e5", "#a5a0ff"),
        ("--accent-contrast", "#ffffff", "#14161f"),
        (
            "--selection",
            "rgb(20 20 35 / 0.065)",
            "rgb(255 255 255 / 0.07)",
        ),
    ] {
        assert!(light.contains(&format!("{name}: {light_value};")));
        assert!(dark.contains(&format!("{name}: {dark_value};")));
    }
}

#[test]
fn contrast_boundary_accepts_four_point_five_and_rejects_just_below() {
    let selection_srgb = [20.0, 20.0, 35.0].map(|channel| channel / 255.0);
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
        let selected_luminance = super::relative_luminance(
            selection_srgb
                .map(|channel| decode_srgb(channel * 0.065 + surface_srgb * (1.0 - 0.065))),
        );
        if selected_luminance < 0.175 {
            lower = surface_srgb;
        } else {
            upper = surface_srgb;
        }
    }
    let surface_boundary = decode_srgb((lower + upper) / 2.0);
    assert!(check_contrast(&contrast_colors(surface_boundary), super::BOTH_APPEARANCES).is_ok());

    let below_boundary = decode_srgb((lower + upper) / 2.0 - 0.0001);
    let error =
        check_contrast(&contrast_colors(below_boundary), super::BOTH_APPEARANCES).unwrap_err();
    assert_eq!(error.kind, ThemeDiagnosticKind::Contrast);
}

#[test]
fn selection_contrast_uses_css_srgb_compositing() {
    let mut colors = contrast_colors(0.18);
    let gray = super::hex_to_linear_srgb("#767676").unwrap();
    for surface in ["--surface-base", "--surface-elevated", "--surface-overlay"] {
        colors.get_mut(surface).unwrap().linear_rgb = gray;
    }

    let error = check_contrast(&colors, super::BOTH_APPEARANCES).unwrap_err();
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

    let error = super::check_contrast(&colors, super::BOTH_APPEARANCES).unwrap_err();
    assert_eq!(error.kind, ThemeDiagnosticKind::Contrast);
    assert!(error.message.contains("--code-bg"));
}

#[test]
fn highlighted_primary_text_contrast_is_checked_against_mark() {
    let mut colors = contrast_colors(1.0);
    colors.insert(
        "--text-primary".into(),
        ThemeColor {
            css: "#6d6d6d".into(),
            linear_rgb: super::hex_to_linear_srgb("#6d6d6d").unwrap(),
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

    let error = check_contrast(&colors, super::BOTH_APPEARANCES).unwrap_err();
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

        let error = check_contrast(&colors, super::BOTH_APPEARANCES).unwrap_err();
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
    std::fs::write(directory.path().join("Alpha.tokens.json"), VALID_THEME).expect("alpha theme");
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
    check_contrast(&BTreeMap::new(), super::BOTH_APPEARANCES)
        .expect("shipped light and dark tokens must be readable");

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
    std::fs::write(outside.path().join("Alpha.tokens.json"), VALID_THEME).expect("external theme");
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
    std::fs::write(outside.path().join("Alpha.tokens.json"), VALID_THEME).expect("external theme");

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

fn bound_theme(body: &str) -> super::ThemeLoad {
    themes(
        &[
            ("bindings.json", &write_binding("alpha")),
            (
                "alpha.tokens.json",
                &format!(r##"{{"id":"alpha","name":"Alpha",{body}}}"##),
            ),
        ],
        None,
    )
}

fn values<'a>(variables: Option<&'a BTreeMap<String, String>>, name: &str) -> Option<&'a str> {
    variables?.get(name).map(String::as_str)
}

#[test]
fn a_two_part_theme_colors_light_and_dark_separately() {
    let loaded = bound_theme(
        r##""tokens":{"--surface-canvas":"#ffffff","--color-accent":"#2b5b84","--text-size":"13px"},
            "dark":{"--surface-canvas":"#101418","--color-accent":"#9fd0ff"}"##,
    );
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    assert_eq!(
        loaded.css_variables.keys().collect::<Vec<_>>(),
        ["--text-size"]
    );
    let light = loaded.light_css_variables.as_ref();
    let dark = loaded.dark_css_variables.as_ref();
    assert_eq!(values(light, "--surface-base"), Some("#ffffff"));
    assert_eq!(values(light, "--accent-contrast"), Some("#ffffff"));
    assert_eq!(values(dark, "--surface-base"), Some("#101418"));
    assert_eq!(values(dark, "--ornament"), Some("#9fd0ff"));
}

#[test]
fn each_part_of_a_theme_is_checked_against_its_own_appearance() {
    // White paper alone cannot be read in dark, where the text stays light.
    let one_part = bound_theme(r##""tokens":{"--surface-canvas":"#ffffff"}"##);
    assert_eq!(one_part.diagnostics[0].kind, ThemeDiagnosticKind::Contrast);
    let light_only = bound_theme(r##""tokens":{"--surface-canvas":"#ffffff"},"dark":{}"##);
    assert!(
        light_only.diagnostics.is_empty(),
        "{:?}",
        light_only.diagnostics
    );

    let unreadable_dark = bound_theme(
        r##""tokens":{"--surface-canvas":"#ffffff"},"dark":{"--surface-canvas":"#ffffff"}"##,
    );
    assert_eq!(
        unreadable_dark.diagnostics[0].kind,
        ThemeDiagnosticKind::Contrast
    );
    assert!(unreadable_dark.light_css_variables.is_none());
    assert!(unreadable_dark.css_variables.is_empty());
}

#[test]
fn a_theme_sets_typefaces_ornament_and_shapes_within_bounds() {
    let loaded = bound_theme(
        r##""tokens":{"--font-ui":"Georgia, serif","--font-heading":"Verdana","--font-text":"Arial",
            "--radius":"8px","--border-width":"2px","--color-ornament":"#336699"}"##,
    );
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let shared = Some(&loaded.css_variables);
    assert_eq!(values(shared, "--font-ui"), Some("Georgia, serif"));
    assert_eq!(values(shared, "--font-heading"), Some("Verdana"));
    assert_eq!(values(shared, "--radius"), Some("8px"));
    assert_eq!(values(shared, "--radius-small"), Some("4px"));
    assert_eq!(values(shared, "--border-width"), Some("2px"));
    assert_eq!(values(shared, "--ornament"), Some("#336699"));

    for body in [
        r##""tokens":{"--radius":"49px"}"##,
        r##""tokens":{"--radius":"NaNpx"}"##,
        r##""tokens":{"--space-unit":"2px"}"##,
        r##""tokens":{"--ornament-shape":"star"}"##,
        r##""tokens":{"--frame-gap":"49px"}"##,
        r##""tokens":{"--border-width":"9px"}"##,
        r##""tokens":{"--radius":"2px"},"dark":{"--radius":"2px"}"##,
        r##""tokens":{"--radius":"2px"},"dark":[]"##,
    ] {
        let rejected = bound_theme(body);
        assert_eq!(
            rejected.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme,
            "{body}"
        );
        assert!(rejected.css_variables.is_empty(), "{body}");
    }
}

#[test]
fn a_theme_leaves_none_of_the_base_looks_colors_or_shapes_behind() {
    let loaded = bound_theme(
        r##""tokens":{"--color-accent":"#1d5f99","--surface-menu":"#ffffff","--surface-canvas":"#fafafa",
            "--surface-code":"#f0f0f0","--color-highlight":"#ffdd55","--space-unit":"5px",
            "--frame-gap":"0px","--shadow-size":"12px","--border-width":"0px",
            "--ornament-shape":"none"},"dark":{}"##,
    );
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let light = loaded.light_css_variables.as_ref();
    assert_eq!(values(light, "--selection"), Some("rgb(29 95 153 / 0.09)"));
    assert_eq!(values(light, "--mark"), Some("rgb(255 221 85 / 0.35)"));
    assert_eq!(values(light, "--surface-overlay"), Some("#ffffff"));
    assert_eq!(values(light, "--code-bg"), Some("#f0f0f0"));
    assert!(values(light, "--accent-strong").is_some_and(|mix| mix.contains("#1d5f99")));
    let shared = Some(&loaded.css_variables);
    assert_eq!(values(shared, "--frame-gap"), Some("0px"));
    assert_eq!(
        values(shared, "--space"),
        Some("calc(5px * var(--density-scale))")
    );
    assert_eq!(
        values(shared, "--shadow"),
        Some("0 4px 12px rgb(0 0 0 / 0.18)")
    );
    assert_eq!(values(shared, "--burst"), Some("none"));
    assert_eq!(values(shared, "--ornament-mark"), Some("transparent"));
    assert_eq!(values(shared, "--ornament-icon"), Some("inline"));
}

#[test]
fn contrasting_designs_each_load_whole_with_a_light_and_a_dark() {
    let themes =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/designs/themes");
    for id in [
        "quiet",
        "workbench",
        "cards",
        "poster",
        "glass",
        "soft",
        "clay",
    ] {
        let loaded = load_theme(&themes, Some(id));
        assert!(
            loaded.diagnostics.is_empty(),
            "{id}: {:?}",
            loaded.diagnostics
        );
        // Nothing a theme can set is left to the built-in look.
        for name in [
            "--font-ui",
            "--font-heading",
            "--radius",
            "--border-width",
            "--space",
            "--frame-gap",
        ] {
            assert!(
                loaded.css_variables.contains_key(name),
                "{id} leaves {name}"
            );
        }
        assert!(
            loaded.css_variables.contains_key("--shadow")
                || values(loaded.light_css_variables.as_ref(), "--shadow").is_some(),
            "{id} leaves --shadow"
        );
        for variables in [&loaded.light_css_variables, &loaded.dark_css_variables] {
            for name in [
                "--surface-base",
                "--text-primary",
                "--border-subtle",
                "--accent",
                "--ornament",
                "--selection",
                "--mark",
            ] {
                assert!(
                    values(variables.as_ref(), name).is_some(),
                    "{id} leaves {name}"
                );
            }
        }
    }
}

#[test]
fn a_hard_shadow_and_case_choices_become_page_values() {
    let loaded = bound_theme(
        r##""tokens":{"--shadow-size":"6px","--shadow-style":"hard","--heading-case":"uppercase",
            "--label-tracking":"0.08em","--pane-style":"raised"}"##,
    );
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let shared = Some(&loaded.css_variables);
    assert_eq!(
        values(shared, "--shadow"),
        Some("6px 6px 0 var(--text-primary)")
    );
    assert_eq!(values(shared, "--heading-transform"), Some("uppercase"));
    assert_eq!(values(shared, "--label-spacing"), Some("0.08em"));
    assert_eq!(values(shared, "--pane-shadow"), Some("var(--shadow)"));
    let rejected = bound_theme(r##""tokens":{"--heading-case":"url(x)"}"##);
    assert_eq!(
        rejected.diagnostics[0].kind,
        ThemeDiagnosticKind::InvalidTheme
    );
}

#[test]
fn gradients_and_shadow_lists_are_applied_as_written() {
    let paint = "radial-gradient(circle at 0% 0%, #00ffff55, transparent 70%), linear-gradient(160deg, #3b1a8a, rgb(0 40 120 / 0.9))";
    let shadow = "-10px -10px 30px #ffffff, inset 0 1px 0 rgba(255,255,255,0.3)";
    let loaded = bound_theme(&format!(
        r##""tokens":{{"--surface-canvas":"#1a1040","--surface-sidebar":"#1a1040","--color-accent":"#9fd0ff","--ink-primary":"#ffffff","--ink-muted":"#d8d0ff",
            "--paint-window":"{paint}","--shadow-space":"{shadow}","--border-subtle":"#ffffff33",
            "--blur":"20px","--control-radius":"999px"}},"dark":{{}}"##
    ));
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let light = loaded.light_css_variables.as_ref();
    assert_eq!(values(light, "--surface-window"), Some(paint));
    assert_eq!(values(light, "--pane-shadow"), Some(shadow));
    assert_eq!(values(light, "--border-subtle"), Some("#ffffff33"));
    let shared = Some(&loaded.css_variables);
    assert_eq!(values(shared, "--blur"), Some("blur(20px)"));
    assert_eq!(values(shared, "--control-radius"), Some("999px"));
}

#[test]
fn a_theme_value_cannot_name_a_file_or_an_address() {
    for value in [
        "url(https://example.invalid/a.png)",
        "linear-gradient(red, url(a))",
        "image-set(a)",
        "var(--accent)",
        "linear-gradient(#fff, #000); color: red",
        "linear-gradient(#fff, #000) }",
        "u\\rl(a)",
        "linear-gradient(\"a\")",
        "linear-gradient(#fff",
        "#12345",
        "",
    ] {
        let body = serde_json::json!({ "--paint-window": value }).to_string();
        let loaded = bound_theme(&format!(r##""tokens":{body}"##));
        assert_eq!(
            loaded.diagnostics[0].kind,
            ThemeDiagnosticKind::InvalidTheme,
            "{value}"
        );
        assert!(loaded.css_variables.is_empty(), "{value}");
    }
}

#[test]
fn text_over_a_hard_to_read_paint_is_reported_and_not_refused() {
    let loaded = bound_theme(
        r##""tokens":{"--surface-canvas":"#101010","--surface-sidebar":"#101010","--color-accent":"#9fd0ff","--ink-primary":"#ffffff","--ink-muted":"#dddddd",
            "--paint-window":"linear-gradient(#0080ff, #ff1493)","--paint-space":"rgba(255,255,255,0.15)"},"dark":{}"##,
    );
    assert_eq!(loaded.theme_id.as_deref(), Some("alpha"));
    assert_eq!(loaded.diagnostics.len(), 1, "{:?}", loaded.diagnostics);
    assert_eq!(loaded.diagnostics[0].kind, ThemeDiagnosticKind::Contrast);
    assert!(loaded.diagnostics[0].message.contains("--paint-space"));
}

/// The custom properties of the first block that follows `selector`.
#[test]
fn the_themes_that_load_are_listed_by_name() {
    let vault = tempfile::tempdir().unwrap();
    let themes = vault.path().join(".notes-app/themes");
    std::fs::create_dir_all(&themes).unwrap();
    let write = |file: &str, text: &str| std::fs::write(themes.join(file), text).unwrap();
    let theme = |id: &str, name: &str| {
        format!(r#"{{ "id": "{id}", "name": "{name}", "tokens": {{ "--radius": "0px" }} }}"#)
    };
    write("beta.tokens.json", &theme("beta", "alpha first"));
    write("alpha.tokens.json", &theme("alpha", "Beta second"));
    write("wrong.tokens.json", &theme("other", "Wrong id"));
    write("broken.tokens.json", "{");
    write("free-form.css", ".item {}");
    write("bindings.json", r#"{ "default": "alpha" }"#);

    let listed: Vec<_> = super::list_themes(&themes)
        .into_iter()
        .map(|theme| (theme.id, theme.name))
        .collect();
    assert_eq!(
        listed,
        [
            ("beta".into(), "alpha first".into()),
            ("alpha".into(), "Beta second".into())
        ]
    );
    assert_eq!(super::list_themes(&vault.path().join("none")), []);
}

/// Whatever a theme file says, nothing it writes may end a declaration or fetch anything.
#[test]
fn hostile_token_values_never_reach_the_page() {
    const NAMES: &[&str] = &[
        "--text-size",
        "--font-text",
        "--font-ui",
        "--font-heading",
        "--font-code",
        "--radius",
        "--border-width",
        "--frame-gap",
        "--space-unit",
        "--shadow-size",
        "--shadow-style",
        "--control-radius",
        "--blur",
        "--press-offset",
        "--pane-gap",
        "--note-glow",
        "--pane-style",
        "--heading-weight",
        "--heading-case",
        "--label-case",
        "--label-tracking",
        "--display-size",
        "--ornament-shape",
        "--window-material",
        "--paint-window",
        "--paint-space",
        "--paint-sidebar",
        "--paint-bar",
        "--paint-menu",
        "--paint-control",
        "--shadow-space",
        "--shadow-menu",
        "--shadow-control",
        "--shadow-pressed",
        "--heading-glow",
        "--accent",
        "--text-primary",
        "--surface-base",
        "--border-subtle",
        "--ornament",
        "--ink-primary",
        "--no-such-token",
        "",
        "}",
        "--x;y",
    ];
    let long = "a".repeat(100_000);
    let values: Vec<serde_json::Value> = [
        "",
        " ",
        "1e999px",
        "-1px",
        "NaNpx",
        "infpx",
        "99999999999999999999px",
        "px",
        "1px;}",
        "url(https://example.invalid/a.png)",
        "URL(x)",
        "u\\72l(x)",
        "image-set(\"x\" 1x)",
        "linear-gradient(url(x), red)",
        "0 0 1px url(x)",
        "red; } body { display: none",
        "</style><script>",
        "expression(1)",
        "@import 'x'",
        "\\",
        "'",
        "\"",
        "(",
        "))))",
        "linear-gradient(((((((((((((((((((((red)",
        "rgb(",
        "#",
        "#ggg",
        "\u{0}",
        "é😀",
        "var(--x)",
        "calc(1px + 1px)",
        "attr(x)",
        "src(x)",
        "cross-fade(url(x), red)",
    ]
    .into_iter()
    .map(serde_json::Value::from)
    .chain([
        serde_json::Value::Null,
        serde_json::json!(true),
        serde_json::json!(1e308),
        serde_json::json!(-1),
        serde_json::json!([]),
        serde_json::json!({}),
        serde_json::json!({ "$value": "url(x)" }),
        serde_json::json!(long),
    ])
    .collect();
    for name in NAMES {
        for value in &values {
            let theme =
                serde_json::json!({ "id": "Alpha", "name": "Alpha", "tokens": { *name: value } });
            let load = themes(
                &[
                    ("Alpha.tokens.json", &theme.to_string()),
                    ("bindings.json", r#"{"default":"Alpha"}"#),
                ],
                None,
            );
            let written = load
                .css_variables
                .iter()
                .chain(load.light_css_variables.iter().flatten())
                .chain(load.dark_css_variables.iter().flatten());
            for (variable, css) in written {
                let low = css.to_ascii_lowercase();
                let quoted = css.starts_with(['"', '\'']);
                assert!(
                    quoted
                        || !(low.contains([';', '{', '}', '<', '\\', '@'])
                            || low.contains("url(")
                            || low.contains("image")
                            || low.contains("expression")),
                    "{name} = {value} wrote {variable}: {css}"
                );
                assert!(css.len() < 4_096, "{name} wrote {} bytes", css.len());
            }
        }
    }
}

#[test]
fn a_theme_says_how_each_part_of_the_window_looks() {
    let load = themes(
        &[(
            "alpha.tokens.json",
            r##"{"id":"alpha","name":"Alpha","tokens":{
              "--tab-ink":"#102030","--tab-size":"13px","--tab-weight":"600",
              "--bar-font":"\"Alpha Sans\", sans-serif","--bar-pad":"8px",
              "--menu-radius":"12px","--menu-border":"2px","--menu-border-style":"dashed",
              "--menu-border-color":"#10203080","--space-ink":"#eeeeee",
              "--paint-tab":"linear-gradient(#ffffff, #eeeeee)"}}"##,
        )],
        Some("alpha"),
    );
    let variable = |name: &str| load.css_variables.get(name).map(String::as_str);
    assert_eq!(variable("--tab-ink"), Some("#102030"));
    assert_eq!(variable("--tab-size"), Some("13px"));
    assert_eq!(variable("--tab-weight"), Some("600"));
    assert_eq!(variable("--bar-pad"), Some("8px"));
    assert_eq!(variable("--menu-border-style"), Some("dashed"));
    assert_eq!(variable("--menu-border-color"), Some("#10203080"));
    assert!(variable("--tab-paint").is_some());
    // Pale text on the plain page is reported, and the theme still applies.
    assert!(
        load.diagnostics
            .iter()
            .any(|found| found.message.contains("a space")),
        "{:?}",
        load.diagnostics
    );
    for wrong in [
        r#""--tab-size":"40px""#,
        r#""--space-size":"12px""#,
        r#""--bar-font":"url(a)""#,
        r#""--menu-border-style":"groove""#,
        r#""--tab-weight":"bold""#,
    ] {
        let file = format!(r#"{{"id":"alpha","name":"Alpha","tokens":{{{wrong}}}}}"#);
        let load = themes(&[("alpha.tokens.json", &file)], Some("alpha"));
        assert_eq!(load.theme_id, None, "{wrong}");
    }
}

#[test]
fn a_theme_sets_heights_small_corners_lines_and_marks() {
    let read = |tokens: &str| {
        let file = format!(r#"{{"id":"alpha","name":"Alpha","tokens":{{{tokens}}}}}"#);
        themes(&[("alpha.tokens.json", &file)], Some("alpha"))
    };
    let load = read(
        r#""--row-height":"26px","--bar-height":"52px","--lines":"ruled",
           "--chosen-mark":"underline","--link-style":"text""#,
    );
    let variable = |name: &str| load.css_variables.get(name).map(String::as_str);
    assert_eq!(
        variable("--row-height"),
        Some("calc(26px * var(--density-scale))")
    );
    assert_eq!(
        variable("--bar-height"),
        Some("calc(52px * var(--density-scale))")
    );
    assert_eq!(variable("--lines"), Some("ruled"));
    assert_eq!(variable("--chosen-mark"), Some("underline"));
    assert_eq!(variable("--link-style"), Some("text"));
    // Small corners are half the others, until the theme says.
    for (tokens, small) in [
        (r#""--radius":"8px""#, "4px"),
        (r#""--radius":"8px","--radius-small":"1px""#, "1px"),
        (r#""--radius-small":"1px","--radius":"8px""#, "1px"),
    ] {
        assert_eq!(
            read(tokens).css_variables["--radius-small"],
            small,
            "{tokens}"
        );
    }
    for wrong in [
        r#""--row-height":"21px""#,
        r#""--row-height":"45px""#,
        r#""--bar-height":"39px""#,
        r#""--bar-height":"73px""#,
        r#""--radius-small":"49px""#,
        r#""--lines":"thick""#,
        r#""--chosen-mark":"none""#,
        r#""--link-style":"red""#,
    ] {
        assert_eq!(read(wrong).theme_id, None, "{wrong}");
    }
}

#[test]
fn a_theme_names_a_background_file_and_how_much_shows() {
    let document = |media: &str, show: &str| super::ThemeDocument {
        id: "alpha".into(),
        name: "Alpha".into(),
        tokens: [("--backdrop-media", media), ("--backdrop-show", show)]
            .into_iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        dark: None,
    };
    let load = super::preview_theme(&document("Alpha one.MP4", "30%")).unwrap();
    assert_eq!(load.css_variables["--backdrop-media"], "Alpha one.MP4");
    assert_eq!(load.css_variables["--backdrop-show"], "30%");
    for (media, show) in [("../a.mp4", "30%"), ("a.html", "30%"), ("a.mp4", "90%")] {
        assert!(
            super::preview_theme(&document(media, show)).is_err(),
            "{media} {show}"
        );
    }
}
