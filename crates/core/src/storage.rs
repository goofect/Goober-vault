//! Where a path lives: its filesystem kind and whether a sync client manages it (D50,
//! D51). Detection is best-effort by design: no API lists every sync folder, so a hit is
//! a warning and a miss proves nothing. The guarantees are elsewhere: the index defaults
//! to per-user app data, and `index_path` refuses any path inside the vault.

use std::path::{Path, PathBuf};

/// The filesystem holding a path, as far as the platform reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesystemKind {
    Local,
    /// NFS, SMB, AFP, WebDAV and similar: reads may stall or fail like an evicted file.
    Network,
    /// A userspace filesystem; many cloud mounts (rclone, Google Drive) are FUSE.
    Fuse,
    /// The platform gave no answer this code understands.
    Unknown,
}

impl FilesystemKind {
    /// Network and FUSE filesystems take the conservative read path (D51).
    pub(crate) fn possibly_remote(self) -> bool {
        matches!(self, FilesystemKind::Network | FilesystemKind::Fuse)
    }

    fn describe(self) -> &'static str {
        match self {
            FilesystemKind::Network => "a network filesystem",
            FilesystemKind::Fuse => "a FUSE filesystem",
            FilesystemKind::Local | FilesystemKind::Unknown => "a local filesystem",
        }
    }
}

#[cfg(unix)]
fn statfs(path: &Path) -> Option<libc::statfs> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut out = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `path` is NUL-terminated and `out` is a properly sized, writable buffer.
    let status = unsafe { libc::statfs(path.as_ptr(), out.as_mut_ptr()) };
    // SAFETY: statfs filled the buffer when it returned 0.
    (status == 0).then(|| unsafe { out.assume_init() })
}

/// Classifies a type name such as macOS `f_fstypename`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn kind_from_type_name(name: &str) -> FilesystemKind {
    let name = name.to_ascii_lowercase();
    if name.contains("fuse") {
        FilesystemKind::Fuse
    } else if [
        "nfs", "smbfs", "cifs", "afpfs", "webdav", "ftp", "9p", "afs",
    ]
    .iter()
    .any(|network| name == *network || name.starts_with(network))
    {
        FilesystemKind::Network
    } else {
        FilesystemKind::Local
    }
}

/// Classifies a Linux `f_type` magic number.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn kind_from_linux_magic(magic: i64) -> FilesystemKind {
    const FUSE: i64 = 0x6573_5546;
    const NETWORK: [i64; 8] = [
        0x6969,      // NFS
        0x517B,      // SMB
        0xFF53_4D42, // CIFS
        0xFE53_4D42, // SMB2
        0x7375_7245, // Coda
        0x5346_414F, // AFS
        0x00C3_6400, // Ceph
        0x0102_1997, // 9P
    ];
    if magic == FUSE {
        FilesystemKind::Fuse
    } else if NETWORK.contains(&magic) {
        FilesystemKind::Network
    } else {
        FilesystemKind::Local
    }
}

/// The kind of filesystem that holds `path`. Never opens a file.
pub(crate) fn filesystem_kind(path: &Path) -> FilesystemKind {
    #[cfg(target_os = "macos")]
    {
        let Some(info) = statfs(path) else {
            return FilesystemKind::Unknown;
        };
        let name = info
            .f_fstypename
            .iter()
            .take_while(|byte| **byte != 0)
            .map(|byte| *byte as u8 as char)
            .collect::<String>();
        let kind = kind_from_type_name(&name);
        if kind == FilesystemKind::Local && info.f_flags & libc::MNT_LOCAL as u32 == 0 {
            return FilesystemKind::Network;
        }
        kind
    }
    #[cfg(target_os = "linux")]
    {
        match statfs(path) {
            #[allow(clippy::unnecessary_cast)]
            Some(info) => kind_from_linux_magic(info.f_type as i64),
            None => FilesystemKind::Unknown,
        }
    }
    #[cfg(windows)]
    {
        windows_filesystem_kind(path)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = path;
        FilesystemKind::Unknown
    }
}

