use notes_core::theme::{
    ThemeDocument, ThemeList, ThemeLoad, WindowMaterial, list_themes, load_theme, preview_theme,
    unloadable_themes,
};
use serde::Serialize;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use tauri::{
    AppHandle, Manager, State,
    window::{Effect, EffectState, EffectsBuilder},
};
use ts_rs::TS;

/// The native material the shell has applied to the main window, after the platform,
/// availability and reduced-transparency checks (D154). The renderer uses it only to let
/// chrome surfaces show the material; it never sees the theme's `--window-material` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(rename_all = "lowercase")]
pub enum AppliedWindowMaterial {
    None,
    Vibrancy,
    Mica,
    Acrylic,
}

impl From<WindowMaterial> for AppliedWindowMaterial {
    fn from(material: WindowMaterial) -> Self {
        match material {
            WindowMaterial::Vibrancy => Self::Vibrancy,
            WindowMaterial::Mica => Self::Mica,
            WindowMaterial::Acrylic => Self::Acrylic,
            WindowMaterial::None | WindowMaterial::Auto => Self::None,
        }
    }
}

/// What the active theme asked for and what the window shows now. Reduced transparency
/// can change while the app runs, so the request is kept and resolved again on refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MaterialState {
    requested: WindowMaterial,
    applied: WindowMaterial,
}

impl MaterialState {
    const fn new() -> Self {
        Self {
            requested: WindowMaterial::None,
            applied: WindowMaterial::None,
        }
    }

    /// Records a newly resolved material. Returns it when the window must change, and
    /// `None` when the window already shows it, so a refresh never re-applies an effect.
    fn update(
        &mut self,
        requested: WindowMaterial,
        resolved: WindowMaterial,
    ) -> Option<WindowMaterial> {
        self.requested = requested;
        if self.applied == resolved {
            return None;
        }
        self.applied = resolved;
        Some(resolved)
    }
}

static MATERIAL_STATE: Mutex<MaterialState> = Mutex::new(MaterialState::new());

static THEME_MATERIAL_GENERATION: AtomicU64 = AtomicU64::new(0);
static THEME_MATERIAL_APPLICATION_LOCK: Mutex<()> = Mutex::new(());

fn next_theme_material_generation() -> u64 {
    THEME_MATERIAL_GENERATION
        .fetch_add(1, Ordering::Relaxed)
        .wrapping_add(1)
}

fn is_current_theme_material_generation(generation: u64) -> bool {
    THEME_MATERIAL_GENERATION.load(Ordering::Relaxed) == generation
}

fn apply_if_current_theme_material(generation: u64, apply: impl FnOnce()) -> bool {
    let _guard = THEME_MATERIAL_APPLICATION_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if is_current_theme_material_generation(generation) {
        apply();
        true
    } else {
        false
    }
}

#[tauri::command]
pub(crate) async fn theme_active(
    app: AppHandle,
    state: State<'_, crate::AppState>,
    layout_theme: Option<String>,
) -> crate::HostResult<ThemeLoad> {
    let material_generation = next_theme_material_generation();
    let active = state.active_vault()?;
    let session = active.session;
    let workspace_state = active.workspace_state;
    // Kept, so the theme's own stylesheet is the layout's too.
    active
        .layout_theme
        .lock()
        .unwrap()
        .clone_from(&layout_theme);
    let theme = tauri::async_runtime::spawn_blocking(move || {
        let workspace = workspace_state.read()?;
        let theme_directory = session.vault().root().join(".notes-app/themes");
        let mut load = load_theme(
            &theme_directory,
            // A layout that names a theme is drawn with it (REQ-WRK-46).
            layout_theme
                .as_deref()
                .or(workspace.active_theme.as_deref()),
        );
        for warning in unloadable_themes(&theme_directory) {
            if !load
                .diagnostics
                .iter()
                .any(|known| known.path == warning.path)
            {
                load.diagnostics.push(warning);
            }
        }
        Ok::<_, crate::HostError>(load)
    })
    .await??;
    apply_if_current_theme_material(material_generation, || {
        apply_window_material(&app, theme.window_material);
    });
    Ok(theme)
}

