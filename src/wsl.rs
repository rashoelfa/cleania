use crate::engine::{CleanResult, CompactEvent, CompactResult, Group, Item, WslDisk, err_result};
use crate::util::{
    Target, canon_win, classify_target, err_text, fmt_size, run_cmd, walk_localappdata_disks,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distro {
    pub name: String,
    pub vhdx_path: String,
    pub has_vhdx: bool,
}

#[derive(Default)]
pub struct WslScan {
    pub disks: Vec<WslDisk>,
    pub groups: Vec<Group>,
    pub vmdisks: Vec<Item>,
    pub errors: Vec<String>,
}

fn distro_from_registry(name: Option<&str>, base_path: Option<&str>) -> Option<Distro> {
    let name = name?.trim();
    let base = base_path?.trim();
    let base = base.strip_prefix(r"\\?\").unwrap_or(base);
    (!name.is_empty() && !base.is_empty()).then(|| Distro {
        name: name.to_string(),
        vhdx_path: format!("{}\\ext4.vhdx", base.trim_end_matches(['\\', '/'])),
        has_vhdx: false,
    })
}

pub fn discover_distros() -> Result<Vec<Distro>, String> {
    native::discover_distros().map(|distros| {
        distros
            .into_iter()
            .map(|mut d| {
                d.has_vhdx = Path::new(&d.vhdx_path).is_file();
                d
            })
            .collect()
    })
}

pub fn running_wsl_distro(exe: &Path) -> Option<String> {
    match classify_target(&exe.to_string_lossy()) {
        Ok(Target::Wsl { distro, .. }) => Some(distro),
        _ => None,
    }
}

pub fn unregister_distros(names: &[String], distros: &mut Vec<Distro>, apply: bool) -> u64 {
    if names.is_empty() {
        return 0;
    }
    println!("== Unregister WSL distros ==");
    let mut freed = 0u64;
    for name in names {
        let sz = distros
            .iter()
            .find(|d| d.name == *name && d.has_vhdx)
            .and_then(|d| fs::metadata(&d.vhdx_path).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        if apply {
            match run_cmd("wsl.exe", &["--unregister", name]) {
                Ok((0, _, _)) => {
                    println!("  unregistered {name} (freed {})", fmt_size(sz));
                    freed += sz;
                    distros.retain(|d| d.name != *name);
                }
                Ok((code, out, err)) => println!(
                    "  {name}: unregister failed (exit {code}): {}",
                    err_text(&out, &err)
                ),
                Err(e) => println!("  {name}: unregister failed: {e}"),
            }
        } else {
            println!("  would unregister {name} (would free {})", fmt_size(sz));
            freed += sz;
        }
    }
    freed
}

fn parse_marker_u64(out: &str, marker: &str) -> Option<u64> {
    let (_, rest) = out.split_once(marker)?;
    rest.split("__")
        .next()?
        .lines()
        .find_map(|l| l.trim().parse::<u64>().ok())
}

pub fn scan_wsl(distros: &[Distro], tick: &(dyn Fn(f64) + Sync)) -> WslScan {
    let vhdxs: Vec<&Distro> = distros.iter().filter(|d| d.has_vhdx).collect();
    let step = 1.0 / (vhdxs.len() as f64 + 1.0);
    let exclude: HashSet<String> = vhdxs
        .iter()
        .map(|d| {
            canon_win(&d.vhdx_path)
                .unwrap_or_else(|| d.vhdx_path.clone())
                .to_ascii_lowercase()
        })
        .collect();
    let local_appdata = env::var("LOCALAPPDATA")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .and_then(|v| canon_win(&v))
        .map(PathBuf::from);

    let scan_script = "\
        echo __DF__; df --output=used -B1 / 2>/dev/null\n\
        if command -v apt-get >/dev/null 2>&1 && [ -d /var/cache/apt/archives ]; then\n\
          echo __APT__; du -sb /var/cache/apt/archives 2>/dev/null | cut -f1\n\
        fi\n\
        if [ -d /var/log/journal ]; then\n\
          echo __JOURNAL__; du -sb /var/log/journal 2>/dev/null | cut -f1\n\
        fi\n\
        echo __TMP__\n\
        find /tmp /var/tmp -mindepth 1 -atime +7 ! -type d -print0 2>/dev/null | xargs -0 -r stat -c '%s' 2>/dev/null | awk '{s+=$1} END {print s+0}'\n\
        true";

    let (distro_scans, other_disks) = thread::scope(|s| {
        let vm_handle = s.spawn(|| {
            let disks = local_appdata
                .as_deref()
                .map(|p| walk_localappdata_disks(p, 6, &exclude))
                .unwrap_or_default();
            tick(step);
            disks
        });

        let handles: Vec<_> = vhdxs
            .iter()
            .map(|d| {
                s.spawn(move || {
                    let out = (|| {
                        let file_bytes = fs::metadata(&d.vhdx_path).map(|m| m.len()).unwrap_or(0);
                        if d.name.starts_with("docker-desktop") {
                            return (
                                WslDisk {
                                    distro: d.name.clone(),
                                    path: d.vhdx_path.clone(),
                                    file_bytes,
                                    used_bytes: 0,
                                },
                                None,
                                None,
                            );
                        }
                        match run_cmd(
                            "wsl.exe",
                            &["-d", &d.name, "-u", "root", "-e", "sh", "-c", scan_script],
                        ) {
                            Ok((0, out, _)) => {
                                let used_bytes = parse_marker_u64(&out, "__DF__").unwrap_or(0);
                                let mut items = Vec::new();
                                if let Some(bytes) = parse_marker_u64(&out, "__APT__") {
                                    items.push(Item {
                                        id: format!("wsl:{}.apt", d.name),
                                        title: "APT package cache".into(),
                                        location: format!("wsl:{}:/var/cache/apt/archives", d.name),
                                        bytes,
                                        size_unknown: false,
                                        selected: true,
                                        needs_admin: false,
                                        note: None,
                                    });
                                }
                                if let Some(bytes) = parse_marker_u64(&out, "__JOURNAL__") {
                                    items.push(Item {
                                        id: format!("wsl:{}.journal", d.name),
                                        title: "Old systemd journal logs".into(),
                                        location: format!("wsl:{}:/var/log/journal", d.name),
                                        bytes,
                                        size_unknown: false,
                                        selected: true,
                                        needs_admin: false,
                                        note: Some("Keeps the last 7 days of logs.".into()),
                                    });
                                }
                                if let Some(bytes) = parse_marker_u64(&out, "__TMP__") {
                                    items.push(Item {
                                        id: format!("wsl:{}.tmp", d.name),
                                        title: "Old /tmp files (>7d)".into(),
                                        location: format!("wsl:{}:/tmp", d.name),
                                        bytes,
                                        size_unknown: false,
                                        selected: true,
                                        needs_admin: false,
                                        note: Some(
                                            "Deletes files in /tmp and /var/tmp not accessed in 7 days."
                                                .into(),
                                        ),
                                    });
                                }
                                let group = (!items.is_empty()).then(|| Group {
                                    id: format!("wsl:{}", d.name),
                                    title: d.name.clone(),
                                    items,
                                });
                                (
                                    WslDisk {
                                        distro: d.name.clone(),
                                        path: d.vhdx_path.clone(),
                                        file_bytes,
                                        used_bytes,
                                    },
                                    group,
                                    None,
                                )
                            }
                            Ok((code, out, err)) => (
                                WslDisk {
                                    distro: d.name.clone(),
                                    path: d.vhdx_path.clone(),
                                    file_bytes,
                                    used_bytes: 0,
                                },
                                None,
                                Some(format!("{}: exit {code}: {}", d.name, err_text(&out, &err))),
                            ),
                            Err(e) => (
                                WslDisk {
                                    distro: d.name.clone(),
                                    path: d.vhdx_path.clone(),
                                    file_bytes,
                                    used_bytes: 0,
                                },
                                None,
                                Some(format!("{}: {e}", d.name)),
                            ),
                        }
                    })();
                    tick(step);
                    out
                })
            })
            .collect();

        let scans: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        (scans, vm_handle.join().unwrap())
    });

    let mut disks = Vec::with_capacity(distro_scans.len());
    let mut groups = Vec::new();
    let mut errors = Vec::new();
    for (disk, group, err) in distro_scans {
        disks.push(disk);
        if let Some(g) = group {
            groups.push(g);
        }
        if let Some(e) = err {
            errors.push(e);
        }
    }

    let vmdisks = other_disks
        .into_iter()
        .map(|(path, bytes)| {
            let loc = path.to_string_lossy().into_owned();
            let title = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("VM disk")
                .to_string();
            Item {
                id: format!("vmdisk:{loc}"),
                title,
                location: loc,
                bytes,
                size_unknown: false,
                selected: false,
                needs_admin: false,
                note: Some("Not registered with WSL. Close any owning app before deleting.".into()),
            }
        })
        .collect();

    WslScan {
        disks,
        groups,
        vmdisks,
        errors,
    }
}

pub fn clean_item(item: &Item) -> CleanResult {
    let Some(rest) = item.id.strip_prefix("wsl:") else {
        return err_result(&item.id, format!("invalid wsl item id: {}", item.id));
    };
    let Some((distro, kind)) = rest.rsplit_once('.') else {
        return err_result(&item.id, format!("invalid wsl item id: {}", item.id));
    };
    let script = match kind {
        "apt" => {
            "b=$(du -sb /var/cache/apt/archives 2>/dev/null | cut -f1); \
             command -v apt-get >/dev/null && apt-get clean >/dev/null 2>&1; \
             a=$(du -sb /var/cache/apt/archives 2>/dev/null | cut -f1); \
             b=${b:-0}; a=${a:-0}; [ \"$b\" -gt \"$a\" ] && echo $((b - a)) || echo 0"
        }
        "journal" => {
            "b=$(du -sb /var/log/journal 2>/dev/null | cut -f1); \
             command -v journalctl >/dev/null && journalctl --vacuum-time=7d >/dev/null 2>&1; \
             a=$(du -sb /var/log/journal 2>/dev/null | cut -f1); \
             b=${b:-0}; a=${a:-0}; [ \"$b\" -gt \"$a\" ] && echo $((b - a)) || echo 0"
        }
        "tmp" => {
            "b=$(find /tmp /var/tmp -mindepth 1 -atime +7 ! -type d -print0 2>/dev/null | xargs -0 -r stat -c '%s' 2>/dev/null | awk '{s+=$1} END {print s+0}'); \
             find /tmp /var/tmp -mindepth 1 -atime +7 -delete 2>/dev/null; \
             a=$(find /tmp /var/tmp -mindepth 1 -atime +7 ! -type d -print0 2>/dev/null | xargs -0 -r stat -c '%s' 2>/dev/null | awk '{s+=$1} END {print s+0}'); \
             b=${b:-0}; a=${a:-0}; [ \"$b\" -gt \"$a\" ] && echo $((b - a)) || echo 0"
        }
        other => {
            return err_result(&item.id, format!("unknown wsl item kind: {other}"));
        }
    };

    match run_cmd(
        "wsl.exe",
        &["-d", distro, "-u", "root", "-e", "sh", "-c", script],
    ) {
        Ok((0, out, _)) => {
            let freed_bytes = out
                .lines()
                .rev()
                .find_map(|l| l.trim().parse::<u64>().ok())
                .unwrap_or(0);
            CleanResult {
                id: item.id.clone(),
                freed_bytes,
                skipped: 0,
                error: None,
            }
        }
        Ok((code, out, err)) => {
            err_result(&item.id, format!("exit {code}: {}", err_text(&out, &err)))
        }
        Err(e) => err_result(&item.id, e),
    }
}

pub fn fstrim_distro(distro: &str) {
    let _ = run_cmd(
        "wsl.exe",
        &[
            "-d",
            distro,
            "-u",
            "root",
            "-e",
            "sh",
            "-c",
            // BusyBox fstrim (Alpine distros such as kiri) has no -a; the root is the distro's VHDX.
            "fstrim / >/dev/null 2>&1",
        ],
    );
}

pub fn is_wsl_path(p: &Path) -> bool {
    let s = p.to_string_lossy().to_ascii_lowercase();
    s.starts_with(r"\\wsl") || s.starts_with(r"\\?\unc\wsl")
}

pub fn has_wsl_ancestor(names: &str) -> bool {
    names.lines().any(|l| {
        matches!(
            l.trim().to_ascii_lowercase().as_str(),
            "wsl.exe" | "wslhost.exe"
        )
    })
}

fn walk_ancestor_names(start_pid: u32, procs: &[(u32, u32, String)]) -> String {
    let mut visited = HashSet::new();
    let mut id = start_pid;
    let mut out = String::new();
    for _ in 0..9 {
        if id == 0 || !visited.insert(id) {
            break;
        }
        let Some((_, ppid, name)) = procs.iter().find(|(pid, _, _)| *pid == id) else {
            break;
        };
        out.push_str(name);
        out.push('\n');
        id = *ppid;
    }
    out
}

pub fn launched_from_wsl() -> bool {
    if env::current_exe().ok().is_some_and(|p| is_wsl_path(&p)) {
        return true;
    }
    native::launched_from_wsl()
}

#[cfg(windows)]
mod native {
    use super::{Distro, distro_from_registry, has_wsl_ancestor, walk_ancestor_names};
    use std::mem::size_of;
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
        RegOpenKeyExW,
    };

    struct RegKey(HKEY);

    impl Drop for RegKey {
        fn drop(&mut self) {
            // SAFETY: RegKey owns an open registry key returned by RegOpenKeyExW.
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }

    struct SnapshotHandle(HANDLE);

    impl Drop for SnapshotHandle {
        fn drop(&mut self) {
            // SAFETY: SnapshotHandle owns a valid handle from CreateToolhelp32Snapshot.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    fn read_reg_string(key: HKEY, value_name: &str) -> Option<String> {
        let name: Vec<u16> = value_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut size = 0u32;
        // SAFETY: Querying required byte size for a null-terminated value name.
        let status = unsafe {
            RegGetValueW(
                key,
                ptr::null(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        // SAFETY: `buf` is at least `size` bytes long and writable.
        let status = unsafe {
            RegGetValueW(
                key,
                ptr::null(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = (size as usize / 2).min(buf.len());
        let slice = &buf[..len];
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        Some(String::from_utf16_lossy(&slice[..end]))
    }

    pub(super) fn discover_distros() -> Result<Vec<Distro>, String> {
        let path: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\0"
            .encode_utf16()
            .collect();
        let mut root: HKEY = ptr::null_mut();
        // SAFETY: `path` is null-terminated UTF-16 and `root` is a valid out-pointer.
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut root) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(Vec::new());
        }
        if status != ERROR_SUCCESS {
            return Err(format!("registry query failed (error {status})"));
        }
        let root = RegKey(root);

        let mut distros = Vec::new();
        let mut index = 0u32;
        let mut name_buf = vec![0u16; 256];
        loop {
            let mut name_len = name_buf.len() as u32;
            // SAFETY: `root.0` is an open registry key; `name_buf` capacity matches `name_len`.
            let status = unsafe {
                RegEnumKeyExW(
                    root.0,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if status == ERROR_NO_MORE_ITEMS {
                break;
            }
            // A partial list would leave some distro disks unprotected, so give up instead.
            if status != ERROR_SUCCESS {
                return Err(format!("registry query failed (error {status})"));
            }
            index += 1;
            let mut sub_name = name_buf[..name_len as usize].to_vec();
            sub_name.push(0);
            let mut sub_key: HKEY = ptr::null_mut();
            // SAFETY: `sub_name` is null-terminated UTF-16; `root.0` is an open registry key.
            let open_status =
                unsafe { RegOpenKeyExW(root.0, sub_name.as_ptr(), 0, KEY_READ, &mut sub_key) };
            if open_status == ERROR_FILE_NOT_FOUND {
                continue;
            }
            if open_status != ERROR_SUCCESS {
                return Err(format!("registry query failed (error {open_status})"));
            }
            let sub_key = RegKey(sub_key);
            let dist_name = read_reg_string(sub_key.0, "DistributionName");
            let base_path = read_reg_string(sub_key.0, "BasePath");
            if let Some(d) = distro_from_registry(dist_name.as_deref(), base_path.as_deref()) {
                distros.push(d);
            }
        }
        Ok(distros)
    }

    pub(super) fn launched_from_wsl() -> bool {
        // SAFETY: Creating a process snapshot requires no special handles or pointers.
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return false;
        }
        let snap = SnapshotHandle(snap);

        let mut procs = Vec::new();
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: `snap.0` is a valid snapshot handle and `entry.dwSize` is initialized.
        if unsafe { Process32FirstW(snap.0, &mut entry) } == 0 {
            return false;
        }
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            procs.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
            // SAFETY: `snap.0` is a valid snapshot handle and `entry.dwSize` is initialized.
            if unsafe { Process32NextW(snap.0, &mut entry) } == 0 {
                break;
            }
        }
        let names = walk_ancestor_names(std::process::id(), &procs);
        has_wsl_ancestor(&names)
    }
}

#[cfg(not(windows))]
mod native {
    use super::Distro;

    pub(super) fn discover_distros() -> Result<Vec<Distro>, String> {
        Err("WSL registry query is only supported on Windows".into())
    }

    pub(super) fn launched_from_wsl() -> bool {
        false
    }
}

const COMPACT_ROUNDS: usize = 3;
const COMPACT_GRACE: Duration = Duration::from_secs(5);
const COMPACT_POLL: Duration = Duration::from_millis(20);
const LOCKED_ERR: &str = "another program keeps restarting WSL and locks the disk. Close apps that use WSL (terminals, editors, Docker), then try again";

#[derive(Debug, PartialEq, Eq)]
enum AcquireError {
    #[cfg_attr(not(windows), allow(dead_code))]
    SharingViolation,
    Other(String),
}

#[cfg(windows)]
mod vhd {
    use super::AcquireError;
    use std::time::Duration;
    use std::{io, ptr, thread};
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_IO_PENDING, ERROR_SHARING_VIOLATION, ERROR_SUCCESS, FALSE, GetLastError,
        HANDLE, INVALID_HANDLE_VALUE, TRUE,
    };
    use windows_sys::Win32::Storage::Vhd::{
        ATTACH_VIRTUAL_DISK_FLAG_NO_DRIVE_LETTER, ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY,
        ATTACH_VIRTUAL_DISK_PARAMETERS, ATTACH_VIRTUAL_DISK_VERSION_1, AttachVirtualDisk,
        COMPACT_VIRTUAL_DISK_FLAG_NONE, COMPACT_VIRTUAL_DISK_PARAMETERS,
        COMPACT_VIRTUAL_DISK_VERSION_1, CompactVirtualDisk, GetVirtualDiskOperationProgress,
        OPEN_VIRTUAL_DISK_FLAG_NONE, OpenVirtualDisk, VIRTUAL_DISK_ACCESS_ATTACH_RO,
        VIRTUAL_DISK_ACCESS_METAOPS, VIRTUAL_DISK_PROGRESS, VIRTUAL_STORAGE_TYPE,
        VIRTUAL_STORAGE_TYPE_DEVICE_VHDX, VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT,
    };
    use windows_sys::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Threading::CreateEventW;

    const PROGRESS_POLL: Duration = Duration::from_millis(250);

    pub(super) struct VhdHandle(HANDLE);

    impl Drop for VhdHandle {
        fn drop(&mut self) {
            // Closing detaches the VHDX because ATTACH_VIRTUAL_DISK_FLAG_PERMANENT_LIFETIME is not set.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    struct EventHandle(HANDLE);

    impl Drop for EventHandle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    // Ensures overlapped I/O finishes before `overlapped` and its event drop, even on unwind.
    struct PendingIo {
        handle: HANDLE,
        overlapped: *const OVERLAPPED,
        active: bool,
    }

    impl Drop for PendingIo {
        fn drop(&mut self) {
            if self.active {
                let mut transferred = 0u32;
                unsafe {
                    GetOverlappedResult(self.handle, self.overlapped, &mut transferred, TRUE);
                }
            }
        }
    }

    fn fmt_win32(op: &str, code: u32) -> String {
        format!("{op}: {}", io::Error::from_raw_os_error(code as i32))
    }

    pub(super) fn open_and_attach_ro(path: &str) -> Result<VhdHandle, AcquireError> {
        let storage_type = VIRTUAL_STORAGE_TYPE {
            DeviceId: VIRTUAL_STORAGE_TYPE_DEVICE_VHDX,
            VendorId: VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT,
        };
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut handle: HANDLE = INVALID_HANDLE_VALUE;

        let err = unsafe {
            OpenVirtualDisk(
                &storage_type,
                wide.as_ptr(),
                VIRTUAL_DISK_ACCESS_METAOPS | VIRTUAL_DISK_ACCESS_ATTACH_RO,
                OPEN_VIRTUAL_DISK_FLAG_NONE,
                ptr::null(),
                &mut handle,
            )
        };
        if err != ERROR_SUCCESS {
            return Err(if err == ERROR_SHARING_VIOLATION {
                AcquireError::SharingViolation
            } else {
                AcquireError::Other(fmt_win32("OpenVirtualDisk", err))
            });
        }

        // Wrap before attach so Drop closes the handle if attach fails.
        let vhd = VhdHandle(handle);
        let attach_params = ATTACH_VIRTUAL_DISK_PARAMETERS {
            Version: ATTACH_VIRTUAL_DISK_VERSION_1,
            ..Default::default()
        };
        let err = unsafe {
            AttachVirtualDisk(
                vhd.0,
                ptr::null_mut(),
                ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY | ATTACH_VIRTUAL_DISK_FLAG_NO_DRIVE_LETTER,
                0,
                &attach_params,
                ptr::null(),
            )
        };
        if err != ERROR_SUCCESS {
            return Err(if err == ERROR_SHARING_VIOLATION {
                AcquireError::SharingViolation
            } else {
                AcquireError::Other(fmt_win32("AttachVirtualDisk", err))
            });
        }
        Ok(vhd)
    }

    impl VhdHandle {
        pub(super) fn compact(&self, mut on_progress: impl FnMut(u8)) -> Result<(), String> {
            let event = unsafe { CreateEventW(ptr::null(), TRUE, FALSE, ptr::null()) };
            if event.is_null() {
                return Err(fmt_win32("CreateEventW", unsafe { GetLastError() }));
            }
            let event = EventHandle(event);

            let params = COMPACT_VIRTUAL_DISK_PARAMETERS {
                Version: COMPACT_VIRTUAL_DISK_VERSION_1,
                ..Default::default()
            };
            let mut overlapped = OVERLAPPED {
                hEvent: event.0,
                ..Default::default()
            };
            let ov_ptr = (&raw mut overlapped) as *const OVERLAPPED;
            let mut pending = PendingIo {
                handle: self.0,
                overlapped: ov_ptr,
                active: false,
            };

            let err = unsafe {
                CompactVirtualDisk(self.0, COMPACT_VIRTUAL_DISK_FLAG_NONE, &params, ov_ptr)
            };
            if err == ERROR_SUCCESS {
                return Ok(());
            }
            if err != ERROR_IO_PENDING {
                return Err(fmt_win32("CompactVirtualDisk", err));
            }
            pending.active = true;

            let mut last_percent: Option<u8> = None;
            loop {
                let mut progress = VIRTUAL_DISK_PROGRESS::default();
                let err = unsafe { GetVirtualDiskOperationProgress(self.0, ov_ptr, &mut progress) };
                if err != ERROR_SUCCESS {
                    // Wait for I/O completion before returning so OVERLAPPED and event stay valid.
                    let mut transferred = 0u32;
                    let ok = unsafe { GetOverlappedResult(self.0, ov_ptr, &mut transferred, TRUE) };
                    pending.active = false;
                    if ok != 0 {
                        return Ok(());
                    }
                    return Err(fmt_win32("GetOverlappedResult", unsafe { GetLastError() }));
                }

                // The values are only defined while pending, and may go down between polls.
                if progress.OperationStatus == ERROR_IO_PENDING && progress.CompletionValue > 0 {
                    let pct = ((u128::from(progress.CurrentValue) * 100)
                        / u128::from(progress.CompletionValue))
                    .min(100) as u8;
                    if last_percent < Some(pct) {
                        last_percent = Some(pct);
                        on_progress(pct);
                    }
                }

                match progress.OperationStatus {
                    ERROR_IO_PENDING => thread::sleep(PROGRESS_POLL),
                    ERROR_SUCCESS => {
                        pending.active = false;
                        return Ok(());
                    }
                    status => {
                        pending.active = false;
                        return Err(fmt_win32("CompactVirtualDisk", status));
                    }
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod vhd {
    use super::AcquireError;

    pub(super) struct VhdHandle;

    pub(super) fn open_and_attach_ro(_path: &str) -> Result<VhdHandle, AcquireError> {
        Err(AcquireError::Other(
            "VHDX compaction is only supported on Windows".into(),
        ))
    }

    impl VhdHandle {
        pub(super) fn compact(&self, _on_progress: impl FnMut(u8)) -> Result<(), String> {
            Err("VHDX compaction is only supported on Windows".into())
        }
    }
}

fn shutdown_wsl() -> Result<(), String> {
    match run_cmd("wsl.exe", &["--shutdown"]) {
        Ok((0, _, _)) => Ok(()),
        Ok((code, out, err)) => Err(format!(
            "skipped (wsl --shutdown exit {code}: {})",
            err_text(&out, &err)
        )),
        Err(e) => Err(format!("skipped (wsl --shutdown failed: {e})")),
    }
}

enum AcquireSlot<H> {
    Pending,
    Held(H),
    Failed(String),
}

// Poll for read-only attach while `wsl --shutdown` runs so we grab each VHDX
// the moment WSL releases it, before background apps can relaunch WSL.
// Acquired handles stay open across rounds to block WSL from remounting them.
fn acquire_all<H>(
    disks: &[(&str, &str)],
    max_rounds: usize,
    grace: Duration,
    poll_interval: Duration,
    mut shutdown: impl FnMut() -> Result<(), String> + Send,
    mut try_acquire: impl FnMut(&str) -> Result<H, AcquireError>,
    mut on_event: impl FnMut(CompactEvent),
) -> Vec<Result<H, String>> {
    let mut slots: Vec<AcquireSlot<H>> = (0..disks.len()).map(|_| AcquireSlot::Pending).collect();

    for round in 1..=max_rounds {
        if !slots.iter().any(|s| matches!(s, AcquireSlot::Pending)) {
            break;
        }
        on_event(CompactEvent::ShuttingDownWsl {
            round: round as u32,
        });

        let shutdown_res = thread::scope(|s| {
            let mut handle = Some(s.spawn(&mut shutdown));
            let mut grace_deadline: Option<Instant> = None;
            let mut finished: Option<Result<(), String>> = None;

            loop {
                if handle.as_ref().is_some_and(|h| h.is_finished()) {
                    let res = handle.take().unwrap().join().unwrap();
                    let failed = res.is_err();
                    finished = Some(res);
                    if failed {
                        break;
                    }
                    grace_deadline = Some(Instant::now() + grace);
                }

                let mut any_pending = false;
                for (slot, (distro, path)) in slots.iter_mut().zip(disks.iter()) {
                    if !matches!(slot, AcquireSlot::Pending) {
                        continue;
                    }
                    match try_acquire(path) {
                        Ok(h) => {
                            *slot = AcquireSlot::Held(h);
                            on_event(CompactEvent::DiskLocked {
                                distro: (*distro).to_string(),
                            });
                        }
                        Err(AcquireError::SharingViolation) => any_pending = true,
                        Err(AcquireError::Other(msg)) => *slot = AcquireSlot::Failed(msg),
                    }
                }

                if !any_pending {
                    break;
                }

                if let Some(deadline) = grace_deadline {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    thread::sleep(poll_interval.min(deadline - now));
                } else {
                    thread::sleep(poll_interval);
                }
            }

            match finished {
                Some(res) => res,
                None => handle.take().unwrap().join().unwrap(),
            }
        });

        if let Err(reason) = shutdown_res {
            for slot in &mut slots {
                if matches!(slot, AcquireSlot::Pending) {
                    *slot = AcquireSlot::Failed(reason.clone());
                }
            }
            break;
        }
    }

    slots
        .into_iter()
        .map(|s| match s {
            AcquireSlot::Held(h) => Ok(h),
            AcquireSlot::Failed(msg) => Err(msg),
            AcquireSlot::Pending => Err(LOCKED_ERR.to_string()),
        })
        .collect()
}

pub fn compact_all(
    distros: &[Distro],
    mut on_event: impl FnMut(CompactEvent),
) -> Vec<CompactResult> {
    let vhdxs: Vec<(&Distro, u64)> = distros
        .iter()
        .filter(|d| d.has_vhdx)
        .map(|d| (d, fs::metadata(&d.vhdx_path).map(|m| m.len()).unwrap_or(0)))
        .collect();
    if vhdxs.is_empty() {
        return Vec::new();
    }

    if !crate::win::is_admin() {
        return vhdxs
            .into_iter()
            .map(|(d, before)| {
                let r = CompactResult {
                    distro: d.name.clone(),
                    before_bytes: before,
                    after_bytes: before,
                    error: Some("compaction requires administrator privileges".into()),
                };
                on_event(CompactEvent::DiskDone { result: r.clone() });
                r
            })
            .collect();
    }

    if launched_from_wsl() {
        return vhdxs
            .into_iter()
            .map(|(d, before)| {
                let r = CompactResult {
                    distro: d.name.clone(),
                    before_bytes: before,
                    after_bytes: before,
                    error: Some("skipped (launched from WSL)".into()),
                };
                on_event(CompactEvent::DiskDone { result: r.clone() });
                r
            })
            .collect();
    }

    // Compaction only returns blocks the distro has trimmed. Docker may have freed space in
    // another distro than the one it was called from, so trim them all.
    for (d, _) in &vhdxs {
        if !d.name.starts_with("docker-desktop") {
            fstrim_distro(&d.name);
        }
    }

    let targets: Vec<(&str, &str)> = vhdxs
        .iter()
        .map(|(d, _)| (d.name.as_str(), d.vhdx_path.as_str()))
        .collect();
    let acquired = acquire_all(
        &targets,
        COMPACT_ROUNDS,
        COMPACT_GRACE,
        COMPACT_POLL,
        shutdown_wsl,
        vhd::open_and_attach_ro,
        &mut on_event,
    );

    // Keep all remaining handles attached until each disk finishes its turn so WSL cannot remount them.
    vhdxs
        .into_iter()
        .zip(acquired)
        .map(|((d, before), state)| {
            let r = match state {
                Ok(vhd) => {
                    on_event(CompactEvent::DiskStarted {
                        distro: d.name.clone(),
                    });
                    let err = vhd
                        .compact(|percent| {
                            on_event(CompactEvent::DiskProgress {
                                distro: d.name.clone(),
                                percent,
                            });
                        })
                        .err();
                    #[cfg_attr(not(windows), allow(clippy::drop_non_drop))]
                    drop(vhd);
                    let after = if err.is_none() {
                        fs::metadata(&d.vhdx_path)
                            .map(|m| m.len())
                            .unwrap_or(before)
                    } else {
                        before
                    };
                    CompactResult {
                        distro: d.name.clone(),
                        before_bytes: before,
                        after_bytes: after,
                        error: err,
                    }
                }
                Err(msg) => CompactResult {
                    distro: d.name.clone(),
                    before_bytes: before,
                    after_bytes: before,
                    error: Some(msg),
                },
            };
            on_event(CompactEvent::DiskDone { result: r.clone() });
            r
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[test]
    fn acquire_releases_during_shutdown_in_round_one() {
        let polled_locked = AtomicBool::new(false);
        let unlocked = AtomicBool::new(false);
        let acquired = AtomicBool::new(false);
        let acquired_before_shutdown_returned = AtomicBool::new(false);
        let shutdowns = AtomicUsize::new(0);

        let res = acquire_all(
            &[("a", "a.vhdx")],
            COMPACT_ROUNDS,
            Duration::from_millis(5),
            Duration::from_millis(1),
            || {
                shutdowns.fetch_add(1, Ordering::SeqCst);
                let deadline = Instant::now() + Duration::from_millis(200);
                while !polled_locked.load(Ordering::Acquire) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(1));
                }
                unlocked.store(true, Ordering::Release);
                while !acquired.load(Ordering::Acquire) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(1));
                }
                acquired_before_shutdown_returned
                    .store(acquired.load(Ordering::Acquire), Ordering::Release);
                Ok(())
            },
            |path| {
                if !unlocked.load(Ordering::Acquire) {
                    polled_locked.store(true, Ordering::Release);
                    return Err(AcquireError::SharingViolation);
                }
                acquired.store(true, Ordering::Release);
                Ok(path.to_string())
            },
            |_| {},
        );

        assert_eq!(shutdowns.load(Ordering::SeqCst), 1);
        assert!(polled_locked.load(Ordering::Acquire));
        assert!(acquired_before_shutdown_returned.load(Ordering::Acquire));
        assert_eq!(res, vec![Ok("a.vhdx".to_string())]);
    }

    #[test]
    fn acquire_releases_during_grace_period_after_shutdown() {
        let shutdowns = AtomicUsize::new(0);
        let shutdown_returned = AtomicBool::new(false);
        let post_shutdown_polls = AtomicUsize::new(0);

        let res = acquire_all(
            &[("a", "a.vhdx")],
            COMPACT_ROUNDS,
            Duration::from_millis(50),
            Duration::from_millis(1),
            || {
                shutdowns.fetch_add(1, Ordering::SeqCst);
                shutdown_returned.store(true, Ordering::Release);
                Ok(())
            },
            |path| {
                if !shutdown_returned.load(Ordering::Acquire) {
                    return Err(AcquireError::SharingViolation);
                }
                if post_shutdown_polls.fetch_add(1, Ordering::SeqCst) + 1 < 3 {
                    return Err(AcquireError::SharingViolation);
                }
                Ok(path.to_string())
            },
            |_| {},
        );

        assert_eq!(shutdowns.load(Ordering::SeqCst), 1);
        assert_eq!(post_shutdown_polls.load(Ordering::SeqCst), 3);
        assert_eq!(res, vec![Ok("a.vhdx".to_string())]);
    }

    #[test]
    fn acquire_retries_locked_disk_without_dropping_held_disk() {
        struct DropCount<'a>(&'a AtomicUsize);
        impl Drop for DropCount<'_> {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }

        let round = AtomicUsize::new(0);
        let a_acquires = AtomicUsize::new(0);
        let a_drops = AtomicUsize::new(0);
        let b_drops = AtomicUsize::new(0);
        let mut events = Vec::new();

        let res = acquire_all(
            &[("a", "a.vhdx"), ("b", "b.vhdx")],
            COMPACT_ROUNDS,
            Duration::from_millis(5),
            Duration::from_millis(1),
            || {
                let r = round.fetch_add(1, Ordering::SeqCst) + 1;
                if r == 2 {
                    assert_eq!(a_drops.load(Ordering::SeqCst), 0);
                }
                Ok(())
            },
            |path| match path {
                "a.vhdx" => {
                    a_acquires.fetch_add(1, Ordering::SeqCst);
                    Ok(DropCount(&a_drops))
                }
                "b.vhdx" => {
                    if round.load(Ordering::SeqCst) >= 2 {
                        Ok(DropCount(&b_drops))
                    } else {
                        Err(AcquireError::SharingViolation)
                    }
                }
                _ => unreachable!(),
            },
            |ev| events.push(ev),
        );

        assert_eq!(round.load(Ordering::SeqCst), 2);
        assert_eq!(a_acquires.load(Ordering::SeqCst), 1);
        assert_eq!(a_drops.load(Ordering::SeqCst), 0);
        assert_eq!(
            events,
            vec![
                CompactEvent::ShuttingDownWsl { round: 1 },
                CompactEvent::DiskLocked {
                    distro: "a".to_string()
                },
                CompactEvent::ShuttingDownWsl { round: 2 },
                CompactEvent::DiskLocked {
                    distro: "b".to_string()
                },
            ]
        );
        assert_eq!(res.len(), 2);
        assert!(res[0].is_ok());
        assert!(res[1].is_ok());
        drop(res);
        assert_eq!(a_drops.load(Ordering::SeqCst), 1);
        assert_eq!(b_drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn acquire_always_locked_stops_after_three_rounds() {
        let shutdowns = AtomicUsize::new(0);
        let res: Vec<Result<(), String>> = acquire_all(
            &[("a", "a.vhdx")],
            COMPACT_ROUNDS,
            Duration::from_millis(2),
            Duration::from_millis(1),
            || {
                shutdowns.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
            |_| Err(AcquireError::SharingViolation),
            |_| {},
        );

        assert_eq!(shutdowns.load(Ordering::SeqCst), 3);
        assert_eq!(res, vec![Err(LOCKED_ERR.to_string())]);
    }

    #[test]
    fn acquire_non_sharing_error_not_retried() {
        let shutdowns = AtomicUsize::new(0);
        let tries = AtomicUsize::new(0);
        let res: Vec<Result<(), String>> = acquire_all(
            &[("a", "a.vhdx")],
            COMPACT_ROUNDS,
            Duration::from_millis(5),
            Duration::from_millis(1),
            || {
                shutdowns.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
            |_| {
                tries.fetch_add(1, Ordering::SeqCst);
                Err(AcquireError::Other(
                    "OpenVirtualDisk: Access is denied.".into(),
                ))
            },
            |_| {},
        );

        assert_eq!(shutdowns.load(Ordering::SeqCst), 1);
        assert_eq!(tries.load(Ordering::SeqCst), 1);
        assert_eq!(
            res,
            vec![Err("OpenVirtualDisk: Access is denied.".to_string())]
        );
    }

    #[test]
    fn acquire_failing_shutdown_stops_after_one_round() {
        let shutdowns = AtomicUsize::new(0);
        let res: Vec<Result<(), String>> = acquire_all(
            &[("a", "a.vhdx")],
            COMPACT_ROUNDS,
            Duration::from_millis(5),
            Duration::from_millis(1),
            || {
                shutdowns.fetch_add(1, Ordering::SeqCst);
                Err("skipped (wsl --shutdown exit 1: boom)".into())
            },
            |_| Err(AcquireError::SharingViolation),
            |_| {},
        );

        assert_eq!(shutdowns.load(Ordering::SeqCst), 1);
        assert_eq!(
            res,
            vec![Err("skipped (wsl --shutdown exit 1: boom)".to_string())]
        );
    }

    #[test]
    fn compact_event_serde_matches_contract() {
        assert_eq!(
            serde_json::to_string(&CompactEvent::ShuttingDownWsl { round: 1 }).unwrap(),
            r#"{"type":"shuttingDownWsl","round":1}"#
        );
        assert_eq!(
            serde_json::to_string(&CompactEvent::DiskProgress {
                distro: "kiri".into(),
                percent: 42,
            })
            .unwrap(),
            r#"{"type":"diskProgress","distro":"kiri","percent":42}"#
        );
    }

    #[test]
    fn distro_from_registry_cases() {
        assert_eq!(
            distro_from_registry(
                Some("Ubuntu"),
                Some(r"\\?\C:\Users\me\AppData\Local\Packages\Ubuntu\LocalState\"),
            ),
            Some(Distro {
                name: "Ubuntu".into(),
                vhdx_path: r"C:\Users\me\AppData\Local\Packages\Ubuntu\LocalState\ext4.vhdx".into(),
                has_vhdx: false,
            })
        );
        assert_eq!(distro_from_registry(None, Some(r"C:\wsl")), None);
        assert_eq!(distro_from_registry(Some(" "), Some(r"C:\wsl")), None);
        assert_eq!(distro_from_registry(Some("Ubuntu"), None), None);
        assert_eq!(distro_from_registry(Some("Ubuntu"), Some("")), None);
    }

    #[test]
    fn walk_ancestor_names_respects_cycle_and_limit() {
        let chain: Vec<(u32, u32, String)> =
            (1..=12).map(|i| (i, i + 1, format!("p{i}.exe"))).collect();
        let names = walk_ancestor_names(1, &chain);
        assert_eq!(names.lines().count(), 9);
        assert!(!names.contains("p10.exe"));

        let cycle = vec![(1, 2, "a.exe".into()), (2, 1, "b.exe".into())];
        assert_eq!(walk_ancestor_names(1, &cycle), "a.exe\nb.exe\n");

        let wsl = vec![(10, 20, "cleania.exe".into()), (20, 0, "wsl.exe".into())];
        assert!(has_wsl_ancestor(&walk_ancestor_names(10, &wsl)));
    }

    #[cfg(windows)]
    #[test]
    fn discover_distros_and_launched_from_wsl_windows() {
        assert!(discover_distros().is_ok());
        let _ = launched_from_wsl();
    }
}
