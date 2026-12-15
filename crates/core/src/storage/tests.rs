use super::*;

#[test]
fn classifies_network_and_fuse_filesystems() {
    assert_eq!(kind_from_type_name("smbfs"), FilesystemKind::Network);
    assert_eq!(kind_from_type_name("nfs"), FilesystemKind::Network);
    assert_eq!(kind_from_type_name("macfuse"), FilesystemKind::Fuse);
    assert_eq!(kind_from_type_name("apfs"), FilesystemKind::Local);
    assert_eq!(kind_from_linux_magic(0x6969), FilesystemKind::Network);
    assert_eq!(kind_from_linux_magic(0x6573_5546), FilesystemKind::Fuse);
    assert_eq!(kind_from_linux_magic(0xEF53), FilesystemKind::Local);
    assert!(FilesystemKind::Fuse.possibly_remote());
    assert!(!FilesystemKind::Unknown.possibly_remote());
}

#[test]
fn recognizes_unc_paths_and_drive_letters() {
    assert!(is_unc_path(r"\\server\share\Vault"));
    assert!(is_unc_path(r"\\?\UNC\server\share\Vault"));
    assert!(is_unc_path("//server/share/Vault"));
    assert!(!is_unc_path(r"\\?\C:\Users\Vault"));
    assert!(!is_unc_path(r"\\.\pipe\name"));
    assert!(!is_unc_path(r"C:\Users\Vault"));
    assert_eq!(drive_letter(r"\\?\Z:\Vault"), Some('Z'));
    assert_eq!(drive_letter(r"C:\Vault"), Some('C'));
    assert_eq!(drive_letter(r"\\server\share"), None);
}

#[cfg(windows)]
#[test]
fn windows_temp_path_exercises_drive_type_and_cloud_file_attributes() {
    use std::os::windows::fs::MetadataExt;

    const PINNED: u32 = 0x0008_0000;
    const UNPINNED: u32 = 0x0010_0000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.md");
    std::fs::write(&path, "entry").unwrap();

    let kind = filesystem_kind(dir.path());
    assert_ne!(kind, FilesystemKind::Unknown);
    let metadata = std::fs::symlink_metadata(&path).unwrap();
    let attributes = metadata.file_attributes();
    let expected = crate::platform::windows_content_unavailable(attributes)
        || attributes & (PINNED | UNPINNED) != 0;
    assert_eq!(has_cloud_attributes(&metadata), expected);
}

#[test]
fn sync_settings_declare_roots_and_add_or_remove_conflict_patterns() {
    let declared_root = std::env::temp_dir().join("declared-root");
    let encoded_root = serde_json::to_string(&declared_root.to_string_lossy()).unwrap();
    let invalid = format!(
        r#"{{
              "sync_roots": [{encoded_root}, "relative"],
              "conflict_patterns": {{
                "add": [{{ "provider": "Example", "suffix": " \\(conflict \\d+\\)" }}, {{ "provider": "Bad", "suffix": "(" }}],
                "remove": ["OneDrive", "Nobody"]
              }},
              "extra": true
            }}"#
    );
    let settings = SyncSettings::from_bytes(invalid.as_bytes());
    let providers = settings
        .conflict_patterns
        .iter()
        .map(|pattern| pattern.provider.as_str())
        .collect::<Vec<_>>();
    // Any problem ignores the whole file: the defaults apply (D68).
    assert!(settings.sync_roots.is_empty());
    assert!(providers.contains(&"OneDrive"));
    assert!(!providers.contains(&"Example"));
    assert_eq!(settings.problems.len(), 4, "{:?}", settings.problems);

    let local_index = std::env::temp_dir().join("local-index");
    let valid = format!(
        r#"{{
              "sync_roots": [{encoded_root}],
              "conflict_patterns": {{
                "add": [{{ "provider": "Example", "suffix": " \\(conflict \\d+\\)" }}],
                "remove": ["OneDrive"]
              }},
              "index_location": {}
            }}"#,
        serde_json::to_string(&local_index.to_string_lossy()).unwrap()
    );
    let valid = SyncSettings::from_bytes(valid.as_bytes());
    assert!(valid.problems.is_empty(), "{:?}", valid.problems);
    assert_eq!(valid.sync_roots, [declared_root]);
    assert_eq!(valid.index_location, Some(local_index));
    let providers = valid
        .conflict_patterns
        .iter()
        .map(|pattern| pattern.provider.as_str())
        .collect::<Vec<_>>();
    assert!(providers.contains(&"Example"));
    assert!(!providers.contains(&"OneDrive"));

    let missing = tempfile::tempdir().unwrap();
    let defaults = SyncSettings::load(missing.path());
    assert!(defaults.problems.is_empty());
    assert_eq!(
        defaults.conflict_patterns.len(),
        crate::vault::default_conflict_patterns().len()
    );

    let dir = tempfile::tempdir().unwrap();
    let declared = dir.path().join("Declared");
    let index = declared.join("index");
    std::fs::create_dir_all(&index).unwrap();
    let hit = sync_root_for(&index, std::slice::from_ref(&declared)).unwrap();
    assert_eq!(hit.reason, "declared in sync.json");
}