/// The themes of the open vault, and this device's choice.
#[tauri::command]
pub(crate) async fn theme_list(state: State<'_, crate::AppState>) -> crate::HostResult<ThemeList> {
    let active = state.active_vault()?;
    tauri::async_runtime::spawn_blocking(move || {
        let chosen = active.workspace_state.read()?.active_theme;
        let themes = list_themes(&active.session.vault().root().join(".notes-app/themes"));
        Ok::<_, crate::HostError>(ThemeList { themes, chosen })
    })
    .await?
}

/// Keeps a theme as this device's choice; none gives the vault's own theme back.
#[tauri::command]
pub(crate) async fn theme_choose(
    id: Option<String>,
    generation: u64,
    state: State<'_, crate::AppState>,
) -> crate::HostResult<()> {
    let active = state.active_vault()?;
    crate::require_current_generation(active.generation, generation)?;
    tauri::async_runtime::spawn_blocking(move || active.workspace_state.choose_theme(id)).await?
}

/// Names the layout this folder opens in (REQ-WRK-58).
#[tauri::command]
pub(crate) async fn folder_layout_set(
    id: String,
    generation: u64,
    state: State<'_, crate::AppState>,
) -> crate::HostResult<()> {
    let active = state.active_vault()?;
    crate::require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(tauri::async_runtime::spawn_blocking(move || session.set_folder_layout(&id)).await??)
}

/// Names the theme this folder is drawn with (REQ-WRK-58).
#[tauri::command]
pub(crate) async fn folder_theme_set(
    id: String,
    generation: u64,
    state: State<'_, crate::AppState>,
) -> crate::HostResult<()> {
    let active = state.active_vault()?;
    crate::require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(tauri::async_runtime::spawn_blocking(move || session.set_folder_theme(&id)).await??)
}

/// A theme's content as its file writes it, for the theme editor.
#[tauri::command]
pub(crate) async fn theme_read(
    id: String,
    state: State<'_, crate::AppState>,
) -> crate::HostResult<ThemeDocument> {
    let session = state.session()?;
    Ok(tauri::async_runtime::spawn_blocking(move || session.read_theme(&id)).await??)
}

/// What unsaved content would draw. Nothing is written.
#[tauri::command]
pub(crate) fn theme_preview(document: ThemeDocument) -> crate::HostResult<ThemeLoad> {
    Ok(preview_theme(&document).map_err(notes_core::Error::InvalidQuery)?)
}

#[tauri::command]
pub(crate) async fn theme_save(
    before: ThemeDocument,
    after: ThemeDocument,
    generation: u64,
    state: State<'_, crate::AppState>,
) -> crate::HostResult<()> {
    let active = state.active_vault()?;
    crate::require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(tauri::async_runtime::spawn_blocking(move || session.save_theme(&before, &after)).await??)
}

/// A new theme, empty or copied from another.
#[tauri::command]
pub(crate) async fn theme_create(
    name: String,
    copy_of: Option<String>,
    generation: u64,
    state: State<'_, crate::AppState>,
) -> crate::HostResult<ThemeDocument> {
    let active = state.active_vault()?;
    crate::require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(tauri::async_runtime::spawn_blocking(move || {
        session.create_theme(&name, copy_of.as_deref())
    })
    .await??)
}

/// Resolves the active theme's material again (for example after the person turned OS
/// reduced transparency on or off) and returns what the window shows now.
/// Copies a picture or video the person picked into the vault's backgrounds (REQ-WRK-66).
#[tauri::command]
pub(crate) async fn backdrop_import(
    source: String,
    generation: u64,
    picked: State<'_, crate::picked::Picked>,
    state: State<'_, crate::AppState>,
) -> crate::HostResult<String> {
    picked.require(&source)?;
    let active = state.active_vault()?;
    crate::require_current_generation(active.generation, generation)?;
    let session = active.session;
    Ok(tauri::async_runtime::spawn_blocking(move || {
        session.import_backdrop(std::path::Path::new(&source))
    })
    .await??)
}

