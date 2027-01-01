use crate::util::{Target, build_protected_win, target_display, validate_one};
use crate::{dev, win, wsl};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::thread;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ScanOptions {
    pub dev_roots: Vec<String>,
    pub paths: Vec<String>,
    pub dev_caches: bool,
    pub docker: bool,
    pub skip_windows: bool,
    pub skip_wsl: bool,
    pub dev_min_age_days: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveInfo {
    pub letter: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub title: String,
    pub location: String,
    pub bytes: u64,
    #[serde(default)]
    pub size_unknown: bool,
    pub selected: bool,
    pub needs_admin: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub title: String,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WslDisk {
    pub distro: String,
    pub path: String,
    pub file_bytes: u64,
    pub used_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub drive: DriveInfo,
    pub admin: bool,
    pub launched_from_wsl: bool,
    pub groups: Vec<Group>,
    pub wsl_disks: Vec<WslDisk>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanResult {
    pub id: String,
    pub freed_bytes: u64,
    pub skipped: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactResult {
    pub distro: String,
    pub before_bytes: u64,
    pub after_bytes: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ItemEvent {
    ItemStarted { id: String },
    ItemDone { result: CleanResult },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum CompactEvent {
    ShuttingDownWsl { round: u32 },
    DiskLocked { distro: String },
    DiskStarted { distro: String },
    DiskProgress { distro: String, percent: u8 },
    DiskDone { result: CompactResult },
}

pub(crate) fn err_result(id: &str, msg: impl Into<String>) -> CleanResult {
    CleanResult {
        id: id.to_string(),
        freed_bytes: 0,
        skipped: 0,
        error: Some(msg.into()),
    }
}

#[derive(Debug, Default)]
pub struct ValidatedTargets {
    pub paths: Vec<Target>,
    pub dev_roots: Vec<Target>,
}

pub fn validate_targets(
    paths: &[String],
    dev_roots: &[String],
    distros: &[wsl::Distro],
) -> Result<ValidatedTargets, String> {
    if paths.is_empty() && dev_roots.is_empty() {
        return Ok(ValidatedTargets::default());
    }
    let reg_vhdxs: Vec<String> = distros
        .iter()
        .filter(|d| d.has_vhdx)
        .map(|d| d.vhdx_path.clone())
        .collect();
    let prot = build_protected_win(&reg_vhdxs);
    let mut homes = HashMap::new();
    let mut out = ValidatedTargets {
        paths: Vec::with_capacity(paths.len()),
        dev_roots: Vec::with_capacity(dev_roots.len()),
    };
    for raw in paths {
        out.paths.push(validate_one(raw, false, &prot, &mut homes)?);
    }
    for raw in dev_roots {
        out.dev_roots
            .push(validate_one(raw, true, &prot, &mut homes)?);
    }
    Ok(out)
}

pub fn is_admin() -> bool {
    win::is_admin()
}

pub fn drive_info() -> DriveInfo {
    win::drive_info()
}

pub fn validate_target(raw: &str, for_dev: bool) -> Result<String, String> {
    let distros = wsl::discover_distros().map_err(|e| format!("WSL discovery failed: {e}"))?;
    let reg_vhdxs: Vec<String> = distros
        .iter()
        .filter(|d| d.has_vhdx)
        .map(|d| d.vhdx_path.clone())
        .collect();
    let prot = build_protected_win(&reg_vhdxs);
    let mut homes = HashMap::new();
    let target = validate_one(raw, for_dev, &prot, &mut homes)?;
    Ok(target_display(&target))
}

struct ProgressTracker<'a, F> {
    total: f64,
    state: Mutex<(f64, u8)>,
    on_progress: &'a F,
}

impl<'a, F: Fn(u8) + Sync> ProgressTracker<'a, F> {
    fn new(total: f64, on_progress: &'a F) -> Self {
        Self {
            total: total.max(1.0),
            state: Mutex::new((0.0, 0)),
            on_progress,
        }
    }

    fn tick(&self, frac: f64) {
        let mut guard = self.state.lock().unwrap();
        guard.0 = (guard.0 + frac).min(self.total);
        let pct = ((guard.0 / self.total) * 100.0).floor().clamp(0.0, 99.0) as u8;
        if pct > guard.1 {
            guard.1 = pct;
            (self.on_progress)(pct);
        }
    }

    fn run_unit<R>(&self, f: impl FnOnce(&(dyn Fn(f64) + Sync)) -> R) -> R {
        let ticked = Mutex::new(0.0f64);
        let unit_tick = |frac: f64| {
            let mut sum = ticked.lock().unwrap();
            let clamped = frac.max(0.0).min((1.0 - *sum).max(0.0));
            *sum += clamped;
            if clamped > 0.0 {
                self.tick(clamped);
            }
        };
        let out = f(&unit_tick);
        let rem = (1.0 - *ticked.lock().unwrap()).max(0.0);
        if rem > 0.0 {
            self.tick(rem);
        }
        out
    }
}

pub fn scan(opts: &ScanOptions, on_progress: impl Fn(u8) + Sync) -> ScanReport {
    scan_inner(opts, None, None, &on_progress)
}

pub fn scan_with_validated(
    opts: &ScanOptions,
    distros: Option<&[wsl::Distro]>,
    validated: ValidatedTargets,
) -> ScanReport {
    scan_inner(opts, distros, Some(validated), &|_| {})
}

fn scan_inner(
    opts: &ScanOptions,
    known_distros: Option<&[wsl::Distro]>,
    validated: Option<ValidatedTargets>,
    on_progress: &(impl Fn(u8) + Sync),
) -> ScanReport {
    // Distros are also needed under --skip-wsl when targets must be checked against their disks.
    let need_distros = known_distros.is_none()
        && (!opts.skip_wsl
            || (validated.is_none() && (!opts.paths.is_empty() || !opts.dev_roots.is_empty())));

    let (drive, admin, launched_from_wsl, distro_res) = thread::scope(|s| {
        let h_drive = s.spawn(win::drive_info);
        let h_admin = s.spawn(win::is_admin);
        let h_wsl = s.spawn(wsl::launched_from_wsl);
        let h_distros = need_distros.then(|| s.spawn(wsl::discover_distros));
        (
            h_drive.join().unwrap(),
            h_admin.join().unwrap(),
            h_wsl.join().unwrap(),
            h_distros.map(|h| h.join().unwrap()),
        )
    });

    let mut errors = Vec::new();
    let owned_distros = match distro_res {
        Some(Ok(d)) => d,
        Some(Err(e)) => {
            errors.push(format!("WSL discovery failed: {e}"));
            Vec::new()
        }
        None => Vec::new(),
    };
    let distros: &[wsl::Distro] = known_distros.unwrap_or(&owned_distros);
    let wsl_distros: &[wsl::Distro] = if opts.skip_wsl { &[] } else { distros };

    let (path_targets, dev_targets) = if let Some(v) = validated {
        (v.paths, v.dev_roots)
    } else if opts.paths.is_empty() && opts.dev_roots.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        let reg_vhdxs: Vec<String> = distros
            .iter()
            .filter(|d| d.has_vhdx)
            .map(|d| d.vhdx_path.clone())
            .collect();
        let prot = build_protected_win(&reg_vhdxs);
        let mut homes = HashMap::new();
        let mut path_targets = Vec::new();
        for raw in &opts.paths {
            match validate_one(raw, false, &prot, &mut homes) {
                Ok(t) => path_targets.push(t),
                Err(e) => errors.push(format!("Refusing target '{raw}': {e}")),
            }
        }
        let mut dev_targets = Vec::new();
        for raw in &opts.dev_roots {
            match validate_one(raw, true, &prot, &mut homes) {
                Ok(t) => dev_targets.push(t),
                Err(e) => errors.push(format!("Refusing target '{raw}': {e}")),
            }
        }
        (path_targets, dev_targets)
    };

    let units = 1
        + usize::from(!opts.skip_windows)
        + usize::from(!opts.skip_wsl)
        + usize::from(!dev_targets.is_empty())
        + usize::from(opts.dev_caches)
        + usize::from(opts.docker)
        + usize::from(!path_targets.is_empty());
    let progress = ProgressTracker::new(units as f64, on_progress);
    progress.tick(1.0);

    let (win_items, wsl_scan, dev_res, caches_res, docker_res, paths_res) = thread::scope(|s| {
        let h_win = s.spawn(|| {
            if opts.skip_windows {
                Vec::new()
            } else {
                progress.run_unit(|tick| win::scan_items(tick))
            }
        });
        let h_wsl = s.spawn(|| {
            if opts.skip_wsl {
                wsl::WslScan::default()
            } else {
                progress.run_unit(|tick| wsl::scan_wsl(distros, tick))
            }
        });
        let h_dev = s.spawn(|| {
            if dev_targets.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                progress.run_unit(|tick| dev::scan_dev(&dev_targets, opts.dev_min_age_days, tick))
            }
        });
        let h_caches = s.spawn(|| {
            if opts.dev_caches {
                progress.run_unit(|tick| dev::scan_caches(wsl_distros, !opts.skip_windows, tick))
            } else {
                (Vec::new(), Vec::new())
            }
        });
        let h_docker = s.spawn(|| {
            if opts.docker {
                progress.run_unit(|tick| dev::scan_docker(wsl_distros, !opts.skip_windows, tick))
            } else {
                (Vec::new(), Vec::new())
            }
        });
        let h_paths = s.spawn(|| {
            if path_targets.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                progress.run_unit(|tick| dev::scan_paths(&path_targets, tick))
            }
        });
        (
            h_win.join().unwrap(),
            h_wsl.join().unwrap(),
            h_dev.join().unwrap(),
            h_caches.join().unwrap(),
            h_docker.join().unwrap(),
            h_paths.join().unwrap(),
        )
    });

    let mut groups = Vec::new();
    let (mut windows, mut browsers, mut apps) = (Vec::new(), Vec::new(), Vec::new());
    for (gid, item) in win_items {
        match gid {
            "windows" => windows.push(item),
            "browsers" => browsers.push(item),
            "apps" => apps.push(item),
            _ => {}
        }
    }
    for (gid, title, items) in [
        ("windows", "Windows", windows),
        ("browsers", "Browsers", browsers),
        ("apps", "Applications", apps),
    ] {
        if !items.is_empty() {
            groups.push(Group {
                id: gid.into(),
                title: title.into(),
                items,
            });
        }
    }
    for g in wsl_scan.groups {
        if !g.items.is_empty() {
            groups.push(g);
        }
    }
    if !dev_res.0.is_empty() {
        groups.push(Group {
            id: "dev".into(),
            title: "Project build folders".into(),
            items: dev_res.0,
        });
    }
    if !caches_res.0.is_empty() {
        groups.push(Group {
            id: "caches".into(),
            title: "Package caches".into(),
            items: caches_res.0,
        });
    }
    if !docker_res.0.is_empty() {
        groups.push(Group {
            id: "docker".into(),
            title: "Docker".into(),
            items: docker_res.0,
        });
    }
    if !paths_res.0.is_empty() {
        groups.push(Group {
            id: "custom".into(),
            title: "Your selections".into(),
            items: paths_res.0,
        });
    }
    if !wsl_scan.vmdisks.is_empty() {
        groups.push(Group {
            id: "vmdisks".into(),
            title: "Other VM disks".into(),
            items: wsl_scan.vmdisks,
        });
    }

    errors.extend(wsl_scan.errors);
    errors.extend(dev_res.1);
    errors.extend(caches_res.1);
    errors.extend(docker_res.1);
    errors.extend(paths_res.1);

    ScanReport {
        drive,
        admin,
        launched_from_wsl,
        groups,
        wsl_disks: wsl_scan.disks,
        errors,
    }
}

pub fn clean(report: &ScanReport, ids: &[String], mut on_item: impl FnMut(ItemEvent)) {
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    if wanted.is_empty() {
        return;
    }

    // Read registered distro disks fresh: the report may predate a new distro or omit
    // them entirely (--skip-wsl). Registry only, so no WSL VM is started.
    let mut reg_vhdxs: Vec<String> = report.wsl_disks.iter().map(|d| d.path.clone()).collect();
    match wsl::discover_distros() {
        Ok(distros) => reg_vhdxs.extend(
            distros
                .into_iter()
                .filter(|d| d.has_vhdx)
                .map(|d| d.vhdx_path),
        ),
        // Without the list we can't tell which disks to protect. There is none outside Windows.
        Err(e) if cfg!(windows) => {
            for id in ids {
                let result = err_result(id, format!("can't check WSL disks: {e}"));
                on_item(ItemEvent::ItemDone { result });
            }
            return;
        }
        Err(_) => {}
    }
    let prot = build_protected_win(&reg_vhdxs);
    let mut homes: HashMap<String, Vec<String>> = HashMap::new();
    let mut touched_distros: Vec<String> = Vec::new();
    let mut seen_distros: HashSet<String> = HashSet::new();

    let mut run_group = |group_id: &str, pnpm_only: Option<bool>| {
        for group in &report.groups {
            let matches_group = if group_id == "wsl:" {
                group.id.starts_with("wsl:")
            } else {
                group.id == group_id
            };
            if !matches_group {
                continue;
            }
            for item in &group.items {
                if !wanted.contains(item.id.as_str()) {
                    continue;
                }
                if let Some(want_pnpm) = pnpm_only {
                    let is_pnpm = dev::is_pnpm_prune_item(item);
                    if is_pnpm != want_pnpm {
                        continue;
                    }
                }
                on_item(ItemEvent::ItemStarted {
                    id: item.id.clone(),
                });
                let result = match group.id.as_str() {
                    "custom" => dev::clean_custom_item(item, &prot, &mut homes),
                    "dev" => dev::clean_dev_item(item, &prot, &mut homes),
                    "caches" => dev::clean_cache_item(item, &prot, &mut homes),
                    "docker" => dev::clean_docker_item(item),
                    "windows" | "browsers" | "apps" => win::clean_item(item),
                    "vmdisks" => dev::clean_vmdisk_item(item, &prot),
                    id if id.starts_with("wsl:") => wsl::clean_item(item),
                    _ => err_result(&item.id, format!("unknown group: {}", group.id)),
                };
                if result.error.is_none()
                    && let Some(distro) = item_wsl_distro(&group.id, item)
                    && seen_distros.insert(distro.clone())
                {
                    touched_distros.push(distro);
                }
                on_item(ItemEvent::ItemDone { result });
            }
        }
    };

    // Execution order: custom -> dev -> caches (pnpm prune last) -> docker -> windows -> browsers -> apps -> wsl -> vmdisks
    run_group("custom", None);
    run_group("dev", None);
    run_group("caches", Some(false));
    run_group("caches", Some(true));
    run_group("docker", None);
    run_group("windows", None);
    run_group("browsers", None);
    run_group("apps", None);
    run_group("wsl:", None);
    run_group("vmdisks", None);

    for distro in &touched_distros {
        wsl::fstrim_distro(distro);
    }
}

fn item_wsl_distro(group_id: &str, item: &Item) -> Option<String> {
    if let Some(d) = group_id.strip_prefix("wsl:") {
        return Some(d.to_string());
    }
    if let Some(rest) = item.location.strip_prefix("wsl:") {
        let (distro, _) = rest.split_once(':')?;
        if group_id != "docker" {
            return Some(distro.to_string());
        }
    }
    None
}

pub fn compact(on_event: impl FnMut(CompactEvent)) -> Vec<CompactResult> {
    let Ok(distros) = wsl::discover_distros() else {
        return Vec::new();
    };
    wsl::compact_all(&distros, on_event)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scan_report_serde_round_trip() {
        let report = ScanReport {
            drive: DriveInfo {
                letter: "C:".into(),
                total_bytes: 511_101_108_224,
                free_bytes: 31_782_305_792,
            },
            admin: false,
            launched_from_wsl: true,
            groups: vec![Group {
                id: "windows".into(),
                title: "Windows".into(),
                items: vec![Item {
                    id: "win.temp".into(),
                    title: "Temporary files".into(),
                    location: r"C:\Users\me\AppData\Local\Temp".into(),
                    bytes: 4_294_967_296,
                    size_unknown: false,
                    selected: true,
                    needs_admin: false,
                    note: None,
                }],
            }],
            wsl_disks: vec![WslDisk {
                distro: "Ubuntu-24.04".into(),
                path: r"C:\Users\me\AppData\Local\wsl\ext4.vhdx".into(),
                file_bytes: 109_521_666_048,
                used_bytes: 67_967_057_920,
            }],
            errors: vec!["Ubuntu-24.04: docker daemon not running".into()],
        };

        let json = serde_json::to_string(&report).unwrap();
        assert!(json.contains("\"totalBytes\":511101108224"));
        assert!(json.contains("\"freeBytes\":31782305792"));
        assert!(json.contains("\"launchedFromWsl\":true"));
        assert!(json.contains("\"sizeUnknown\":false"));
        assert!(json.contains("\"needsAdmin\":false"));
        assert!(json.contains("\"note\":null"));
        assert!(json.contains("\"wslDisks\""));
        assert!(json.contains("\"fileBytes\":109521666048"));
        assert!(json.contains("\"usedBytes\":67967057920"));

        let decoded: ScanReport = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, report);
    }

    #[test]
    fn test_scan_options_default_and_camel_case() {
        let json = r#"{"devRoots":["C:\\code"],"paths":[],"devCaches":true,"docker":false}"#;
        let opts: ScanOptions = serde_json::from_str(json).unwrap();
        assert_eq!(
            opts,
            ScanOptions {
                dev_roots: vec![r"C:\code".into()],
                paths: vec![],
                dev_caches: true,
                docker: false,
                skip_windows: false,
                skip_wsl: false,
                dev_min_age_days: 0,
            }
        );
        let skip_json = r#"{"skipWindows":true,"skipWsl":true,"devMinAgeDays":14}"#;
        let skip_opts: ScanOptions = serde_json::from_str(skip_json).unwrap();
        assert!(skip_opts.skip_windows && skip_opts.skip_wsl && skip_opts.dev_min_age_days == 14);
        let partial: ScanOptions = serde_json::from_str("{}").unwrap();
        assert_eq!(partial, ScanOptions::default());
    }

    #[test]
    fn test_progress_tracker_strictly_increasing_capped_at_99() {
        let seen = Mutex::new(Vec::new());
        let cb = |p: u8| seen.lock().unwrap().push(p);
        let tracker = ProgressTracker::new(3.0, &cb);
        for f in [0.0, 0.25, 0.001, 0.75, 1.0, 1.5, 2.0] {
            tracker.tick(f);
        }
        let values = seen.into_inner().unwrap();
        assert!(!values.is_empty());
        assert!(values.windows(2).all(|w| w[0] < w[1]));
        assert!(values.iter().all(|&p| p <= 99));
        assert_eq!(*values.last().unwrap(), 99);
    }
}