#[test]
fn remembering_the_index_folder_keeps_other_keys_and_never_replaces_a_broken_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(SYNC_SETTINGS_FILE);
    let declared_root = dir.path().join("declared-root");
    let index_location = dir.path().join("local-index");
    let initial = serde_json::json!({ "sync_roots": [declared_root] });
    std::fs::write(&file, serde_json::to_vec(&initial).unwrap()).unwrap();
    remember_index_location(dir.path(), &index_location).unwrap();
    let settings = SyncSettings::load(dir.path());
    assert!(settings.problems.is_empty(), "{:?}", settings.problems);
    assert_eq!(settings.sync_roots, [declared_root]);
    assert_eq!(settings.index_location, Some(index_location));

    std::fs::write(&file, "{ not json").unwrap();
    assert!(remember_index_location(dir.path(), Path::new("/other")).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
    let leftovers = std::fs::read_dir(dir.path()).unwrap().count();
    assert_eq!(leftovers, 1);
}

#[test]
fn a_usable_index_folder_is_created_and_written() {
    let dir = tempfile::tempdir().unwrap();
    let index = dir.path().join("nested").join("index");
    let usable = usable_index_dir(&index).unwrap();
    assert_eq!(usable, index.canonicalize().unwrap());
    assert_eq!(std::fs::read_dir(&usable).unwrap().count(), 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = dir.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        let refused = usable_index_dir(&locked);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(refused.is_err());
    }
}

#[test]
fn finds_markers_known_roots_and_dropbox_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let synced = dir.path().join("Shared");
    let index = synced.join("app/index");
    std::fs::create_dir_all(&index).unwrap();
    assert!(sync_root_with(&index, &[]).is_none_or(|hit| hit.reason.contains("filesystem")));

    std::fs::write(synced.join(".dropbox"), "").unwrap();
    let hit = sync_root_with(&index, &[]).unwrap();
    assert_eq!(hit.root, canonical(&synced));
    assert!(hit.reason.contains(".dropbox"));
    std::fs::remove_file(synced.join(".dropbox")).unwrap();

    std::fs::create_dir(synced.join(".stfolder")).unwrap();
    assert!(
        sync_root_with(&index, &[])
            .unwrap()
            .reason
            .contains(".stfolder")
    );
    std::fs::remove_dir(synced.join(".stfolder")).unwrap();

    let config = dir.path().join("info.json");
    std::fs::write(
        &config,
        format!(
            r#"{{"personal":{{"path":{}}}}}"#,
            serde_json::to_string(&synced.to_string_lossy()).unwrap()
        ),
    )
    .unwrap();
    let known = dropbox_info_paths(&config)
        .into_iter()
        .map(|path| (path, "Dropbox configuration"))
        .collect::<Vec<_>>();
    let hit = sync_root_with(&index, &known).unwrap();
    assert_eq!(hit.reason, "Dropbox configuration");
}
