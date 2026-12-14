# W2b native window materials: platform API report

This is an API inventory, not a runtime spike result. D107 status below records
only whether the native material was exercised in the app. All three platforms
remain `not run` for this slice.

| Platform | API offer | Reduced transparency and fallback | W2b result |
| --- | --- | --- | --- |
| macOS | AppKit `NSVisualEffectView` offers semantic `sidebar` and `titlebar` materials, with behind-window or within-window blending. The pinned Tauri 2.13.0 API exposes `Effect::Sidebar` and `Effect::Titlebar`. | `NSWorkspace.accessibilityDisplayShouldReduceTransparency` reports the Reduce Transparency setting and AppKit provides a notification when display accessibility options change. When enabled, use opaque surfaces and clear the effect. | `not run` |
| Windows | Tauri 2.13.0 exposes `Effect::Mica` for Windows 11 and `Effect::Acrylic` for Windows 10/11. DWM's `DWMSBT_MAINWINDOW` maps to Mica for long-lived windows on Windows 11; `DWMSBT_TRANSIENTWINDOW` maps to Desktop Acrylic. Windows guidance reserves Acrylic for transient surfaces and describes Mica as an opaque, wallpaper-tinted material. | `UISettings.AdvancedEffectsEnabled` reports the system Transparency effects setting. The Windows App SDK `AcrylicBrush` offers a solid `FallbackColor` when its effect cannot render, including when the user disables Transparency effects. Tauri's native `Effect::Acrylic` does not expose that brush property, so an adapter must gate it and use an opaque surface when advanced effects are disabled. | `not run` |
| Linux | Tauri's window-effects API is unsupported on Linux. GTK exposes native windows and titlebar integration, but there is no portable Tauri backdrop-material API; any compositor-specific effect would need a separate spike and fallback. | Keep chrome, editor, and reading surfaces opaque. No portable reduced-transparency detector was confirmed for this Tauri path. | `not run` |

## Current implementation constraint

Tauri's `Window::set_effects` requires a transparent window. The main window in
`app/src-tauri/tauri.conf.json` does not enable `transparent` (the Tauri default
is `false`), and that configuration file is outside lane C's ownership. No
native adapter was added. The app's existing theme loader accepts only opaque
six-digit hex color tokens for its base, elevated, and overlay surfaces and
checks themed text contrast at 4.5:1 in light and dark appearances; the native
material must stay behind those opaque editor and reading backings.

The W2 section requires theme opt-in but does not define the token name or
value shape. That contract also needs to be decided before a theme can request
a native effect.

## References

- [Tauri 2.13.0 `Window::set_effects`](https://docs.rs/tauri/2.13.0/tauri/window/struct.Window.html#method.set_effects) and [Tauri `Effect`](https://docs.rs/tauri/2.13.0/tauri/window/enum.Effect.html)
- [Apple `NSVisualEffectView`](https://developer.apple.com/documentation/appkit/nsvisualeffectview) and [Reduce Transparency setting](https://developer.apple.com/documentation/appkit/nsworkspace/accessibilitydisplayshouldreducetransparency)
- [Microsoft DWM system backdrop types](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwm_systembackdrop_type), [Windows materials](https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/materials), [Acrylic fallback behavior](https://learn.microsoft.com/en-us/windows/apps/develop/ui/in-app-acrylic), and [UISettings](https://learn.microsoft.com/en-us/uwp/api/windows.ui.viewmanagement.uisettings)
- [GTK 4 `GtkWindow`](https://docs.gtk.org/gtk4/class.Window.html)