/// The bytes of one background, for the page to draw.
#[tauri::command]
pub(crate) async fn backdrop_read(
    name: String,
    state: State<'_, crate::AppState>,
) -> crate::HostResult<tauri::ipc::Response> {
    let session = state.session()?;
    let bytes = tauri::async_runtime::spawn_blocking(move || session.backdrop(&name)).await??;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub(crate) fn window_material_refresh(app: AppHandle) -> AppliedWindowMaterial {
    let _guard = THEME_MATERIAL_APPLICATION_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let requested = material_state().requested;
    apply_window_material(&app, requested).into()
}

fn material_state() -> std::sync::MutexGuard<'static, MaterialState> {
    MATERIAL_STATE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

fn requested_platform_material(requested: WindowMaterial) -> WindowMaterial {
    #[cfg(target_os = "macos")]
    {
        match requested {
            WindowMaterial::Auto | WindowMaterial::Vibrancy => WindowMaterial::Vibrancy,
            _ => WindowMaterial::None,
        }
    }
    #[cfg(windows)]
    {
        match requested {
            WindowMaterial::Auto | WindowMaterial::Mica => WindowMaterial::Mica,
            WindowMaterial::Acrylic => WindowMaterial::Acrylic,
            _ => WindowMaterial::None,
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = requested;
        WindowMaterial::None
    }
}

fn resolve_window_material(
    requested: WindowMaterial,
    available: bool,
    reduced_transparency: bool,
) -> WindowMaterial {
    let material = requested_platform_material(requested);
    if material == WindowMaterial::None || !available || reduced_transparency {
        WindowMaterial::None
    } else {
        material
    }
}

fn apply_window_material(app: &AppHandle, requested: WindowMaterial) -> WindowMaterial {
    let candidate = requested_platform_material(requested);
    let available = native_material_available(candidate);
    let reduced_transparency = available && reduced_transparency_enabled();
    let material = resolve_window_material(requested, available, reduced_transparency);
    let Some(change) = material_state().update(requested, material) else {
        return material;
    };
    let effects = match change {
        WindowMaterial::Vibrancy => Some(
            EffectsBuilder::new()
                .effect(Effect::Sidebar)
                .state(EffectState::FollowsWindowActiveState)
                .build(),
        ),
        WindowMaterial::Mica => Some(EffectsBuilder::new().effect(Effect::Mica).build()),
        WindowMaterial::Acrylic => Some(EffectsBuilder::new().effect(Effect::Acrylic).build()),
        WindowMaterial::None | WindowMaterial::Auto => None,
    };
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_effects(effects);
    }
    material
}

#[cfg(target_os = "macos")]
fn native_material_available(material: WindowMaterial) -> bool {
    material == WindowMaterial::Vibrancy
}

#[cfg(windows)]
fn native_material_available(material: WindowMaterial) -> bool {
    let Ok(version) = sysinfo::System::os_version() else {
        return false;
    };
    let Some(build) = version
        .split_once('(')
        .and_then(|(_, build)| build.strip_suffix(')'))
        .and_then(|build| build.trim().parse::<u32>().ok())
    else {
        return false;
    };
    match material {
        WindowMaterial::Mica => build >= 22_000,
        WindowMaterial::Acrylic => build >= 17_763,
        _ => false,
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn native_material_available(_: WindowMaterial) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn reduced_transparency_enabled() -> bool {
    use std::ffi::{c_char, c_void};

    type Id = *mut c_void;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Id;
        fn objc_msgSend();
    }

    unsafe {
        // Query the public NSWorkspace preference because Tauri does not expose it.
        let class = objc_getClass(c"NSWorkspace".as_ptr());
        if class.is_null() {
            return true;
        }
        let shared_workspace = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(Id, Id) -> Id,
        >(objc_msgSend);
        let read_bool = std::mem::transmute::<
            unsafe extern "C" fn(),
            unsafe extern "C" fn(Id, Id) -> i8,
        >(objc_msgSend);
        let workspace = shared_workspace(class, sel_registerName(c"sharedWorkspace".as_ptr()));
        if workspace.is_null() {
            return true;
        }
        read_bool(
            workspace,
            sel_registerName(c"accessibilityDisplayShouldReduceTransparency".as_ptr()),
        ) != 0
    }
}

#[cfg(windows)]
fn reduced_transparency_enabled() -> bool {
    use std::ffi::c_void;

    const HKEY_CURRENT_USER: isize = -2_147_483_647;
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const RRF_RT_REG_DWORD: u32 = 0x10;

    #[link(name = "Advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            key: isize,
            subkey: *const u16,
            value: *const u16,
            flags: u32,
            value_type: *mut u32,
            data: *mut c_void,
            data_size: *mut u32,
        ) -> i32;
    }

    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "EnableTransparency\0".encode_utf16().collect();
    let mut setting = 1_u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut setting as *mut u32).cast(),
            &mut size,
        )
    };
    match status {
        0 => setting == 0,
        ERROR_FILE_NOT_FOUND => false,
        _ => true,
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn reduced_transparency_enabled() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::{
        AppliedWindowMaterial, MaterialState, apply_if_current_theme_material,
        is_current_theme_material_generation, next_theme_material_generation,
        resolve_window_material,
    };
    use notes_core::theme::WindowMaterial;

    #[test]
    fn every_material_resolves_for_the_host_platform() {
        #[cfg(target_os = "macos")]
        let cases = [
            (WindowMaterial::None, WindowMaterial::None),
            (WindowMaterial::Auto, WindowMaterial::Vibrancy),
            (WindowMaterial::Vibrancy, WindowMaterial::Vibrancy),
            (WindowMaterial::Mica, WindowMaterial::None),
            (WindowMaterial::Acrylic, WindowMaterial::None),
        ];
        #[cfg(windows)]
        let cases = [
            (WindowMaterial::None, WindowMaterial::None),
            (WindowMaterial::Auto, WindowMaterial::Mica),
            (WindowMaterial::Vibrancy, WindowMaterial::None),
            (WindowMaterial::Mica, WindowMaterial::Mica),
            (WindowMaterial::Acrylic, WindowMaterial::Acrylic),
        ];
        #[cfg(not(any(target_os = "macos", windows)))]
        let cases = [
            (WindowMaterial::None, WindowMaterial::None),
            (WindowMaterial::Auto, WindowMaterial::None),
            (WindowMaterial::Vibrancy, WindowMaterial::None),
            (WindowMaterial::Mica, WindowMaterial::None),
            (WindowMaterial::Acrylic, WindowMaterial::None),
        ];

        for (requested, expected) in cases {
            assert_eq!(
                resolve_window_material(requested, true, false),
                expected,
                "{requested:?}"
            );
        }
    }

    #[test]
    fn unavailable_materials_and_reduced_transparency_resolve_to_none() {
        for requested in [
            WindowMaterial::Auto,
            WindowMaterial::Vibrancy,
            WindowMaterial::Mica,
            WindowMaterial::Acrylic,
        ] {
            assert_eq!(
                resolve_window_material(requested, false, false),
                WindowMaterial::None,
                "unavailable {requested:?}"
            );
            assert_eq!(
                resolve_window_material(requested, true, true),
                WindowMaterial::None,
                "reduced transparency for {requested:?}"
            );
        }
    }

    #[test]
    fn later_theme_loads_supersede_older_material_requests() {
        let older = next_theme_material_generation();
        let newer = next_theme_material_generation();
        let mut applied = Vec::new();

        assert!(is_current_theme_material_generation(newer));
        assert!(!apply_if_current_theme_material(older, || applied.push(older)));
        assert!(apply_if_current_theme_material(newer, || applied.push(newer)));
        assert_eq!(applied, [newer]);
    }

    #[test]
    fn a_refresh_changes_the_window_only_when_the_resolved_material_changes() {
        let mut state = MaterialState::new();
        assert_eq!(
            state.update(WindowMaterial::Auto, WindowMaterial::None),
            None
        );
        assert_eq!(
            state.update(WindowMaterial::Auto, WindowMaterial::Mica),
            Some(WindowMaterial::Mica)
        );
        assert_eq!(
            state.update(WindowMaterial::Auto, WindowMaterial::Mica),
            None
        );
        // Reduced transparency turned on while the app runs: the material is cleared.
        assert_eq!(
            state.update(WindowMaterial::Auto, WindowMaterial::None),
            Some(WindowMaterial::None)
        );
        assert_eq!(state.requested, WindowMaterial::Auto);
    }

    #[test]
    fn the_renderer_sees_only_applied_materials() {
        assert_eq!(
            AppliedWindowMaterial::from(WindowMaterial::Auto),
            AppliedWindowMaterial::None
        );
        assert_eq!(
            serde_json::to_value(AppliedWindowMaterial::from(WindowMaterial::Vibrancy)).unwrap(),
            serde_json::json!("vibrancy")
        );
    }
}
