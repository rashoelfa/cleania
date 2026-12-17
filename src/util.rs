use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::thread;

pub struct CleanStats {
    pub freed: u64,
    pub skipped: u64,
}

pub fn fmt_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.1} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn is_reparse_or_symlink(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn worker_count(items: usize) -> usize {
    let max_threads = thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    items.min(max_threads).max(1)
}

pub fn dir_size(root: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(root) else {
        return 0;
    };
    if is_reparse_or_symlink(&meta) {
        return 0;
    }
    if !meta.is_dir() {
        return meta.len();
    }
    let Ok(entries) = fs::read_dir(root) else {
        return 0;
    };

    let mut top_bytes = 0u64;
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if is_reparse_or_symlink(&m) {
            continue;
        }
        if m.is_dir() {
            dirs.push(p);
        } else {
            top_bytes += m.len();
        }
    }
    if dirs.is_empty() {
        return top_bytes;
    }

    let n = worker_count(dirs.len());
    let queue = Mutex::new(dirs);
    let total = AtomicU64::new(top_bytes);

    thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| {
                let mut local = 0u64;
                let mut stack = Vec::new();
                while let Some(dir) = queue.lock().unwrap().pop() {
                    stack.push(dir);
                    while let Some(cur) = stack.pop() {
                        let Ok(rd) = fs::read_dir(&cur) else { continue };
                        for e in rd.flatten() {
                            let p = e.path();
                            let Ok(m) = fs::symlink_metadata(&p) else {
                                continue;
                            };
                            if is_reparse_or_symlink(&m) {
                                continue;
                            }
                            if m.is_dir() {
                                stack.push(p);
                            } else {
                                local += m.len();
                            }
                        }
                    }
                }
                total.fetch_add(local, Ordering::Relaxed);
            });
        }
    });

    total.load(Ordering::Relaxed)
}

pub fn clean_dir_contents(root: &Path) -> CleanStats {
    let mut stats = CleanStats { freed: 0, skipped: 0 };
    let Ok(meta) = fs::symlink_metadata(root) else {
        return stats;
    };
    if is_reparse_or_symlink(&meta) || !meta.is_dir() {
        return stats;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return stats;
    };
    for entry in entries.flatten() {
        delete_entry(&entry.path(), &mut stats);
    }
    stats
}

fn delete_entry(path: &Path, stats: &mut CleanStats) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        stats.skipped += 1;
        return false;
    };
    if is_reparse_or_symlink(&meta) {
        let res = if meta.is_dir() {
            fs::remove_dir(path)
        } else {
            fs::remove_file(path)
        };
        if res.is_ok() {
            return true;
        }
        stats.skipped += 1;
        return false;
    }
    if meta.is_dir() {
        let mut child_failed = false;
        if let Ok(rd) = fs::read_dir(path) {
            for e in rd.flatten() {
                if !delete_entry(&e.path(), stats) {
                    child_failed = true;
                }
            }
        }
        if fs::remove_dir(path).is_ok() {
            return true;
        }
        if !child_failed {
            stats.skipped += 1;
        }
        return false;
    }
    if fs::remove_file(path).is_ok() {
        stats.freed += meta.len();
        true
    } else {
        stats.skipped += 1;
        false
    }
}

pub fn walk_localappdata_disks(
    root: &Path,
    max_depth: usize,
    exclude_vhdxs: &HashSet<String>,
) -> Vec<(PathBuf, u64)> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };

    let mut top_results = Vec::new();
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if is_reparse_or_symlink(&m) {
            continue;
        }
        inspect_disk_entry(p, &m, 1, max_depth, exclude_vhdxs, &mut top_results, &mut dirs);
    }
    if dirs.is_empty() {
        top_results.sort_by(|a, b| a.0.cmp(&b.0));
        return top_results;
    }

    let n = worker_count(dirs.len());
    let queue = Mutex::new(dirs);
    let results = Mutex::new(top_results);

    thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| {
                let mut local_res = Vec::new();
                let mut stack = Vec::new();
                while let Some(item) = queue.lock().unwrap().pop() {
                    stack.push(item);
                    while let Some((dir, depth)) = stack.pop() {
                        let Ok(rd) = fs::read_dir(&dir) else { continue };
                        for e in rd.flatten() {
                            let p = e.path();
                            let Ok(m) = fs::symlink_metadata(&p) else {
                                continue;
                            };
                            if is_reparse_or_symlink(&m) {
                                continue;
                            }
                            inspect_disk_entry(
                                p,
                                &m,
                                depth + 1,
                                max_depth,
                                exclude_vhdxs,
                                &mut local_res,
                                &mut stack,
                            );
                        }
                    }
                }
                results.lock().unwrap().extend(local_res);
            });
        }
    });

    let mut out = results.into_inner().unwrap();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn inspect_disk_entry(
    path: PathBuf,
    meta: &Metadata,
    depth: usize,
    max_depth: usize,
    exclude_vhdxs: &HashSet<String>,
    found: &mut Vec<(PathBuf, u64)>,
    stack: &mut Vec<(PathBuf, usize)>,
) {
    let lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if meta.is_dir() {
        if lower.ends_with(".bundle") {
            let sz = dir_size(&path);
            found.push((path, sz));
        } else if depth < max_depth {
            stack.push((path, depth));
        }
    } else if meta.is_file() && lower.ends_with(".vhdx") {
        let norm = path.to_string_lossy().to_ascii_lowercase();
        if !exclude_vhdxs.contains(&norm) {
            found.push((path, meta.len()));
        }
    }
}

pub fn decode_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return decode_utf16_le(&bytes[2..]);
    }
    if bytes.len() >= 2 && bytes.len().is_multiple_of(2) {
        let zero_odd = bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
        if zero_odd * 2 >= bytes.len() / 2 {
            return decode_utf16_le(bytes);
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn decode_utf16_le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    String::from_utf16_lossy(&units).replace('\0', "")
}

pub fn run_cmd(program: &str, args: &[&str]) -> Result<(i32, String, String), String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    Ok((
        out.status.code().unwrap_or(-1),
        decode_bytes(&out.stdout),
        decode_bytes(&out.stderr),
    ))
}
