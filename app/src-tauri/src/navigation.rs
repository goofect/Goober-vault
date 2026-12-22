//! Keeps the app's window on the app's own page (REQ-EDT-19). A link in a note, a dropped
//! link or a context-menu "open" would otherwise replace the app with another page, with no
//! way back and unsaved text lost. The UI cancels link clicks itself (`src/linkGuard.ts`);
//! this refuses whatever else tries to move the web view.

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{Manager, Runtime, Url};

pub(crate) fn plugin<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("navigation-guard")
        .on_navigation(|webview, url| {
            let dev_url = tauri::is_dev()
                .then(|| webview.config().build.dev_url.as_ref())
                .flatten();
            may_load(url, dev_url, cfg!(windows))
        })
        .build()
}

/// Whether the web view may load `url`: the app's entry page (under its own scheme, or the
/// dev server in development), and the blank and `srcdoc` documents frames start as. Some
/// web views ask about frames too, without saying which page is asked about.
fn may_load(url: &Url, dev_url: Option<&Url>, windows: bool) -> bool {
    if url.scheme() == "about" {
        return matches!(url.path(), "blank" | "srcdoc");
    }
    // A relative link would name another path and reload the app.
    let entry = matches!(url.path(), "" | "/" | "/index.html");
    if let Some(dev) = dev_url
        && url.origin() == dev.origin()
    {
        return entry || url.path() == dev.path();
    }
    // The web view on Windows serves the app over http; elsewhere it has its own scheme.
    let (scheme, host) = if windows {
        ("http", "tauri.localhost")
    } else {
        ("tauri", "localhost")
    };
    url.scheme() == scheme && url.host_str() == Some(host) && url.port().is_none() && entry
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        text.parse().unwrap()
    }

    #[test]
    fn only_the_apps_own_page_may_load() {
        let dev = url("http://localhost:1420");
        // (address, dev server, Windows, may load)
        let cases = [
            ("tauri://localhost", None, false, true),
            ("tauri://localhost/", None, false, true),
            ("tauri://localhost/index.html#fn-1", None, false, true),
            ("http://tauri.localhost/", None, true, true),
            ("http://localhost:1420/", Some(&dev), false, true),
            ("http://localhost:1420/?t=1", Some(&dev), true, true),
            // Frames the UI fills itself (the library's reader).
            ("about:blank", None, false, true),
            ("about:srcdoc", None, true, true),
            // A relative link in a note would reload the app.
            ("tauri://localhost/Alpha.md", None, false, false),
            ("http://tauri.localhost/Alpha", None, true, false),
            ("http://localhost:1420/Alpha", Some(&dev), false, false),
            // Everything else.
            ("http://example.com/", None, false, false),
            ("https://example.com/", Some(&dev), true, false),
            ("http://127.0.0.1:8765/", Some(&dev), false, false),
            ("http://localhost:8765/", Some(&dev), false, false),
            ("http://localhost:1420/", None, false, false),
            // The other platform's address is an ordinary web address here.
            ("http://tauri.localhost/", None, false, false),
            ("tauri://localhost/", None, true, false),
            ("https://tauri.localhost/", None, true, false),
            ("http://tauri.localhost:8765/", None, true, false),
            ("http://tauri.localhost.example.com/", None, true, false),
            ("tauri://example.com/", None, false, false),
            ("about:config", None, false, false),
            ("file:///etc/passwd", None, false, false),
            ("data:text/html,x", None, false, false),
            ("javascript:alert(1)", None, false, false),
            ("mailto:alpha@example.com", None, false, false),
            ("vault-image://localhost/1/1", None, false, false),
        ];
        for (address, dev_url, windows, expected) in cases {
            assert_eq!(
                may_load(&url(address), dev_url, windows),
                expected,
                "{address} (dev: {}, windows: {windows})",
                dev_url.is_some()
            );
        }
    }
}
