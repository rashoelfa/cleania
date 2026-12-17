use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;

#[derive(Default)]
pub struct CleanStats {
    pub freed: u64,
    pub skipped: u64,
}

pub fn fmt_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB { format!("{:.1} GiB", b / GIB) }
    else if b >= MIB { format!("{:.1} MiB", b / MIB) }
    else if b >= KIB { format!("{:.1} KiB", b / KIB) }
    else { format!("{bytes} B") }
}

pub fn is_reparse_or_symlink(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if (meta.file_attributes() & 0x0400) != 0 {
            return true;
        }
    }
    false
}

fn walk_subtree<T>(
    stack: &mut Vec<(PathBuf, usize)>,
    max_depth: Option<usize>,
    visit: &(impl Fn(&Path, &Metadata, &mut T) -> bool + Sync),
    acc: &mut T,
) {
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(m) = fs::symlink_metadata(&p) else { continue };
            if is_reparse_or_symlink(&m) { continue; }
            if visit(&p, &m, acc) && m.is_dir() && max_depth.is_none_or(|md| depth + 1 < md) {
                stack.push((p, depth + 1));
            }
        }
    }
}

pub fn par_walk<T: Default + Send>(
    root: &Path,
    max_depth: Option<usize>,
    visit: impl Fn(&Path, &Metadata, &mut T) -> bool + Sync,
    combine: impl Fn(&mut T, T),
) -> T {
    let Ok(meta) = fs::symlink_metadata(root) else { return T::default() };
    if is_reparse_or_symlink(&meta) { return T::default(); }
    let mut top = T::default();
    if !meta.is_dir() {
        visit(root, &meta, &mut top);
        return top;
    }
    let Ok(rd) = fs::read_dir(root) else { return top };
    let mut dirs = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        let Ok(m) = fs::symlink_metadata(&p) else { continue };
        if is_reparse_or_symlink(&m) { continue; }
        if visit(&p, &m, &mut top) && m.is_dir() && max_depth.is_none_or(|md| 1 < md) {
            dirs.push((p, 1));
        }
    }
    if dirs.is_empty() { return top; }

    let max_t = thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let n = dirs.len().min(max_t).max(1);
    let queue = Mutex::new(dirs);
    let partials = Mutex::new(Vec::with_capacity(n));
    thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| {
                let (mut local, mut stack) = (T::default(), Vec::new());
                while let Some(item) = queue.lock().unwrap().pop() {
                    stack.push(item);
                    walk_subtree(&mut stack, max_depth, &visit, &mut local);
                }
                partials.lock().unwrap().push(local);
            });
        }
    });
    for part in partials.into_inner().unwrap() {
        combine(&mut top, part);
    }
    top
}

pub fn dir_size(root: &Path) -> u64 {
    par_walk(root, None, |_, m, acc: &mut u64| {
        if !m.is_dir() { *acc += m.len(); }
        true
    }, |a, b| *a += b)
}

fn single_thread_dir_size(root: &Path) -> u64 {
    let (mut total, mut stack) = (0u64, vec![(root.to_path_buf(), 0usize)]);
    walk_subtree(&mut stack, None, &|_, m, acc: &mut u64| {
        if !m.is_dir() { *acc += m.len(); }
        true
    }, &mut total);
    total
}

pub fn walk_localappdata_disks(root: &Path, max_depth: usize, exclude_vhdxs: &HashSet<String>) -> Vec<(PathBuf, u64)> {
    let mut out: Vec<(PathBuf, u64)> = par_walk(
        root,
        Some(max_depth),
        |path, meta, acc: &mut Vec<(PathBuf, u64)>| {
            let lower = path.file_name().and_then(|n| n.to_str()).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
            if meta.is_dir() {
                let in_vm_bundles = path.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("vm_bundles"));
                if lower.ends_with(".bundle") && in_vm_bundles {
                    acc.push((path.to_path_buf(), single_thread_dir_size(path)));
                    return false;
                }
                return true;
            }
            if meta.is_file() && (lower.ends_with(".vhdx") || lower.ends_with(".vhd")) {
                let norm = path.to_string_lossy().to_ascii_lowercase();
                if !exclude_vhdxs.contains(&norm) { acc.push((path.to_path_buf(), meta.len())); }
            }
            false
        },
        |a, b| a.extend(b),
    );
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn clean_dir_contents(root: &Path) -> CleanStats {
    let mut stats = CleanStats::default();
    let Ok(meta) = fs::symlink_metadata(root) else { return stats };
    if is_reparse_or_symlink(&meta) || !meta.is_dir() { return stats; }
    if let Ok(rd) = fs::read_dir(root) {
        for e in rd.flatten() { delete_entry(&e.path(), &mut stats); }
    }
    stats
}

fn delete_entry(path: &Path, stats: &mut CleanStats) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else { stats.skipped += 1; return false; };
    if is_reparse_or_symlink(&meta) {
        if fs::remove_file(path).or_else(|_| fs::remove_dir(path)).is_ok() { return true; }
        stats.skipped += 1;
        return false;
    }
    if meta.is_dir() {
        let mut child_failed = false;
        if let Ok(rd) = fs::read_dir(path) {
            for e in rd.flatten() { if !delete_entry(&e.path(), stats) { child_failed = true; } }
        }
        if fs::remove_dir(path).is_ok() { return true; }
        if !child_failed { stats.skipped += 1; }
        return false;
    }
    if fs::remove_file(path).is_ok() { stats.freed += meta.len(); true } else { stats.skipped += 1; false }
}

pub fn run_cmd(program: &str, args: &[&str]) -> Result<(i32, String, String), String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().map_err(|e| format!("{program}: {e}"))?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}