/// `\\server\share`, its verbatim form `\\?\UNC\server\share`, or the same with `/`.
/// Device paths (`\\.\`) and verbatim drive paths (`\\?\C:\`) are not UNC.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_unc_path(text: &str) -> bool {
    let text = text.replace('/', "\\");
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return rest
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("UNC\\"));
    }
    text.starts_with(r"\\") && !text.starts_with(r"\\.\")
}

/// The drive letter of `C:\…` or `\\?\C:\…`.
#[cfg_attr(not(windows), allow(dead_code))]
fn drive_letter(text: &str) -> Option<char> {
    let text = text.strip_prefix(r"\\?\").unwrap_or(text);
    let mut characters = text.chars();
    match (characters.next(), characters.next()) {
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => Some(letter),
        _ => None,
    }
}

/// UNC paths and drives that `GetDriveTypeW` reports as remote, which includes mapped
/// network drives (D65).
#[cfg(windows)]
fn windows_filesystem_kind(path: &Path) -> FilesystemKind {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root_path_name: *const u16) -> u32;
    }
    const DRIVE_REMOTE: u32 = 4;
    let text = path.to_string_lossy();
    if is_unc_path(&text) {
        return FilesystemKind::Network;
    }
    let Some(letter) = drive_letter(&text) else {
        return FilesystemKind::Unknown;
    };
    let root = format!("{letter}:\\")
        .encode_utf16()
        .chain([0])
        .collect::<Vec<u16>>();
    // SAFETY: `root` is a NUL-terminated UTF-16 string that outlives the call.
    if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE {
        FilesystemKind::Network
    } else {
        FilesystemKind::Local
    }
}

/// Why a path counts as sync-managed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SyncRootHit {
    pub root: PathBuf,
    pub reason: String,
}

/// Default sync folders, provider environment variables and documented provider config.
fn known_sync_roots(home: Option<&Path>) -> Vec<(PathBuf, &'static str)> {
    let mut candidates = Vec::new();
    for variable in [
        "DROPBOX_HOME",
        "ONEDRIVE",
        "OneDrive",
        "OneDriveConsumer",
        "OneDriveCommercial",
        "GOOGLE_DRIVE_HOME",
        "ICLOUD_DRIVE_HOME",
        "SYNCTHING_ROOT",
    ] {
        if let Some(path) = std::env::var_os(variable) {
            candidates.push((PathBuf::from(path), "provider environment variable"));
        }
    }
    let mut dropbox_configs = Vec::new();
    if let Some(home) = home {
        for folder in [
            "Dropbox",
            "OneDrive",
            "Google Drive",
            "GoogleDrive",
            "iCloud Drive",
            "Library/Mobile Documents/com~apple~CloudDocs",
        ] {
            candidates.push((home.join(folder), "default sync folder"));
        }
        if let Ok(entries) = std::fs::read_dir(home.join("Library/CloudStorage")) {
            for entry in entries.flatten() {
                candidates.push((entry.path(), "macOS File Provider folder"));
            }
        }
        dropbox_configs.push(home.join(".dropbox/info.json"));
    }
    for variable in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(variable) {
            dropbox_configs.push(PathBuf::from(base).join("Dropbox/info.json"));
        }
    }
    for config in dropbox_configs {
        candidates.extend(
            dropbox_info_paths(&config)
                .into_iter()
                .map(|path| (path, "Dropbox configuration")),
        );
    }
    candidates
}

/// Dropbox documents `info.json` as `{ "personal": { "path": … }, "business": { … } }`.
fn dropbox_info_paths(config: &Path) -> Vec<PathBuf> {
    let Ok(bytes) = std::fs::read(config) else {
        return Vec::new();
    };
    let Ok(serde_json::Value::Object(accounts)) = serde_json::from_slice(&bytes) else {
        return Vec::new();
    };
    accounts
        .values()
        .filter_map(|account| account.get("path")?.as_str().map(PathBuf::from))
        .collect()
}

