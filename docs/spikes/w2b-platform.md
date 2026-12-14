# W2b native window materials: platform API report

This is an API inventory, not a runtime spike result. D107 status below records
only whether the native material was exercised in the app. All three platforms
remain `not run` for this slice.

| Platform | API offer | Reduced transparency and fallback | W2b result |
| --- | --- | --- | --- |
| macOS | AppKit `NSVisualEffectView` offers semantic `sidebar` and `titlebar` materials, with behind-window or within-window blending. The pinned Tauri 2.13.0 API exposes `Effect::Sidebar` and `Effect::Titlebar`. | `NSWorkspace.accessibilityDisplayShouldReduceTransparency` reports the Reduce Transparency setting and AppKit provides a notification when display accessibility options change. When enabled, use opaque surfaces and clear the effect. | `not run` |
| Windows | Tauri 2.13.0 exposes `Effect::Mica` for Windows 11 and `Effect::Acrylic` for Windows 10/11. DWM's `DWMSBT_MAINWINDOW` maps to Mica for long-lived windows on Windows 11; `DWMSBT_TRANSIENTWINDOW` maps to Desktop Acrylic. Windows guidance reserves Acrylic for transient surfaces and describes Mica as an opaque, wallpaper-tinted material. | `UISettings.AdvancedEffectsEnabled` reports the system Transparency effects setting. The Windows App SDK `AcrylicBrush` offers a solid `FallbackColor` when its effect cannot render, including when the user disables Transparency effects. Tauri's native `Effect::Acrylic` does not expose that brush property, so an adapter must gate it and use an opaque surface when advanced effects are disabled. | `not run` |
| Linux | Tauri's window-effects API is unsupported on Linux. GTK exposes native windows and titlebar integration, but there is no portable Tauri backdrop-material API; any compositor-specific effect would need a separate spike and fallback. | Keep chrome, editor, and reading surfaces opaque. No portable reduced-transparency detector was confirmed for this Tauri path. | `not run` |

## W2b.1 implementation state

D154 now defines the shell-only `--window-material` token and its five values.
The loader reads it from the selected theme, including the device-local theme
override, excludes it from CSS, and reports unknown values as an info
diagnostic. The shell maps supported values through Tauri 2.13.0 and clears the
effect for unsupported materials or when reduced transparency is enabled.

Tauri's `Window::set_effects` requires a transparent window, so the main window
configuration enables transparency. The editor, note-reading, and other web
surfaces retain their existing opaque token backgrounds. Tauri exposes this as
a window-level effect; the API does not let this slice target individual HTML
chrome elements. No app runtime visual probe was run, so the actual material
placement and contrast on each OS remain unverified. All three W2b runtime
results remain `not run` under D107.

On macOS the shell reads `NSWorkspace.accessibilityDisplayShouldReduceTransparency`
when it loads the active theme. On Windows it checks the system
`EnableTransparency` setting and OS build before requesting the corresponding
Tauri effect. Linux resolves every native material to `none`.

## References

- [Tauri 2.13.0 `Window::set_effects`](https://docs.rs/tauri/2.13.0/tauri/window/struct.Window.html#method.set_effects) and [Tauri `Effect`](https://docs.rs/tauri/2.13.0/tauri/window/enum.Effect.html)
- [Apple `NSVisualEffectView`](https://developer.apple.com/documentation/appkit/nsvisualeffectview) and [Reduce Transparency setting](https://developer.apple.com/documentation/appkit/nsworkspace/accessibilitydisplayshouldreducetransparency)
- [Microsoft DWM system backdrop types](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwm_systembackdrop_type), [Windows materials](https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/materials), [Acrylic fallback behavior](https://learn.microsoft.com/en-us/windows/apps/develop/ui/in-app-acrylic), and [UISettings](https://learn.microsoft.com/en-us/uwp/api/windows.ui.viewmanagement.uisettings)
- [GTK 4 `GtkWindow`](https://docs.gtk.org/gtk4/class.Window.html)
