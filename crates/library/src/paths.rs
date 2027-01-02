//! Domain layer: paths inside a work, kept as `/`-separated text that can never leave
//! the work's root.

/// File extensions that hold articles. Compared without case.
pub const ARTICLE_EXTENSIONS: &[&str] = &["md", "markdown", "html", "htm", "xhtml"];

/// Image types the reader may load from a work, by extension.
pub const IMAGE_TYPES: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("svg", "image/svg+xml"),
    ("bmp", "image/bmp"),
    ("avif", "image/avif"),
];

pub fn extension(path: &str) -> Option<String> {
    let name = path.rsplit('/').next()?;
    let (stem, extension) = name.rsplit_once('.')?;
    (!stem.is_empty()).then(|| extension.to_ascii_lowercase())
}

pub fn is_article_path(path: &str) -> bool {
    extension(path).is_some_and(|extension| ARTICLE_EXTENSIONS.contains(&extension.as_str()))
}

pub fn image_type(path: &str) -> Option<&'static str> {
    let extension = extension(path)?;
    IMAGE_TYPES
        .iter()
        .find(|(known, _)| *known == extension)
        .map(|(_, content_type)| *content_type)
}

/// The folder part of a path, without a trailing `/` (empty at the root).
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// The last segment without an article extension.
pub fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    strip_article_extension(name)
}

/// Drops a known article extension, and only that, so `Mr. Alpha` keeps its dot.
pub fn strip_article_extension(path: &str) -> &str {
    match path.rsplit_once('.') {
        Some((base, extension))
            if !base.is_empty()
                && !base.ends_with('/')
                && ARTICLE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()) =>
        {
            base
        }
        _ => path,
    }
}

/// Normalizes a path inside a work: `\` becomes `/`, `.` and empty segments go, and `..`
/// pops a segment. A path that would leave the root, or that is absolute, gives `None`.
pub fn normalize(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    if path.starts_with('/') || path.contains('\0') || has_drive_prefix(&path) {
        return None;
    }
    normalize_name(&path)
}

/// `normalize` for names that never reach the file system (ZIM entries): a title such as
/// `Q: A` is not a drive, and a backslash is part of the name.
pub fn normalize_name(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn has_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Resolves a relative reference (`../b.html#x`, `c%20d.md`) from a document in folder
/// `base_dir`. Query and fragment are dropped. URLs with a scheme, network paths (`//`),
/// and anything that leaves the root give `None`.
pub fn resolve(base_dir: &str, reference: &str) -> Option<String> {
    resolve_with(base_dir, reference, normalize)
}

/// The path a link leads to and the article ID there. With `exact` names (ZIM) the path is
/// the ID.
pub fn link_target(
    base_dir: &str,
    id_root: &str,
    reference: &str,
    exact: bool,
) -> Option<(String, String)> {
    if exact {
        let path = resolve_with(base_dir, reference, normalize_name)?;
        Some((path.clone(), path))
    } else {
        let path = resolve(base_dir, reference)?;
        let id = article_id(id_root, &path);
        Some((path, id))
    }
}

fn resolve_with(
    base_dir: &str,
    reference: &str,
    normalize: fn(&str) -> Option<String>,
) -> Option<String> {
    let reference = reference.trim();
    if reference.starts_with("//") || reference.starts_with("\\\\") || has_scheme(reference) {
        return None;
    }
    let reference = reference.split(['#', '?']).next().unwrap_or_default();
    if reference.is_empty() {
        return None;
    }
    let decoded = notes_core::markdown::percent_decode_strict(reference)?;
    if decoded.starts_with('/') {
        return normalize(decoded.trim_start_matches('/'));
    }
    if base_dir.is_empty() {
        normalize(&decoded)
    } else {
        normalize(&format!("{base_dir}/{decoded}"))
    }
}

/// True when the text starts with a URL scheme such as `https:` or `mailto:`.
pub fn has_scheme(reference: &str) -> bool {
    match reference.find(':') {
        Some(colon) => {
            let scheme = &reference[..colon];
            !scheme.is_empty()
                && scheme.len() > 1
                && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        }
        None => false,
    }
}

/// The article ID for an entry path: relative to `id_root`, without its extension.
pub fn article_id(id_root: &str, path: &str) -> String {
    let relative = if id_root.is_empty() {
        path
    } else {
        path.strip_prefix(id_root)
            .and_then(|rest| rest.strip_prefix('/'))
            .unwrap_or(path)
    };
    strip_article_extension(relative).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizing_never_leaves_the_root() {
        assert_eq!(normalize("a/./b//c").as_deref(), Some("a/b/c"));
        assert_eq!(normalize("a/../b").as_deref(), Some("b"));
        assert_eq!(normalize("a\\b").as_deref(), Some("a/b"));
        for escaping in ["../a", "a/../../b", "/etc/passwd", "C:/x", "", "a/.."] {
            assert_eq!(normalize(escaping), None, "{escaping}");
        }
    }

    #[test]
    fn references_resolve_against_the_document_folder() {
        assert_eq!(resolve("t", "b.html#x").as_deref(), Some("t/b.html"));
        assert_eq!(resolve("t/u", "../b%20c.md?q").as_deref(), Some("t/b c.md"));
        assert_eq!(resolve("t", "/root.html").as_deref(), Some("root.html"));
        for refused in [
            "https://example.org/a",
            "//example.org/a",
            "javascript:alert(1)",
            "#only",
            "../../x",
            "",
        ] {
            assert_eq!(resolve("t", refused), None, "{refused}");
        }
    }

    #[test]
    fn article_ids_drop_only_article_extensions() {
        assert_eq!(article_id("", "topics/alpha.md"), "topics/alpha");
        assert_eq!(article_id("OEBPS", "OEBPS/Text/one.xhtml"), "Text/one");
        assert_eq!(article_id("", "Mr. Alpha"), "Mr. Alpha");
        assert_eq!(stem("a/b/Gamma.HTML"), "Gamma");
    }
}
