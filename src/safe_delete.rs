//! Handle-relative Windows file and directory deletion, closing TOCTOU junction races.

use crate::analyze::to_win_wide;
use crate::util::{self, CleanStats};
use std::mem::{MaybeUninit, offset_of, size_of, size_of_val};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DELETE_ON_CLOSE, FILE_NON_DIRECTORY_FILE, FILE_OPEN_FOR_BACKUP_INTENT,
    FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile, NtOpenFile,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_DELETE_PENDING, ERROR_DIR_NOT_EMPTY,
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES,
    ERROR_NOT_SUPPORTED, ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, OBJ_DONT_REPARSE, RtlNtStatusToDosError, STATUS_DELETE_PENDING,
    STATUS_PENDING, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
    FILE_ATTRIBUTE_TEMPORARY, FILE_BASIC_INFO, FILE_DISPOSITION_FLAG_DELETE,
    FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_BOTH_DIR_INFO, FILE_LIST_DIRECTORY, FILE_NAME_NORMALIZED,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO,
    FILE_WRITE_ATTRIBUTES, FileAttributeTagInfo, FileBasicInfo, FileDispositionInfo,
    FileDispositionInfoEx, FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo,
    FileStandardInfo, GetFileInformationByHandleEx, GetFinalPathNameByHandleW, OPEN_EXISTING,
    SYNCHRONIZE, SetFileInformationByHandle, VOLUME_NAME_DOS,
};
use windows_sys::Win32::System::IO::{IO_STATUS_BLOCK, IO_STATUS_BLOCK_0};

const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
const NT_OPEN_OPTIONS: u32 = FILE_OPEN_REPARSE_POINT | FILE_OPEN_FOR_BACKUP_INTENT;
const REPARSE_TAG_NAME_SURROGATE: u32 = 0x2000_0000;
const DIR_BUF_BYTES: usize = 16 * 1024;
const MAX_RETRIES: usize = 50;

/// Policy deciding whether an opened reparse point is deleted as a leaf or recursed into.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkPolicy {
    /// Treat every reparse point as a leaf (matches `util::is_reparse_or_symlink`).
    AllReparsePoints,
    /// Treat only name-surrogate reparse points as links, recursing into non-surrogate
    /// reparse points like OneDrive cloud placeholders (matches `util::is_link`).
    NameSurrogatesOnly,
}

impl LinkPolicy {
    fn is_leaf_link(self, attrs: u32, reparse_tag: u32) -> bool {
        if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0 {
            return false;
        }
        match self {
            Self::AllReparsePoints => true,
            Self::NameSurrogatesOnly => (reparse_tag & REPARSE_TAG_NAME_SURROGATE) != 0,
        }
    }
}

struct Handle(HANDLE);

impl Handle {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: `self.0` is an owned, open Win32/NT handle.
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// Keeps a folder's path pointing at the same folder while held.
///
/// The folder is open without `FILE_SHARE_DELETE`, so neither it nor an ancestor can be renamed. The
/// hidden guard file inside stops it being turned into a junction in place, which Windows allows
/// only for empty folders.
pub(crate) struct ParentLock {
    _guard_file: Option<Handle>,
    _dir: Handle,
}

#[repr(C, align(8))]
struct DirBuf([MaybeUninit<u8>; DIR_BUF_BYTES]);

fn open_start_entry(path: &Path, access: u32, share: u32, flags: u32) -> Result<Handle, u32> {
    let wide = to_win_wide(path);
    // SAFETY: `wide` is NUL-terminated; all optional pointers are null.
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            access,
            share,
            ptr::null(),
            OPEN_EXISTING,
            flags,
            ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        // SAFETY: `CreateFileW` just failed on this thread.
        Err(unsafe { GetLastError() })
    } else {
        Ok(Handle(h))
    }
}

