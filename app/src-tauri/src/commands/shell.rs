//! Assets, event subscription, metrics, window frame and zoom, and image responses.

use crate::*;

/// Returns a URL for an image attachment resolved inside the currently open vault.
#[tauri::command]
pub(crate) async fn asset_url(path: String, state: State<'_, AppState>) -> HostResult<String> {
    let active = state.active_vault()?;
    let generation = active.generation;
    let (root, path, content_type) = spawn_blocking(move || {
        let vault = active.session.vault();
        let root = vault.root().to_path_buf();
        let entry = vault.lookup(&path)?;
        if entry.kind != EntryKind::Attachment {
            return Err(HostError {
                code: "not_an_image",
                message: "The linked item is not an image attachment.".into(),
            });
        }
        let Some(content_type) = image_content_type(&entry.path) else {
            return Err(HostError {
                code: "not_an_image",
                message: "This image format is not supported in the preview.".into(),
            });
        };
        let candidate = root.join(&entry.path);
        let path = fs::canonicalize(&candidate).map_err(asset_io_error)?;
        if !path.starts_with(&root) || !fs::metadata(&path).map_err(asset_io_error)?.is_file() {
            return Err(HostError {
                code: "not_in_vault",
                message: "The image is not a regular file inside the open folder.".into(),
            });
        }
        Ok::<_, HostError>((root, path, content_type))
    })
    .await??;

    let id = state.images.lock().unwrap().register(
        generation,
        VaultImage {
            path,
            root,
            content_type,
        },
    )?;
    Ok(format!("vault-image://localhost/{generation}/{id}"))
}

pub(crate) fn image_content_type(path: &str) -> Option<&'static str> {
    let extension = Path::new(path).extension()?.to_str()?;
    [
        ("png", "image/png"),
        ("jpg", "image/jpeg"),
        ("jpeg", "image/jpeg"),
        ("gif", "image/gif"),
        ("webp", "image/webp"),
        ("svg", "image/svg+xml"),
        ("bmp", "image/bmp"),
        ("avif", "image/avif"),
    ]
    .into_iter()
    .find_map(|(ext, mime)| extension.eq_ignore_ascii_case(ext).then_some(mime))
}

pub(crate) fn asset_io_error(error: std::io::Error) -> HostError {
    HostError {
        code: if error.kind() == std::io::ErrorKind::NotFound {
            "not_found"
        } else {
            "asset_unreadable"
        },
        message: error.to_string(),
    }
}

#[tauri::command]
pub(crate) async fn vault_subscribe(
    on_event: Channel<VaultEnvelope>,
    state: State<'_, AppState>,
) -> HostResult<()> {
    state.subscribers.lock().unwrap().push(on_event);
    Ok(())
}

/// Called once by the UI after its first paint; closes the startup timer.
#[tauri::command]
pub(crate) fn ui_ready(state: State<'_, AppState>) -> f64 {
    *state
        .ready_ms
        .lock()
        .unwrap()
        .get_or_insert_with(|| state.started.elapsed().as_secs_f64() * 1000.0)
}

#[tauri::command]
pub(crate) async fn metrics(state: State<'_, AppState>) -> HostResult<Metrics> {
    let startup_ms = *state.ready_ms.lock().unwrap();
    let core_rss_bytes = spawn_blocking(core_rss).await?;
    Ok(Metrics {
        startup_ms,
        core_rss_bytes,
    })
}

pub(crate) fn core_rss() -> u64 {
    let Ok(pid) = sysinfo::get_current_pid() else {
        return 0;
    };
    let Ok(mut sys) = sysinfo::System::new() else {
        return 0;
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        false,
        ProcessRefreshKind::nothing().with_memory(),
    );
    sys.process(pid).map(|p| p.memory()).unwrap_or(0)
}

/// Applies the opened vault's stored zoom and window frame (D31). A frame whose title
/// strip is on no current monitor is skipped and the window stays where it is. A state
/// file that cannot be read is reported by the renderer's own read; here it only means
/// nothing is restored.
pub(crate) async fn restore_window(app: &AppHandle, generation: u64) {
    let state = app.state::<AppState>();
    let Ok(active) = state.active_vault() else {
        return;
    };
    if active.generation != generation {
        return;
    }
    let store = active.workspace_state;
    let stored = spawn_blocking(move || store.read())
        .await
        .ok()
        .and_then(Result::ok);
    let (frame, zoom) = stored
        .map(|value| (value.window, value.zoom_percent))
        .unwrap_or((None, None));
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let zoom = zoom.unwrap_or(100);
        if window.set_zoom(f64::from(zoom) / 100.0).is_ok() {
            *state.applied_zoom.lock().unwrap() = zoom;
        }
        if let Some(frame) = frame {
            let monitors = window
                .available_monitors()
                .unwrap_or_default()
                .iter()
                .map(|monitor| workspace_state::MonitorArea {
                    x: monitor.position().x,
                    y: monitor.position().y,
                    width: monitor.size().width,
                    height: monitor.size().height,
                })
                .collect::<Vec<_>>();
            if workspace_state::restorable(&frame, &monitors) {
                if window.is_maximized().unwrap_or(false) {
                    let _ = window.unmaximize();
                }
                let _ = window.set_size(tauri::PhysicalSize::new(frame.width, frame.height));
                let _ = window.set_position(tauri::PhysicalPosition::new(frame.x, frame.y));
                if frame.maximized {
                    let _ = window.maximize();
                }
            }
        }
    }
    state
        .frame_restored_for
        .fetch_max(generation, Ordering::SeqCst);
}

