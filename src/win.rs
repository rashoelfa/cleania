use crate::engine::{CleanResult, DriveInfo, Item, err_result};
use crate::util::{
    ProtectedWin, build_protected_win, canon_win, check_win, clean_dir_contents, dir_size,
    err_text, is_reparse_or_symlink, revalidate_win_path, run_cmd, win_paths_eq,
};
use std::path::{Path, PathBuf};
use std::{env, fs, thread};

#[derive(Clone, Copy)]
enum EnvBase {
    Temp,
    SystemRoot,
    LocalAppData,
    AppData,
    ProgramData,
}

#[derive(Clone, Copy)]
enum Layout {
    Whole,
    Subs(&'static [&'static str]),
    Chromium,
    Electron(&'static [&'static str]),
    AllChildSubs(&'static [&'static str]),
}

struct Rule {
    id: &'static str,
    title: &'static str,
    group: &'static str,
    base: EnvBase,
    rel: &'static [&'static str],
    layout: Layout,
    needs_admin: bool,
    selected: bool,
    note: Option<&'static str>,
}

#[derive(Default)]
struct WinBases {
    temp: Option<PathBuf>,
    system_root: Option<PathBuf>,
    local_app_data: Option<PathBuf>,
    app_data: Option<PathBuf>,
    program_data: Option<PathBuf>,
}

struct WinTargetSpec {
    id: &'static str,
    title: &'static str,
    group: &'static str,
    path: PathBuf,
    dirs: Vec<PathBuf>,
    needs_admin: bool,
    selected: bool,
    note: Option<&'static str>,
}

const CHROMIUM_PROFILE_SUBS: &[&str] = &[
    "Cache",
    "Code Cache",
    "GPUCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
];

const CHROMIUM_ROOT_SUBS: &[&str] = &[
    "ShaderCache",
    "GrShaderCache",
    "GraphiteDawnCache",
    "GPUPersistentCache",
];

const SHADER_NOTE: &str = "Games may stutter while this rebuilds.";