fn final_path_by_handle(handle: &Handle) -> Option<String> {
    let mut buf = vec![0u16; 260];
    loop {
        let cap = u32::try_from(buf.len()).ok()?;
        // SAFETY: `handle` is valid and `buf` has `cap` writable UTF-16 code units.
        let len = unsafe {
            GetFinalPathNameByHandleW(
                handle.raw(),
                buf.as_mut_ptr(),
                cap,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        };
        if len == 0 {
            return None;
        }
        let len = len as usize;
        if len < buf.len() {
            return Some(util::strip_win_verbatim(&String::from_utf16_lossy(
                &buf[..len],
            )));
        }
        buf.resize(len, 0);
    }
}

fn nt_open_raw(root: HANDLE, name: &[u16], access: u32, attributes: u32) -> Result<Handle, u32> {
    static EMPTY: [u16; 1] = [0];
    let byte_len = name
        .len()
        .checked_mul(size_of::<u16>())
        .and_then(|n| u16::try_from(n).ok())
        .ok_or(ERROR_INVALID_PARAMETER)?;
    let unicode = UNICODE_STRING {
        Length: byte_len,
        MaximumLength: byte_len,
        Buffer: if name.is_empty() {
            EMPTY.as_ptr().cast_mut()
        } else {
            name.as_ptr().cast_mut()
        },
    };
    let object_attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: root,
        ObjectName: &raw const unicode,
        Attributes: attributes,
        SecurityDescriptor: ptr::null(),
        SecurityQualityOfService: ptr::null(),
    };
    // Only listing needs synchronous I/O. Asking for SYNCHRONIZE elsewhere would fail on files we may
    // delete only because we control their folder.
    let sync = if access & SYNCHRONIZE != 0 {
        FILE_SYNCHRONOUS_IO_NONALERT
    } else {
        0
    };
    let mut handle: HANDLE = ptr::null_mut();
    let mut io_status = IO_STATUS_BLOCK {
        Anonymous: IO_STATUS_BLOCK_0 {
            Status: STATUS_PENDING,
        },
        Information: 0,
    };
    // SAFETY: `object_attributes` and `unicode` remain valid for the duration of `NtOpenFile`;
    // `root` is a valid open handle, and `handle`/`io_status` are writable stack locals.
    let status = unsafe {
        NtOpenFile(
            &mut handle,
            access,
            &raw const object_attributes,
            &mut io_status,
            SHARE_ALL,
            NT_OPEN_OPTIONS | sync,
        )
    };
    if status >= 0 {
        Ok(Handle(handle))
    } else if status == STATUS_DELETE_PENDING {
        // `RtlNtStatusToDosError` maps `STATUS_DELETE_PENDING` to `ERROR_ACCESS_DENIED`.
        Err(ERROR_DELETE_PENDING)
    } else {
        // SAFETY: `RtlNtStatusToDosError` is a pure status-code mapping function.
        Err(unsafe { RtlNtStatusToDosError(status) })
    }
}

/// Open `name` relative to `parent` without following reparse points and preserving exact case.
fn nt_open_relative(parent: &Handle, name: &[u16], access: u32) -> Result<Handle, u32> {
    // Match std: no `OBJ_CASE_INSENSITIVE` (names come from enumeration, preserving case-sensitive
    // dirs), and fall back to `0` if this Windows build rejects `OBJ_DONT_REPARSE`.
    static OBJ_ATTRS: AtomicU32 = AtomicU32::new(OBJ_DONT_REPARSE);

    let attrs = OBJ_ATTRS.load(Ordering::Relaxed);
    match nt_open_raw(parent.raw(), name, access, attrs) {
        Err(ERROR_INVALID_PARAMETER) if attrs == OBJ_DONT_REPARSE => {
            OBJ_ATTRS.store(0, Ordering::Relaxed);
            nt_open_raw(parent.raw(), name, access, 0)
        }
        res => res,
    }
}

/// Create a hidden file in `dir` that nobody else can move or delete, and that goes away on close.
fn create_guard_file(dir: &Handle) -> Result<Handle, u32> {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let name: Vec<u16> = format!(
        ".cleania-{}-{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
    .encode_utf16()
    .collect();
    let byte_len = size_of_val(name.as_slice()) as u16;
    let unicode = UNICODE_STRING {
        Length: byte_len,
        MaximumLength: byte_len,
        Buffer: name.as_ptr().cast_mut(),
    };
    let object_attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: dir.raw(),
        ObjectName: &raw const unicode,
        Attributes: 0,
        SecurityDescriptor: ptr::null(),
        SecurityQualityOfService: ptr::null(),
    };
    let mut handle: HANDLE = ptr::null_mut();
    let mut io_status = IO_STATUS_BLOCK {
        Anonymous: IO_STATUS_BLOCK_0 {
            Status: STATUS_PENDING,
        },
        Information: 0,
    };
    // SAFETY: `object_attributes`, `unicode` and `name` outlive the call, `dir` is an open handle, and
    // `handle`/`io_status` are writable stack locals.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            DELETE,
            &raw const object_attributes,
            &mut io_status,
            ptr::null(),
            FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_TEMPORARY,
            0,
            FILE_CREATE,
            FILE_NON_DIRECTORY_FILE | FILE_DELETE_ON_CLOSE | FILE_OPEN_REPARSE_POINT,
            ptr::null(),
            0,
        )
    };
    if status >= 0 {
        Ok(Handle(handle))
    } else {
        // SAFETY: `RtlNtStatusToDosError` is a pure status-code mapping function.
        Err(unsafe { RtlNtStatusToDosError(status) })
    }
}

fn nt_open_self(handle: &Handle, access: u32) -> Result<Handle, u32> {
    nt_open_relative(handle, &[], access)
}

fn is_gone_error(err: u32) -> bool {
    matches!(
        err,
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_DELETE_PENDING
    )
}

