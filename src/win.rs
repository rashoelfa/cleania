use crate::engine::{CleanResult, DriveInfo, Item, err_result};
use crate::util::{
    build_protected_win, canon_win, check_win, clean_dir_contents, dir_size, err_text,
    is_reparse_or_symlink, revalidate_win_path, run_cmd, win_paths_eq,
};
use std::path::PathBuf;
use std::{env, fs, thread};

struct WinTargetSpec {
    id: &'static str,
    title: &'static str,
    path: PathBuf,
    needs_admin: bool,
}

fn resolve_targets() -> Vec<WinTargetSpec> {
    let env_dir = |k: &str| -> Option<PathBuf> {
        let v = env::var(k).ok()?;
        let t = v.trim();
        let p = PathBuf::from(t);
        (!t.is_empty() && p.is_absolute()).then_some(p)
    };
    let mut targets = Vec::new();
    if let Some(temp) = env_dir("TEMP") {
        targets.push(WinTargetSpec {
            id: "win.temp",
            title: "Temporary files",
            path: temp,
            needs_admin: false,
        });
    }
    if let Some(sr) = env_dir("SystemRoot") {
        targets.push(WinTargetSpec {
            id: "win.systemTemp",
            title: "Windows temporary files",
            path: sr.join("Temp"),
            needs_admin: true,
        });
        targets.push(WinTargetSpec {
            id: "win.updateDownloads",
            title: "Windows Update downloads",
            path: sr.join("SoftwareDistribution").join("Download"),
            needs_admin: true,
        });
    }
    if let Some(local) = env_dir("LOCALAPPDATA") {
        targets.push(WinTargetSpec {
            id: "win.crashDumps",
            title: "Crash dumps",
            path: local.join("CrashDumps"),
            needs_admin: false,
        });
    }
    // Resolve first (a redirected %TEMP% junction is legitimate), then check where it lands.
    // System targets live inside %SystemRoot% and must not be redirected at all; user
    // targets may be, but the destination must pass the protected-directory rules.
    let prot = build_protected_win(&[]);
    targets.retain_mut(|t| {
        let raw = t.path.to_string_lossy().into_owned();
        let Some(canon) = canon_win(&raw) else {
            return false;
        };
        let ok = fs::symlink_metadata(&canon).is_ok_and(|m| !is_reparse_or_symlink(&m))
            && if t.needs_admin {
                win_paths_eq(&raw, &canon)
            } else {
                check_win(&canon, &prot).is_ok()
            };
        t.path = PathBuf::from(canon);
        ok
    });
    targets
}

pub fn scan_items() -> Vec<Item> {
    let targets = resolve_targets();
    let (mut items, rb_bytes) = thread::scope(|s| {
        let rb_handle = s.spawn(recycle_bin_size);
        let handles: Vec<_> = targets
            .into_iter()
            .map(|t| {
                s.spawn(move || {
                    let bytes = dir_size(&t.path);
                    Item {
                        id: t.id.into(),
                        title: t.title.into(),
                        location: t.path.to_string_lossy().into_owned(),
                        bytes,
                        selected: true,
                        needs_admin: t.needs_admin,
                        note: None,
                    }
                })
            })
            .collect();
        let items: Vec<Item> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let rb_bytes = rb_handle.join().unwrap();
        (items, rb_bytes)
    });

    items.push(Item {
        id: "win.recycleBin".into(),
        title: "Recycle Bin".into(),
        location: "Recycle Bin".into(),
        bytes: rb_bytes,
        selected: false,
        needs_admin: false,
        note: None,
    });
    items
}

pub fn clean_item(item: &Item) -> CleanResult {
    if item.id == "win.recycleBin" {
        return match run_cmd(
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "Clear-RecycleBin -Force -ErrorAction SilentlyContinue",
            ],
        ) {
            Ok((0, _, _)) => CleanResult {
                id: item.id.clone(),
                freed_bytes: item.bytes,
                skipped: 0,
                error: None,
            },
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
    let known = resolve_targets()
        .into_iter()
        .any(|t| t.id == item.id && win_paths_eq(&t.path.to_string_lossy(), &path_str));
    if !path.is_absolute() || path.components().count() <= 2 || !known {
        return err_result(
            &item.id,
            format!("refusing invalid Windows path: {}", item.location),
        );
    }
    let stats = clean_dir_contents(&path);
    CleanResult {
        id: item.id.clone(),
        freed_bytes: stats.freed,
        skipped: stats.skipped,
        error: None,
    }
}

pub fn is_admin() -> bool {
    matches!(run_cmd("fltmc", &[]), Ok((0, _, _)))
}

pub fn drive_info() -> DriveInfo {
    let ps = r#"$d=[IO.DriveInfo]::new('C'); "$($d.TotalSize)|$($d.AvailableFreeSpace)""#;
    let (total_bytes, free_bytes) = run_cmd("powershell", &["-NoProfile", "-Command", ps])
        .ok()
        .filter(|(c, _, _)| *c == 0)
        .and_then(|(_, out, _)| {
            let (t, f) = out.trim().split_once('|')?;
            Some((t.trim().parse::<u64>().ok()?, f.trim().parse::<u64>().ok()?))
        })
        .unwrap_or((0, 0));
    DriveInfo {
        letter: "C:".into(),
        total_bytes,
        free_bytes,
    }
}

fn recycle_bin_size() -> u64 {
    let ps = "[uint64]((New-Object -ComObject Shell.Application).NameSpace(10).Items() | Measure-Object -Property Size -Sum).Sum";
    run_cmd("powershell", &["-NoProfile", "-Command", ps])
        .ok()
        .filter(|(c, _, _)| *c == 0)
        .and_then(|(_, out, _)| out.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

pub fn hiberfil_size() -> Option<u64> {
    fs::symlink_metadata(r"C:\hiberfil.sys")
        .ok()
        .map(|m| m.len())
}
