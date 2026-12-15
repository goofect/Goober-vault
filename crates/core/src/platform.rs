//! Platform flags for cloud-provider placeholders: whether the OS reports that a file's
//! contents are evicted. No dependency on any other module, so the storage, vault and
//! note layers can all use it.

#[cfg(any(target_os = "macos", test))]
pub(crate) const MACOS_SF_DATALESS: u32 = 0x4000_0000;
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