fn query_attr_tag(handle: &Handle) -> Result<(u32, u32), u32> {
    let mut info = MaybeUninit::<FILE_ATTRIBUTE_TAG_INFO>::uninit();
    // SAFETY: `handle` is valid and `info` is writable for `size_of::<FILE_ATTRIBUTE_TAG_INFO>()`.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle.raw(),
            FileAttributeTagInfo,
            info.as_mut_ptr().cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    if ok != 0 {
        // SAFETY: `GetFileInformationByHandleEx` succeeded and initialized `info`.
        let info = unsafe { info.assume_init() };
        return Ok((info.FileAttributes, info.ReparseTag));
    }
    // SAFETY: `GetFileInformationByHandleEx` just failed on this thread.
    let err = unsafe { GetLastError() };
    if !matches!(
        err,
        ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED | ERROR_INVALID_FUNCTION
    ) {
        return Err(err);
    }

    let mut basic = MaybeUninit::<FILE_BASIC_INFO>::uninit();
    // SAFETY: `handle` is valid and `basic` is writable for `size_of::<FILE_BASIC_INFO>()`.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle.raw(),
            FileBasicInfo,
            basic.as_mut_ptr().cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    if ok == 0 {
        // SAFETY: `GetFileInformationByHandleEx` just failed on this thread.
        return Err(unsafe { GetLastError() });
    }
    // SAFETY: `GetFileInformationByHandleEx` succeeded and initialized `basic`.
    let attrs = unsafe { basic.assume_init() }.FileAttributes;
    // Fail closed if a reparse point exists on a filesystem that refused `FileAttributeTagInfo`.
    let tag = if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        REPARSE_TAG_NAME_SURROGATE
    } else {
        0
    };
    Ok((attrs, tag))
}

/// Logical size and number of hard links.
fn query_len_and_links(handle: &Handle) -> Option<(u64, u32)> {
    let mut info = MaybeUninit::<FILE_STANDARD_INFO>::uninit();
    // SAFETY: `handle` is valid and `info` is writable for `size_of::<FILE_STANDARD_INFO>()`.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle.raw(),
            FileStandardInfo,
            info.as_mut_ptr().cast(),
            size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    // SAFETY: `GetFileInformationByHandleEx` succeeded and initialized `info`.
    let info = unsafe { info.assume_init() };
    Some((
        u64::try_from(info.EndOfFile).unwrap_or(0),
        info.NumberOfLinks,
    ))
}

fn list_dir_names(dir: &Handle) -> Result<Vec<Box<[u16]>>, u32> {
    const DOT: u16 = b'.' as u16;
    const NAME_OFFSET: usize = offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);

    // SAFETY: `DirBuf` consists solely of `MaybeUninit<u8>`, which requires no initialization.
    let mut buf: Box<DirBuf> = unsafe { Box::<DirBuf>::new_uninit().assume_init() };
    let mut names = Vec::new();
    let mut restart = true;

    loop {
        let class = if restart {
            FileIdBothDirectoryRestartInfo
        } else {
            FileIdBothDirectoryInfo
        };
        restart = false;

        // SAFETY: `dir` is valid and `buf.0` is an 8-byte aligned writable buffer of `DIR_BUF_BYTES`.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                dir.raw(),
                class,
                buf.0.as_mut_ptr().cast(),
                DIR_BUF_BYTES as u32,
            )
        };
        if ok == 0 {
            // SAFETY: `GetFileInformationByHandleEx` just failed on this thread.
            let err = unsafe { GetLastError() };
            if err == ERROR_NO_MORE_FILES || (names.is_empty() && err == ERROR_FILE_NOT_FOUND) {
                break;
            }
            return Err(err);
        }

        let mut cursor = 0usize;
        while cursor + NAME_OFFSET <= DIR_BUF_BYTES {
            let entry_ptr = buf.0[cursor..].as_ptr().cast::<FILE_ID_BOTH_DIR_INFO>();
            // SAFETY: `cursor + NAME_OFFSET <= DIR_BUF_BYTES` guarantees the fixed header fields
            // are in bounds, and `read_unaligned` handles drivers that ignore 8-byte entry padding.
            let (next_entry, name_bytes) = unsafe {
                let next = (&raw const (*entry_ptr).NextEntryOffset).read_unaligned() as usize;
                let len = (&raw const (*entry_ptr).FileNameLength).read_unaligned() as usize;
                (next, len)
            };
            let name_end = cursor
                .saturating_add(NAME_OFFSET)
                .saturating_add(name_bytes);
            if name_bytes.is_multiple_of(size_of::<u16>()) && name_end <= DIR_BUF_BYTES {
                let units = name_bytes / size_of::<u16>();
                let mut name = Vec::with_capacity(units);
                // SAFETY: `name_end <= DIR_BUF_BYTES` keeps all `units` UTF-16 code units in bounds
                // of the initialized entry written by `GetFileInformationByHandleEx`.
                unsafe {
                    let name_ptr = (&raw const (*entry_ptr).FileName).cast::<u16>();
                    for i in 0..units {
                        name.push(name_ptr.add(i).read_unaligned());
                    }
                }
                if !matches!(name.as_slice(), [] | [DOT] | [DOT, DOT]) {
                    names.push(name.into_boxed_slice());
                }
            }
            if next_entry == 0 {
                break;
            }
            let Some(next_cursor) = cursor.checked_add(next_entry) else {
                break;
            };
            cursor = next_cursor;
        }
    }

    Ok(names)
}