const RULES: &[Rule] = &[
    Rule {
        id: "win.temp",
        title: "Temporary files",
        group: "windows",
        base: EnvBase::Temp,
        rel: &[],
        layout: Layout::Whole,
        needs_admin: false,
        selected: true,
        note: None,
    },
    Rule {
        id: "win.systemTemp",
        title: "Windows temporary files",
        group: "windows",
        base: EnvBase::SystemRoot,
        rel: &["Temp"],
        layout: Layout::Whole,
        needs_admin: true,
        selected: true,
        note: None,
    },
    Rule {
        id: "win.updateDownloads",
        title: "Windows Update downloads",
        group: "windows",
        base: EnvBase::SystemRoot,
        rel: &["SoftwareDistribution", "Download"],
        layout: Layout::Whole,
        needs_admin: true,
        selected: true,
        note: None,
    },
    Rule {
        id: "win.crashDumps",
        title: "Crash dumps",
        group: "windows",
        base: EnvBase::LocalAppData,
        rel: &["CrashDumps"],
        layout: Layout::Whole,
        needs_admin: false,
        selected: true,
        note: None,
    },
    Rule {
        id: "win.internetCache",
        title: "Internet cache",
        group: "windows",
        base: EnvBase::LocalAppData,
        rel: &["Microsoft", "Windows", "INetCache"],
        // Content.* holds open Office and Outlook files: never touch.
        layout: Layout::Subs(&["IE"]),
        needs_admin: false,
        selected: true,
        note: None,
    },
    Rule {
        id: "win.errorReports",
        title: "Windows error reports",
        group: "windows",
        base: EnvBase::ProgramData,
        rel: &["Microsoft", "Windows", "WER"],
        layout: Layout::Subs(&["ReportArchive", "ReportQueue"]),
        needs_admin: true,
        selected: true,
        note: None,
    },
    Rule {
        id: "win.logs",
        title: "Windows log files",
        group: "windows",
        base: EnvBase::SystemRoot,
        rel: &["Logs"],
        layout: Layout::Subs(&["CBS", "DISM"]),
        needs_admin: true,
        selected: true,
        note: None,
    },
    Rule {
        id: "win.shaderCache.directx",
        title: "DirectX shader cache",
        group: "windows",
        base: EnvBase::LocalAppData,
        rel: &["D3DSCache"],
        layout: Layout::Whole,
        needs_admin: false,
        selected: false,
        note: Some(SHADER_NOTE),
    },
    Rule {
        id: "win.shaderCache.nvidia",
        title: "NVIDIA shader cache",
        group: "windows",
        base: EnvBase::LocalAppData,
        rel: &["NVIDIA"],
        layout: Layout::Subs(&["DXCache", "GLCache"]),
        needs_admin: false,
        selected: false,
        note: Some(SHADER_NOTE),
    },
    Rule {
        id: "win.shaderCache.amd",
        title: "AMD shader cache",
        group: "windows",
        base: EnvBase::LocalAppData,
        rel: &["AMD"],
        layout: Layout::Subs(&["DxCache", "DxcCache", "OglCache", "OglpCache", "VkCache"]),
        needs_admin: false,
        selected: false,
        note: Some(SHADER_NOTE),
    },
    Rule {
        id: "browser.chrome",
        title: "Google Chrome cache",
        group: "browsers",
        base: EnvBase::LocalAppData,
        rel: &["Google", "Chrome", "User Data"],
        layout: Layout::Chromium,
        needs_admin: false,
        selected: false,
        note: Some("Close Google Chrome first. Files in use are skipped."),
    },
    Rule {
        id: "browser.edge",
        title: "Microsoft Edge cache",
        group: "browsers",
        base: EnvBase::LocalAppData,
        rel: &["Microsoft", "Edge", "User Data"],
        layout: Layout::Chromium,
        needs_admin: false,
        selected: false,
        note: Some("Close Microsoft Edge first. Files in use are skipped."),
    },
    Rule {
        id: "browser.brave",
        title: "Brave cache",
        group: "browsers",
        base: EnvBase::LocalAppData,
        rel: &["BraveSoftware", "Brave-Browser", "User Data"],
        layout: Layout::Chromium,
        needs_admin: false,
        selected: false,
        note: Some("Close Brave first. Files in use are skipped."),
    },
    Rule {
        id: "browser.vivaldi",
        title: "Vivaldi cache",
        group: "browsers",
        base: EnvBase::LocalAppData,
        rel: &["Vivaldi", "User Data"],
        layout: Layout::Chromium,
        needs_admin: false,
        selected: false,
        note: Some("Close Vivaldi first. Files in use are skipped."),
    },
    Rule {
        id: "browser.firefox",
        title: "Firefox cache",
        group: "browsers",
        base: EnvBase::LocalAppData,
        rel: &["Mozilla", "Firefox", "Profiles"],
        layout: Layout::AllChildSubs(&["cache2", "startupCache"]),
        needs_admin: false,
        selected: false,
        note: Some("Close Firefox first. Files in use are skipped."),
    },
    Rule {
        id: "app.discord",
        title: "Discord cache",
        group: "apps",
        base: EnvBase::AppData,
        rel: &["discord"],
        layout: Layout::Electron(&[]),
        needs_admin: false,
        selected: true,
        note: Some("Close Discord first. Files in use are skipped."),
    },
    Rule {
        id: "app.slack",
        title: "Slack cache",
        group: "apps",
        base: EnvBase::AppData,
        rel: &["Slack"],
        layout: Layout::Electron(&[]),
        needs_admin: false,
        selected: true,
        note: Some("Close Slack first. Files in use are skipped."),
    },
    Rule {
        id: "app.vscode",
        title: "Visual Studio Code cache",
        group: "apps",
        base: EnvBase::AppData,
        rel: &["Code"],
        layout: Layout::Electron(&["CachedData", "CachedExtensionVSIXs", "logs"]),
        needs_admin: false,
        selected: true,
        note: Some("Close Visual Studio Code first. Files in use are skipped."),
    },
    Rule {
        id: "app.steam",
        title: "Steam browser cache",
        group: "apps",
        base: EnvBase::LocalAppData,
        rel: &["Steam", "htmlcache"],
        layout: Layout::Chromium,
        needs_admin: false,
        selected: true,
        note: Some("Close Steam first. Files in use are skipped."),
    },
];

fn env_bases() -> WinBases {
    let env_dir = |k: &str| -> Option<PathBuf> {
        let v = env::var(k).ok()?;
        let t = v.trim();
        let p = PathBuf::from(t);
        (!t.is_empty() && p.is_absolute()).then_some(p)
    };
    WinBases {
        temp: env_dir("TEMP"),
        system_root: env_dir("SystemRoot"),
        local_app_data: env_dir("LOCALAPPDATA"),
        app_data: env_dir("APPDATA"),
        program_data: env_dir("ProgramData"),
    }
}

fn safe_subdir(dir: PathBuf) -> Option<PathBuf> {
    let meta = fs::symlink_metadata(&dir).ok()?;
    if !meta.is_dir() || is_reparse_or_symlink(&meta) {
        return None;
    }
    let raw = dir.to_string_lossy();
    let canon = canon_win(&raw)?;
    win_paths_eq(&raw, &canon).then(|| PathBuf::from(canon))
}

fn child_dirs(root: &Path, filter: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let name = name.to_str()?;
            filter(name).then(|| safe_subdir(root.join(name)))?
        })
        .collect();
    dirs.sort();
    dirs
}

