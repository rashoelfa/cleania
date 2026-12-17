use crate::util::{fmt_size, run_cmd, walk_localappdata_disks};
use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distro {
    pub name: String,
    pub base_path: String,
    pub vhdx_path: String,
}

pub struct DistroResult {
    pub name: String,
    pub before: Option<u64>,
    pub after: Option<u64>,
    pub du_lines: Vec<String>,
    pub error: Option<String>,
}

pub struct VhdxResult {
    pub path: String,
    pub before: u64,
    pub after: Option<u64>,
    pub error: Option<String>,
}

pub fn parse_registry_lines(raw: &str) -> Vec<Distro> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        let Some((name, base)) = line.split_once('|') else {
            continue;
        };
        let name = name.trim();
        let base = base.trim();
        let base = base.strip_prefix(r"\\?\").unwrap_or(base);
        if name.is_empty() || base.is_empty() {
            continue;
        }
        let vhdx_path = format!("{}\\ext4.vhdx", base.trim_end_matches(['\\', '/']));
        out.push(Distro {
            name: name.to_string(),
            base_path: base.to_string(),
            vhdx_path,
        });
    }
    out
}

pub fn discover_distros() -> Result<Vec<Distro>, String> {
    let ps = r#"Get-ChildItem HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss -ErrorAction SilentlyContinue | ForEach-Object { $p = Get-ItemProperty $_.PSPath; "$($p.DistributionName)|$($p.BasePath)" }"#;
    let (code, out, err) = run_cmd("powershell", &["-NoProfile", "-Command", ps])?;
    if code != 0 {
        return Err(format!("registry query failed (exit {code}): {}", err.trim()));
    }
    let distros = parse_registry_lines(&out)
        .into_iter()
        .filter(|d| Path::new(&d.vhdx_path).is_file())
        .collect();
    Ok(distros)
}

fn parse_marker_sections(out: &str) -> (Option<u64>, Option<u64>, Vec<String>) {
    enum Sec {
        None,
        DfBefore,
        DfAfter,
        Du,
    }
    let mut sec = Sec::None;
    let mut before = None;
    let mut after = None;
    let mut du = Vec::new();

    for raw_line in out.lines() {
        let line = raw_line.trim();
        match line {
            "__DF_BEFORE__" => sec = Sec::DfBefore,
            "__DF_AFTER__" => sec = Sec::DfAfter,
            "__DU__" => sec = Sec::Du,
            "__CLEAN__" => sec = Sec::None,
            "" => {}
            _ => match sec {
                Sec::DfBefore => {
                    if let Ok(v) = line.parse::<u64>() {
                        before = Some(v);
                    }
                }
                Sec::DfAfter => {
                    if let Ok(v) = line.parse::<u64>() {
                        after = Some(v);
                    }
                }
                Sec::Du => du.push(line.to_string()),
                Sec::None => {}
            },
        }
    }
    (before, after, du)
}

