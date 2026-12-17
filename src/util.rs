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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Win(PathBuf),
    Wsl { distro: String, path: String },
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
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(m) = fs::symlink_metadata(&p) else {
                continue;
            };
            if is_reparse_or_symlink(&m) {
                continue;
            }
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
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        if is_reparse_or_symlink(&m) {
            continue;
        }
        if visit(&p, &m, &mut top) && m.is_dir() && max_depth.is_none_or(|md| 1 < md) {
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

pub fn dir_size(root: &Path) -> u64 {
    par_walk(
        root,
        None,
        |_, m, acc: &mut u64| {
            if !m.is_dir() {
                *acc += m.len();
            }
            true
        },
        |a, b| *a += b,
    )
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
    walk_subtree(
        &mut stack,
        None,
        &|_, m, acc: &mut u64| {
            if !m.is_dir() {
                *acc += m.len();
            }
            true
        },
        &mut total,
    );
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
                let in_vm_bundles = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("vm_bundles"));
                if lower.ends_with(".bundle") && in_vm_bundles {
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

pub fn delete_entry(path: &Path, stats: &mut CleanStats) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        stats.skipped += 1;
        return false;
    };
    if is_reparse_or_symlink(&meta) {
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

pub type CmdResult = Result<(i32, String, String), String>;

pub fn run_cmd(program: &str, args: &[&str]) -> CmdResult {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

pub fn classify_target(raw: &str) -> Result<Target, String> {
    if raw.is_empty() {
        return Err("empty path".into());
    }
    if let Some(rest) = raw.strip_prefix("wsl:") {
        let Some((distro, path)) = rest.split_once(':') else {
            return Err(format!(
                "invalid wsl: path (expected wsl:<distro>:/abs/path): {raw}"
            ));
        };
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
    let normalized_unc = raw.replace('/', "\\");
    let stripped =
        if normalized_unc.len() >= 8 && normalized_unc[..8].eq_ignore_ascii_case(r"\\?\UNC\") {
            format!(r"\\{}", &normalized_unc[8..])
        } else {
            normalized_unc
        };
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
            "/".to_string()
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

fn normalize_win_key(raw: &str) -> String {
    let s = raw.replace('/', "\\");
    let s = if s.len() >= 4 && s[..4].eq_ignore_ascii_case(r"\\?\") {
        &s[4..]
    } else {
        s.as_str()
    };
    let mut out = String::with_capacity(s.len());
    let mut prev_slash = false;
    for (i, ch) in s.chars().enumerate() {
        if ch == '\\' {
            if i < 2 || !prev_slash {
                out.push('\\');
            }
            prev_slash = true;
        } else {
            out.push(ch.to_ascii_lowercase());
            prev_slash = false;
        }
    }
    if out.len() > 3 {
        out.trim_end_matches('\\').to_string()
    } else {
        out
    }
}

pub fn validate_target(
    target: &Target,
    protected_win_dirs: &[String],
    registered_vhdxs: &[String],
) -> Result<(), String> {
    match target {
        Target::Wsl { path, .. } => {
            if path.split('/').any(|seg| seg == "..") {
                return Err(format!("refusing path with '..': {path}"));
            }
            let comps: Vec<&str> = path
                .split('/')
                .filter(|s| !s.is_empty() && *s != ".")
                .collect();
            if comps.len() < 2 {
                return Err(format!(
                    "refusing WSL path with fewer than 2 components: {path}"
                ));
            }
            Ok(())
        }
        Target::Win(p) => {
            let raw = p.to_string_lossy();
            let s = raw.replace('/', "\\");
            let s = if s.len() >= 4 && s[..4].eq_ignore_ascii_case(r"\\?\") {
                &s[4..]
            } else {
                s.as_str()
            };
            if s.split('\\').any(|seg| seg == "..") {
                return Err(format!("refusing path with '..': {raw}"));
            }
            if s.starts_with(r"\\") {
                let parts: Vec<&str> = s
                    .trim_start_matches('\\')
                    .split('\\')
                    .filter(|x| !x.is_empty() && *x != ".")
                    .collect();
                if parts.len() <= 2 {
                    return Err(format!("refusing UNC share root: {raw}"));
                }
            } else if s.len() >= 2
                && s.as_bytes()[0].is_ascii_alphabetic()
                && s.as_bytes()[1] == b':'
            {
                let rest = &s[2..];
                let parts: Vec<&str> = rest
                    .split('\\')
                    .filter(|x| !x.is_empty() && *x != ".")
                    .collect();
                if parts.is_empty() {
                    return Err(format!("refusing drive root: {raw}"));
                }
            } else {
                return Err(format!("refusing non-absolute or root Windows path: {raw}"));
            }

            let key = normalize_win_key(s);
            for prot in protected_win_dirs {
                if !prot.is_empty() && key == normalize_win_key(prot) {
                    return Err(format!("refusing protected directory: {raw}"));
                }
            }
            for vhdx in registered_vhdxs {
                if !vhdx.is_empty() && key == normalize_win_key(vhdx) {
                    return Err(format!(
                        "refusing registered distro disk (use --unregister instead): {raw}"
                    ));
                }
            }
            Ok(())
        }
    }
}
