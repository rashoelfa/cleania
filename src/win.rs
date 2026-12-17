use crate::util::{clean_dir_contents, dir_size, fmt_size, run_cmd};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::thread;

pub struct WinReport {
    pub total_size: u64,
    pub total_freed: u64,
}

fn resolve_targets() -> Vec<PathBuf> {
    let get = |k: &str| -> Option<String> {
        let v = env::var(k).ok()?;
        let t = v.trim();
        if t.is_empty() {
            None
        } else {
            Some(t.trim_end_matches(['\\', '/']).to_string())
        }
    };

    let mut targets = Vec::new();
    if let Some(temp) = get("TEMP") {
        targets.push(PathBuf::from(temp));
    }
    if let Some(sr) = get("SystemRoot") {
        targets.push(PathBuf::from(format!("{sr}\\Temp")));
        targets.push(PathBuf::from(format!("{sr}\\SoftwareDistribution\\Download")));
    }
    if let Some(local) = get("LOCALAPPDATA") {
        targets.push(PathBuf::from(format!("{local}\\CrashDumps")));
        targets.push(PathBuf::from(format!("{local}\\npm-cache")));
        targets.push(PathBuf::from(format!("{local}\\pip\\Cache")));
    }
    targets
}

pub fn run(apply: bool) -> WinReport {
    println!("== Step 1: Windows junk ==");
    let targets = resolve_targets();

    let results: Vec<(String, u64, u64, u64)> = thread::scope(|s| {
        let handles: Vec<_> = targets
            .iter()
            .map(|path| {
                s.spawn(move || {
                    let display = path.to_string_lossy().into_owned();
                    if apply {
                        let stats = clean_dir_contents(path);
                        (display, stats.freed, stats.freed, stats.skipped)
                    } else {
                        (display, dir_size(path), 0, 0)
                    }
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    let mut total_size = 0u64;
    let mut total_freed = 0u64;
    for (path, size, freed, skipped) in &results {
        total_size += size;
        total_freed += freed;
        if apply {
            println!(
                "  {path}  freed {}, {skipped} items skipped (in use)",
                fmt_size(*freed)
            );
        } else {
            println!("  {path}  {}", fmt_size(*size));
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
            Ok((code, _, err)) => println!("  Recycle Bin: failed (exit {code}): {}", err.trim()),
            Err(e) => println!("  Recycle Bin: failed: {e}"),
        }
    } else {
        println!("  Recycle Bin: would be emptied");
    }

    WinReport {
        total_size,
        total_freed,
    }
}

pub fn c_drive_free() -> Option<u64> {
    let (code, out, _) = run_cmd(
        "powershell",
        &["-NoProfile", "-Command", "(Get-PSDrive C).Free"],
    )
    .ok()?;
    if code != 0 {
        return None;
    }
    out.trim().parse::<u64>().ok()
}

pub fn hiberfil_size() -> Option<u64> {
    fs::symlink_metadata(r"C:\hiberfil.sys")
        .ok()
        .map(|m| m.len())
}