fn is_chromium_profile(name: &str) -> bool {
    name == "Default" || name == "Guest Profile" || name.starts_with("Profile ")
}

fn expand_dirs(root: &Path, layout: Layout) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push_subs = |base: &Path, subs: &[&str]| {
        for sub in subs {
            if let Some(d) = safe_subdir(base.join(sub)) {
                dirs.push(d);
            }
        }
    };
    match layout {
        Layout::Whole => dirs.push(root.to_path_buf()),
        Layout::Subs(subs) => push_subs(root, subs),
        Layout::Chromium => {
            push_subs(root, CHROMIUM_ROOT_SUBS);
            for profile in child_dirs(root, is_chromium_profile) {
                push_subs(&profile, CHROMIUM_PROFILE_SUBS);
            }
        }
        Layout::Electron(extra) => {
            push_subs(root, CHROMIUM_PROFILE_SUBS);
            push_subs(root, CHROMIUM_ROOT_SUBS);
            push_subs(root, extra);
        }
        Layout::AllChildSubs(subs) => {
            for child in child_dirs(root, |_| true) {
                push_subs(&child, subs);
            }
        }
    }
    dirs
}

fn expand_targets(bases: &WinBases, prot: Option<&ProtectedWin>) -> Vec<WinTargetSpec> {
    let mut targets = Vec::new();
    for rule in RULES {
        let base = match rule.base {
            EnvBase::Temp => bases.temp.as_ref(),
            EnvBase::SystemRoot => bases.system_root.as_ref(),
            EnvBase::LocalAppData => bases.local_app_data.as_ref(),
            EnvBase::AppData => bases.app_data.as_ref(),
            EnvBase::ProgramData => bases.program_data.as_ref(),
        };
        let Some(base) = base else {
            continue;
        };
        let mut raw_root = base.clone();
        for seg in rule.rel {
            raw_root.push(seg);
        }
        // Resolve first (a redirected %TEMP% junction is legitimate), then check where it lands.
        // Admin targets live under system roots and must not be redirected at all; user targets
        // may be, provided the destination passes the protected-directory rules.
        let raw = raw_root.to_string_lossy().into_owned();
        let Some(canon) = canon_win(&raw) else {
            continue;
        };
        let root_ok = fs::symlink_metadata(&canon)
            .is_ok_and(|m| m.is_dir() && !is_reparse_or_symlink(&m))
            && if rule.needs_admin {
                win_paths_eq(&raw, &canon)
            } else {
                prot.is_none_or(|p| check_win(&canon, p).is_ok())
            };
        if !root_ok {
            continue;
        }
        let canon_root = PathBuf::from(canon);
        let dirs = expand_dirs(&canon_root, rule.layout);
        if dirs.is_empty() {
            continue;
        }
        targets.push(WinTargetSpec {
            id: rule.id,
            title: rule.title,
            group: rule.group,
            path: canon_root,
            dirs,
            needs_admin: rule.needs_admin,
            selected: rule.selected,
            note: rule.note,
        });
    }
    targets
}

fn resolve_targets() -> Vec<WinTargetSpec> {
    let prot = build_protected_win(&[]);
    expand_targets(&env_bases(), Some(&prot))
}

fn dism_path_in(system_root: Option<&Path>) -> Option<PathBuf> {
    let p = system_root?.join("System32").join("Dism.exe");
    p.is_file().then_some(p)
}

fn dism_exit_result(code: i32, out: &str, err: &str) -> Result<(), String> {
    match code {
        0 | 3010 => Ok(()),
        _ => {
            let msg = err_text(out, err);
            if msg.is_empty() {
                Err(format!("DISM failed (exit {code})"))
            } else {
                Err(format!("DISM failed (exit {code}): {msg}"))
            }
        }
    }
}

#[cfg(any(windows, test))]
fn parse_delivery_optimization_bytes(out: &str) -> Option<u64> {
    out.lines().find_map(|l| l.trim().parse::<u64>().ok())
}

