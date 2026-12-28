use super::*;
use crate::vault::tests::sample;

#[test]
fn d151_save_conflicts_when_another_writer_holds_the_note_file_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(&root).unwrap();
    let path = root.join("entry.md");
    let source = "entry\n";
    fs::write(&path, source).unwrap();
    let vault = Vault::open(&root).unwrap();
    let base = Revision::of(source.as_bytes(), None);
    let held = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let _held = crate::lock::lock(held).unwrap();

    let result = vault.save_note("entry.md", "changed\n", &base).unwrap();

    assert!(matches!(
        result,
        SaveOutcome::Conflict { ref disk } if disk.hash == base.hash
    ));
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
}

#[test]
fn d151_note_file_remains_readable_and_writable_while_locked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.md");
    let source = "entry\n";
    fs::write(&path, source).unwrap();
    let held = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let held = crate::lock::lock(held).unwrap();

    assert_eq!(fs::read(&path).unwrap(), source.as_bytes());
    let mut writer = OpenOptions::new().write(true).open(&path).unwrap();
    writer.write_all(source.as_bytes()).unwrap();
    drop(writer);
    drop(held);
}

#[test]
fn d151_save_refuses_to_replace_a_path_that_no_longer_names_the_locked_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(&root).unwrap();
    let path = root.join("entry.md");
    let previous = root.join("entry.previous.md");
    let source = "entry\n";
    fs::write(&path, source).unwrap();
    let vault = Vault::open(&root).unwrap();
    let base = Revision::of(source.as_bytes(), None);
    let hook_path = path.clone();
    let hook_previous = previous.clone();
    let hook_source = source.to_string();
    NOTE_WRITE_WINDOW_TEST_HOOK.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&hook_path, &hook_previous).unwrap();
            fs::write(&hook_path, &hook_source).unwrap();
        }));
    });

    let result = vault.save_note("entry.md", "changed\n", &base).unwrap();

    assert!(matches!(result, SaveOutcome::Conflict { ref disk } if disk.hash == base.hash));
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    assert_eq!(fs::read_to_string(previous).unwrap(), source);
}

#[test]
fn d151_save_refuses_to_replace_a_note_that_becomes_a_symlink_to_the_locked_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(&root).unwrap();
    let path = root.join("entry.md");
    let previous = root.join("entry.previous.md");
    let probe = root.join("probe.md");
    let source = "entry\n";
    fs::write(&path, source).unwrap();
    if !symlink_succeeded_or_is_unavailable(create_test_file_symlink(&path, &probe)) {
        return;
    }
    fs::remove_file(probe).unwrap();
    let vault = Vault::open(&root).unwrap();
    let base = Revision::of(source.as_bytes(), None);
    let hook_path = path.clone();
    let hook_previous = previous.clone();
    NOTE_WRITE_WINDOW_TEST_HOOK.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&hook_path, &hook_previous).unwrap();
            create_test_file_symlink(&hook_previous, &hook_path).unwrap();
        }));
    });

    let result = vault.save_note("entry.md", "changed\n", &base);

    assert!(result.is_err(), "a symbolic-link path must be refused");
    assert!(
        fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(previous).unwrap(), source);
}

#[test]
fn save_refuses_to_replace_a_note_beneath_a_parent_replaced_with_a_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    let parent = root.join("group");
    let outside = dir.path().join("outside");
    let probe = root.join("probe");
    let probe_target = dir.path().join("probe-target");
    fs::create_dir_all(&parent).unwrap();
    let path = parent.join("entry.md");
    let source = "entry\n";
    fs::write(&path, source).unwrap();
    fs::create_dir(&probe_target).unwrap();
    if !symlink_succeeded_or_is_unavailable(create_test_dir_symlink(&probe_target, &probe)) {
        return;
    }
    remove_test_dir_symlink(&probe).unwrap();
    let vault = Vault::open(&root).unwrap();
    let base = Revision::of(source.as_bytes(), None);
    let hook_parent = parent.clone();
    let hook_outside = outside.clone();
    NOTE_WRITE_WINDOW_TEST_HOOK.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&hook_parent, &hook_outside).unwrap();
            create_test_dir_symlink(&hook_outside, &hook_parent).unwrap();
        }));
    });

    let result = vault.save_note("group/entry.md", "changed\n", &base);

    assert!(result.is_err(), "a parent symbolic link must be refused");
    assert!(
        fs::symlink_metadata(&parent)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_to_string(outside.join("entry.md")).unwrap(),
        source
    );
}

#[cfg(unix)]
fn create_test_file_symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn create_test_file_symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

#[cfg(unix)]
fn create_test_dir_symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(unix)]
fn remove_test_dir_symlink(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

#[cfg(windows)]
fn create_test_dir_symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_dir(target, link)
}