pub fn clean_distros(distros: &[Distro], apply: bool) -> Vec<DistroResult> {
    println!("== Step 2: WSL distros ==");
    let targets: Vec<&Distro> = distros
        .iter()
        .filter(|d| !d.name.starts_with("docker-desktop"))
        .collect();

    if targets.is_empty() {
        println!("  (no WSL2 distros found)");
        return Vec::new();
    }

    let script = if apply {
        "echo __DF_BEFORE__; df --output=used -B1 / 2>/dev/null; echo __CLEAN__; \
         command -v apt-get >/dev/null && apt-get clean; \
         command -v journalctl >/dev/null && journalctl --vacuum-time=7d; \
         find /tmp /var/tmp -mindepth 1 -atime +7 -delete 2>/dev/null; \
         command -v fstrim >/dev/null && fstrim -av; \
         echo __DF_AFTER__; df --output=used -B1 / 2>/dev/null; true"
    } else {
        "echo __DF_BEFORE__; df --output=used -B1 / 2>/dev/null; echo __DU__; \
         du -sh /var/cache/apt/archives /var/log/journal /tmp /var/tmp 2>/dev/null; true"
    };

    let results: Vec<DistroResult> = thread::scope(|s| {
        let handles: Vec<_> = targets
            .iter()
            .map(|d| {
                s.spawn(move || {
                    match run_cmd("wsl.exe", &["-d", &d.name, "-u", "root", "-e", "sh", "-c", script]) {
                        Ok((0, out, _)) => {
                            let (before, after, du_lines) = parse_marker_sections(&out);
                            DistroResult {
                                name: d.name.clone(),
                                before,
                                after,
                                du_lines,
                                error: None,
                            }
                        }
                        Ok((code, out, err)) => {
                            let msg = if err.trim().is_empty() { out } else { err };
                            DistroResult {
                                name: d.name.clone(),
                                before: None,
                                after: None,
                                du_lines: Vec::new(),
                                error: Some(format!("exit {code}: {}", msg.trim())),
                            }
                        }
                        Err(e) => DistroResult {
                            name: d.name.clone(),
                            before: None,
                            after: None,
                            du_lines: Vec::new(),
                            error: Some(e),
                        },
                    }
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    for r in &results {
        if let Some(err) = &r.error {
            println!("  {}: failed ({err})", r.name);
            continue;
        }
        let used_str = r.before.map(fmt_size).unwrap_or_else(|| "N/A".to_string());
        if apply {
            let after_str = r.after.map(fmt_size).unwrap_or_else(|| "N/A".to_string());
            let freed_str = match (r.before, r.after) {
                (Some(b), Some(a)) => fmt_size(b.saturating_sub(a)),
                _ => "N/A".to_string(),
            };
            println!("  {}: {used_str} -> {after_str} (freed {freed_str})", r.name);
        } else {
            println!("  {}: root used {used_str}", r.name);
            for line in &r.du_lines {
                println!("    {line}");
            }
        }
    }

    results
}

pub fn is_wsl_path(p: &Path) -> bool {
    let s = p.to_string_lossy().to_ascii_lowercase();
    s.starts_with(r"\\wsl") || s.starts_with(r"\\?\unc\wsl")
}

pub fn compact_and_scan_disks(distros: &[Distro], apply: bool) -> (Vec<VhdxResult>, bool) {
    println!("== Step 3: Compact VHDX ==");
    let exclude: HashSet<String> = distros
        .iter()
        .map(|d| d.vhdx_path.to_ascii_lowercase())
        .collect();

    let local_appdata = env::var("LOCALAPPDATA")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);

    let (vhdx_sizes, other_disks) = thread::scope(|s| {
        let scan_handle = s.spawn(|| {
            local_appdata
                .as_deref()
                .map(|p| walk_localappdata_disks(p, 6, &exclude))
                .unwrap_or_default()
        });
        let sizes: Vec<(&str, u64)> = distros
            .iter()
            .map(|d| {
                let sz = fs::metadata(&d.vhdx_path).map(|m| m.len()).unwrap_or(0);
                (d.vhdx_path.as_str(), sz)
            })
            .collect();
        (sizes, scan_handle.join().unwrap())
    });

    let mut compacted = false;
    let mut vhdx_results = Vec::new();

    if apply && !distros.is_empty() {
        let self_kill = env::current_exe().ok().is_some_and(|p| is_wsl_path(&p));
        if self_kill {
            eprintln!(
                "Error: compaction must run from a Windows terminal (running from \\\\wsl would kill our own parent); skipping step 3."
            );
            for (path, sz) in vhdx_sizes {
                vhdx_results.push(VhdxResult {
                    path: path.to_string(),
                    before: sz,
                    after: None,
                    error: Some("skipped (launched from \\\\wsl)".to_string()),
                });
            }
        } else {
            println!("  Shutting down WSL (all distros and WSL terminals will close)");
            let _ = run_cmd("wsl.exe", &["--shutdown"]);
            thread::sleep(Duration::from_secs(5));
            compacted = true;

            let script_path =
                env::temp_dir().join(format!("cleanup_diskpart_{}.txt", std::process::id()));
            for (path, before) in vhdx_sizes {
                let script = format!(
                    "select vdisk file=\"{path}\"\nattach vdisk readonly\ncompact vdisk\ndetach vdisk\n"
                );
                if let Err(e) = fs::write(&script_path, script) {
                    println!("  {path}: failed to write diskpart script: {e}");
                    vhdx_results.push(VhdxResult {
                        path: path.to_string(),
                        before,
                        after: None,
                        error: Some(e.to_string()),
                    });
                    continue;
                }
                let sp = script_path.to_string_lossy().into_owned();
                let res = run_cmd("diskpart", &["/s", &sp]);
                let _ = fs::remove_file(&script_path);
                match res {
                    Ok((0, _, _)) => {
                        let after = fs::metadata(path).map(|m| m.len()).unwrap_or(before);
                        let saved = before.saturating_sub(after);
                        println!(
                            "  {path}: {} -> {} (saved {})",
                            fmt_size(before),
                            fmt_size(after),
                            fmt_size(saved)
                        );
                        vhdx_results.push(VhdxResult {
                            path: path.to_string(),
                            before,
                            after: Some(after),
                            error: None,
                        });
                    }
                    Ok((code, out, err)) => {
                        let combined = format!("{}{}", out.trim(), err.trim());
                        println!("  {path}: diskpart failed (exit {code}): {combined}");
                        vhdx_results.push(VhdxResult {
                            path: path.to_string(),
                            before,
                            after: None,
                            error: Some(format!("diskpart exit {code}")),
                        });
                    }
                    Err(e) => {
                        println!("  {path}: diskpart failed: {e}");
                        vhdx_results.push(VhdxResult {
                            path: path.to_string(),
                            before,
                            after: None,
                            error: Some(e),
                        });
                    }
                }
            }
        }
    } else {
        for (path, sz) in vhdx_sizes {
            println!("  would compact {path} ({})", fmt_size(sz));
            vhdx_results.push(VhdxResult {
                path: path.to_string(),
                before: sz,
                after: None,
                error: None,
            });
        }
    }

    println!("  Other VM disks (report only):");
    if other_disks.is_empty() {
        println!("    (none)");
    } else {
        for (p, sz) in &other_disks {
            println!("    {} ({})", p.display(), fmt_size(*sz));
        }
    }

    (vhdx_results, compacted)
}
