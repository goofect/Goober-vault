//! Platform flags for cloud-provider placeholders: whether the OS reports that a file's
//! contents are evicted. No dependency on any other module, so the storage, vault and
//! note layers can all use it.

#[cfg(any(target_os = "macos", test))]
pub(crate) const MACOS_SF_DATALESS: u32 = 0x4000_0000;
/// Reads a file on the calling thread without downloading it if it has been evicted.
pub(crate) fn read_local(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    allow_downloads(false);
    let bytes = std::fs::read(path);
    #[cfg(target_os = "macos")]
    {
        // IOPOL_MATERIALIZE_DATALESS_FILES_DEFAULT: the thread decides nothing again.
        unsafe extern "C" {
            fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
        }
        // SAFETY: as in `allow_downloads`.
        unsafe { setiopolicy_np(3, 1, 0) };
    }
    bytes
}

/// Sets whether reads on this thread may download a file macOS has evicted (REQ-STO-24).
/// When they may not, such a read fails with `EDEADLK` instead.
pub(crate) fn allow_downloads(allow: bool) {
    #[cfg(target_os = "macos")]
    {
        // <sys/resource.h>: IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD,
        // and IOPOL_MATERIALIZE_DATALESS_FILES_OFF and _ON.
        unsafe extern "C" {
            fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
        }
        // SAFETY: three integers in, a status out. A refusal leaves downloading as it was.
        unsafe { setiopolicy_np(3, 1, if allow { 2 } else { 1 }) };
    }
    let _ = allow;
}

/// Whether a read failed only because the file is in the cloud and was not to be downloaded.
pub(crate) fn refused_download(error: &std::io::Error) -> bool {
    #[cfg(target_os = "macos")]
    return error.raw_os_error() == Some(libc::EDEADLK);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = error;
        false
    }
}

#[cfg(any(windows, test))]
pub(crate) const WINDOWS_UNAVAILABLE_ATTRIBUTES: u32 = 0x0000_1000 | 0x0004_0000 | 0x0040_0000;

#[cfg(any(target_os = "macos", test))]
pub(crate) fn macos_content_unavailable(flags: u32) -> bool {
    flags & MACOS_SF_DATALESS != 0
}

#[cfg(any(windows, test))]
pub(crate) fn windows_content_unavailable(attributes: u32) -> bool {
    attributes & WINDOWS_UNAVAILABLE_ATTRIBUTES != 0
}