/// A provider marker at the top of a synced tree.
fn has_sync_marker(folder: &Path) -> Option<&'static str> {
    if folder.join(".stfolder").is_dir() {
        Some("Syncthing marker .stfolder")
    } else if std::fs::symlink_metadata(folder.join(".dropbox")).is_ok() {
        Some("Dropbox marker .dropbox")
    } else {
        None
    }
}

/// Cloud placeholder or cloud-files attributes: macOS dataless, or Windows recall,
/// offline, pinned, or unpinned (OneDrive-style placeholders, D65).
pub(crate) fn has_cloud_attributes(metadata: &std::fs::Metadata) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::darwin::fs::MetadataExt;
        if crate::note::macos_content_unavailable(metadata.st_flags()) {
            return true;
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const PINNED: u32 = 0x0008_0000;
        const UNPINNED: u32 = 0x0010_0000;
        let attributes = metadata.file_attributes();
        if crate::note::windows_content_unavailable(attributes)
            || attributes & (PINNED | UNPINNED) != 0
        {
            return true;
        }
    }
    let _ = metadata;
    false
}

fn has_placeholder_attributes(folder: &Path) -> bool {
    std::fs::symlink_metadata(folder).is_ok_and(|metadata| has_cloud_attributes(&metadata))
}

/// True when `path` or a folder above it carries cloud-files attributes.
pub(crate) fn has_cloud_attributes_above(path: &Path) -> bool {
    path.ancestors().any(has_placeholder_attributes)
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// The first sign that `path` is inside a sync-managed folder: a known root, a provider
/// marker or placeholder attributes on an ancestor, or a network or FUSE filesystem.
pub(crate) fn sync_root_for(path: &Path, declared: &[PathBuf]) -> Option<SyncRootHit> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let mut known = declared
        .iter()
        .map(|root| (root.clone(), "declared in sync.json"))
        .collect::<Vec<_>>();
    known.extend(known_sync_roots(home.as_deref()));
    sync_root_with(path, &known)
}

/// The device-local settings file, in per-user app data and never in a vault (D61).
pub const SYNC_SETTINGS_FILE: &str = "sync.json";

/// Device-local settings from `sync.json` (D61, D66, D68): declared sync roots,
/// conflict-copy pattern changes, and the folder chosen for the index when the default
/// app-data folder is unusable. The file is optional and edited by hand. It is validated
/// on load: any problem ignores the whole file, the defaults apply, and the problems are
/// reported (D68).
///
/// ```json
/// {
///   "sync_roots": ["/absolute/path/to/a/synced/folder"],
///   "conflict_patterns": {
///     "add": [{ "provider": "Example", "suffix": " \\(conflict \\d+\\)" }],
///     "remove": ["OneDrive"]
///   },
///   "index_location": "/absolute/path/to/a/local/folder"
/// }
/// ```
#[derive(Debug, Clone)]
pub struct SyncSettings {
    pub sync_roots: Vec<PathBuf>,
    pub conflict_patterns: Vec<crate::vault::ConflictPattern>,
    /// The local folder the person chose for the index and drafts (D66).
    pub index_location: Option<PathBuf>,
    pub problems: Vec<String>,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            sync_roots: Vec::new(),
            conflict_patterns: crate::vault::default_conflict_patterns(),
            index_location: None,
            problems: Vec::new(),
        }
    }
}

impl SyncSettings {
    /// Reads `sync.json` from the app-data folder. A missing file means the defaults.
    pub fn load(app_data: &Path) -> Self {
        let path = app_data.join(SYNC_SETTINGS_FILE);
        match std::fs::read(&path) {
            Ok(bytes) => Self::from_bytes(&bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => Self {
                problems: vec![format!("Could not read {}: {error}", path.display())],
                ..Self::default()
            },
        }
    }

    /// Parses and validates the file. Any problem means the defaults, with the problems.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut parsed = Self::parse(bytes);
        if parsed.problems.is_empty() {
            return parsed;
        }
        let problems = std::mem::take(&mut parsed.problems);
        Self {
            problems,
            ..Self::default()
        }
    }