#[cfg(windows)]
fn remove_test_dir_symlink(path: &Path) -> io::Result<()> {
    fs::remove_dir(path)
}

fn symlink_succeeded_or_is_unavailable(result: io::Result<()>) -> bool {
    match result {
        Ok(()) => true,
        Err(error)
            if cfg!(windows)
                && matches!(
                    error.kind(),
                    io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported
                ) =>
        {
            false
        }
        Err(error) => panic!("could not create a test symlink: {error}"),
    }
}

#[cfg(unix)]
#[test]
fn content_read_refuses_a_fifo_without_blocking_on_open() {
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(&root).unwrap();
    let path = root.join("entry.md");
    fs::write(&path, "note").unwrap();
    let vault = Vault::open(&root).unwrap();
    fs::remove_file(&path).unwrap();
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);

    let (reply, result) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = reply.send(vault.read_note("entry.md"));
    });
    let result = result
        .recv_timeout(Duration::from_secs(1))
        .expect("a FIFO note read must not block on open");

    assert!(result.is_err(), "the replaced note is unavailable");
    worker
        .join()
        .expect("the rejected note read worker returned");
}

#[cfg(unix)]
#[test]
fn content_read_does_not_block_if_a_checked_file_becomes_a_fifo() {
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(&root).unwrap();
    let path = root.join("entry.md");
    fs::write(&path, "note").unwrap();
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();

    let (checked_tx, checked_rx) = mpsc::channel();
    let (open_tx, open_rx) = mpsc::channel();
    let (reply, result) = mpsc::channel();
    let worker_path = path.clone();
    let worker = thread::spawn(move || {
        let opened = open_regular_file_with(&worker_path, Some(&root), || {
            checked_tx
                .send(())
                .expect("report the completed type check");
            let _ = open_rx.recv();
        });
        let _ = reply.send(opened);
    });
    checked_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the file type was checked before open");
    fs::remove_file(&path).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
    open_tx.send(()).expect("allow the raced open");

    let opened_without_waiting = result.recv_timeout(Duration::from_secs(5));
    let returned_before_deadline = opened_without_waiting.is_ok();
    if !returned_before_deadline {
        // Pair with a blocking FIFO open so a missing O_NONBLOCK cannot strand this test.
        drop(OpenOptions::new().write(true).open(&path).unwrap());
    }
    let opened = match opened_without_waiting {
        Ok(opened) => opened,
        Err(_) => result
            .recv_timeout(Duration::from_secs(1))
            .expect("the replaced FIFO open returned"),
    };
    worker.join().unwrap();

    assert!(
        returned_before_deadline,
        "opening a raced FIFO must be nonblocking"
    );
    assert!(matches!(
        opened,
        Err(error) if error.kind() == io::ErrorKind::InvalidInput
    ));
}

#[cfg(unix)]
#[test]
fn rooted_read_does_not_follow_a_parent_replaced_with_a_symlink_after_check() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    let parent = root.join("group");
    let outside = dir.path().join("outside");
    fs::create_dir_all(&parent).unwrap();
    fs::create_dir(&outside).unwrap();
    let note = parent.join("entry.md");
    fs::write(&note, "inside bytes").unwrap();
    fs::write(outside.join("entry.md"), "outside bytes").unwrap();

    let opened = open_regular_file_with(&note, Some(&root), || {
        fs::remove_dir_all(&parent).unwrap();
        create_test_dir_symlink(&outside, &parent).unwrap();
    });

    assert!(
        opened.is_err(),
        "a rooted read must reject a parent replaced with a symlink without returning outside bytes"
    );
}

#[cfg(unix)]
#[test]
fn rooted_read_does_not_follow_a_note_replaced_with_a_symlink_after_check() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(&root).unwrap();
    let note = root.join("entry.md");
    let outside = dir.path().join("outside.md");
    fs::write(&note, "inside bytes").unwrap();
    fs::write(&outside, "outside bytes").unwrap();

    let opened = open_regular_file_with(&note, Some(&root), || {
        fs::remove_file(&note).unwrap();
        create_test_file_symlink(&outside, &note).unwrap();
    });

    assert!(
        opened.is_err(),
        "a rooted read must reject a note replaced with a symlink without returning outside bytes"
    );
}

#[cfg(any(unix, windows))]
#[test]
fn read_refuses_a_note_replaced_with_a_symlink_after_the_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    fs::create_dir(&root).unwrap();
    let note = root.join("entry.md");
    let outside = dir.path().join("outside.md");
    fs::write(&note, "inside").unwrap();
    fs::write(&outside, "outside bytes").unwrap();
    let vault = Vault::open(&root).unwrap();

    fs::remove_file(&note).unwrap();
    if !symlink_succeeded_or_is_unavailable(create_test_file_symlink(&outside, &note)) {
        return;
    }

    assert!(
        vault.read_note("entry.md").is_err(),
        "the read must fail without returning outside bytes"
    );
}

