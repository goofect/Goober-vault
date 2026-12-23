//! The Windows handles behind `note_fs`: a parent folder is held open and checked.

use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::io;
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;
use std::ptr;

type Handle = *mut c_void;

const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_READ_DATA: u32 = 0x0000_0001;
const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
const FILE_TRAVERSE: u32 = 0x0000_0020;
const FILE_WRITE_DATA: u32 = 0x0000_0002;
const DELETE: u32 = 0x0001_0000;
const SYNCHRONIZE: u32 = 0x0010_0000;
const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x0000_0007;
const OPEN_EXISTING: u32 = 3;
const FILE_OPEN: u32 = 1;
const FILE_CREATE: u32 = 2;
const FILE_NON_DIRECTORY_FILE: u32 = 0x0000_0040;
const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;
const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;
const FILE_ID_INFO_CLASS: i32 = 18;
const FILE_RENAME_INFO_CLASS: i32 = 3;
const FILE_DISPOSITION_INFO_CLASS: i32 = 4;

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root_directory: Handle,
    object_name: *mut UnicodeString,
    attributes: u32,
    security_descriptor: *mut c_void,
    security_quality_of_service: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
union IoStatus {
    status: i32,
    pointer: *mut c_void,
}

#[repr(C)]
struct IoStatusBlock {
    status: IoStatus,
    information: usize,
}

#[repr(C)]
struct FileRenameInfo {
    replace_if_exists: u8,
    root_directory: Handle,
    file_name_length: u32,
    file_name: [u16; 1],
}

#[repr(C)]
struct FileDispositionInfo {
    delete_file: u8,
}

#[repr(C)]
struct FileIdInfo {
    volume_serial_number: u64,
    file_id: [u8; 16],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        file_name: *const u16,
        desired_access: u32,
        share_mode: u32,
        security_attributes: *const c_void,
        creation_disposition: u32,
        flags_and_attributes: u32,
        template_file: Handle,
    ) -> Handle;
    fn GetFileInformationByHandleEx(
        file: Handle,
        information_class: i32,
        information: *mut c_void,
        size: u32,
    ) -> i32;
    fn SetFileInformationByHandle(
        file: Handle,
        information_class: i32,
        information: *const c_void,
        size: u32,
    ) -> i32;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtCreateFile(
        file: *mut Handle,
        desired_access: u32,
        object_attributes: *const ObjectAttributes,
        io_status_block: *mut IoStatusBlock,
        allocation_size: *const i64,
        file_attributes: u32,
        share_access: u32,
        create_disposition: u32,
        create_options: u32,
        ea_buffer: *const c_void,
        ea_length: u32,
    ) -> i32;
    fn RtlNtStatusToDosError(status: i32) -> u32;
}

pub(super) fn open_root(path: &Path) -> io::Result<File> {
    let mut wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
    wide.push(0);
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES | FILE_TRAVERSE | SYNCHRONIZE,
            FILE_SHARE_READ_WRITE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    if handle == -1isize as Handle {
        return Err(io::Error::last_os_error());
    }
    let directory = unsafe { File::from_raw_handle(handle) };
    ensure_directory(&directory)?;
    Ok(directory)
}

pub(super) fn open_directory_at(parent: &File, name: &OsStr) -> io::Result<File> {
    let directory = open_relative(parent, name, true, false)?;
    ensure_directory(&directory)?;
    Ok(directory)
}

pub(super) fn create_temporary(parent: &File, name: &OsStr) -> io::Result<File> {
    open_relative(parent, name, false, false)
}

pub(super) fn open_file_for_read_at(parent: &File, name: &OsStr) -> io::Result<File> {
    open_relative(parent, name, false, true)
}

