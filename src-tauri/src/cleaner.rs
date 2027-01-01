use crate::state::BusyGuard;
use cleania::engine::{
    self, CompactEvent, CompactResult, DriveInfo, ItemEvent, ScanOptions, ScanReport,
};
use cleania::wsl;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::{env, fs};
use tauri::State;
use tauri::ipc::Channel;

/// Shared state for the Windows + WSL cleaner.
#[derive(Default)]
pub struct CleanerState {
    last_report: Arc<Mutex<Option<ScanReport>>>,
    busy: Arc<AtomicBool>,
}

/// Persisted user cleaner preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub dev_roots: Vec<String>,
    pub paths: Vec<String>,
    pub dev_caches: bool,
    pub docker: bool,
    pub dev_min_age_days: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dev_roots: Vec::new(),
            paths: Vec::new(),
            dev_caches: true,
            docker: false,
            dev_min_age_days: 0,
        }
    }
}

/// Summary returned after cleaning selected cleaner items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanResponse {
    pub freed_bytes: u64,
    pub drive: DriveInfo,
}

/// Summary returned after compacting WSL virtual disks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactResponse {
    pub results: Vec<CompactResult>,
    pub drive: DriveInfo,
}

pub(crate) fn app_data_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("cleania")
}

fn settings_path_in(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

fn load_settings_from(path: &Path) -> Settings {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_settings_to(path: &Path, settings: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("write {}: {e}", path.display()))
}

fn filter_clean_ids(report: &ScanReport, ids: Vec<String>) -> Vec<String> {
    let known: HashSet<&str> = report
        .groups
        .iter()
        .flat_map(|g| g.items.iter().map(|i| i.id.as_str()))
        .collect();
    ids.into_iter()
        .filter(|id| known.contains(id.as_str()))
        .collect()
}

/// Load saved cleaner settings from `%LOCALAPPDATA%\cleania\settings.json`.
#[tauri::command]
pub async fn cleaner_settings() -> Result<Settings, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let path = settings_path_in(&app_data_dir());
        Ok(load_settings_from(&path))
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Persist cleaner settings to `%LOCALAPPDATA%\cleania\settings.json`.
#[tauri::command]
pub async fn cleaner_save_settings(settings: Settings) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = settings_path_in(&app_data_dir());
        save_settings_to(&path, &settings)
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Run a dry-run cleaner scan and cache the resulting report.
#[tauri::command]
pub async fn cleaner_scan(
    options: ScanOptions,
    on_progress: Channel<u8>,
    state: State<'_, CleanerState>,
) -> Result<ScanReport, String> {
    let guard = BusyGuard::try_acquire(&state.busy)?;
    let last_report = Arc::clone(&state.last_report);

    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let report = engine::scan(&options, |p| {
            let _ = on_progress.send(p);
        });
        let mut lock = last_report
            .lock()
            .map_err(|_| "Cleaner state lock poisoned.".to_string())?;
        *lock = Some(report.clone());
        Ok(report)
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Clean the selected item IDs from the most recent scan report.
#[tauri::command]
pub async fn cleaner_clean(
    ids: Vec<String>,
    on_event: Channel<ItemEvent>,
    state: State<'_, CleanerState>,
) -> Result<CleanResponse, String> {
    let guard = BusyGuard::try_acquire(&state.busy)?;
    let last_report = Arc::clone(&state.last_report);

    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let report = {
            let lock = last_report
                .lock()
                .map_err(|_| "Cleaner state lock poisoned.".to_string())?;
            lock.clone()
                .ok_or_else(|| "No scan results available. Scan first.".to_string())?
        };
        let valid_ids = filter_clean_ids(&report, ids);
        let mut freed_bytes = 0u64;
        engine::clean(&report, &valid_ids, |ev| {
            if let ItemEvent::ItemDone { ref result } = ev
                && result.error.is_none()
            {
                freed_bytes += result.freed_bytes;
            }
            let _ = on_event.send(ev);
        });
        let drive = engine::drive_info();
        Ok(CleanResponse { freed_bytes, drive })
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Shut down WSL and compact registered distro VHDX disks.
#[tauri::command]
pub async fn cleaner_compact(
    on_event: Channel<CompactEvent>,
    state: State<'_, CleanerState>,
) -> Result<CompactResponse, String> {
    let guard = BusyGuard::try_acquire(&state.busy)?;
    let last_report = Arc::clone(&state.last_report);

    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let cached = {
            let lock = last_report
                .lock()
                .map_err(|_| "Cleaner state lock poisoned.".to_string())?;
            lock.as_ref().map(|r| (r.launched_from_wsl, r.admin))
        };
        let (launched_from_wsl, is_admin) =
            cached.unwrap_or_else(|| (wsl::launched_from_wsl(), engine::is_admin()));

        if launched_from_wsl {
            return Err(
                "Open this app from Windows, not from a WSL terminal, to compact.".to_string(),
            );
        }
        if !is_admin {
            return Err("Administrator rights are required to compact WSL disks.".to_string());
        }

        let results = engine::compact(|ev| {
            let _ = on_event.send(ev);
        });
        let drive = engine::drive_info();
        Ok(CompactResponse { results, drive })
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Validate and normalize a user-selected custom target or dev root path.
#[tauri::command]
pub async fn validate_target(raw: String, for_dev: bool) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || engine::validate_target(&raw, for_dev))
        .await
        .map_err(|e| format!("Task failed: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use cleania::engine::{Group, Item};

    #[test]
    fn test_settings_defaults_and_round_trip() {
        let def = Settings::default();
        assert_eq!(
            def,
            Settings {
                dev_roots: vec![],
                paths: vec![],
                dev_caches: true,
                docker: false,
                dev_min_age_days: 0,
            }
        );
        let legacy: Settings = serde_json::from_str(
            r#"{"devRoots":["C:\\code"],"paths":[],"devCaches":false,"docker":true}"#,
        )
        .unwrap();
        assert_eq!(legacy.dev_min_age_days, 0);
        assert!(!legacy.dev_caches && legacy.docker);

        let partial: Settings = serde_json::from_str(r#"{"docker":true}"#).unwrap();
        assert!(partial.dev_caches);
        assert!(partial.docker);
        assert_eq!(partial.dev_min_age_days, 0);

        let dir = env::temp_dir().join(format!("cleania_app_settings_test_{}", std::process::id()));
        let path = settings_path_in(&dir);
        let saved = Settings {
            dev_roots: vec![r"C:\code".into()],
            paths: vec![r"wsl:Ubuntu:/tmp/x".into()],
            dev_caches: false,
            docker: true,
            dev_min_age_days: 14,
        };
        save_settings_to(&path, &saved).unwrap();
        assert_eq!(load_settings_from(&path), saved);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_filter_clean_ids() {
        let report = ScanReport {
            drive: DriveInfo::default(),
            admin: false,
            launched_from_wsl: false,
            groups: vec![Group {
                id: "windows".into(),
                title: "Windows".into(),
                items: vec![Item {
                    id: "win.temp".into(),
                    title: "Temp".into(),
                    location: r"C:\Temp".into(),
                    bytes: 10,
                    size_unknown: false,
                    selected: true,
                    needs_admin: false,
                    note: None,
                }],
            }],
            wsl_disks: vec![],
            errors: vec![],
        };
        assert_eq!(
            filter_clean_ids(&report, vec!["win.temp".into(), "bogus".into()]),
            vec!["win.temp".to_string()]
        );
    }
}