#[cfg(any(unix, windows))]
#[test]
fn read_refuses_a_parent_replaced_with_a_symlink_after_the_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    let parent = root.join("group");
    let outside = dir.path().join("outside");
    fs::create_dir_all(&parent).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(parent.join("entry.md"), "inside").unwrap();
    fs::write(outside.join("entry.md"), "outside bytes").unwrap();
    let vault = Vault::open(&root).unwrap();

    fs::remove_dir_all(&parent).unwrap();
    if !symlink_succeeded_or_is_unavailable(create_test_dir_symlink(&outside, &parent)) {
        return;
    }

    assert!(
        vault.read_note("group/entry.md").is_err(),
        "the read must fail without returning outside bytes"
    );
}

#[cfg(windows)]
#[test]
fn windows_read_refuses_a_parent_replaced_with_a_junction_after_the_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    let parent = root.join("group");
    let outside = dir.path().join("outside");
    fs::create_dir_all(&parent).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(parent.join("entry.md"), "inside").unwrap();
    fs::write(outside.join("entry.md"), "outside bytes").unwrap();
    let vault = Vault::open(&root).unwrap();

    fs::remove_dir_all(&parent).unwrap();
    // Unlike a symlink, a junction needs no privilege.
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&parent)
        .arg(&outside)
        .status()
        .unwrap();
    assert!(status.success());

    assert!(vault.read_note("group/entry.md").is_err());
}

/// Stands in for a cloud file: a reparse point that is not a name surrogate. No filter
/// owns this tag, so only a normal open reports that nothing can serve it.
#[cfg(windows)]
#[test]
fn windows_read_of_a_non_link_reparse_point_uses_a_normal_open() {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            device: *mut c_void,
            code: u32,
            input: *const c_void,
            input_size: u32,
            output: *mut c_void,
            output_size: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
    }
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const ERROR_CANT_ACCESS_FILE: i32 = 1920;
    // REPARSE_GUID_DATA_BUFFER: tag, data length, reserved, GUID, four data bytes.
    #[repr(C)]
    struct ReparseData(u32, u16, u16, [u32; 4], [u8; 4]);

    let dir = tempfile::tempdir().unwrap();
    let note = dir.path().join("entry.md");
    fs::write(&note, "stub bytes").unwrap();
    let data = ReparseData(0x0000_0042, 4, 0, [1, 2, 3, 4], [0; 4]);
    let file = OpenOptions::new().write(true).open(&note).unwrap();
    let mut returned = 0;
    let set = unsafe {
        DeviceIoControl(
            file.as_raw_handle().cast(),
            FSCTL_SET_REPARSE_POINT,
            (&raw const data).cast(),
            size_of::<ReparseData>() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(set, 0, "{}", io::Error::last_os_error());
    drop(file);

    let error = open_regular_file(&note, Some(dir.path())).unwrap_err();

    assert_eq!(error.raw_os_error(), Some(ERROR_CANT_ACCESS_FILE));
}

#[cfg(any(unix, windows))]
#[test]
fn read_allows_a_symlinked_vault_root() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    let alias = dir.path().join("vault-alias");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("entry.md"), "inside").unwrap();
    if !symlink_succeeded_or_is_unavailable(create_test_dir_symlink(&root, &alias)) {
        return;
    }

    let vault = Vault::open(alias).unwrap();

    assert_eq!(vault.read_note("entry.md").unwrap().text(), Some("inside"));
}

#[test]
fn reads_return_a_revision_of_the_exact_bytes() {
    let dir = sample();
    let v = Vault::open(dir.path()).unwrap();
    let f = v.read_note("A note.md").unwrap();
    assert_eq!(f.text(), Some("# A"));
    assert_eq!(f.revision.size, 3);
    assert_eq!(f.revision.hash, blake3::hash(b"# A").to_hex().to_string());
    assert!(matches!(
        v.read_note("Group/diagram.png"),
        Err(Error::NotANote(_))
    ));
}

#[test]
fn bounded_note_read_refuses_an_oversized_file_without_truncating_it() {
    let dir = sample();
    let path = dir.path().join("A note.md");
    fs::write(&path, b"123456").unwrap();
    let v = Vault::open(dir.path()).unwrap();

    let error = v.read_note_with_max_size("A note.md", Some(5)).unwrap_err();

    assert!(matches!(
        error,
        Error::Io { source, .. } if source.kind() == io::ErrorKind::InvalidData
    ));
    assert_eq!(fs::read(path).unwrap(), b"123456");
    assert!(v.diagnostics().iter().all(|diagnostic| {
        !(diagnostic.path == "A note.md" && diagnostic.kind == DiagnosticKind::UnreadableFile)
    }));
}

