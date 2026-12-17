use crate::engine::{CleanResult, CompactEvent, CompactResult, Group, Item, WslDisk};
use crate::util::{Target, classify_target, err_text, fmt_size, run_cmd, walk_localappdata_disks};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs, thread};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distro {
    pub name: String,
    pub vhdx_path: String,
    pub has_vhdx: bool,
}

pub struct WslScan {
    pub disks: Vec<WslDisk>,
    pub groups: Vec<Group>,
    pub vmdisks: Vec<Item>,
    pub errors: Vec<String>,
}

pub fn parse_registry_lines(raw: &str) -> Vec<Distro> {
    raw.lines()
        .filter_map(|line| {
            let (name, base) = line.trim().split_once('|')?;
            let name = name.trim();
            let base = base.trim().strip_prefix(r"\\?\").unwrap_or(base.trim());
            (!name.is_empty() && !base.is_empty()).then(|| Distro {
                name: name.to_string(),
                vhdx_path: format!("{}\\ext4.vhdx", base.trim_end_matches(['\\', '/'])),
                has_vhdx: false,
            })
        })
        .collect()
}

pub fn discover_distros() -> Result<Vec<Distro>, String> {
    let ps = r#"Get-ChildItem HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss -ErrorAction SilentlyContinue | ForEach-Object { $p = Get-ItemProperty $_.PSPath; "$($p.DistributionName)|$($p.BasePath)" }"#;
    let (code, out, err) = run_cmd("powershell", &["-NoProfile", "-Command", ps])?;
    if code != 0 {
        return Err(format!(
            "registry query failed (exit {code}): {}",
            err.trim()
        ));
    }
    Ok(parse_registry_lines(&out)
        .into_iter()
        .map(|mut d| {
            d.has_vhdx = Path::new(&d.vhdx_path).is_file();
            d
        })
        .collect())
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

pub fn scan_wsl(distros: &[Distro]) -> WslScan {
    let vhdxs: Vec<&Distro> = distros.iter().filter(|d| d.has_vhdx).collect();
    let exclude: HashSet<String> = vhdxs
        .iter()
        .map(|d| d.vhdx_path.to_ascii_lowercase())
        .collect();
    let local_appdata = env::var("LOCALAPPDATA")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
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
            local_appdata
                .as_deref()
                .map(|p| walk_localappdata_disks(p, 6, &exclude))
                .unwrap_or_default()
        });

        let handles: Vec<_> = vhdxs
            .iter()
            .map(|d| {
                s.spawn(move || {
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
        return CleanResult {
            id: item.id.clone(),
            freed_bytes: 0,
            skipped: 0,
            error: Some(format!("invalid wsl item id: {}", item.id)),
        };
    };
    let Some((distro, kind)) = rest.rsplit_once('.') else {
        return CleanResult {
            id: item.id.clone(),
            freed_bytes: 0,
            skipped: 0,
            error: Some(format!("invalid wsl item id: {}", item.id)),
        };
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
            return CleanResult {
                id: item.id.clone(),
                freed_bytes: 0,
                skipped: 0,
                error: Some(format!("unknown wsl item kind: {other}")),
            };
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
        Ok((code, out, err)) => CleanResult {
            id: item.id.clone(),
            freed_bytes: 0,
            skipped: 0,
            error: Some(format!("exit {code}: {}", err_text(&out, &err))),
        },
        Err(e) => CleanResult {
            id: item.id.clone(),
            freed_bytes: 0,
            skipped: 0,
            error: Some(e),
        },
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
            "command -v fstrim >/dev/null && fstrim -av >/dev/null 2>&1; true",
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

pub fn launched_from_wsl() -> bool {
    if env::current_exe().ok().is_some_and(|p| is_wsl_path(&p)) {
        return true;
    }
    let pid = std::process::id();
    let ps = format!(
        "$id={pid}; for($i=0; $i -lt 9 -and $id; $i++){{ \
         $p=Get-CimInstance Win32_Process -Filter \"ProcessId=$id\" -ErrorAction SilentlyContinue; \
         if(-not $p){{break}}; $p.Name; $id=$p.ParentProcessId }}"
    );
    run_cmd("powershell", &["-NoProfile", "-Command", &ps])
        .is_ok_and(|(c, out, _)| c == 0 && has_wsl_ancestor(&out))
}

fn shutdown_wsl() -> Option<String> {
    match run_cmd("wsl.exe", &["--shutdown"]) {
        Ok((0, _, _)) => {
            thread::sleep(Duration::from_secs(5));
            None
        }
        Ok((code, out, err)) => Some(format!(
            "skipped (wsl --shutdown exit {code}: {})",
            err_text(&out, &err)
        )),
        Err(e) => Some(format!("skipped (wsl --shutdown failed: {e})")),
    }
}

fn compact_one(distro: &str, path: &str, before: u64, script_path: &Path) -> CompactResult {
    let script = format!(
        "select vdisk file=\"{path}\"\nattach vdisk readonly\ncompact vdisk\ndetach vdisk\n"
    );
    let sp = script_path.to_string_lossy().into_owned();
    let res = match fs::write(script_path, script.as_bytes()) {
        Err(e) => CompactResult {
            distro: distro.to_string(),
            before_bytes: before,
            after_bytes: before,
            error: Some(e.to_string()),
        },
        Ok(()) => match run_cmd("diskpart", &["/s", &sp]) {
            Ok((0, _, _)) => {
                let after = fs::metadata(path).map(|m| m.len()).unwrap_or(before);
                CompactResult {
                    distro: distro.to_string(),
                    before_bytes: before,
                    after_bytes: after,
                    error: None,
                }
            }
            Ok((code, out, err)) => {
                let detach = format!("select vdisk file=\"{path}\"\ndetach vdisk\n");
                if fs::write(script_path, detach.as_bytes()).is_ok() {
                    let _ = run_cmd("diskpart", &["/s", &sp]);
                }
                let detail = err_text(&out, &err);
                let msg = if detail.is_empty() {
                    format!("diskpart exit {code}")
                } else {
                    format!("diskpart exit {code}: {detail}")
                };
                CompactResult {
                    distro: distro.to_string(),
                    before_bytes: before,
                    after_bytes: before,
                    error: Some(msg),
                }
            }
            Err(e) => CompactResult {
                distro: distro.to_string(),
                before_bytes: before,
                after_bytes: before,
                error: Some(e),
            },
        },
    };
    let _ = fs::remove_file(script_path);
    res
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

    on_event(CompactEvent::ShuttingDownWsl);
    if let Some(reason) = shutdown_wsl() {
        return vhdxs
            .into_iter()
            .map(|(d, before)| {
                let r = CompactResult {
                    distro: d.name.clone(),
                    before_bytes: before,
                    after_bytes: before,
                    error: Some(reason.clone()),
                };
                on_event(CompactEvent::DiskDone { result: r.clone() });
                r
            })
            .collect();
    }

    let script_path = env::temp_dir().join(format!("cleanup_diskpart_{}.txt", std::process::id()));
    vhdxs
        .into_iter()
        .map(|(d, before)| {
            on_event(CompactEvent::DiskStarted {
                distro: d.name.clone(),
                path: d.vhdx_path.clone(),
            });
            let r = compact_one(&d.name, &d.vhdx_path, before, &script_path);
            on_event(CompactEvent::DiskDone { result: r.clone() });
            r
        })
        .collect()
}
