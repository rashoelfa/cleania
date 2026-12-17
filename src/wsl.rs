use crate::util::{Target, classify_target, fmt_size, run_cmd, walk_localappdata_disks};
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

#[derive(Default)]
struct DistroResult {
    name: String,
    before: Option<u64>,
    after: Option<u64>,
    du_lines: Vec<String>,
    error: Option<String>,
}

pub struct VhdxResult {
    pub path: String,
    pub before: u64,
    pub after: Option<u64>,
    pub error: Option<String>,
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
                Ok((code, out, err)) => {
                    let msg = if err.trim().is_empty() { out } else { err };
                    println!("  {name}: unregister failed (exit {code}): {}", msg.trim());
                }
                Err(e) => println!("  {name}: unregister failed: {e}"),
            }
        } else {
            println!("  would unregister {name} (would free {})", fmt_size(sz));
            freed += sz;
        }
    }
    freed
}

fn parse_df_num(section: &str) -> Option<u64> {
    section
        .split("__")
        .next()
        .and_then(|s| s.lines().find_map(|l| l.trim().parse::<u64>().ok()))
}

fn parse_marker_sections(out: &str) -> (Option<u64>, Option<u64>, Vec<String>) {
    let before = out
        .split_once("__DF_BEFORE__")
        .and_then(|(_, r)| parse_df_num(r));
    let after = out
        .split_once("__DF_AFTER__")
        .and_then(|(_, r)| parse_df_num(r));
    let du = out
        .split_once("__DU__")
        .map(|(_, r)| {
            r.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    (before, after, du)
}

pub fn clean_distros(distros: &[Distro], apply: bool) {
    println!("== Step 2: WSL distros ==");
    let targets: Vec<&Distro> = distros
        .iter()
        .filter(|d| d.has_vhdx && !d.name.starts_with("docker-desktop"))
        .collect();
    if targets.is_empty() {
        println!("  (no WSL2 distros found)");
        return;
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
        targets
            .iter()
            .map(|d| {
                s.spawn(move || {
                    match run_cmd(
                        "wsl.exe",
                        &["-d", &d.name, "-u", "root", "-e", "sh", "-c", script],
                    ) {
                        Ok((0, out, _)) => {
                            let (before, after, du_lines) = parse_marker_sections(&out);
                            DistroResult {
                                name: d.name.clone(),
                                before,
                                after,
                                du_lines,
                                ..Default::default()
                            }
                        }
                        Ok((code, out, err)) => {
                            let msg = if err.trim().is_empty() { out } else { err };
                            DistroResult {
                                name: d.name.clone(),
                                error: Some(format!("exit {code}: {}", msg.trim())),
                                ..Default::default()
                            }
                        }
                        Err(e) => DistroResult {
                            name: d.name.clone(),
                            error: Some(e),
                            ..Default::default()
                        },
                    }
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });

    for r in &results {
        if let Some(err) = &r.error {
            println!("  {}: failed ({err})", r.name);
            continue;
        }
        let used_str = r.before.map(fmt_size).unwrap_or_else(|| "N/A".into());
        if apply {
            let after_str = r.after.map(fmt_size).unwrap_or_else(|| "N/A".into());
            let freed_str = match (r.before, r.after) {
                (Some(b), Some(a)) => fmt_size(b.saturating_sub(a)),
                _ => "N/A".into(),
            };
            println!(
                "  {}: {used_str} -> {after_str} (freed {freed_str})",
                r.name
            );
        } else {
            println!("  {}: root used {used_str}", r.name);
            for line in &r.du_lines {
                println!("    {line}");
            }
        }
    }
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

fn prepare_compaction() -> Option<String> {
    if launched_from_wsl() {
        eprintln!(
            "Error: compaction must run from a Windows terminal (running from \\\\wsl would kill our own parent); skipping step 3."
        );
        return Some("skipped (launched from WSL)".into());
    }
    println!("  Shutting down WSL (all distros and WSL terminals will close)");
    match run_cmd("wsl.exe", &["--shutdown"]) {
        Ok((0, _, _)) => {
            thread::sleep(Duration::from_secs(5));
            None
        }
        Ok((code, out, err)) => {
            let msg = if err.trim().is_empty() { out } else { err };
            eprintln!("  wsl --shutdown failed (exit {code}): {}", msg.trim());
            Some(format!("skipped (wsl --shutdown exit {code})"))
        }
        Err(e) => {
            eprintln!("  wsl --shutdown failed: {e}");
            Some("skipped (wsl --shutdown failed)".into())
        }
    }
}

fn compact_one(path: &str, before: u64, script_path: &Path) -> VhdxResult {
    let script = format!(
        "select vdisk file=\"{path}\"\nattach vdisk readonly\ncompact vdisk\ndetach vdisk\n"
    );
    let sp = script_path.to_string_lossy().into_owned();
    let mut after = None;
    let error = match fs::write(script_path, script.as_bytes()) {
        Err(e) => {
            println!("  {path}: failed to write diskpart script: {e}");
            Some(e.to_string())
        }
        Ok(()) => match run_cmd("diskpart", &["/s", &sp]) {
            Ok((0, _, _)) => {
                let a = fs::metadata(path).map(|m| m.len()).unwrap_or(before);
                println!(
                    "  {path}: {} -> {} (saved {})",
                    fmt_size(before),
                    fmt_size(a),
                    fmt_size(before.saturating_sub(a))
                );
                after = Some(a);
                None
            }
            Ok((code, out, err)) => {
                println!(
                    "  {path}: diskpart failed (exit {code}): {}{}",
                    out.trim(),
                    err.trim()
                );
                let detach = format!("select vdisk file=\"{path}\"\ndetach vdisk\n");
                if fs::write(script_path, detach.as_bytes()).is_ok() {
                    let _ = run_cmd("diskpart", &["/s", &sp]);
                }
                Some(format!("diskpart exit {code}"))
            }
            Err(e) => {
                println!("  {path}: diskpart failed: {e}");
                Some(e)
            }
        },
    };
    let _ = fs::remove_file(script_path);
    VhdxResult {
        path: path.to_string(),
        before,
        after,
        error,
    }
}

pub fn compact_and_scan_disks(distros: &[Distro], apply: bool) -> (Vec<VhdxResult>, bool) {
    println!("== Step 3: Compact VHDX ==");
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

    let (vhdx_sizes, other_disks) = thread::scope(|s| {
        let scan = s.spawn(|| {
            local_appdata
                .as_deref()
                .map(|p| walk_localappdata_disks(p, 6, &exclude))
                .unwrap_or_default()
        });
        let sizes: Vec<(&str, u64)> = vhdxs
            .iter()
            .map(|d| {
                (
                    d.vhdx_path.as_str(),
                    fs::metadata(&d.vhdx_path).map(|m| m.len()).unwrap_or(0),
                )
            })
            .collect();
        (sizes, scan.join().unwrap())
    });

    let mut compacted = false;
    let vhdx_results = if !apply || vhdx_sizes.is_empty() {
        vhdx_sizes
            .into_iter()
            .map(|(p, sz)| {
                println!("  would compact {p} ({})", fmt_size(sz));
                VhdxResult {
                    path: p.to_string(),
                    before: sz,
                    after: None,
                    error: None,
                }
            })
            .collect()
    } else if let Some(reason) = prepare_compaction() {
        vhdx_sizes
            .into_iter()
            .map(|(p, sz)| VhdxResult {
                path: p.to_string(),
                before: sz,
                after: None,
                error: Some(reason.clone()),
            })
            .collect()
    } else {
        compacted = true;
        let script_path =
            env::temp_dir().join(format!("cleanup_diskpart_{}.txt", std::process::id()));
        vhdx_sizes
            .into_iter()
            .map(|(p, before)| compact_one(p, before, &script_path))
            .collect()
    };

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