/// Saves the main window's frame into the active vault's workspace state once moves
/// and resizes have stopped. A maximized, minimized, or full-screen window keeps the
/// last normal frame, so unmaximizing after a restart returns to it.
pub(crate) fn run_window_frame_saver(app: AppHandle, changes: std::sync::mpsc::Receiver<()>) {
    use std::sync::mpsc::RecvTimeoutError;
    while changes.recv().is_ok() {
        loop {
            match changes.recv_timeout(WINDOW_FRAME_QUIET) {
                Ok(()) => continue,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        save_window_frame(&app);
    }
}

pub(crate) fn save_window_frame(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(active) = state.active_vault() else {
        return;
    };
    if state.frame_restored_for.load(Ordering::SeqCst) != active.generation {
        return;
    }
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    if window.is_minimized().unwrap_or(true) || window.is_fullscreen().unwrap_or(true) {
        return;
    }
    let (Ok(maximized), Ok(position), Ok(size)) = (
        window.is_maximized(),
        window.outer_position(),
        window.inner_size(),
    ) else {
        return;
    };
    let current = workspace_state::WindowGeometry {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
        maximized,
    };
    let _ = active.workspace_state.update_window(|frame, _| {
        *frame = match (*frame, maximized) {
            (Some(normal), true) => Some(workspace_state::WindowGeometry {
                maximized: true,
                ..normal
            }),
            _ => Some(current),
        };
    });
}

/// One page-zoom step for the main window, saved in the active vault's workspace
/// state (D31). With no vault open the zoom applies until a vault is opened.
#[tauri::command]
pub(crate) async fn window_zoom(
    change: workspace_state::ZoomChange,
    app: AppHandle,
    state: State<'_, AppState>,
) -> HostResult<u16> {
    let next = workspace_state::next_zoom(Some(*state.applied_zoom.lock().unwrap()), change);
    let window = app
        .get_webview_window(MAIN_WINDOW)
        .ok_or_else(|| HostError {
            code: "no_window",
            message: "The main window is not open.".into(),
        })?;
    window.set_zoom(f64::from(next) / 100.0)?;
    *state.applied_zoom.lock().unwrap() = next;
    if let Ok(active) = state.active_vault() {
        let store = active.workspace_state;
        spawn_blocking(move || {
            store.update_window(|_, zoom| *zoom = (next != 100).then_some(next))
        })
        .await??;
    }
    Ok(next)
}

pub(crate) fn publish_close_request(app: &AppHandle, target: CloseTarget) {
    let (request, request_id) = {
        let state = app.state::<AppState>();
        let mut close = state.close.lock().unwrap();
        close.next_request_id = close.next_request_id.wrapping_add(1).max(1);
        let request_id = close.next_request_id;
        let kind = match target {
            CloseTarget::Window(_) => CloseRequestKind::Window,
            CloseTarget::App => CloseRequestKind::App,
        };
        close.pending = Some(PendingClose { request_id, target });
        (CloseRequest { request_id, kind }, request_id)
    };

    if app.emit(CLOSE_REQUESTED_EVENT, request).is_err() {
        let state = app.state::<AppState>();
        let mut close = state.close.lock().unwrap();
        if close.pending.as_ref().map(|pending| pending.request_id) == Some(request_id) {
            close.pending = None;
        }
    }
}

/// An image is read whole into memory, so a larger one is not served.
const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) fn vault_image_response(
    app: &AppHandle,
    uri_path: &str,
) -> tauri::http::Response<Vec<u8>> {
    let mut parts = uri_path.trim_start_matches('/').split('/');
    let Some(generation) = parts.next().and_then(|part| part.parse::<u64>().ok()) else {
        return image_not_found();
    };
    let Some(id) = parts.next().and_then(|part| part.parse::<u64>().ok()) else {
        return image_not_found();
    };
    if parts.next().is_some() {
        return image_not_found();
    }

    let state = app.state::<AppState>();
    let Some(image) = state.images.lock().unwrap().get(generation, id) else {
        return image_not_found();
    };
    let Ok(path) = fs::canonicalize(&image.path) else {
        return image_not_found();
    };
    if !path.starts_with(&image.root)
        || !fs::metadata(&path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= MAX_IMAGE_BYTES)
    {
        return image_not_found();
    }
    let Ok(bytes) = fs::read(path) else {
        return image_not_found();
    };

    tauri::http::Response::builder()
        .status(tauri::http::StatusCode::OK)
        .header(tauri::http::header::CONTENT_TYPE, image.content_type)
        .header(tauri::http::header::CACHE_CONTROL, "no-store")
        .header(tauri::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(bytes)
        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

pub(crate) fn image_not_found() -> tauri::http::Response<Vec<u8>> {
    tauri::http::Response::builder()
        .status(tauri::http::StatusCode::NOT_FOUND)
        .header(tauri::http::header::CACHE_CONTROL, "no-store")
        .body(Vec::new())
        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}