#[test]
fn save_is_compare_and_swap() {
    let dir = sample();
    let v = Vault::open(dir.path()).unwrap();
    let base = v.read_note("A note.md").unwrap().revision;

    let SaveOutcome::Saved { revision: r1 } = v.save_note("A note.md", "# A\nmore", &base).unwrap()
    else {
        panic!("expected a save");
    };
    assert_eq!(
        fs::read_to_string(dir.path().join("A note.md")).unwrap(),
        "# A\nmore"
    );

    // A save based on the old revision is now a conflict and writes nothing.
    let out = v.save_note("A note.md", "stale edit", &base).unwrap();
    assert_eq!(out, SaveOutcome::Conflict { disk: r1.clone() });
    assert_eq!(
        fs::read_to_string(dir.path().join("A note.md")).unwrap(),
        "# A\nmore"
    );

    // An external change is caught the same way.
    fs::write(dir.path().join("A note.md"), "changed elsewhere").unwrap();
    assert!(matches!(
        v.save_note("A note.md", "mine", &r1).unwrap(),
        SaveOutcome::Conflict { .. }
    ));

    // No temporary files are left behind.
    let leftovers: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty());
}

#[test]
fn saving_unchanged_text_does_not_touch_the_file() {
    let dir = sample();
    let v = Vault::open(dir.path()).unwrap();
    let path = dir.path().join("A note.md");
    let before = fs::metadata(&path).unwrap().modified().unwrap();
    let base = v.read_note("A note.md").unwrap().revision;
    assert!(matches!(
        v.save_note("A note.md", "# A", &base).unwrap(),
        SaveOutcome::Saved { .. }
    ));
    assert_eq!(before, fs::metadata(&path).unwrap().modified().unwrap());
}

#[test]
fn non_utf8_notes_render_lossy_and_are_reported() {
    let dir = sample();
    fs::write(dir.path().join("latin1.md"), b"caf\xe9").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let r = v.render_note("latin1.md").unwrap();
    assert!(r.lossy);
    assert!(r.html.contains('\u{fffd}'));
    assert!(
        v.diagnostics()
            .iter()
            .any(|i| i.path == "latin1.md" && i.kind == DiagnosticKind::NotUtf8)
    );
}

#[test]
fn rendering_does_not_change_the_file() {
    let dir = sample();
    let path = dir.path().join("b note.md");
    let before = fs::metadata(&path).unwrap().modified().unwrap();
    let v = Vault::open(dir.path()).unwrap();
    v.render_note("b note.md").unwrap();
    assert_eq!(before, fs::metadata(&path).unwrap().modified().unwrap());
}

#[cfg(unix)]
#[test]
fn unreadable_notes_are_reported() {
    use std::os::unix::fs::PermissionsExt;
    let dir = sample();
    let path = dir.path().join("A note.md");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let held = File::open(&path).is_err();
    let result = v.read_note("A note.md");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    if held {
        assert!(matches!(result, Err(Error::Io { .. })));
        assert!(
            v.diagnostics()
                .iter()
                .any(|i| i.path == "A note.md" && i.kind == DiagnosticKind::UnreadableFile)
        );
    }
}

#[cfg(unix)]
#[test]
fn a_note_this_user_cannot_write_is_refused_although_others_can() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root may write any file, whatever its mode");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Alpha.md");
    fs::write(&path, "entry\n").unwrap();
    // The owner may not write, the group may: the mode alone does not look read-only.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o464)).unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let base = vault.read_note("Alpha.md").unwrap().revision;

    let error = vault
        .save_note("Alpha.md", "changed\n", &base)
        .expect_err("a note this user cannot write must not be replaced");

    assert_eq!(error.code(), "read_only_file", "{error}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "entry\n");
}

#[cfg(target_os = "macos")]
#[test]
fn a_rewrite_keeps_extended_attributes_and_the_creation_date() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry.md");
    fs::write(&path, "old").unwrap();
    let set = std::process::Command::new("/usr/bin/xattr")
        .args(["-w", "user.tag", "kept"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(set.success());
    let created = fs::metadata(&path).unwrap().created().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let hash = read_file_bounded_in_root(&path, None, None)
        .unwrap()
        .revision
        .hash;
    assert_eq!(write_atomic(&path, b"new", &hash).unwrap(), None);
    let tag = std::process::Command::new("/usr/bin/xattr")
        .args(["-p", "user.tag"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&tag.stdout).trim(), "kept");
    assert_eq!(fs::metadata(&path).unwrap().created().unwrap(), created);
}