fn delivery_optimization_size() -> Option<u64> {
    #[cfg(windows)]
    {
        let (code, out, _) = run_cmd(
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "(Get-DeliveryOptimizationPerfSnap -WarningAction SilentlyContinue -ErrorAction Stop).CacheSizeBytes",
            ],
        )
        .ok()?;
        (code == 0).then(|| parse_delivery_optimization_bytes(&out))?
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn scan_items(tick: &(dyn Fn(f64) + Sync)) -> Vec<(&'static str, Item)> {
    let bases = env_bases();
    let prot = build_protected_win(&[]);
    let targets = expand_targets(&bases, Some(&prot));
    let step = 1.0 / (targets.len() as f64 + 2.0);
    let (mut items, rb_bytes, do_bytes) = thread::scope(|s| {
        let rb_handle = s.spawn(|| {
            let b = recycle_bin_size();
            tick(step);
            b
        });
        let do_handle = s.spawn(|| {
            // Takes seconds and only an administrator can clean it, so don't slow down other scans.
            let b = is_admin().then(delivery_optimization_size).flatten();
            tick(step);
            b
        });
        let handles: Vec<_> = targets
            .into_iter()
            .map(|t| {
                s.spawn(move || {
                    let bytes: u64 = t.dirs.iter().map(|d| dir_size(d)).sum();
                    tick(step);
                    (
                        t.group,
                        Item {
                            id: t.id.into(),
                            title: t.title.into(),
                            location: t.path.to_string_lossy().into_owned(),
                            bytes,
                            size_unknown: false,
                            selected: t.selected,
                            needs_admin: t.needs_admin,
                            note: t.note.map(str::to_string),
                        },
                    )
                })
            })
            .collect();
        let items: Vec<(&'static str, Item)> =
            handles.into_iter().map(|h| h.join().unwrap()).collect();
        let rb_bytes = rb_handle.join().unwrap();
        let do_bytes = do_handle.join().unwrap();
        (items, rb_bytes, do_bytes)
    });

    items.push((
        "windows",
        Item {
            id: "win.recycleBin".into(),
            title: "Recycle Bin".into(),
            location: "Recycle Bin".into(),
            bytes: rb_bytes,
            size_unknown: false,
            selected: false,
            needs_admin: false,
            note: None,
        },
    ));
    if let Some(bytes) = do_bytes {
        items.push((
            "windows",
            Item {
                id: "win.deliveryOptimization".into(),
                title: "Delivery Optimization files".into(),
                location: "Delivery Optimization cache".into(),
                bytes,
                size_unknown: false,
                selected: true,
                needs_admin: true,
                note: Some("Update files Windows keeps to share with other PCs.".into()),
            },
        ));
    }
    if dism_path_in(bases.system_root.as_deref()).is_some() {
        items.push((
            "windows",
            Item {
                id: "win.componentStore".into(),
                title: "Old Windows update files".into(),
                location: "Windows component store".into(),
                bytes: 0,
                size_unknown: true,
                selected: false,
                needs_admin: true,
                note: Some(
                    "Removes replaced versions of Windows updates. Size isn't known beforehand and it can take 10 minutes or more."
                        .into(),
                ),
            },
        ));
    }
    items
}

pub fn clean_item(item: &Item) -> CleanResult {
    if item.id == "win.recycleBin" {
        return match native::empty_recycle_bin() {
            Ok(()) => CleanResult {
                id: item.id.clone(),
                freed_bytes: item.bytes,
                skipped: 0,
                error: None,
            },
            Err(e) => err_result(&item.id, e),
        };
    }

    if item.id == "win.componentStore" {
        let Some(dism) = dism_path_in(env_bases().system_root.as_deref()) else {
            return err_result(&item.id, "Dism.exe not found");
        };
        let (_, free_before) = native::drive_info();
        let dism_str = dism.to_string_lossy();
        return match run_cmd(
            &dism_str,
            &[
                "/Online",
                "/Cleanup-Image",
                "/StartComponentCleanup",
                "/Quiet",
                "/NoRestart",
            ],
        ) {
            Ok((code, out, err)) => match dism_exit_result(code, &out, &err) {
                Ok(()) => {
                    let (_, free_after) = native::drive_info();
                    CleanResult {
                        id: item.id.clone(),
                        freed_bytes: free_after.saturating_sub(free_before),
                        skipped: 0,
                        error: None,
                    }
                }
                Err(e) => err_result(&item.id, e),
            },
            Err(e) => err_result(&item.id, e),
        };
    }

    if item.id == "win.deliveryOptimization" {
        let before = delivery_optimization_size().unwrap_or(item.bytes);
        return match run_cmd(
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Delete-DeliveryOptimizationCache -Force -ErrorAction Stop",
            ],
        ) {
            Ok((0, _, _)) => {
                // Unknown afterwards: claim nothing rather than everything.
                let after = delivery_optimization_size().unwrap_or(before);
                CleanResult {
                    id: item.id.clone(),
                    freed_bytes: before.saturating_sub(after),
                    skipped: 0,
                    error: None,
                }
            }
            Ok((code, out, err)) => {
                err_result(&item.id, format!("exit {code}: {}", err_text(&out, &err)))
            }
            Err(e) => err_result(&item.id, e),
        };
    }

    let path = match revalidate_win_path(&item.location) {
        Ok(p) => p,
        Err(e) => return err_result(&item.id, e),
    };
    let path_str = path.to_string_lossy();
    let target = resolve_targets()
        .into_iter()
        .find(|t| t.id == item.id && win_paths_eq(&t.path.to_string_lossy(), &path_str));
    let Some(target) = target.filter(|_| path.is_absolute() && path.components().count() > 2)
    else {
        return err_result(
            &item.id,
            format!("refusing invalid Windows path: {}", item.location),
        );
    };
    let (mut freed, mut skipped) = (0u64, 0u64);
    for dir in &target.dirs {
        let stats = clean_dir_contents(dir);
        freed += stats.freed;
        skipped += stats.skipped;
    }
    CleanResult {
        id: item.id.clone(),
        freed_bytes: freed,
        skipped,
        error: None,
    }
}

pub fn is_admin() -> bool {
    native::is_admin()
}

pub fn drive_info() -> DriveInfo {
    let (total_bytes, free_bytes) = native::drive_info();
    DriveInfo {
        letter: "C:".into(),
        total_bytes,
        free_bytes,
    }
}

/// Measured on disk: Windows' own total keeps the size items had when they were deleted, which is
/// far too high once a deleted folder has lost files.
fn recycle_bin_size() -> u64 {
    native::recycle_bin_dirs().iter().map(|d| dir_size(d)).sum()
}

#[cfg(windows)]
mod native {
    use std::mem::{size_of, size_of_val};
    use std::path::{Path, PathBuf};
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree, S_OK};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows_sys::Win32::UI::Shell::{
        SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW, SHQUERYRBINFO,
        SHQueryRecycleBinW,
    };

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;

    struct HandleGuard(HANDLE);

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            // SAFETY: HandleGuard owns a valid handle returned by OpenProcessToken.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    fn open_process_token() -> Option<HandleGuard> {
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: GetCurrentProcess returns a pseudo-handle valid for the current process,
        // and `token` is a valid out-pointer.
        let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
        (ok != 0).then(|| HandleGuard(token))
    }

    pub(super) fn is_admin() -> bool {
        let Some(token) = open_process_token() else {
            return false;
        };
        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        // SAFETY: `token.0` is an open TOKEN_QUERY handle; `elevation` is writable for
        // the size passed.
        let ok = unsafe {
            GetTokenInformation(
                token.0,
                TokenElevation,
                (&raw mut elevation).cast(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            )
        };
        ok != 0 && elevation.TokenIsElevated != 0
    }

    pub(super) fn drive_info() -> (u64, u64) {
        let root: Vec<u16> = "C:\\\0".encode_utf16().collect();
        let mut free_available = 0u64;
        let mut total_bytes = 0u64;
        // SAFETY: `root` is null-terminated UTF-16; output pointers are valid and aligned.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                root.as_ptr(),
                &mut free_available,
                &mut total_bytes,
                ptr::null_mut(),
            )
        };
        if ok != 0 {
            (total_bytes, free_available)
        } else {
            (0, 0)
        }
    }

    /// This user's Recycle Bin folder on every drive; emptying the bin touches only these.
    pub(super) fn recycle_bin_dirs() -> Vec<PathBuf> {
        let Some(sid) = current_user_sid() else {
            return Vec::new();
        };
        // SAFETY: `GetLogicalDrives` takes no arguments and returns a bitmask of drive letters.
        let mask = unsafe { GetLogicalDrives() };
        ('A'..='Z')
            .enumerate()
            .filter(|(bit, _)| mask & (1 << bit) != 0)
            .map(|(_, letter)| format!("{letter}:\\"))
            .filter(|root| {
                let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
                // SAFETY: `wide` is NUL-terminated UTF-16.
                let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
                kind == DRIVE_FIXED || kind == DRIVE_REMOVABLE
            })
            .map(|root| Path::new(&root).join("$Recycle.Bin").join(&sid))
            .collect()
    }

    fn current_user_sid() -> Option<String> {
        let token = open_process_token()?;
        // u64 keeps the buffer aligned for TOKEN_USER; a SID is at most 68 bytes.
        let mut buf = [0u64; 16];
        let mut ret_len = 0u32;
        // SAFETY: `token.0` is an open TOKEN_QUERY handle and `buf` is writable for the size passed.
        let ok = unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                buf.as_mut_ptr().cast(),
                size_of_val(&buf) as u32,
                &mut ret_len,
            )
        };
        if ok == 0 {
            return None;
        }
        let mut wide: *mut u16 = ptr::null_mut();
        // SAFETY: the call above filled `buf` with a TOKEN_USER whose SID pointer points into `buf`.
        let ok = unsafe {
            let user = &*buf.as_ptr().cast::<TOKEN_USER>();
            ConvertSidToStringSidW(user.User.Sid, &mut wide)
        };
        if ok == 0 {
            return None;
        }
        // SAFETY: on success `wide` is a NUL-terminated string that we must free with LocalFree.
        unsafe {
            let len = (0..).take_while(|&i| *wide.add(i) != 0).count();
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(wide, len));
            LocalFree(wide.cast());
            Some(sid)
        }
    }

    pub(super) fn empty_recycle_bin() -> Result<(), String> {
        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `null` queries all drives; `info.cbSize` is initialized as required.
        let hr = unsafe { SHQueryRecycleBinW(ptr::null(), &mut info) };
        if hr == S_OK && info.i64NumItems == 0 {
            return Ok(());
        }
        // SAFETY: null HWND and null root path empty the Recycle Bin on all drives with no UI.
        let hr = unsafe {
            SHEmptyRecycleBinW(
                ptr::null_mut(),
                ptr::null(),
                SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
            )
        };
        if hr == S_OK {
            Ok(())
        } else {
            Err(format!("SHEmptyRecycleBinW failed: 0x{:08x}", hr as u32))
        }
    }
}