fn set_attributes(handle: &Handle, attrs: u32) {
    let Ok(attr_handle) = nt_open_self(handle, FILE_WRITE_ATTRIBUTES) else {
        return;
    };
    let info = FILE_BASIC_INFO {
        CreationTime: 0,
        LastAccessTime: 0,
        LastWriteTime: 0,
        ChangeTime: 0,
        // `0` would mean "leave the attributes alone".
        FileAttributes: if attrs == 0 {
            FILE_ATTRIBUTE_NORMAL
        } else {
            attrs
        },
    };
    // SAFETY: `attr_handle` is valid and `info` is an initialized `FILE_BASIC_INFO`.
    unsafe {
        SetFileInformationByHandle(
            attr_handle.raw(),
            FileBasicInfo,
            (&raw const info).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        );
    }
}

fn try_set_delete_disposition(handle: &Handle, attrs: u32) -> Result<(), u32> {
    let ex = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    // SAFETY: `handle` is valid and `ex` is an initialized `FILE_DISPOSITION_INFO_EX`.
    let ok = unsafe {
        SetFileInformationByHandle(
            handle.raw(),
            FileDispositionInfoEx,
            (&raw const ex).cast(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    if ok != 0 {
        return Ok(());
    }
    // SAFETY: `SetFileInformationByHandle` just failed on this thread.
    let err = unsafe { GetLastError() };
    if !matches!(
        err,
        ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED | ERROR_INVALID_FUNCTION
    ) {
        return Err(err);
    }

    let readonly = (attrs & FILE_ATTRIBUTE_READONLY) != 0;
    if readonly {
        // All hard links share the attributes, and another link may be outside the cleaned folder.
        if query_len_and_links(handle).is_none_or(|(_, links)| links > 1) {
            return Err(ERROR_ACCESS_DENIED);
        }
        set_attributes(handle, attrs & !FILE_ATTRIBUTE_READONLY);
    }
    let basic = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: `handle` is valid and `basic` is an initialized `FILE_DISPOSITION_INFO`.
    let ok = unsafe {
        SetFileInformationByHandle(
            handle.raw(),
            FileDispositionInfo,
            (&raw const basic).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok != 0 {
        return Ok(());
    }
    // SAFETY: `SetFileInformationByHandle` just failed on this thread.
    let err = unsafe { GetLastError() };
    if readonly {
        set_attributes(handle, attrs);
    }
    Err(err)
}

fn retry_on_error<T>(retry_code: u32, mut f: impl FnMut() -> Result<T, u32>) -> Result<T, u32> {
    for _ in 0..MAX_RETRIES {
        match f() {
            Err(err) if err == retry_code => thread::yield_now(),
            res => return res,
        }
    }
    f()
}

fn delete_handle_with_retry(
    handle: Handle,
    attrs: u32,
    retry_code: Option<u32>,
) -> Result<(), u32> {
    match retry_code {
        Some(code) => retry_on_error(code, || try_set_delete_disposition(&handle, attrs)),
        None => try_set_delete_disposition(&handle, attrs),
    }
}

fn delete_dir_children(
    dir: &Handle,
    stats: &mut CleanStats,
    policy: LinkPolicy,
    after_list: &mut impl FnMut(),
) -> Result<bool, u32> {
    let names = list_dir_names(dir)?;
    after_list();
    let mut child_failed = false;
    for name in &names {
        if !delete_child(dir, name, stats, policy, after_list) {
            child_failed = true;
        }
    }
    Ok(child_failed)
}

fn delete_child(
    parent: &Handle,
    name: &[u16],
    stats: &mut CleanStats,
    policy: LinkPolicy,
    after_list: &mut impl FnMut(),
) -> bool {
    let handle = match nt_open_relative(parent, name, FILE_READ_ATTRIBUTES) {
        Ok(h) => h,
        Err(err) if is_gone_error(err) => return true,
        Err(_) => {
            stats.skipped += 1;
            return false;
        }
    };
    delete_opened_entry(handle, stats, policy, after_list)
}

fn delete_opened_entry(
    handle: Handle,
    stats: &mut CleanStats,
    policy: LinkPolicy,
    after_list: &mut impl FnMut(),
) -> bool {
    let Ok((attrs, reparse_tag)) = query_attr_tag(&handle) else {
        stats.skipped += 1;
        return false;
    };

    if policy.is_leaf_link(attrs, reparse_tag) {
        let del = match retry_on_error(ERROR_SHARING_VIOLATION, || nt_open_self(&handle, DELETE)) {
            Ok(h) => h,
            Err(err) if is_gone_error(err) => return true,
            Err(_) => {
                stats.skipped += 1;
                return false;
            }
        };
        drop(handle);
        if delete_handle_with_retry(del, attrs, Some(ERROR_SHARING_VIOLATION)).is_ok() {
            return true;
        }
        stats.skipped += 1;
        return false;
    }

    if (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 {
        let (list_handle, child_failed) = match nt_open_self(
            &handle,
            SYNCHRONIZE | FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES,
        ) {
            Ok(dir) => {
                drop(handle);
                let cf = delete_dir_children(&dir, stats, policy, after_list).unwrap_or(false);
                (dir, cf)
            }
            Err(_) => (handle, false),
        };
        let del = match nt_open_self(&list_handle, DELETE) {
            Ok(h) => h,
            Err(err) if is_gone_error(err) => return true,
            Err(_) => {
                if !child_failed {
                    stats.skipped += 1;
                }
                return false;
            }
        };
        drop(list_handle);
        let retry = (!child_failed).then_some(ERROR_DIR_NOT_EMPTY);
        if delete_handle_with_retry(del, attrs, retry).is_ok() {
            return true;
        }
        if !child_failed {
            stats.skipped += 1;
        }
        return false;
    }

    let file_len = query_len_and_links(&handle).map_or(0, |(len, _)| len);
    let del = match retry_on_error(ERROR_SHARING_VIOLATION, || nt_open_self(&handle, DELETE)) {
        Ok(h) => h,
        Err(err) if is_gone_error(err) => return true,
        Err(_) => {
            stats.skipped += 1;
            return false;
        }
    };
    drop(handle);
    if delete_handle_with_retry(del, attrs, Some(ERROR_SHARING_VIOLATION)).is_ok() {
        stats.freed += file_len;
        true
    } else {
        stats.skipped += 1;
        false
    }
}

fn delete_entry_inner(
    path: &Path,
    expected: &Path,
    stats: &mut CleanStats,
    policy: LinkPolicy,
    check_final: impl FnOnce(&str) -> Result<(), String>,
    after_list: &mut impl FnMut(),
) -> Result<bool, String> {
    let handle = open_start_entry(
        path,
        FILE_READ_ATTRIBUTES,
        SHARE_ALL,
        FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
    )
    .map_err(|err| {
        stats.skipped += 1;
        format!("cannot open {}: os error {err}", path.display())
    })?;

    let Some(final_path) = final_path_by_handle(&handle) else {
        stats.skipped += 1;
        return Err(format!("cannot resolve final path for {}", path.display()));
    };
    let expected_str = expected.to_string_lossy();
    if !util::win_paths_eq(&final_path, &expected_str) {
        stats.skipped += 1;
        return Err(format!(
            "refusing path mismatch ({} != {final_path})",
            expected.display()
        ));
    }
    if let Err(err) = check_final(&final_path) {
        stats.skipped += 1;
        return Err(err);
    }

    Ok(delete_opened_entry(handle, stats, policy, after_list))
}

pub(crate) fn delete_entry(path: &Path, stats: &mut CleanStats) -> bool {
    delete_entry_inner(
        path,
        path,
        stats,
        LinkPolicy::AllReparsePoints,
        |_| Ok(()),
        &mut || {},
    )
    .unwrap_or(false)
}

pub(crate) fn delete_entry_checked(
    path: &Path,
    expected: &Path,
    stats: &mut CleanStats,
    policy: LinkPolicy,
    check_final: impl FnOnce(&str) -> Result<(), String>,
) -> Result<bool, String> {
    delete_entry_inner(path, expected, stats, policy, check_final, &mut || {})
}

pub(crate) fn clean_dir_contents(root: &Path) -> CleanStats {
    let mut stats = CleanStats::default();
    let Ok(handle) = open_start_entry(
        root,
        FILE_READ_ATTRIBUTES,
        SHARE_ALL,
        FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
    ) else {
        return stats;
    };
    let Some(final_path) = final_path_by_handle(&handle) else {
        stats.skipped += 1;
        return stats;
    };
    if !util::win_paths_eq(&final_path, &root.to_string_lossy()) {
        stats.skipped += 1;
        return stats;
    }
    let Ok((attrs, _)) = query_attr_tag(&handle) else {
        return stats;
    };
    if (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0 || (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0 {
        return stats;
    }
    let Ok(dir) = nt_open_self(
        &handle,
        SYNCHRONIZE | FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES,
    ) else {
        return stats;
    };
    drop(handle);
    let _ = delete_dir_children(&dir, &mut stats, LinkPolicy::AllReparsePoints, &mut || {});
    stats
}

/// Open `parent` without `FILE_SHARE_DELETE` and verify its final path matches `expected_parent`.
///
/// When `allow_root_reparse` is `true`, `parent` is the scan root itself and may legitimately be a
/// junction or `subst` drive; otherwise `parent` must not be a link. Without `require_guard_file`, a
/// folder we can't write to is still locked against renames.
pub(crate) fn lock_parent_dir(
    parent: &Path,
    expected_parent: &Path,
    allow_root_reparse: bool,
    require_guard_file: bool,
    check_final_parent: impl FnOnce(&str) -> Result<(), String>,
) -> Result<ParentLock, String> {
    let flags = if allow_root_reparse {
        FILE_FLAG_BACKUP_SEMANTICS
    } else {
        FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS
    };
    let handle = open_start_entry(
        parent,
        FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        flags,
    )
    .map_err(|err| format!("cannot open parent {}: os error {err}", parent.display()))?;

    // Created before the checks below, so what they see stays true while the lock is held.
    let guard_file = match create_guard_file(&handle) {
        Ok(file) => Some(file),
        Err(err) if require_guard_file => {
            return Err(format!(
                "can't safely move items out of {} to the Recycle Bin as administrator (os error {err}); delete permanently instead",
                parent.display()
            ));
        }
        Err(_) => None,
    };

    let final_path = final_path_by_handle(&handle)
        .ok_or_else(|| format!("cannot resolve final path for {}", parent.display()))?;
    if !util::win_paths_eq(&final_path, &expected_parent.to_string_lossy()) {
        return Err(format!(
            "refusing parent path mismatch ({} != {final_path})",
            expected_parent.display()
        ));
    }
    let (attrs, reparse_tag) = query_attr_tag(&handle)
        .map_err(|err| format!("cannot inspect parent {}: os error {err}", parent.display()))?;
    if (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0
        || (!allow_root_reparse && LinkPolicy::NameSurrogatesOnly.is_leaf_link(attrs, reparse_tag))
    {
        return Err(format!(
            "refusing non-directory parent: {}",
            parent.display()
        ));
    }
    check_final_parent(&final_path)?;
    Ok(ParentLock {
        _guard_file: guard_file,
        _dir: handle,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyze;
    use std::fs::{self, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempDir {
        path: PathBuf,
        junctions: Vec<PathBuf>,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicUsize = AtomicUsize::new(0);
            let base = std::env::temp_dir();
            let base = util::canon_win(&base.to_string_lossy())
                .map(PathBuf::from)
                .unwrap_or(base);
            let path = base.join(format!(
                "cleania-sd-{tag}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self {
                path,
                junctions: Vec::new(),
            }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn make_junction(&mut self, link: &Path, target: &Path) {
            let status = Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &link.to_string_lossy(),
                    &target.to_string_lossy(),
                ])
                .status()
                .expect("run mklink /J");
            assert!(status.success(), "mklink /J failed");
            self.junctions.push(link.to_path_buf());
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            for j in &self.junctions {
                let _ = fs::remove_dir(j);
            }
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn write_file(path: &Path, data: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(path, data).expect("write fixture file");
    }

    fn empty_prot() -> util::ProtectedWin {
        util::ProtectedWin {
            ancestors_forbidden: Vec::new(),
            inside_forbidden: Vec::new(),
            reg_vhdxs: Vec::new(),
        }
    }

    #[test]
    fn test_swap_race_preserves_victim_files() {
        let mut tmp = TempDir::new("swap");
        let target = tmp.path().join("target");
        let moved = tmp.path().join("target_moved");
        let victim = tmp.path().join("victim");

        write_file(&target.join("same.txt"), b"target-file");
        write_file(&target.join("nested").join("deep.txt"), b"target-deep");
        write_file(&victim.join("same.txt"), b"victim-file");
        write_file(&victim.join("nested").join("deep.txt"), b"victim-deep");

        let mut stats = CleanStats::default();
        let mut swapped = false;
        let ok = delete_entry_inner(
            &target,
            &target,
            &mut stats,
            LinkPolicy::AllReparsePoints,
            |_| Ok(()),
            &mut || {
                if !swapped {
                    swapped = true;
                    fs::rename(&target, &moved).expect("rename opened dir away");
                    tmp.make_junction(&target, &victim);
                }
            },
        )
        .expect("delete_entry_inner");

        assert!(swapped);
        assert!(ok);
        assert!(!moved.exists());
        assert_eq!(stats.skipped, 0);
        assert_eq!(
            stats.freed,
            (b"target-file".len() + b"target-deep".len()) as u64
        );
        assert_eq!(fs::read(victim.join("same.txt")).unwrap(), b"victim-file");
        assert_eq!(
            fs::read(victim.join("nested").join("deep.txt")).unwrap(),
            b"victim-deep"
        );
    }

    #[test]
    fn test_ancestor_junction_refused() {
        let mut tmp = TempDir::new("ancjunc");
        let real = tmp.path().join("real");
        let sub = real.join("sub");
        let victim_file = sub.join("keep.txt");
        write_file(&victim_file, b"precious");

        let junc = tmp.path().join("junc");
        tmp.make_junction(&junc, &real);
        let through_junc = junc.join("sub");

        let mut stats = CleanStats::default();
        assert!(!delete_entry(&through_junc, &mut stats));
        assert_eq!(stats.freed, 0);
        assert_eq!(stats.skipped, 1);
        assert!(victim_file.exists());

        let clean_stats = clean_dir_contents(&through_junc);
        assert_eq!(clean_stats.freed, 0);
        assert_eq!(clean_stats.skipped, 1);
        assert!(victim_file.exists());
    }

    #[test]
    fn test_junction_inside_tree_removed_without_touching_target() {
        let mut tmp = TempDir::new("innerjunc");
        let victim = tmp.path().join("victim");
        let precious = victim.join("keep.txt");
        write_file(&precious, b"stay");

        let root = tmp.path().join("root");
        write_file(&root.join("real.txt"), b"123456");
        let link = root.join("link");
        tmp.make_junction(&link, &victim);

        let mut stats = CleanStats::default();
        assert!(delete_entry(&root, &mut stats));
        assert!(!root.exists());
        assert!(!link.exists());
        assert_eq!(stats.freed, 6);
        assert_eq!(stats.skipped, 0);
        assert_eq!(fs::read(&precious).unwrap(), b"stay");
    }

    #[test]
    fn test_readonly_deleted_and_locked_file_skipped_with_exact_stats() {
        let tmp = TempDir::new("ro_lock");
        let dir = tmp.path().join("dir");
        let ro = dir.join("readonly.txt");
        let sib = dir.join("sibling.txt");
        let locked = dir.join("locked.txt");

        write_file(&ro, b"readonly");
        write_file(&sib, b"sibling-data");
        write_file(&locked, b"in-use-bytes");

        let mut perms = fs::metadata(&ro).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&ro, perms).unwrap();

        let _lock_guard = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&locked)
            .expect("open locked file without FILE_SHARE_DELETE");

        let mut stats = CleanStats::default();
        assert!(!delete_entry(&dir, &mut stats));
        assert!(!ro.exists());
        assert!(!sib.exists());
        assert!(locked.exists());
        assert!(dir.exists());
        assert_eq!(
            stats.freed,
            (b"readonly".len() + b"sibling-data".len()) as u64
        );
        assert_eq!(stats.skipped, 1);
    }

    #[test]
    fn test_long_path_over_260_chars_deleted() {
        let tmp = TempDir::new("longpath");
        let mut dir = tmp.path().to_path_buf();
        for i in 0..8 {
            dir = dir.join(format!("segment_{i:02}_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
        }
        let file = dir.join("deep_file.txt");
        let full_str = file.to_string_lossy().into_owned();
        assert!(full_str.len() > 260, "path len = {}", full_str.len());

        let verbatim_dir = PathBuf::from(format!(r"\\?\{}", dir.to_string_lossy()));
        let verbatim_file = PathBuf::from(format!(r"\\?\{}", file.to_string_lossy()));
        fs::create_dir_all(&verbatim_dir).expect("create long dir");
        fs::write(&verbatim_file, b"long-payload").expect("write long file");

        let mut stats = CleanStats::default();
        assert!(delete_entry(&file, &mut stats));
        assert_eq!(stats.freed, b"long-payload".len() as u64);
        assert_eq!(stats.skipped, 0);
        assert!(!verbatim_file.exists());
    }

    #[test]
    fn test_clean_dir_contents_keeps_root_and_refuses_non_dir_or_reparse() {
        let mut tmp = TempDir::new("cleandir");
        let root = tmp.path().join("root");
        write_file(&root.join("a.txt"), b"hello");
        write_file(&root.join("sub").join("b.txt"), b"world!");

        let stats = clean_dir_contents(&root);
        assert_eq!(stats.freed, 11);
        assert_eq!(stats.skipped, 0);
        assert!(root.is_dir());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);

        let file = tmp.path().join("plain.txt");
        write_file(&file, b"keep");
        let file_stats = clean_dir_contents(&file);
        assert_eq!(file_stats.freed, 0);
        assert_eq!(file_stats.skipped, 0);
        assert!(file.exists());

        let victim = tmp.path().join("victim");
        let victim_file = victim.join("stay.txt");
        write_file(&victim_file, b"stay");
        let junc = tmp.path().join("junc");
        tmp.make_junction(&junc, &victim);
        let junc_stats = clean_dir_contents(&junc);
        assert_eq!(junc_stats.freed, 0);
        assert_eq!(junc_stats.skipped, 0);
        assert!(victim_file.exists());
    }

    #[test]
    fn test_delete_path_outside_root_refused_and_junction_root_allowed() {
        let mut tmp = TempDir::new("delpath");
        let real_root = tmp.path().join("real_root");
        let outside = tmp.path().join("outside.txt");
        let target = real_root.join("sub").join("victim.txt");
        write_file(&outside, b"outside");
        write_file(&target, b"inside");

        let junc_root = tmp.path().join("junc_root");
        tmp.make_junction(&junc_root, &real_root);
        let prot = empty_prot();

        assert!(analyze::delete_path(&junc_root, &real_root, &outside, true, &prot).is_err());
        assert!(
            analyze::delete_path(
                &junc_root,
                &real_root,
                &junc_root.join("..").join("outside.txt"),
                true,
                &prot
            )
            .is_err()
        );
        assert!(outside.exists());

        let via_junc = junc_root.join("sub").join("victim.txt");
        analyze::delete_path(&junc_root, &real_root, &via_junc, true, &prot)
            .expect("delete under junction scan root");
        assert!(!target.exists());
        assert!(real_root.join("sub").exists());
    }

    /// Turn an existing empty folder into a junction without renaming it.
    fn convert_to_junction(dir: &Path, target: &Path) -> Result<(), u32> {
        use windows_sys::Win32::System::IO::DeviceIoControl;
        const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;

        let sub: Vec<u16> = format!(r"\??\{}", target.display())
            .encode_utf16()
            .collect();
        let bytes = (sub.len() * 2) as u16;
        let mut buf = Vec::new();
        buf.extend(0xA000_0003u32.to_le_bytes());
        buf.extend((bytes + 12).to_le_bytes());
        buf.extend(0u16.to_le_bytes());
        for v in [0, bytes, bytes + 2, 0] {
            buf.extend(v.to_le_bytes());
        }
        buf.extend(sub.iter().chain(&[0, 0]).flat_map(|u| u.to_le_bytes()));

        let handle = open_start_entry(
            dir,
            FILE_WRITE_ATTRIBUTES,
            SHARE_ALL,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
        )?;
        let mut returned = 0;
        // SAFETY: `handle` is open and `buf` is an initialized REPARSE_DATA_BUFFER of the given size.
        let ok = unsafe {
            DeviceIoControl(
                handle.raw(),
                FSCTL_SET_REPARSE_POINT,
                buf.as_ptr().cast(),
                buf.len() as u32,
                ptr::null_mut(),
                0,
                &mut returned,
                ptr::null_mut(),
            )
        };
        // SAFETY: read straight after the call on this thread.
        if ok != 0 {
            Ok(())
        } else {
            Err(unsafe { GetLastError() })
        }
    }

    #[test]
    fn test_folder_converted_to_junction_in_place_preserves_victim() {
        let mut tmp = TempDir::new("convert");
        let target = tmp.path().join("target");
        let away = tmp.path().join("away.txt");
        let victim = tmp.path().join("victim");
        write_file(&target.join("same.txt"), b"target");
        write_file(&victim.join("same.txt"), b"victim");
        tmp.junctions.push(target.clone());

        let mut stats = CleanStats::default();
        delete_entry_inner(
            &target,
            &target,
            &mut stats,
            LinkPolicy::AllReparsePoints,
            |_| Ok(()),
            &mut || {
                fs::rename(target.join("same.txt"), &away).expect("empty the folder");
                convert_to_junction(&target, &victim).expect("convert in place");
                assert!(target.join("same.txt").exists(), "junction must work");
            },
        )
        .expect("delete_entry_inner");

        assert_eq!(fs::read(victim.join("same.txt")).unwrap(), b"victim");
        assert_eq!(stats.freed, 0);
    }

    #[test]
    fn test_locked_parent_cannot_be_redirected() {
        let mut tmp = TempDir::new("parentlock");
        let parent = tmp.path().join("parent");
        let victim = tmp.path().join("victim");
        write_file(&parent.join("x.txt"), b"mine");
        write_file(&victim.join("x.txt"), b"victim");
        tmp.junctions.push(parent.clone());

        let lock = lock_parent_dir(&parent, &parent, false, true, |_| Ok(())).expect("lock");
        assert!(fs::rename(&parent, tmp.path().join("moved")).is_err());
        fs::rename(parent.join("x.txt"), tmp.path().join("x.txt")).expect("move the item out");
        for entry in fs::read_dir(&parent).unwrap().flatten() {
            assert!(
                fs::remove_file(entry.path()).is_err(),
                "guard file must stay"
            );
        }
        assert!(convert_to_junction(&parent, &victim).is_err());

        drop(lock);
        assert_eq!(
            fs::read_dir(&parent).unwrap().count(),
            0,
            "guard file left behind"
        );
        convert_to_junction(&parent, &victim).expect("only the lock prevented it");
        assert!(lock_parent_dir(&parent, &parent, false, true, |_| Ok(())).is_err());
    }

    #[test]
    fn test_root_replaced_after_scan_is_refused() {
        let mut tmp = TempDir::new("rootswap");
        let root = tmp.path().join("root");
        let victim = tmp.path().join("victim");
        write_file(&root.join("data.txt"), b"mine");
        write_file(&victim.join("data.txt"), b"victim");

        let cancel = std::sync::atomic::AtomicBool::new(false);
        let tree = analyze::scan(&root, &cancel, |_| {}).expect("scan");
        fs::rename(&root, tmp.path().join("moved")).unwrap();
        tmp.make_junction(&root, &victim);

        for permanent in [true, false] {
            let res = analyze::delete_path(
                tree.root_path(),
                tree.canon_root(),
                &root.join("data.txt"),
                permanent,
                &empty_prot(),
            );
            assert!(res.is_err());
        }
        assert_eq!(fs::read(victim.join("data.txt")).unwrap(), b"victim");
    }

    #[test]
    fn test_file_without_permissions_is_deleted_through_its_folder() {
        let tmp = TempDir::new("acl");
        let file = tmp.path().join("dir").join("locked-down.txt");
        write_file(&file, b"12345");
        let out = Command::new("icacls")
            .arg(&file)
            .args(["/inheritance:r", "/deny", "*S-1-1-0:(F)"])
            .output()
            .expect("run icacls");
        assert!(out.status.success());
        assert!(fs::read(&file).is_err(), "the ACL must deny access");

        let stats = clean_dir_contents(file.parent().unwrap());
        assert_eq!((stats.freed, stats.skipped), (5, 0));
        assert!(!file.exists());
    }

    /// Needs a real Recycle Bin, so CI runs it by name (elevated, where the guard file is required).
    #[test]
    #[ignore]
    fn recycle_moves_item_while_parent_is_locked() {
        let tmp = TempDir::new("recycle");
        let file = tmp.path().join("cleania-test-recycle.txt");
        write_file(&file, b"recycle me");
        analyze::delete_path(tmp.path(), tmp.path(), &file, false, &empty_prot()).expect("recycle");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }
}
