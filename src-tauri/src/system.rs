use cleania::{engine, util, wsl};
use serde::Serialize;
use std::path::Path;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_opener::OpenerExt;

/// Startup environment metadata stored in Tauri state.
pub struct AppMeta {
    pub mica: bool,
}

/// Application environment details exposed to the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: String,
    pub admin: bool,
    pub mica: bool,
    pub launched_from_wsl: bool,
}

/// Summary of a mounted fixed or removable drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveView {
    pub path: String,
    pub label: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

pub(crate) fn parse_windows_build(ver_out: &str) -> Option<u32> {
    let inner = ver_out
        .split_once('[')
        .and_then(|(_, rest)| rest.split_once(']'))
        .map_or(ver_out, |(inside, _)| inside);
    let token = inner.split_whitespace().find(|t| t.contains('.'))?;
    let mut parts = token.split('.');
    let _major: u32 = parts.next()?.parse().ok()?;
    let _minor: u32 = parts.next()?.parse().ok()?;
    parts.next()?.parse().ok()
}

pub(crate) fn is_win11_or_newer() -> bool {
    if !cfg!(windows) {
        return false;
    }
    util::run_cmd("cmd", &["/c", "ver"])
        .ok()
        .filter(|(code, _, _)| *code == 0)
        .and_then(|(_, out, _)| parse_windows_build(&out))
        .is_some_and(|build| build >= 22000)
}

pub(crate) fn relaunch_ps_script(exe: &Path) -> String {
    let escaped = exe.to_string_lossy().replace('\'', "''");
    format!("Start-Process -FilePath '{escaped}' -Verb RunAs")
}

fn file_path_to_string(fp: FilePath) -> Result<String, String> {
    fp.into_path()
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| format!("Invalid path: {e}"))
}

#[cfg(windows)]
fn list_drives_blocking() -> Vec<DriveView> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;

    // SAFETY: `GetLogicalDrives` takes no arguments and returns a bitmask of drive letters.
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();

    for bit in 0..26u32 {
        if (mask & (1 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit as u8) as char;
        let path = format!("{letter}:\\");
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();

        // SAFETY: `wide` is a valid NUL-terminated UTF-16 string for the duration of the call.
        let drive_type = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if drive_type != DRIVE_FIXED && drive_type != DRIVE_REMOVABLE {
            continue;
        }

        let mut free_avail = 0u64;
        let mut total_bytes = 0u64;
        // SAFETY: `wide` is NUL-terminated and output pointers point to valid stack `u64`s.
        let ok_space = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_avail,
                &mut total_bytes,
                std::ptr::null_mut(),
            )
        } != 0;
        if !ok_space {
            continue;
        }

        let mut vol_buf = [0u16; 261];
        // SAFETY: `wide` is NUL-terminated and `vol_buf` provides `vol_buf.len()` writable UTF-16 units.
        let ok_vol = unsafe {
            GetVolumeInformationW(
                wide.as_ptr(),
                vol_buf.as_mut_ptr(),
                vol_buf.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        } != 0;
        let label = if ok_vol {
            let len = vol_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(vol_buf.len());
            String::from_utf16_lossy(&vol_buf[..len])
        } else {
            String::new()
        };

        drives.push(DriveView {
            path,
            label,
            total_bytes,
            free_bytes: free_avail,
        });
    }

    drives
}

#[cfg(not(windows))]
fn list_drives_blocking() -> Vec<DriveView> {
    Vec::new()
}

/// Return application version, elevation, Mica, and WSL launch status.
#[tauri::command]
pub async fn app_info(app: AppHandle, meta: State<'_, AppMeta>) -> Result<AppInfo, String> {
    let version = app.package_info().version.to_string();
    let mica = meta.mica;
    tauri::async_runtime::spawn_blocking(move || {
        let (admin, launched_from_wsl) = std::thread::scope(|s| {
            let h_admin = s.spawn(engine::is_admin);
            let h_wsl = s.spawn(wsl::launched_from_wsl);
            (
                h_admin.join().unwrap_or(false),
                h_wsl.join().unwrap_or(false),
            )
        });
        AppInfo {
            version,
            admin,
            mica,
            launched_from_wsl,
        }
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))
}

/// List fixed and removable Windows drives with labels and byte capacities.
#[tauri::command]
pub async fn list_drives() -> Result<Vec<DriveView>, String> {
    tauri::async_runtime::spawn_blocking(list_drives_blocking)
        .await
        .map_err(|e| format!("Task failed: {e}"))
}

/// Open a native folder picker dialog and return the chosen path.
#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .blocking_pick_folder()
            .map(file_path_to_string)
            .transpose()
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Open a native file picker dialog and return the chosen path.
#[tauri::command]
pub async fn pick_file(app: AppHandle) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .blocking_pick_file()
            .map(file_path_to_string)
            .transpose()
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Reveal `path` in Windows Explorer.
#[tauri::command]
pub async fn reveal(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        tauri_plugin_opener::reveal_item_in_dir(Path::new(&path)).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Open `path` with the default system handler.
#[tauri::command]
pub async fn open_path(path: String, app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.opener()
            .open_path(path, None::<&str>)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Relaunch the application elevated as administrator and exit the current instance.
#[tauri::command]
pub async fn relaunch_admin(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let exe = std::env::current_exe()
            .map_err(|_| "Could not locate current executable.".to_string())?;
        let ps = relaunch_ps_script(&exe);
        let ok = util::run_cmd("powershell", &["-NoProfile", "-Command", &ps])
            .is_ok_and(|(code, _, _)| code == 0);
        if ok {
            app.exit(0);
            Ok(())
        } else {
            Err("Administrator rights were not granted.".to_string())
        }
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_relaunch_escape() {
        assert_eq!(
            relaunch_ps_script(Path::new(r"C:\Users\O'Brien\cleania-gui.exe")),
            r"Start-Process -FilePath 'C:\Users\O''Brien\cleania-gui.exe' -Verb RunAs"
        );
    }

    #[test]
    fn test_parse_windows_build() {
        assert_eq!(
            parse_windows_build("\r\nMicrosoft Windows [Version 10.0.22631.4460]\r\n"),
            Some(22631)
        );
        assert_eq!(
            parse_windows_build("Microsoft Windows [Versión 10.0.19045.5011]"),
            Some(19045)
        );
        assert_eq!(parse_windows_build("unexpected"), None);
    }
}