#[cfg(not(windows))]
mod native {
    pub(super) fn is_admin() -> bool {
        false
    }

    pub(super) fn drive_info() -> (u64, u64) {
        (0, 0)
    }

    pub(super) fn recycle_bin_dirs() -> Vec<std::path::PathBuf> {
        Vec::new()
    }

    pub(super) fn empty_recycle_bin() -> Result<(), String> {
        Err("Recycle Bin is only supported on Windows".into())
    }
}

pub fn hiberfil_size() -> Option<u64> {
    fs::symlink_metadata(r"C:\hiberfil.sys")
        .ok()
        .map(|m| m.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static SEQ: AtomicUsize = AtomicUsize::new(0);
            let base = env::temp_dir()
                .canonicalize()
                .unwrap_or_else(|_| env::temp_dir());
            let dir = base.join(format!(
                "cleania-win-{tag}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn touch(root: &Path, rel: &[&str], data: &[u8]) -> PathBuf {
        let mut p = root.to_path_buf();
        for seg in rel {
            p.push(seg);
        }
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, data).unwrap();
        p
    }

    #[test]
    fn test_chromium_profiles_and_preserves_user_data() {
        let tmp = TempDir::new("chromium");
        let local = tmp.path().join("Local");
        let chrome = local.join("Google").join("Chrome").join("User Data");

        let root_shader = touch(&chrome, &["ShaderCache", "s.bin"], b"1234");
        let root_gr = touch(&chrome, &["GrShaderCache", "g.bin"], b"1234");
        let root_gd = touch(&chrome, &["GraphiteDawnCache", "gd.bin"], b"1234");
        let root_gpu = touch(&chrome, &["GPUPersistentCache", "gp.bin"], b"1234");

        let def_cache = touch(&chrome, &["Default", "Cache", "c.bin"], b"12345");
        let def_code = touch(&chrome, &["Default", "Code Cache", "cc.bin"], b"12345");
        let def_gpu = touch(&chrome, &["Default", "GPUCache", "g.bin"], b"12345");
        let def_dg = touch(&chrome, &["Default", "DawnGraphiteCache", "d.bin"], b"12");
        let def_dw = touch(&chrome, &["Default", "DawnWebGPUCache", "w.bin"], b"12");
        let guest_cache = touch(&chrome, &["Guest Profile", "Cache", "g.bin"], b"123");
        let p1_cache = touch(&chrome, &["Profile 1", "Cache", "p1.bin"], b"123");
        let p2_gpu = touch(&chrome, &["Profile 2", "GPUCache", "p2.bin"], b"123");

        let cookies = touch(&chrome, &["Default", "Network", "Cookies"], b"secret");
        let history = touch(&chrome, &["Default", "History"], b"history");
        let logins = touch(&chrome, &["Default", "Login Data"], b"logins");
        let ls = touch(&chrome, &["Default", "Local Storage", "ls.ldb"], b"ls");
        let p1_cookies = touch(&chrome, &["Profile 1", "Network", "Cookies"], b"p1");
        let non_prof = touch(&chrome, &["System Profile", "Cache", "keep.bin"], b"keep");
        let other = touch(&chrome, &["Snapshots", "Cache", "keep2.bin"], b"keep2");

        let bases = WinBases {
            local_app_data: Some(local),
            ..WinBases::default()
        };
        let specs = expand_targets(&bases, None);
        let spec = specs.iter().find(|s| s.id == "browser.chrome").unwrap();
        assert!(
            specs
                .iter()
                .filter(|s| s.group == "browsers")
                .all(|s| !s.selected)
        );
        assert_eq!(spec.group, "browsers");
        assert!(!spec.needs_admin);
        assert!(spec.note.is_some());
        assert_eq!(spec.dirs.len(), 12);

        for keep in [
            &cookies,
            &history,
            &logins,
            &ls,
            &p1_cookies,
            &non_prof,
            &other,
        ] {
            assert!(
                !spec.dirs.iter().any(|d| keep.starts_with(d)),
                "must not include {}",
                keep.display()
            );
        }

        let mut freed = 0u64;
        for d in &spec.dirs {
            freed += clean_dir_contents(d).freed;
        }
        assert!(freed > 0);
        for gone in [
            &root_shader,
            &root_gr,
            &root_gd,
            &root_gpu,
            &def_cache,
            &def_code,
            &def_gpu,
            &def_dg,
            &def_dw,
            &guest_cache,
            &p1_cache,
            &p2_gpu,
        ] {
            assert!(!gone.exists(), "should be deleted: {}", gone.display());
        }
        for keep in [
            &cookies,
            &history,
            &logins,
            &ls,
            &p1_cookies,
            &non_prof,
            &other,
        ] {
            assert!(keep.exists(), "must survive clean: {}", keep.display());
        }
    }

    #[test]
    fn test_firefox_only_cache2_and_startup_cache() {
        let tmp = TempDir::new("firefox");
        let local = tmp.path().join("Local");
        let profiles = local.join("Mozilla").join("Firefox").join("Profiles");

        let c1 = touch(&profiles, &["abc.default-release", "cache2", "e1"], b"111");
        let s1 = touch(
            &profiles,
            &["abc.default-release", "startupCache", "s1"],
            b"222",
        );
        let c2 = touch(&profiles, &["xyz.dev", "cache2", "e2"], b"333");
        let cookies = touch(&profiles, &["abc.default-release", "cookies.sqlite"], b"c");
        let places = touch(&profiles, &["abc.default-release", "places.sqlite"], b"p");
        let logins = touch(&profiles, &["abc.default-release", "logins.json"], b"l");

        let bases = WinBases {
            local_app_data: Some(local),
            ..WinBases::default()
        };
        let specs = expand_targets(&bases, None);
        let spec = specs.iter().find(|s| s.id == "browser.firefox").unwrap();
        assert_eq!(spec.group, "browsers");
        assert_eq!(spec.dirs.len(), 3);

        for d in &spec.dirs {
            clean_dir_contents(d);
        }
        assert!(!c1.exists() && !s1.exists() && !c2.exists());
        assert!(cookies.exists() && places.exists() && logins.exists());
    }

    #[test]
    fn test_inetcache_apps_and_windows_rules() {
        let tmp = TempDir::new("winrules");
        let local = tmp.path().join("Local");
        let roaming = tmp.path().join("Roaming");
        let sys = tmp.path().join("Windows");
        let prog = tmp.path().join("ProgramData");

        let ie_file = touch(
            &local,
            &["Microsoft", "Windows", "INetCache", "IE", "f.tmp"],
            b"ie",
        );
        let outlook = touch(
            &local,
            &[
                "Microsoft",
                "Windows",
                "INetCache",
                "Content.Outlook",
                "A1",
                "doc.docx",
            ],
            b"keep",
        );
        let mso = touch(
            &local,
            &["Microsoft", "Windows", "INetCache", "Content.MSO", "x.xlsx"],
            b"keep",
        );

        touch(
            &prog,
            &["Microsoft", "Windows", "WER", "ReportArchive", "r1"],
            b"1",
        );
        touch(&sys, &["Logs", "CBS", "cbs.log"], b"1");
        touch(&local, &["D3DSCache", "s.bin"], b"1");
        touch(&local, &["NVIDIA", "DXCache", "n.bin"], b"1");
        touch(&local, &["AMD", "VkCache", "a.bin"], b"1");

        let code_cache = touch(&roaming, &["Code", "CachedData", "d.bin"], b"123");
        let code_vsix = touch(&roaming, &["Code", "CachedExtensionVSIXs", "v"], b"123");
        let code_logs = touch(&roaming, &["Code", "logs", "main.log"], b"123");
        let code_settings = touch(&roaming, &["Code", "User", "settings.json"], b"{}");
        touch(&roaming, &["discord", "Cache", "dc"], b"1");
        touch(
            &local,
            &["Steam", "htmlcache", "Default", "Cache", "s"],
            b"1",
        );
        // Empty root with no matching cache dirs must be dropped.
        fs::create_dir_all(local.join("Vivaldi").join("User Data").join("Default")).unwrap();

        let bases = WinBases {
            system_root: Some(sys),
            local_app_data: Some(local),
            app_data: Some(roaming),
            program_data: Some(prog),
            ..WinBases::default()
        };
        let specs = expand_targets(&bases, None);

        let inet = specs.iter().find(|s| s.id == "win.internetCache").unwrap();
        assert_eq!(inet.group, "windows");
        assert_eq!(inet.dirs.len(), 1);
        assert!(inet.selected && !inet.needs_admin);
        for d in &inet.dirs {
            clean_dir_contents(d);
        }
        assert!(!ie_file.exists());
        assert!(outlook.exists() && mso.exists());

        let wer = specs.iter().find(|s| s.id == "win.errorReports").unwrap();
        assert!(wer.needs_admin && wer.selected);
        let logs = specs.iter().find(|s| s.id == "win.logs").unwrap();
        assert!(logs.needs_admin && logs.selected);
        for id in [
            "win.shaderCache.directx",
            "win.shaderCache.nvidia",
            "win.shaderCache.amd",
        ] {
            let s = specs.iter().find(|s| s.id == id).unwrap();
            assert!(!s.selected && !s.needs_admin);
            assert_eq!(s.note, Some(SHADER_NOTE));
        }

        let vscode = specs.iter().find(|s| s.id == "app.vscode").unwrap();
        assert_eq!(vscode.group, "apps");
        for d in &vscode.dirs {
            clean_dir_contents(d);
        }
        assert!(!code_cache.exists() && !code_vsix.exists() && !code_logs.exists());
        assert!(code_settings.exists());

        assert!(specs.iter().any(|s| s.id == "app.discord"));
        assert!(specs.iter().any(|s| s.id == "app.steam"));
        assert!(!specs.iter().any(|s| s.id == "browser.vivaldi"));
    }

    #[cfg(windows)]
    #[test]
    fn test_drive_info_windows() {
        let info = drive_info();
        assert_eq!(info.letter, "C:");
        assert!(info.free_bytes > 0, "expected free_bytes > 0");
        assert!(
            info.total_bytes >= info.free_bytes,
            "expected total_bytes >= free_bytes"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_symlink_inside_root_not_followed() {
        let tmp = TempDir::new("symlink");
        let local = tmp.path().join("Local");
        let victim = tmp.path().join("victim");
        let precious = touch(&victim, &["precious.txt"], b"keep");
        let def = local
            .join("Google")
            .join("Chrome")
            .join("User Data")
            .join("Default");
        fs::create_dir_all(&def).unwrap();
        std::os::unix::fs::symlink(&victim, def.join("Cache")).unwrap();

        let bases = WinBases {
            local_app_data: Some(local),
            ..WinBases::default()
        };
        let specs = expand_targets(&bases, None);
        assert!(!specs.iter().any(|s| s.id == "browser.chrome"));
        assert!(precious.exists());
    }

    #[cfg(windows)]
    #[test]
    fn test_junction_inside_root_not_followed() {
        use std::process::Command;

        let tmp = TempDir::new("junction");
        let local = tmp.path().join("Local");
        let victim = tmp.path().join("victim");
        let precious = touch(&victim, &["precious.txt"], b"keep");
        let def = local
            .join("Google")
            .join("Chrome")
            .join("User Data")
            .join("Default");
        fs::create_dir_all(&def).unwrap();
        let link = def.join("Cache");
        let status = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &link.to_string_lossy(),
                &victim.to_string_lossy(),
            ])
            .status()
            .unwrap();
        assert!(status.success());

        let bases = WinBases {
            local_app_data: Some(local),
            ..WinBases::default()
        };
        let specs = expand_targets(&bases, None);
        assert!(!specs.iter().any(|s| s.id == "browser.chrome"));
        assert!(precious.exists());
        let _ = fs::remove_dir(&link);
    }

    #[test]
    fn test_dism_exit_result() {
        assert_eq!(dism_exit_result(0, "", ""), Ok(()));
        assert_eq!(dism_exit_result(3010, "reboot required", ""), Ok(()));
        let err = dism_exit_result(740, "", "elevation required").unwrap_err();
        assert!(err.contains("740") && err.contains("elevation required"));
        let err_empty = dism_exit_result(1, "", "").unwrap_err();
        assert!(err_empty.contains("exit 1"));
    }

    #[test]
    fn test_dism_path_in_missing_and_present() {
        assert!(dism_path_in(None).is_none());
        let tmp = TempDir::new("dism");
        assert!(dism_path_in(Some(tmp.path())).is_none());
        let exe = touch(tmp.path(), &["System32", "Dism.exe"], b"stub");
        assert_eq!(dism_path_in(Some(tmp.path())), Some(exe));
    }

    #[test]
    fn test_parse_delivery_optimization_bytes() {
        assert_eq!(
            parse_delivery_optimization_bytes("123456\r\n"),
            Some(123456)
        );
        assert_eq!(parse_delivery_optimization_bytes("0\n"), Some(0));
        assert_eq!(parse_delivery_optimization_bytes(""), None);
        assert_eq!(parse_delivery_optimization_bytes("error"), None);
    }
}