fn open_relative(
    parent: &File,
    name: &OsStr,
    directory: bool,
    read_only: bool,
) -> io::Result<File> {
    let mut wide = name.encode_wide().collect::<Vec<_>>();
    let name_bytes = wide
        .len()
        .checked_mul(size_of::<u16>())
        .filter(|length| *length <= u16::MAX as usize)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path component too long"))?;
    if wide.is_empty() || wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path component is empty or contains a null",
        ));
    }
    let mut name = UnicodeString {
        length: name_bytes as u16,
        maximum_length: name_bytes as u16,
        buffer: wide.as_mut_ptr(),
    };
    let attributes = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        root_directory: parent.as_raw_handle() as Handle,
        object_name: &mut name,
        attributes: OBJ_CASE_INSENSITIVE,
        security_descriptor: ptr::null_mut(),
        security_quality_of_service: ptr::null_mut(),
    };
    let mut status_block = IoStatusBlock {
        status: IoStatus { status: 0 },
        information: 0,
    };
    let mut handle = ptr::null_mut();
    let (access, disposition, options, file_attributes) = if directory {
        (
            FILE_READ_ATTRIBUTES | FILE_TRAVERSE | SYNCHRONIZE,
            FILE_OPEN,
            FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            0,
        )
    } else if read_only {
        (
            FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            0,
        )
    } else {
        (
            FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | DELETE | SYNCHRONIZE,
            FILE_CREATE,
            FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            FILE_ATTRIBUTE_NORMAL,
        )
    };
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &attributes,
            &mut status_block,
            ptr::null(),
            file_attributes,
            FILE_SHARE_READ_WRITE_DELETE,
            disposition,
            options,
            ptr::null(),
            0,
        )
    };
    if status < 0 {
        let error = unsafe { RtlNtStatusToDosError(status) };
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    Ok(unsafe { File::from_raw_handle(handle) })
}

fn ensure_directory(file: &File) -> io::Result<()> {
    let metadata = file.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "note parent is not a normal directory",
        ));
    }
    Ok(())
}

pub(super) fn same_directory(left: &File, right: &File) -> io::Result<bool> {
    fn identity(file: &File) -> io::Result<(u64, [u8; 16])> {
        let mut info = FileIdInfo {
            volume_serial_number: 0,
            file_id: [0; 16],
        };
        let succeeded = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle() as Handle,
                FILE_ID_INFO_CLASS,
                (&mut info as *mut FileIdInfo).cast(),
                size_of::<FileIdInfo>() as u32,
            )
        };
        if succeeded == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok((info.volume_serial_number, info.file_id))
        }
    }

    Ok(identity(left)? == identity(right)?)
}

pub(super) fn move_temporary_into_place(
    parent: &File,
    note: &str,
    temporary_file: &File,
) -> io::Result<()> {
    let name = Path::new(note)
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "note has no file name"))?;
    let wide = name.encode_wide().collect::<Vec<_>>();
    let name_bytes = wide
        .len()
        .checked_mul(size_of::<u16>())
        .filter(|length| *length <= u32::MAX as usize)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path component too long"))?;
    let name_offset = offset_of!(FileRenameInfo, file_name);
    let size = name_offset
        .checked_add(name_bytes)
        .filter(|size| *size <= u32::MAX as usize)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path component too long"))?;
    let words = size.div_ceil(size_of::<usize>());
    let mut buffer = vec![0usize; words];
    let info = buffer.as_mut_ptr().cast::<FileRenameInfo>();
    unsafe {
        ptr::addr_of_mut!((*info).replace_if_exists).write(0);
        ptr::addr_of_mut!((*info).root_directory).write(parent.as_raw_handle() as Handle);
        ptr::addr_of_mut!((*info).file_name_length).write(name_bytes as u32);
        ptr::copy_nonoverlapping(
            wide.as_ptr(),
            buffer
                .as_mut_ptr()
                .cast::<u8>()
                .add(name_offset)
                .cast::<u16>(),
            wide.len(),
        );
    }
    let succeeded = unsafe {
        SetFileInformationByHandle(
            temporary_file.as_raw_handle() as Handle,
            FILE_RENAME_INFO_CLASS,
            info.cast(),
            size as u32,
        )
    };
    if succeeded == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(super) fn remove_temporary(file: &File) -> io::Result<()> {
    let disposition = FileDispositionInfo { delete_file: 1 };
    let succeeded = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle() as Handle,
            FILE_DISPOSITION_INFO_CLASS,
            (&disposition as *const FileDispositionInfo).cast(),
            size_of::<FileDispositionInfo>() as u32,
        )
    };
    if succeeded == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