    fn parse(bytes: &[u8]) -> Self {
        use serde_json::Value;
        let mut settings = Self::default();
        let document = match serde_json::from_slice::<Value>(bytes) {
            Ok(Value::Object(document)) => document,
            Ok(_) => {
                settings
                    .problems
                    .push("sync.json must contain an object.".into());
                return settings;
            }
            Err(error) => {
                settings
                    .problems
                    .push(format!("sync.json is not valid JSON: {error}"));
                return settings;
            }
        };
        for key in document.keys() {
            if !matches!(
                key.as_str(),
                "sync_roots" | "conflict_patterns" | "index_location"
            ) {
                settings
                    .problems
                    .push(format!("sync.json has an unknown key '{key}'."));
            }
        }
        match document.get("index_location") {
            None => {}
            Some(Value::String(location)) if Path::new(location).is_absolute() => {
                settings.index_location = Some(PathBuf::from(location));
            }
            Some(_) => settings
                .problems
                .push("index_location must be an absolute path string.".into()),
        }
        match document.get("sync_roots") {
            None => {}
            Some(Value::Array(roots)) => {
                for root in roots {
                    match root.as_str().map(PathBuf::from) {
                        Some(path) if path.is_absolute() => settings.sync_roots.push(path),
                        _ => settings
                            .problems
                            .push("Each sync_roots entry must be an absolute path string.".into()),
                    }
                }
            }
            Some(_) => settings
                .problems
                .push("sync_roots must be a list of paths.".into()),
        }
        let Some(patterns) = document.get("conflict_patterns") else {
            return settings;
        };
        let Some(patterns) = patterns.as_object() else {
            settings
                .problems
                .push("conflict_patterns must be an object with 'add' and 'remove'.".into());
            return settings;
        };
        for key in patterns.keys() {
            if key != "add" && key != "remove" {
                settings
                    .problems
                    .push(format!("conflict_patterns has an unknown key '{key}'."));
            }
        }
        if let Some(remove) = patterns.get("remove") {
            let Some(remove) = remove.as_array() else {
                settings
                    .problems
                    .push("conflict_patterns.remove must be a list of provider names.".into());
                return settings;
            };
            for provider in remove {
                let Some(provider) = provider.as_str() else {
                    settings
                        .problems
                        .push("conflict_patterns.remove lists provider names.".into());
                    continue;
                };
                let before = settings.conflict_patterns.len();
                settings
                    .conflict_patterns
                    .retain(|pattern| !pattern.provider.eq_ignore_ascii_case(provider));
                if settings.conflict_patterns.len() == before {
                    settings.problems.push(format!(
                        "conflict_patterns.remove names '{provider}', which is not a shipped pattern."
                    ));
                }
            }
        }
        if let Some(add) = patterns.get("add") {
            let Some(add) = add.as_array() else {
                settings
                    .problems
                    .push("conflict_patterns.add must be a list.".into());
                return settings;
            };
            for entry in add {
                let provider = entry.get("provider").and_then(Value::as_str);
                let suffix = entry.get("suffix").and_then(Value::as_str);
                let (Some(provider), Some(suffix)) = (provider, suffix) else {
                    settings.problems.push(
                        "Each conflict_patterns.add entry needs 'provider' and 'suffix' strings."
                            .into(),
                    );
                    continue;
                };
                match crate::vault::ConflictPattern::new(provider, suffix) {
                    Ok(pattern) => settings.conflict_patterns.push(pattern),
                    Err(error) => settings.problems.push(format!(
                        "Conflict pattern '{provider}' has an invalid suffix: {error}"
                    )),
                }
            }
        }
        settings
    }
}

