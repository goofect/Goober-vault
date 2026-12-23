//! The design a folder starts with (REQ-WRK-48): ordinary theme and layout files, written
//! once. From then on they are the person's to edit, copy or delete.

use std::fs;
use std::io::Write;
use std::path::Path;

/// Names the layout a folder opens in. Its presence also says the folder is set up.
const DEFAULT_LAYOUT: &str = "layouts.json";

/// In the order they are written. The marker is last, so it stands for all of them.
const FILES: [(&str, &str); 4] = [
    (
        "themes/minimal-vintage.tokens.json",
        include_str!("../starter/themes/minimal-vintage.tokens.json"),
    ),
    (
        "themes/bindings.json",
        "{ \"default\": \"minimal-vintage\" }\n",
    ),
    (
        "layouts/minimal-vintage.json",
        include_str!("../starter/layouts/minimal-vintage.json"),
    ),
    (DEFAULT_LAYOUT, "{ \"default\": \"minimal-vintage\" }\n"),
];

/// Writes the starting design into a folder that has no theme or layout of its own, and
/// says whether it did. An existing file is never replaced.
pub fn write_once(root: &Path) -> std::io::Result<bool> {
    let app = root.join(".notes-app");
    for directory in [app.clone(), app.join("themes"), app.join("layouts")] {
        // A link or a file in the way is the person's arrangement, so nothing is written.
        match fs::symlink_metadata(&directory) {
            Ok(found) if !found.is_dir() => return Ok(false),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if fs::symlink_metadata(app.join(DEFAULT_LAYOUT)).is_ok() {
        return Ok(false);
    }
    // Any entry counts, a placeholder for a file not yet downloaded included.
    for directory in [app.join("themes"), app.join("layouts")] {
        match fs::read_dir(&directory) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    return Ok(false);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    fs::create_dir_all(app.join("themes"))?;
    fs::create_dir_all(app.join("layouts"))?;
    for (name, contents) in FILES {
        let mut file = fs::File::options()
            .write(true)
            .create_new(true)
            .open(app.join(name))?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layouts::LayoutRegistry;
    use crate::theme::load_theme;

    #[test]
    fn an_empty_folder_gets_the_starting_design_with_nothing_to_report() {
        let folder = tempfile::tempdir().unwrap();
        assert!(write_once(folder.path()).unwrap());

        let layouts = LayoutRegistry::load(folder.path());
        assert_eq!(layouts.default.as_deref(), Some("minimal-vintage"));
        assert!(layouts.diagnostics.is_empty(), "{:?}", layouts.diagnostics);
        assert_eq!(layouts.layouts.len(), 1);
        assert_eq!(layouts.layouts[0].spec.id, "minimal-vintage");
        assert!(layouts.layouts[0].diagnostics.is_empty());

        let theme = load_theme(&folder.path().join(".notes-app/themes"), None);
        assert_eq!(theme.theme_id.as_deref(), Some("minimal-vintage"));
        assert!(theme.diagnostics.is_empty(), "{:?}", theme.diagnostics);
    }

    #[test]
    fn a_starting_file_that_is_deleted_or_changed_stays_that_way() {
        let folder = tempfile::tempdir().unwrap();
        write_once(folder.path()).unwrap();
        let app = folder.path().join(".notes-app");
        fs::remove_file(app.join("layouts/minimal-vintage.json")).unwrap();
        fs::remove_file(app.join("themes/minimal-vintage.tokens.json")).unwrap();
        fs::remove_file(app.join("themes/bindings.json")).unwrap();

        assert!(!write_once(folder.path()).unwrap());
        assert!(!app.join("layouts/minimal-vintage.json").exists());
        assert!(!app.join("themes/bindings.json").exists());
    }

    #[test]
    fn a_folder_with_a_theme_or_a_layout_of_its_own_is_left_alone() {
        for own in ["themes/free-form.css", "layouts/mine.json"] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join(".notes-app").join(own);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "{}").unwrap();

            assert!(!write_once(folder.path()).unwrap(), "{own}");
            assert!(!folder.path().join(".notes-app/layouts.json").exists());
        }
    }
}
