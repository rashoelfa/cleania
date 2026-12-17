use crate::util::{CleanStats, clean_dir_contents, dir_size, err_text, fmt_size, run_cmd};
use std::path::PathBuf;
use std::{env, fs, thread};

pub struct WinReport {
    pub total_bytes: u64,
}

struct TargetResult {
    path: String,
    stats: CleanStats,
}

fn resolve_targets() -> Vec<PathBuf> {
    let env_dir = |k: &str| -> Option<PathBuf> {
        let v = env::var(k).ok()?;
        let t = v.trim();
        let p = PathBuf::from(t);
        (!t.is_empty() && p.is_absolute()).then_some(p)
    };
    let mut targets = Vec::new();
    if let Some(temp) = env_dir("TEMP") {
        targets.push(temp);
    }
    if let Some(sr) = env_dir("SystemRoot") {
        targets.push(sr.join("Temp"));
        targets.push(sr.join("SoftwareDistribution").join("Download"));
    }
    if let Some(local) = env_dir("LOCALAPPDATA") {
        targets.push(local.join("CrashDumps"));
        targets.push(local.join("npm-cache"));
        targets.push(local.join("pip").join("Cache"));
    }
    targets.retain(|p| p.is_absolute() && p.components().count() > 2);
    targets
}

pub fn run(apply: bool) -> WinReport {
    println!("== Step 1: Windows junk ==");
    let targets = resolve_targets();
    let results: Vec<TargetResult> = thread::scope(|s| {
        targets
            .iter()
            .map(|path| {
                s.spawn(move || TargetResult {
                    path: path.to_string_lossy().into_owned(),
                    stats: if apply {
                        clean_dir_contents(path)
                    } else {
                        CleanStats {
                            freed: dir_size(path),
                            skipped: 0,
                        }
                    },
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });

    let mut total_bytes = 0u64;
    for r in &results {
        total_bytes += r.stats.freed;
        if apply {
            println!(
                "  {}  freed {}, {} items skipped (in use)",
                r.path,
                fmt_size(r.stats.freed),
                r.stats.skipped
            );
        } else {
            println!("  {}  {}", r.path, fmt_size(r.stats.freed));
        }
    }

    if apply {
        match run_cmd(
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "Clear-RecycleBin -Force -ErrorAction SilentlyContinue",
            ],
        ) {
            Ok((0, _, _)) => println!("  Recycle Bin: emptied"),
            Ok((code, out, err)) => println!(
                "  Recycle Bin: failed (exit {code}): {}",
                err_text(&out, &err)
            ),
            Err(e) => println!("  Recycle Bin: failed: {e}"),
        }
    } else {
        println!("  Recycle Bin: would be emptied");
    }
    WinReport { total_bytes }
}

pub fn c_drive_free() -> Option<u64> {
    let (code, out, _) = run_cmd(
        "powershell",
        &["-NoProfile", "-Command", "(Get-PSDrive C).Free"],
    )
    .ok()?;
    (code == 0)
        .then(|| out.trim().parse::<u64>().ok())
        .flatten()
}

pub fn hiberfil_size() -> Option<u64> {
    fs::symlink_metadata(r"C:\hiberfil.sys")
        .ok()
        .map(|m| m.len())
}
