use std::fs::File;
use std::io;

pub(crate) struct LockedFile {
    file: File,
    #[cfg(windows)]
    overlapped: Overlapped,
}

impl LockedFile {
    pub(crate) fn file(&self) -> &File {
        &self.file
    }
}

pub(crate) fn lock(file: File) -> io::Result<LockedFile> {
    #[cfg(windows)]
    {
        let mut overlapped = Overlapped::new();
        lock_windows(&file, &mut overlapped, false)?;
        Ok(LockedFile { file, overlapped })
    }
    #[cfg(not(windows))]
    {
        file.lock()?;
        Ok(LockedFile { file })
    }
}

pub(crate) fn try_lock(file: File) -> std::result::Result<LockedFile, std::fs::TryLockError> {
    #[cfg(windows)]
    {
        let mut overlapped = Overlapped::new();
        lock_windows(&file, &mut overlapped, true).map_err(|error| {
            if error.raw_os_error() == Some(33) {
                std::fs::TryLockError::WouldBlock
            } else {
                std::fs::TryLockError::Error(error)
            }
        })?;
        Ok(LockedFile { file, overlapped })
    }
    #[cfg(not(windows))]
    {
        file.try_lock()?;
        Ok(LockedFile { file })
    }
}

impl Drop for LockedFile {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: this handle and OVERLAPPED identify the live range lock.
            unsafe {
                let _ = UnlockFileEx(
                    self.file.as_raw_handle().cast(),
                    0,
                    1,
                    0,
                    &mut self.overlapped,
                );
            }
        }
        #[cfg(not(windows))]
        {
            let _ = self.file.unlock();
        }
    }
}

/// The number the file system gives this file. A copy gets another one.
pub(crate) fn file_number(file: &File) -> io::Result<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(file.metadata()?.ino())
    }
    #[cfg(windows)]
    {
        Ok(windows_file_id(file)?.1)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "file identity checks are unavailable on this platform",
        ))
    }
}

pub(crate) fn same_file(left: &File, right: &File) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let left_metadata = left.metadata()?;
        let right_metadata = right.metadata()?;
        Ok(left_metadata.dev() == right_metadata.dev()
            && left_metadata.ino() == right_metadata.ino())
    }
    #[cfg(windows)]
    {
        Ok(windows_file_id(left)? == windows_file_id(right)?)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (left, right);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "file identity checks are unavailable on this platform",
        ))
    }
}

#[cfg(windows)]
#[repr(C)]
struct Overlapped {
    _internal: usize,
    _internal_high: usize,
    _offset: u32,
    _offset_high: u32,
    _event: usize,
}

#[cfg(windows)]
impl Overlapped {
    fn new() -> Self {
        Self {
            _internal: 0,
            _internal_high: 0,
            _offset: 0,
            // Lock a byte far beyond any practical note or device-state file contents.
            _offset_high: 1 << 28,
            _event: 0,
        }
    }
}

#[cfg(windows)]
fn lock_windows(file: &File, overlapped: &mut Overlapped, try_only: bool) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;

    const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x0000_0001;
    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;
    let flags = LOCKFILE_EXCLUSIVE_LOCK
        | if try_only {
            LOCKFILE_FAIL_IMMEDIATELY
        } else {
            0
        };
    // SAFETY: the handle is live and OVERLAPPED describes a one-byte range.
    if unsafe { LockFileEx(file.as_raw_handle().cast(), flags, 0, 1, 0, overlapped) } == 0 {
        let error = io::Error::last_os_error();
        return Err(match error.raw_os_error() {
            Some(5) => io::Error::new(io::ErrorKind::PermissionDenied, error),
            Some(1 | 50 | 87) => io::Error::new(io::ErrorKind::Unsupported, error),
            _ => error,
        });
    }
    Ok(())
}

/// The volume and file numbers Windows gives an open file. `std` has no stable way to read them.
#[cfg(windows)]
pub fn windows_file_id(file: &File) -> io::Result<(u32, u64)> {
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[repr(C)]
    struct ByHandleFileInformation {
        attributes: u32,
        creation_time: FileTime,
        last_access_time: FileTime,
        last_write_time: FileTime,
        volume_serial_number: u32,
        file_size_high: u32,
        file_size_low: u32,
        number_of_links: u32,
        file_index_high: u32,
        file_index_low: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(
            file: *mut std::ffi::c_void,
            information: *mut ByHandleFileInformation,
        ) -> i32;
    }

    let mut information = std::mem::MaybeUninit::<ByHandleFileInformation>::uninit();
    // SAFETY: the handle is live, and the API fills the supplied structure on success.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle().cast(), information.as_mut_ptr()) }
        == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: GetFileInformationByHandle returned success and initialized the structure.
    let information = unsafe { information.assume_init() };
    Ok((
        information.volume_serial_number,
        (u64::from(information.file_index_high) << 32) | u64::from(information.file_index_low),
    ))
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LockFileEx(
        file: *mut std::ffi::c_void,
        flags: u32,
        reserved: u32,
        bytes_low: u32,
        bytes_high: u32,
        overlapped: *mut Overlapped,
    ) -> i32;
    fn UnlockFileEx(
        file: *mut std::ffi::c_void,
        reserved: u32,
        bytes_low: u32,
        bytes_high: u32,
        overlapped: *mut Overlapped,
    ) -> i32;
}