/// Remembers the folder chosen for the index and drafts in `sync.json` (D66). Every other
/// key is kept as written. A file that is not a JSON object is never replaced.
pub fn remember_index_location(app_data: &Path, location: &Path) -> crate::Result<()> {
    let path = app_data.join(SYNC_SETTINGS_FILE);
    let io = |source| crate::Error::Io {
        path: path.clone(),
        source,
    };
    let mut document = match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(serde_json::Value::Object(document)) => document,
            _ => {
                return Err(crate::Error::Transfer(format!(
                    "{} is not a JSON object; fix it by hand before choosing a folder",
                    path.display()
                )));
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(error) => return Err(io(error)),
    };
    document.insert(
        "index_location".into(),
        serde_json::Value::String(location.to_string_lossy().into_owned()),
    );
    std::fs::create_dir_all(app_data).map_err(io)?;
    let text = serde_json::to_vec_pretty(&serde_json::Value::Object(document))
        .map_err(|error| crate::Error::Transfer(error.to_string()))?;
    let temporary = app_data.join(format!(".sync.json.{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&temporary, text).map_err(io)?;
    std::fs::rename(&temporary, &path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        io(error)
    })
}

/// Checks that a folder can hold the index and the draft store: it can be created and
/// written, and it is not on a network drive (D65, D66). Returns it canonicalized.
pub fn usable_index_dir(dir: &Path) -> crate::Result<PathBuf> {
    let io = |source| crate::Error::Io {
        path: dir.to_path_buf(),
        source,
    };
    refuse_network_before_creating(dir)?;
    std::fs::create_dir_all(dir).map_err(io)?;
    let dir = dir.canonicalize().map_err(io)?;
    if filesystem_kind(&dir) == FilesystemKind::Network {
        return Err(crate::Error::IndexOnNetworkDrive(dir));
    }
    let probe = dir.join(format!(".write-check-{}", uuid::Uuid::new_v4()));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .map_err(|source| crate::Error::Io {
            path: dir.clone(),
            source,
        })?;
    let _ = std::fs::remove_file(&probe);
    Ok(dir)
}

/// Refuses an index or draft folder on a network drive before any folder is created
/// there, by classifying the nearest folder that already exists (D65).
pub(crate) fn refuse_network_before_creating(dir: &Path) -> crate::Result<()> {
    match dir
        .ancestors()
        .find_map(|folder| folder.canonicalize().ok())
    {
        Some(existing) if filesystem_kind(&existing) == FilesystemKind::Network => {
            Err(crate::Error::IndexOnNetworkDrive(dir.to_path_buf()))
        }
        _ => Ok(()),
    }
}

fn sync_root_with(path: &Path, known: &[(PathBuf, &'static str)]) -> Option<SyncRootHit> {
    let path = canonical(path);
    for (root, reason) in known {
        if let Ok(root) = root.canonicalize()
            && path.starts_with(&root)
        {
            return Some(SyncRootHit {
                root,
                reason: (*reason).to_string(),
            });
        }
    }
    for ancestor in path.ancestors() {
        if let Some(reason) = has_sync_marker(ancestor) {
            return Some(SyncRootHit {
                root: ancestor.to_path_buf(),
                reason: reason.to_string(),
            });
        }
        if has_placeholder_attributes(ancestor) {
            return Some(SyncRootHit {
                root: ancestor.to_path_buf(),
                reason: "cloud placeholder attributes".into(),
            });
        }
    }
    let kind = filesystem_kind(&path);
    kind.possibly_remote().then(|| SyncRootHit {
        root: path.clone(),
        reason: kind.describe().into(),
    })
}

/// Known cloud (file-provider) roots that hold `path`, for the layered-sync check.
pub(crate) fn cloud_root_for(path: &Path) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let path = canonical(path);
    known_sync_roots(home.as_deref())
        .into_iter()
        .filter_map(|(root, _)| root.canonicalize().ok())
        .find(|root| path.starts_with(root))
        .or_else(|| {
            path.ancestors()
                .find(|ancestor| {
                    std::fs::symlink_metadata(ancestor.join(".dropbox")).is_ok()
                        || has_placeholder_attributes(ancestor)
                })
                .map(Path::to_path_buf)
        })
}

#[cfg(test)]
mod tests {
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
        let expected = crate::note::windows_content_unavailable(attributes)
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
}
