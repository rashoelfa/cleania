use std::collections::{HashMap, HashSet};
use std::env;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;

pub type CmdResult = Result<(i32, String, String), String>;

#[derive(Default)]
pub struct CleanStats {
    pub freed: u64,
    pub skipped: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Win(PathBuf),
    Wsl { distro: String, path: String },
}

pub struct ProtectedWin {
    pub ancestors_forbidden: Vec<String>,
    pub inside_forbidden: Vec<String>,
    pub reg_vhdxs: Vec<String>,
}

pub fn err_text(out: &str, err: &str) -> String {
    let t = err.trim();
    if t.is_empty() { out.trim() } else { t }.to_string()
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

pub fn is_link(meta: &Metadata) -> bool {
    meta.file_type().is_symlink()
}

#[cfg(any(windows, test))]
pub(crate) fn is_cloud_reparse_tag(tag: u32) -> bool {
    (tag & 0xFFFF_0FFF) == 0x9000_001A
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
            let Ok(m) = e.metadata() else {
                continue;
            };
            if !is_reparse_or_symlink(&m)
                && visit(&p, &m, acc)
                && m.is_dir()
                && max_depth.is_none_or(|md| depth + 1 < md)
            {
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
    let Ok(meta) = fs::symlink_metadata(root) else {
        return T::default();
    };
    if is_reparse_or_symlink(&meta) {
        return T::default();
    }
    let mut top = T::default();
    if !meta.is_dir() {
        visit(root, &meta, &mut top);
        return top;
    }
    let Ok(rd) = fs::read_dir(root) else {
        return top;
    };
    let mut dirs = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        // Comes with the folder listing on Windows; a stat by path would open every file.
        let Ok(m) = e.metadata() else {
            continue;
        };
        if !is_reparse_or_symlink(&m)
            && visit(&p, &m, &mut top)
            && m.is_dir()
            && max_depth.is_none_or(|md| 1 < md)
        {
            dirs.push((p, 1));
        }
    }
    if dirs.is_empty() {
        return top;
    }

    let max_t = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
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

fn count_file_bytes(_: &Path, m: &Metadata, acc: &mut u64) -> bool {
    if !m.is_dir() {
        *acc += m.len();
    }
    true
}

pub fn dir_size(root: &Path) -> u64 {
    par_walk(root, None, count_file_bytes, |a, b| *a += b)
}

pub fn single_thread_dir_size(root: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(root) else {
        return 0;
    };
    if is_reparse_or_symlink(&meta) {
        return 0;
    }
    if !meta.is_dir() {
        return meta.len();
    }
    let (mut total, mut stack) = (0u64, vec![(root.to_path_buf(), 0usize)]);
    walk_subtree(&mut stack, None, &count_file_bytes, &mut total);
    total
}

pub fn walk_localappdata_disks(
    root: &Path,
    max_depth: usize,
    exclude_vhdxs: &HashSet<String>,
) -> Vec<(PathBuf, u64)> {
    let mut out: Vec<(PathBuf, u64)> = par_walk(
        root,
        Some(max_depth),
        |path, meta, acc: &mut Vec<(PathBuf, u64)>| {
            let lower = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if meta.is_dir() {
                let in_vm = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("vm_bundles"));
                if lower.ends_with(".bundle") && in_vm {
                    acc.push((path.to_path_buf(), single_thread_dir_size(path)));
                    return false;
                }
                return true;
            }
            if meta.is_file() && (lower.ends_with(".vhdx") || lower.ends_with(".vhd")) {
                let norm = path.to_string_lossy().to_ascii_lowercase();
                if !exclude_vhdxs.contains(&norm) {
                    acc.push((path.to_path_buf(), meta.len()));
                }
            }
            false
        },
        |a, b| a.extend(b),
    );
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn clean_dir_contents(root: &Path) -> CleanStats {
    #[cfg(windows)]
    {
        crate::safe_delete::clean_dir_contents(root)
    }
    #[cfg(not(windows))]
    {
        let mut stats = CleanStats::default();
        let Ok(meta) = fs::symlink_metadata(root) else {
            return stats;
        };
        if is_reparse_or_symlink(&meta) || !meta.is_dir() {
            return stats;
        }
        if let Ok(rd) = fs::read_dir(root) {
            for e in rd.flatten() {
                delete_entry(&e.path(), &mut stats);
            }
        }
        stats
    }
}

#[cfg(not(windows))]
pub(crate) fn delete_entry_with(
    path: &Path,
    stats: &mut CleanStats,
    is_leaf_link: fn(&Metadata) -> bool,
) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        stats.skipped += 1;
        return false;
    };
    if is_leaf_link(&meta) {
        if fs::remove_file(path)
            .or_else(|_| fs::remove_dir(path))
            .is_ok()
        {
            return true;
        }
        stats.skipped += 1;
        return false;
    }
    if meta.is_dir() {
        let mut child_failed = false;
        if let Ok(rd) = fs::read_dir(path) {
            for e in rd.flatten() {
                if !delete_entry_with(&e.path(), stats, is_leaf_link) {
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

pub fn delete_entry(path: &Path, stats: &mut CleanStats) -> bool {
    #[cfg(windows)]
    {
        crate::safe_delete::delete_entry(path, stats)
    }
    #[cfg(not(windows))]
    {
        delete_entry_with(path, stats, is_reparse_or_symlink)
    }
}

pub fn run_cmd(program: &str, args: &[&str]) -> CmdResult {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("{program}: {e}"))?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

pub fn strip_win_verbatim(raw: &str) -> String {
    let starts = |n: usize, prefix: &str| {
        raw.get(..n)
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    if starts(8, r"\\?\UNC\") {
        format!(r"\\{}", &raw[8..])
    } else if starts(4, r"\\?\") {
        raw[4..].to_string()
    } else {
        raw.to_string()
    }
}

pub fn classify_target(raw: &str) -> Result<Target, String> {
    if raw.is_empty() {
        return Err("empty path".into());
    }
    if let Some(rest) = raw.strip_prefix("wsl:") {
        let (distro, path) = rest
            .split_once(':')
            .ok_or_else(|| format!("invalid wsl: path: {raw}"))?;
        if distro.is_empty() || !path.starts_with('/') {
            return Err(format!(
                "invalid wsl: path (expected wsl:<distro>:/abs/path): {raw}"
            ));
        }
        return Ok(Target::Wsl {
            distro: distro.to_string(),
            path: path.to_string(),
        });
    }
    let stripped = strip_win_verbatim(&raw.replace('/', "\\"));
    let lower = stripped.to_ascii_lowercase();
    let rest = if lower.starts_with(r"\\wsl.localhost\") {
        Some(&stripped[r"\\wsl.localhost\".len()..])
    } else if lower.starts_with(r"\\wsl$\") {
        Some(&stripped[r"\\wsl$\".len()..])
    } else {
        None
    };
    if let Some(rest) = rest {
        let (distro, sub) = rest.split_once('\\').unwrap_or((rest, ""));
        if distro.is_empty() {
            return Err(format!("missing WSL distro in UNC path: {raw}"));
        }
        let sub = sub.trim_start_matches('\\').replace('\\', "/");
        let path = if sub.is_empty() {
            "/".into()
        } else {
            format!("/{sub}")
        };
        return Ok(Target::Wsl {
            distro: distro.to_string(),
            path,
        });
    }
    Ok(Target::Win(PathBuf::from(raw)))
}

pub fn precheck_win_raw(raw: &str) -> Result<(), String> {
    let s = strip_win_verbatim(&raw.replace('/', "\\"));
    if s.is_empty() {
        return Err("empty Windows path".into());
    }
    let rest = if let Some(after) = s.strip_prefix(r"\\") {
        after
    } else if s.len() >= 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1] == b':' {
        if !s.as_bytes().get(2).is_some_and(|&b| b == b'\\') {
            return Err(format!("refusing drive-relative Windows path: {raw}"));
        }
        &s[3..]
    } else {
        return Err(format!("refusing non-absolute Windows path: {raw}"));
    };
    for seg in rest.split('\\').filter(|seg| !seg.is_empty()) {
        if seg == ".." || seg.ends_with('.') || seg.ends_with(' ') {
            return Err(format!("refusing unsafe path segment '{seg}': {raw}"));
        }
    }
    Ok(())
}

pub fn canon_win(raw: &str) -> Option<String> {
    fs::canonicalize(raw)
        .ok()
        .map(|p| strip_win_verbatim(&p.to_string_lossy()))
}

pub fn win_paths_eq(a: &str, b: &str) -> bool {
    let norm = |s: &str| -> String {
        let stripped = strip_win_verbatim(&s.replace('/', "\\"));
        let trimmed = stripped.trim_end_matches('\\');
        if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
            format!("{trimmed}\\").to_ascii_lowercase()
        } else {
            trimmed.to_ascii_lowercase()
        }
    };
    norm(a) == norm(b)
}

pub fn verify_win_canon(stored: &str, canon: &str, is_reparse: bool) -> Result<(), String> {
    if is_reparse {
        return Err(format!("refusing reparse point: {stored}"));
    }
    if !win_paths_eq(stored, canon) {
        return Err(format!("refusing path mismatch ({stored} != {canon})"));
    }
    Ok(())
}

pub fn revalidate_win_path(raw: &str) -> Result<PathBuf, String> {
    precheck_win_raw(raw)?;
    let meta = fs::symlink_metadata(raw).map_err(|e| format!("cannot stat {raw}: {e}"))?;
    let is_reparse = is_reparse_or_symlink(&meta);
    let canon = canon_win(raw).ok_or_else(|| format!("does not exist: {raw}"))?;
    verify_win_canon(raw, &canon, is_reparse)?;
    Ok(PathBuf::from(canon))
}

fn win_components(raw: &str) -> Vec<String> {
    let s = strip_win_verbatim(&raw.replace('/', "\\"));
    let mut parts = Vec::new();
    let rest = if let Some(after) = s.strip_prefix(r"\\") {
        let mut iter = after.split('\\').filter(|x| !x.is_empty());
        if let Some(srv) = iter.next() {
            parts.push(format!(r"\\{}", srv.to_ascii_lowercase()));
        }
        for x in iter {
            parts.push(x.to_ascii_lowercase());
        }
        return parts;
    } else if s.len() >= 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1] == b':' {
        parts.push(s[..2].to_ascii_lowercase());
        &s[2..]
    } else {
        return parts;
    };
    for x in rest.split('\\').filter(|x| !x.is_empty()) {
        parts.push(x.to_ascii_lowercase());
    }
    parts
}

fn posix_comps(p: &str) -> Vec<&str> {
    p.split('/').filter(|s| !s.is_empty()).collect()
}

fn is_prefix<T: PartialEq>(prefix: &[T], full: &[T]) -> bool {
    full.len() >= prefix.len() && full[..prefix.len()] == *prefix
}

pub(crate) fn check_win_depth(
    canon: &str,
    prot: &ProtectedWin,
    min_comps: usize,
) -> Result<(), String> {
    let comps = win_components(canon);
    if comps.len() < min_comps {
        return Err(format!("refusing drive root or top-level path: {canon}"));
    }
    if prot.reg_vhdxs.iter().any(|v| win_components(v) == comps) {
        return Err(format!(
            "refusing registered distro disk (use --unregister instead): {canon}"
        ));
    }
    if prot.ancestors_forbidden.iter().any(|p| {
        let pc = win_components(p);
        !pc.is_empty() && is_prefix(&comps, &pc)
    }) {
        return Err(format!("refusing protected directory or ancestor: {canon}"));
    }
    if prot.inside_forbidden.iter().any(|p| {
        let pc = win_components(p);
        !pc.is_empty() && is_prefix(&pc, &comps)
    }) {
        return Err(format!("refusing system/program directory: {canon}"));
    }
    Ok(())
}

pub fn check_win(canon: &str, prot: &ProtectedWin) -> Result<(), String> {
    check_win_depth(canon, prot, 3)
}

pub fn check_wsl(resolved: &str, homes: &[String], is_dev: bool) -> Result<(), String> {
    if !resolved.starts_with('/') {
        return Err(format!("refusing non-absolute WSL path: {resolved}"));
    }
    let comps = posix_comps(resolved);
    if comps.len() < 2 {
        return Err(format!(
            "refusing WSL root or top-level path (< 2 components): {resolved}"
        ));
    }
    const FORBIDDEN: &[&str] = &[
        "/mnt", "/proc", "/sys", "/dev", "/run", "/usr", "/etc", "/bin", "/sbin", "/lib", "/lib32",
        "/lib64", "/boot", "/snap", "/var/lib",
    ];
    if FORBIDDEN.iter().any(|f| is_prefix(&posix_comps(f), &comps)) {
        return Err(format!("refusing system/mount subtree: {resolved}"));
    }
    let is_anc = homes
        .iter()
        .map(String::as_str)
        .chain(["/root", "/home"])
        .any(|h| {
            let hc = posix_comps(h);
            !hc.is_empty() && is_prefix(&comps, &hc)
        });
    if is_anc {
        let allowed_dev = is_dev
            && homes.iter().map(String::as_str).chain(["/root"]).any(|h| {
                let hc = posix_comps(h);
                hc.len() >= 2 && is_prefix(&hc, &comps)
            });
        if !allowed_dev {
            return Err(format!("refusing home root or ancestor: {resolved}"));
        }
    }
    Ok(())
}

pub fn build_protected_win(reg_vhdxs: &[String]) -> ProtectedWin {
    let env_canon = |k: &str| env::var(k).ok().and_then(|v| canon_win(v.trim()));
    let mut ancestors: Vec<String> = ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "ProgramData"]
        .into_iter()
        .filter_map(env_canon)
        .collect();
    if let Some(u) = canon_win(r"C:\Users") {
        ancestors.push(u);
    }
    let mut vhdxs = Vec::new();
    for v in reg_vhdxs {
        let cv = canon_win(v).unwrap_or_else(|| strip_win_verbatim(v));
        if let Some(p) = Path::new(&cv).parent() {
            ancestors.push(p.to_string_lossy().into_owned());
        }
        vhdxs.push(cv);
    }
    let inside = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(env_canon)
        .collect();
    ProtectedWin {
        ancestors_forbidden: ancestors,
        inside_forbidden: inside,
        reg_vhdxs: vhdxs,
    }
}

pub fn wsl_homes(
    distro: &str,
    cache: &mut HashMap<String, Vec<String>>,
) -> Result<Vec<String>, String> {
    if let Some(h) = cache.get(distro) {
        return Ok(h.clone());
    }
    let cmd = "getent passwd | cut -d: -f6";
    let (code, out, err) = run_cmd(
        "wsl.exe",
        &["-d", distro, "-u", "root", "-e", "sh", "-c", cmd],
    )?;
    if code != 0 {
        return Err(format!(
            "failed to query homes in {distro}: {}",
            err_text(&out, &err)
        ));
    }
    let homes: Vec<String> = out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    cache.insert(distro.to_string(), homes.clone());
    Ok(homes)
}

pub fn validate_one(
    raw: &str,
    is_dev: bool,
    prot: &ProtectedWin,
    homes_cache: &mut HashMap<String, Vec<String>>,
) -> Result<Target, String> {
    match classify_target(raw)? {
        Target::Win(p) => {
            let s = p.to_string_lossy();
            precheck_win_raw(&s)?;
            let canon = canon_win(&s).ok_or_else(|| format!("does not exist: {raw}"))?;
            check_win(&canon, prot)?;
            Ok(Target::Win(PathBuf::from(canon)))
        }
        Target::Wsl { distro, path } => {
            let homes = wsl_homes(&distro, homes_cache)?;
            let sh = "r=$(readlink -f -- \"$1\") && [ -e \"$r\" ] && printf '%s\\n' \"$r\"";
            let (code, stdout, stderr) = run_cmd(
                "wsl.exe",
                &[
                    "-d", &distro, "-u", "root", "-e", "sh", "-c", sh, "sh", &path,
                ],
            )?;
            if code != 0 || stdout.trim().is_empty() {
                let msg = err_text(&stdout, &stderr);
                return Err(if msg.is_empty() {
                    format!("does not exist in {distro}: {path}")
                } else {
                    msg
                });
            }
            let resolved = stdout.lines().next().unwrap_or("").trim().to_string();
            check_wsl(&resolved, &homes, is_dev)?;
            Ok(Target::Wsl {
                distro,
                path: resolved,
            })
        }
    }
}

pub fn target_display(t: &Target) -> String {
    match t {
        Target::Win(p) => p.to_string_lossy().into_owned(),
        Target::Wsl { distro, path } => format!("wsl:{distro}:{path}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_win_verbatim_handles_non_ascii_paths() {
        assert_eq!(strip_win_verbatim(r"D:\Données\x"), r"D:\Données\x");
        assert_eq!(strip_win_verbatim("日本語"), "日本語");
        assert_eq!(strip_win_verbatim(r"\\?\D:\é"), r"D:\é");
        assert_eq!(strip_win_verbatim(r"\\?\unc\srv\é"), r"\\srv\é");
    }
}
