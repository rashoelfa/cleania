use crate::engine::{CleanResult, Item, err_result};
use crate::util::{
    CleanStats, ProtectedWin, Target, canon_win, check_win, check_wsl, classify_target,
    clean_dir_contents, delete_entry, dir_size, err_text, is_reparse_or_symlink, par_walk,
    revalidate_win_path, run_cmd, single_thread_dir_size, wsl_homes,
};
use crate::wsl::Distro;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::{env, fs, thread};

const SECS_PER_DAY: u64 = 86_400;

const WSL_RECHECK: &str =
    "r=$(readlink -f -- \"$1\"); [ \"$r\" = \"$1\" ] || { echo \"path changed\" >&2; exit 3; }";

const DEV_ARTIFACT_NAMES: &[&str] = &[
    ".next",
    ".turbo",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    "node_modules",
    ".venv",
    "venv",
    "target",
    "dist",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheKind {
    WinPnpm,
    WinDir,
    WslPnpm(String),
    WslUv(String),
    WslDir,
}

pub fn classify_cache_kind(item: &Item) -> CacheKind {
    if item.id == "cache.win.pnpm" {
        return CacheKind::WinPnpm;
    }
    if item.location.starts_with("wsl:") {
        if let Ok(Target::Wsl { distro, .. }) = classify_target(&item.location) {
            if item.id == format!("cache.wsl.{distro}.pnpm") {
                return CacheKind::WslPnpm(distro);
            }
            if item.id == format!("cache.wsl.{distro}.uv") {
                return CacheKind::WslUv(distro);
            }
        }
        return CacheKind::WslDir;
    }
    CacheKind::WinDir
}

pub fn is_pnpm_prune_item(item: &Item) -> bool {
    matches!(
        classify_cache_kind(item),
        CacheKind::WinPnpm | CacheKind::WslPnpm(_)
    )
}

fn check_posix_clean_shape(path: &str) -> Result<(&str, &str), String> {
    if !path.starts_with('/') || path.ends_with('/') {
        return Err(format!("refusing invalid WSL path: {path}"));
    }
    if path.split('/').any(|s| s == "." || s == "..") {
        return Err(format!("refusing unsafe WSL path segment: {path}"));
    }
    let (parent, name) = path
        .rsplit_once('/')
        .ok_or_else(|| format!("refusing invalid WSL path: {path}"))?;
    if name.is_empty() {
        return Err(format!("refusing invalid WSL path: {path}"));
    }
    Ok((if parent.is_empty() { "/" } else { parent }, name))
}

pub fn check_wsl_dev_item(path: &str, homes: &[String]) -> Result<(), String> {
    let (_, name) = check_posix_clean_shape(path)?;
    check_wsl(path, homes, false)?;
    if !DEV_ARTIFACT_NAMES.contains(&name) {
        return Err(format!("refusing non-artifact WSL dev path: {path}"));
    }
    Ok(())
}

pub fn check_wsl_cache_parent(
    path: &str,
    resolved_parent: &str,
    homes: &[String],
) -> Result<(), String> {
    let (parent, _) = check_posix_clean_shape(path)?;
    check_wsl(parent, homes, false)?;
    check_wsl(resolved_parent, homes, false)?;
    Ok(())
}

fn revalidate_win(raw: &str, prot: &ProtectedWin) -> Result<PathBuf, String> {
    let path = revalidate_win_path(raw)?;
    check_win(&path.to_string_lossy(), prot)?;
    Ok(path)
}

fn revalidate_wsl(
    raw: &str,
    is_dev: bool,
    homes: &mut HashMap<String, Vec<String>>,
) -> Result<(String, String), String> {
    match classify_target(raw)? {
        Target::Wsl { distro, path } => {
            let h = wsl_homes(&distro, homes)?;
            check_wsl(&path, &h, is_dev)?;
            Ok((distro, path))
        }
        Target::Win(_) => Err(format!("expected WSL target: {raw}")),
    }
}

pub fn scan_paths(targets: &[Target], tick: &(dyn Fn(f64) + Sync)) -> (Vec<Item>, Vec<String>) {
    let mut items = Vec::new();
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    let step = 1.0 / targets.len().max(1) as f64;

    for target in targets {
        match target {
            Target::Win(path) => {
                let loc = path.to_string_lossy().into_owned();
                if !seen.insert(loc.clone()) {
                    tick(step);
                    continue;
                }
                let Ok(meta) = fs::symlink_metadata(path) else {
                    errors.push(format!("{loc}: not found"));
                    tick(step);
                    continue;
                };
                let is_bundle = meta.is_dir()
                    && path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|s| s.to_ascii_lowercase().ends_with(".bundle"));
                let delete_self = !meta.is_dir() || is_bundle || is_reparse_or_symlink(&meta);
                let bytes = if meta.is_dir() {
                    dir_size(path)
                } else {
                    meta.len()
                };
                let title = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&loc)
                    .to_string();
                let note = if delete_self {
                    "Deletes this item."
                } else {
                    "Empties folder contents; keeps the folder."
                };
                items.push(Item {
                    id: format!("custom:{loc}"),
                    title,
                    location: loc,
                    bytes,
                    size_unknown: false,
                    selected: true,
                    needs_admin: false,
                    note: Some(note.into()),
                });
            }
            Target::Wsl { distro, path } => {
                let loc = format!("wsl:{distro}:{path}");
                if !seen.insert(loc.clone()) {
                    tick(step);
                    continue;
                }
                let script = format!("{WSL_RECHECK}\ndu -sb -- \"$1\" 2>/dev/null | cut -f1");
                match run_cmd(
                    "wsl.exe",
                    &[
                        "-d", distro, "-u", "root", "-e", "sh", "-c", &script, "sh", path,
                    ],
                ) {
                    Ok((0, out, _)) => {
                        let bytes = out
                            .lines()
                            .find_map(|l| l.trim().parse::<u64>().ok())
                            .unwrap_or(0);
                        let title = Path::new(path)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .filter(|s| !s.is_empty())
                            .unwrap_or(path)
                            .to_string();
                        items.push(Item {
                            id: format!("custom:{loc}"),
                            title,
                            location: loc,
                            bytes,
                            size_unknown: false,
                            selected: true,
                            needs_admin: false,
                            note: None,
                        });
                    }
                    Ok((code, out, err)) => {
                        errors.push(format!("{loc}: exit {code}: {}", err_text(&out, &err)));
                    }
                    Err(e) => errors.push(format!("{loc}: {e}")),
                }
            }
        }
        tick(step);
    }
    (items, errors)
}

pub fn clean_custom_item(
    item: &Item,
    prot: &ProtectedWin,
    homes: &mut HashMap<String, Vec<String>>,
) -> CleanResult {
    if item.location.starts_with("wsl:") {
        let (distro, path) = match revalidate_wsl(&item.location, false, homes) {
            Ok(v) => v,
            Err(e) => return err_result(&item.id, e),
        };
        let script = format!(
            "{WSL_RECHECK}\n\
             b=$(du -sb -- \"$1\" 2>/dev/null | cut -f1)\n\
             if [ -d \"$1\" ]; then find \"$1\" -mindepth 1 -delete; else rm -f -- \"$1\"; fi\n\
             a=$(du -sb -- \"$1\" 2>/dev/null | cut -f1)\n\
             b=${{b:-0}}; a=${{a:-0}}; [ \"$b\" -gt \"$a\" ] && echo $((b - a)) || echo 0"
        );
        return match run_cmd(
            "wsl.exe",
            &[
                "-d", &distro, "-u", "root", "-e", "sh", "-c", &script, "sh", &path,
            ],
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
            Ok((code, out, err)) => {
                err_result(&item.id, format!("exit {code}: {}", err_text(&out, &err)))
            }
            Err(e) => err_result(&item.id, e),
        };
    }

    let path = match revalidate_win(&item.location, prot) {
        Ok(p) => p,
        Err(e) => return err_result(&item.id, e),
    };
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return err_result(&item.id, format!("not found: {}", item.location));
    };
    let is_bundle = meta.is_dir()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|s| s.to_ascii_lowercase().ends_with(".bundle"));
    let delete_self = !meta.is_dir() || is_bundle || is_reparse_or_symlink(&meta);
    let mut stats = CleanStats::default();
    if delete_self {
        delete_entry(&path, &mut stats);
    } else {
        stats = clean_dir_contents(&path);
    }
    CleanResult {
        id: item.id.clone(),
        freed_bytes: stats.freed,
        skipped: stats.skipped,
        error: None,
    }
}

fn is_dev_artifact(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    match name {
        ".next" | ".turbo" | "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache" => {
            true
        }
        // Project-local only: global installs (`lib/node_modules`) have no sibling package.json.
        "node_modules" => path
            .parent()
            .is_some_and(|p| p.join("package.json").is_file()),
        ".venv" | "venv" => path.join("pyvenv.cfg").is_file(),
        "target" => path
            .parent()
            .is_some_and(|p| p.join("Cargo.toml").is_file()),
        "dist" => path
            .parent()
            .is_some_and(|p| p.join("package.json").is_file()),
        _ => false,
    }
}

/// Dot-dirs and AppData hold installed tools (nvm, vscode-server, global npm), not projects;
/// an unmatched node_modules is a global install whose packages must not be scanned.
fn is_tool_dir(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
        n.starts_with('.') || n.eq_ignore_ascii_case("AppData") || n == "node_modules"
    })
}

fn dev_age_status(
    now: SystemTime,
    newest_mtime: SystemTime,
    min_age_days: u32,
) -> (bool, Option<String>) {
    if min_age_days == 0 {
        return (true, None);
    }
    let age_days = now
        .duration_since(newest_mtime)
        .unwrap_or(Duration::ZERO)
        .as_secs()
        / SECS_PER_DAY;
    if age_days >= u64::from(min_age_days) {
        return (true, None);
    }
    let note = match age_days {
        0 => "Project changed today.".to_string(),
        1 => "Project changed 1 day ago.".to_string(),
        n => format!("Project changed {n} days ago."),
    };
    (false, Some(note))
}

fn project_newest_mtime(parent: &Path) -> Option<SystemTime> {
    par_walk(
        parent,
        None,
        |path, meta, acc: &mut Option<SystemTime>| {
            if meta.is_dir() {
                return !is_dev_artifact(path) && !is_tool_dir(path);
            }
            if let Ok(mt) = meta.modified() {
                *acc = Some(acc.map_or(mt, |cur| cur.max(mt)));
            }
            false
        },
        |a, b| {
            if let Some(tb) = b {
                *a = Some(a.map_or(tb, |ta| ta.max(tb)));
            }
        },
    )
}

fn collect_parent_mtimes(
    artifacts: &[PathBuf],
    measure: impl Fn(&Path) -> Option<SystemTime>,
) -> HashMap<PathBuf, Option<SystemTime>> {
    let mut map = HashMap::new();
    for art in artifacts {
        if let Some(parent) = art.parent()
            && !map.contains_key(parent)
        {
            map.insert(parent.to_path_buf(), measure(parent));
        }
    }
    map
}

pub fn scan_dev(
    roots: &[Target],
    min_age_days: u32,
    tick: &(dyn Fn(f64) + Sync),
) -> (Vec<Item>, Vec<String>) {
    let step = 1.0 / roots.len().max(1) as f64;
    let results: Vec<(Vec<Item>, Vec<String>)> = thread::scope(|s| {
        let handles: Vec<_> = roots
            .iter()
            .map(|root| {
                s.spawn(move || {
                    let res = match root {
                        Target::Win(path) => scan_dev_win(path, min_age_days),
                        Target::Wsl { distro, path } => scan_dev_wsl(distro, path, min_age_days),
                    };
                    tick(step);
                    res
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    let mut items = Vec::new();
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    for (its, errs) in results {
        errors.extend(errs);
        for it in its {
            if seen.insert(it.id.clone()) {
                items.push(it);
            }
        }
    }
    items.sort_by(|a, b| {
        b.bytes
            .cmp(&a.bytes)
            .then_with(|| a.location.cmp(&b.location))
    });
    (items, errors)
}

fn scan_dev_win(root: &Path, min_age_days: u32) -> (Vec<Item>, Vec<String>) {
    scan_dev_win_at(root, min_age_days, SystemTime::now())
}

fn scan_dev_win_at(root: &Path, min_age_days: u32, now: SystemTime) -> (Vec<Item>, Vec<String>) {
    let display = root.to_string_lossy();
    if fs::symlink_metadata(root).is_err() {
        return (Vec::new(), vec![format!("{display}: not found")]);
    }
    let matched: Vec<PathBuf> = par_walk(
        root,
        None,
        |path, meta, acc: &mut Vec<PathBuf>| {
            if !meta.is_dir() {
                return false;
            }
            if is_dev_artifact(path) {
                acc.push(path.to_path_buf());
                return false;
            }
            !is_tool_dir(path)
        },
        |a, b| a.extend(b),
    );
    let parent_mtimes = if min_age_days > 0 {
        collect_parent_mtimes(&matched, project_newest_mtime)
    } else {
        HashMap::new()
    };
    let items = matched
        .into_par_iter()
        .map(|p| {
            let bytes = single_thread_dir_size(&p);
            let (selected, note) = if min_age_days > 0 {
                let newest = p
                    .parent()
                    .and_then(|parent| parent_mtimes.get(parent).copied().flatten())
                    .or_else(|| {
                        fs::symlink_metadata(&p)
                            .ok()
                            .and_then(|m| m.modified().ok())
                    });
                match newest {
                    Some(mt) => dev_age_status(now, mt, min_age_days),
                    None => (true, None),
                }
            } else {
                (true, None)
            };
            let loc = p.to_string_lossy().into_owned();
            let title = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("artifact")
                .to_string();
            Item {
                id: format!("dev:{loc}"),
                title,
                location: loc,
                bytes,
                size_unknown: false,
                selected,
                needs_admin: false,
                note,
            }
        })
        .collect();
    (items, Vec::new())
}

fn wsl_dev_scan_script(min_age_days: u32) -> String {
    if min_age_days == 0 {
        return format!(
            "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\n\
             {WSL_RECHECK}\n\
             [ -d \"$1\" ] || {{ echo \"not a directory: $1\" >&2; exit 1; }}\n\
             tmp=$(mktemp) || exit 1\n\
             trap 'rm -f \"$tmp\"' EXIT\n\
             find \"$1\" -mindepth 1 \\( \\\n\
               -type d \\( -name .next -o -name .turbo -o -name __pycache__ -o -name .pytest_cache -o -name .mypy_cache -o -name .ruff_cache \\) -prune -print0 \\\n\
               -o -type d -name node_modules -execdir test -f package.json \\; -prune -print0 \\\n\
               -o -type d \\( -name .venv -o -name venv \\) -exec test -f {{}}/pyvenv.cfg \\; -prune -print0 \\\n\
               -o -type d -name target -execdir test -f Cargo.toml \\; -prune -print0 \\\n\
               -o -type d -name dist -execdir test -f package.json \\; -prune -print0 \\\n\
               -o -type d \\( -name '.*' -o -iname AppData -o -name node_modules \\) -prune \\\n\
             \\) > \"$tmp\"\n\
             xargs -0 -r du -sb < \"$tmp\""
        );
    }
    format!(
        "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\n\
         {WSL_RECHECK}\n\
         [ -d \"$1\" ] || {{ echo \"not a directory: $1\" >&2; exit 1; }}\n\
         tmp=$(mktemp) || exit 1\n\
         cache=$(mktemp) || {{ rm -f \"$tmp\"; exit 1; }}\n\
         trap 'rm -f \"$tmp\" \"$cache\"' EXIT\n\
         find \"$1\" -mindepth 1 \\( \\\n\
           -type d \\( -name .next -o -name .turbo -o -name __pycache__ -o -name .pytest_cache -o -name .mypy_cache -o -name .ruff_cache \\) -prune -print0 \\\n\
           -o -type d -name node_modules -execdir test -f package.json \\; -prune -print0 \\\n\
           -o -type d \\( -name .venv -o -name venv \\) -exec test -f {{}}/pyvenv.cfg \\; -prune -print0 \\\n\
           -o -type d -name target -execdir test -f Cargo.toml \\; -prune -print0 \\\n\
           -o -type d -name dist -execdir test -f package.json \\; -prune -print0 \\\n\
           -o -type d \\( -name '.*' -o -iname AppData -o -name node_modules \\) -prune \\\n\
         \\) > \"$tmp\"\n\
         xargs -0 -r sh -c '\n\
           cache=$1; shift\n\
           for p in \"$@\"; do\n\
             b=$(du -sb -- \"$p\" 2>/dev/null | cut -f1)\n\
             parent=${{p%/*}}; [ -z \"$parent\" ] && parent=/\n\
             if mt=$(P=\"$parent\" awk '\\''BEGIN{{p=ENVIRON[\"P\"]}} {{i=index($0,\"\\t\"); if(i>0 && substr($0,i+1)==p){{print substr($0,1,i-1); f=1; exit}}}} END{{exit !f}}'\\'' \"$cache\"); then\n\
               :\n\
             else\n\
               mt=$(find \"$parent\" -mindepth 1 \\( \\\n\
                 -type d \\( -name .next -o -name .turbo -o -name __pycache__ -o -name .pytest_cache -o -name .mypy_cache -o -name .ruff_cache \\) -prune \\\n\
                 -o -type d -name node_modules -execdir test -f package.json \\; -prune \\\n\
                 -o -type d \\( -name .venv -o -name venv \\) -exec test -f {{}}/pyvenv.cfg \\; -prune \\\n\
                 -o -type d -name target -execdir test -f Cargo.toml \\; -prune \\\n\
                 -o -type d -name dist -execdir test -f package.json \\; -prune \\\n\
                 -o -type d \\( -name \".*\" -o -iname AppData -o -name node_modules \\) -prune \\\n\
                 -o -type f -printf \"%T@\\n\" \\\n\
               \\) 2>/dev/null | awk '\\''{{v=int($1); if(!s || v>m){{m=v; s=1}}}} END{{if(s) print m}}'\\'')\n\
               printf \"%s\\t%s\\n\" \"$mt\" \"$parent\" >> \"$cache\"\n\
             fi\n\
             eff=$mt\n\
             if [ -z \"$eff\" ]; then\n\
               eff=$(find \"$p\" -maxdepth 0 -printf \"%T@\\n\" 2>/dev/null | awk '\\''NR==1{{print int($1)}}'\\'')\n\
             fi\n\
             printf \"%s\\t%s\\t%s\\0\" \"${{b:-0}}\" \"$eff\" \"$p\"\n\
           done\n\
         ' sh \"$cache\" < \"$tmp\""
    )
}

fn parse_wsl_dev_output(distro: &str, out: &str, min_age_days: u32, now: SystemTime) -> Vec<Item> {
    if min_age_days == 0 {
        return out
            .lines()
            .filter_map(|l| {
                let (sz, path) = l.split_once('\t')?;
                let bytes = sz.trim().parse::<u64>().ok()?;
                let loc = format!("wsl:{distro}:{path}");
                let title = Path::new(path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("artifact")
                    .to_string();
                Some(Item {
                    id: format!("dev:{loc}"),
                    title,
                    location: loc,
                    bytes,
                    size_unknown: false,
                    selected: true,
                    needs_admin: false,
                    note: None,
                })
            })
            .collect();
    }
    out.split('\0')
        .filter(|rec| !rec.is_empty())
        .filter_map(|rec| {
            let mut parts = rec.splitn(3, '\t');
            let (Some(sz), Some(mt_s), Some(path)) = (parts.next(), parts.next(), parts.next())
            else {
                return None;
            };
            let bytes = sz.trim().parse::<u64>().ok()?;
            let (selected, note) = match mt_s.trim().parse::<i64>() {
                Ok(secs) => {
                    let mt = if secs >= 0 {
                        SystemTime::UNIX_EPOCH + Duration::from_secs(secs as u64)
                    } else {
                        SystemTime::UNIX_EPOCH
                    };
                    dev_age_status(now, mt, min_age_days)
                }
                Err(_) => (true, None),
            };
            let loc = format!("wsl:{distro}:{path}");
            let title = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("artifact")
                .to_string();
            Some(Item {
                id: format!("dev:{loc}"),
                title,
                location: loc,
                bytes,
                size_unknown: false,
                selected,
                needs_admin: false,
                note,
            })
        })
        .collect()
}

fn scan_dev_wsl(distro: &str, root: &str, min_age_days: u32) -> (Vec<Item>, Vec<String>) {
    let script = wsl_dev_scan_script(min_age_days);
    let label = format!("wsl:{distro}:{root}");
    match run_cmd(
        "wsl.exe",
        &[
            "-d", distro, "-u", "root", "-e", "sh", "-c", &script, "sh", root,
        ],
    ) {
        Ok((0, out, _)) => (
            parse_wsl_dev_output(distro, &out, min_age_days, SystemTime::now()),
            Vec::new(),
        ),
        Ok((code, out, err)) => (
            Vec::new(),
            vec![format!("{label}: exit {code}: {}", err_text(&out, &err))],
        ),
        Err(e) => (Vec::new(), vec![format!("{label}: {e}")]),
    }
}

pub fn clean_dev_item(
    item: &Item,
    prot: &ProtectedWin,
    homes: &mut HashMap<String, Vec<String>>,
) -> CleanResult {
    if item.location.starts_with("wsl:") {
        let (distro, path) = match classify_target(&item.location) {
            Ok(Target::Wsl { distro, path }) => {
                let h = match wsl_homes(&distro, homes) {
                    Ok(h) => h,
                    Err(e) => return err_result(&item.id, e),
                };
                if let Err(e) = check_wsl_dev_item(&path, &h) {
                    return err_result(&item.id, e);
                }
                (distro, path)
            }
            Ok(Target::Win(_)) => {
                return err_result(&item.id, format!("expected WSL target: {}", item.location));
            }
            Err(e) => return err_result(&item.id, e),
        };
        let script = format!(
            "{WSL_RECHECK}\n\
             [ -d \"$1\" ] && [ ! -L \"$1\" ] || {{ echo \"not a directory: $1\" >&2; exit 3; }}\n\
             base=${{1##*/}}\n\
             parent=${{1%/*}}\n\
             case \"$base\" in\n\
               node_modules|dist) [ -f \"$parent/package.json\" ] || {{ echo \"missing package.json\" >&2; exit 3; }} ;;\n\
               target) [ -f \"$parent/Cargo.toml\" ] || {{ echo \"missing Cargo.toml\" >&2; exit 3; }} ;;\n\
               .venv|venv) [ -f \"$1/pyvenv.cfg\" ] || {{ echo \"missing pyvenv.cfg\" >&2; exit 3; }} ;;\n\
               .next|.turbo|__pycache__|.pytest_cache|.mypy_cache|.ruff_cache) ;;\n\
               *) echo \"unexpected artifact: $base\" >&2; exit 3 ;;\n\
             esac\n\
             b=$(du -sb -- \"$1\" 2>/dev/null | cut -f1)\n\
             rm -rf -- \"$1\"\n\
             [ ! -e \"$1\" ] && echo \"${{b:-0}}\" || echo 0"
        );
        return match run_cmd(
            "wsl.exe",
            &[
                "-d", &distro, "-u", "root", "-e", "sh", "-c", &script, "sh", &path,
            ],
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
            Ok((code, out, err)) => {
                err_result(&item.id, format!("exit {code}: {}", err_text(&out, &err)))
            }
            Err(e) => err_result(&item.id, e),
        };
    }

    let path = match revalidate_win(&item.location, prot) {
        Ok(p) => p,
        Err(e) => return err_result(&item.id, e),
    };
    if !is_dev_artifact(&path) {
        return err_result(
            &item.id,
            format!("refusing non-artifact dev path: {}", item.location),
        );
    }
    let mut stats = CleanStats::default();
    delete_entry(&path, &mut stats);
    CleanResult {
        id: item.id.clone(),
        freed_bytes: stats.freed,
        skipped: stats.skipped,
        error: None,
    }
}

pub fn scan_caches(
    distros: &[Distro],
    include_windows: bool,
    tick: &(dyn Fn(f64) + Sync),
) -> (Vec<Item>, Vec<String>) {
    let (win_items, (wsl_items, errors)) = thread::scope(|s| {
        let h_win = s.spawn(|| {
            if include_windows {
                scan_win_caches(tick)
            } else {
                tick(0.5);
                Vec::new()
            }
        });
        let h_wsl = s.spawn(|| scan_wsl_caches(distros, tick));
        (h_win.join().unwrap(), h_wsl.join().unwrap())
    });
    let mut items = win_items;
    items.extend(wsl_items);
    items.sort_by_key(is_pnpm_prune_item);
    (items, errors)
}

struct WinCacheSpec {
    id: &'static str,
    title: &'static str,
    path: PathBuf,
    selected: bool,
    note: Option<&'static str>,
}

fn win_cache_specs(local: Option<&str>, profile: Option<&str>) -> Vec<WinCacheSpec> {
    let mut specs = Vec::new();
    if let Some(l) = local {
        let base = PathBuf::from(l);
        specs.push(WinCacheSpec {
            id: "cache.win.npm",
            title: "npm cache",
            path: base.join("npm-cache"),
            selected: true,
            note: None,
        });
        specs.push(WinCacheSpec {
            id: "cache.win.pip",
            title: "pip cache",
            path: base.join("pip").join("Cache"),
            selected: true,
            note: None,
        });
        specs.push(WinCacheSpec {
            id: "cache.win.uv",
            title: "uv cache",
            path: base.join("uv").join("cache"),
            selected: true,
            note: None,
        });
        specs.push(WinCacheSpec {
            id: "cache.win.nugetHttp",
            title: "NuGet download cache",
            path: base.join("NuGet").join("v3-cache"),
            selected: true,
            note: None,
        });
        specs.push(WinCacheSpec {
            id: "cache.win.goBuild",
            title: "Go build cache",
            path: base.join("go-build"),
            selected: true,
            note: None,
        });
        specs.push(WinCacheSpec {
            id: "cache.win.playwright",
            title: "Playwright browsers",
            path: base.join("ms-playwright"),
            selected: false,
            note: Some("Run \"playwright install\" to get them back."),
        });
    }
    if let Some(u) = profile {
        let base = PathBuf::from(u);
        specs.push(WinCacheSpec {
            id: "cache.win.cargo",
            title: "Cargo registry cache",
            path: base.join(".cargo").join("registry").join("cache"),
            selected: true,
            note: None,
        });
        specs.push(WinCacheSpec {
            id: "cache.win.nuget",
            title: "NuGet packages",
            path: base.join(".nuget").join("packages"),
            selected: true,
            note: Some("Projects download them again on the next restore."),
        });
        specs.push(WinCacheSpec {
            id: "cache.win.gradle",
            title: "Gradle cache",
            path: base.join(".gradle").join("caches"),
            selected: true,
            note: Some("Projects download it again on the next build."),
        });
        specs.push(WinCacheSpec {
            id: "cache.win.goMod",
            title: "Go modules",
            path: base.join("go").join("pkg").join("mod"),
            selected: true,
            note: Some("Projects download them again on the next build."),
        });
        specs.push(WinCacheSpec {
            id: "cache.win.huggingface",
            title: "Hugging Face models",
            path: base.join(".cache").join("huggingface").join("hub"),
            selected: false,
            note: Some("Models can take hours to download again."),
        });
        specs.push(WinCacheSpec {
            id: "cache.win.ollama",
            title: "Ollama models",
            path: base.join(".ollama").join("models"),
            selected: false,
            note: Some("Models can take hours to download again."),
        });
    }
    if let Some(l) = local {
        specs.push(WinCacheSpec {
            id: "cache.win.pnpm",
            title: "pnpm store",
            path: PathBuf::from(l).join("pnpm").join("store"),
            selected: true,
            note: Some("Runs pnpm store prune."),
        });
    }
    specs
}

fn scan_win_caches(tick: &(dyn Fn(f64) + Sync)) -> Vec<Item> {
    let local = env::var("LOCALAPPDATA")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let profile = env::var("USERPROFILE")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let mut specs = win_cache_specs(local.as_deref(), profile.as_deref());
    specs.retain(|sp| fs::symlink_metadata(&sp.path).is_ok_and(|m| !is_reparse_or_symlink(&m)));
    for sp in &mut specs {
        if let Some(canon) = canon_win(&sp.path.to_string_lossy()) {
            sp.path = PathBuf::from(canon);
        }
    }

    if specs.is_empty() {
        tick(0.5);
        return Vec::new();
    }
    let step = 0.5 / specs.len() as f64;
    thread::scope(|s| {
        let handles: Vec<_> = specs
            .into_iter()
            .map(|sp| {
                s.spawn(move || {
                    let bytes = dir_size(&sp.path);
                    tick(step);
                    Item {
                        id: sp.id.into(),
                        title: sp.title.into(),
                        location: sp.path.to_string_lossy().into_owned(),
                        bytes,
                        size_unknown: false,
                        selected: sp.selected,
                        needs_admin: false,
                        note: sp.note.map(str::to_string),
                    }
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

/// `~/.cache` also holds files that scripts and tools rely on, so only package manager
/// folders in it are selected by default; Ollama models are opt-in because re-downloading is slow.
fn wsl_cache_selected(key: &str) -> bool {
    if key == "ollama" {
        return false;
    }
    key.strip_prefix("dotcache:")
        .is_none_or(|name| matches!(name, "pip" | "pnpm" | "uv"))
}

fn scan_wsl_caches(distros: &[Distro], tick: &(dyn Fn(f64) + Sync)) -> (Vec<Item>, Vec<String>) {
    let targets: Vec<&Distro> = distros
        .iter()
        .filter(|d| !d.name.starts_with("docker-desktop"))
        .collect();
    if targets.is_empty() {
        tick(0.5);
        return (Vec::new(), Vec::new());
    }
    let script = "\
        export PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$HOME/.local/share/pnpm:$PATH\"\n\
        uvd=\"\"\n\
        if command -v uv >/dev/null 2>&1; then\n\
          uvd=$(uv cache dir 2>/dev/null || true)\n\
          [ -n \"$uvd\" ] && uvd=$(readlink -f -- \"$uvd\" 2>/dev/null || printf '%s' \"$uvd\")\n\
        fi\n\
        psd=\"\"\n\
        if command -v pnpm >/dev/null 2>&1; then\n\
          psd=$(pnpm store path 2>/dev/null || true)\n\
          [ -n \"$psd\" ] && psd=$(readlink -f -- \"$psd\" 2>/dev/null || printf '%s' \"$psd\")\n\
        fi\n\
        for d in \"$HOME\"/.cache/*; do\n\
          [ -e \"$d\" ] && [ ! -L \"$d\" ] || continue\n\
          rd=$(readlink -f -- \"$d\" 2>/dev/null || printf '%s' \"$d\")\n\
          [ -n \"$uvd\" ] && [ \"$rd\" = \"$uvd\" ] && continue\n\
          [ -n \"$psd\" ] && [ \"$rd\" = \"$psd\" ] && continue\n\
          b=$(du -sb -- \"$rd\" 2>/dev/null | cut -f1)\n\
          printf 'dotcache:%s\\t~/.cache/%s\\t%s\\t%s\\n' \"${d##*/}\" \"${d##*/}\" \"${b:-0}\" \"$d\"\n\
        done\n\
        for spec in \\\n\
          \"npm_cacache:npm cache:$HOME/.npm/_cacache\" \\\n\
          \"npm_npx:npm npx cache:$HOME/.npm/_npx\" \\\n\
          \"cargo_cache:Cargo registry cache:$HOME/.cargo/registry/cache\" \\\n\
          \"cargo_src:Cargo registry src:$HOME/.cargo/registry/src\" \\\n\
          \"cargo_git:Cargo git checkouts:$HOME/.cargo/git/checkouts\" \\\n\
          \"gradle:Gradle cache:$HOME/.gradle/caches\" \\\n\
          \"nuget:NuGet packages:$HOME/.nuget/packages\" \\\n\
          \"go_mod:Go modules:$HOME/go/pkg/mod\" \\\n\
          \"ollama:Ollama models:$HOME/.ollama/models\"; do\n\
          key=${spec%%:*}; rest=${spec#*:}; lbl=${rest%%:*}; p=${rest#*:}\n\
          [ -e \"$p\" ] && [ ! -L \"$p\" ] || continue\n\
          rp=$(readlink -f -- \"$p\" 2>/dev/null || printf '%s' \"$p\")\n\
          b=$(du -sb -- \"$rp\" 2>/dev/null | cut -f1)\n\
          printf '%s\\t%s\\t%s\\t%s\\n' \"$key\" \"$lbl\" \"${b:-0}\" \"$p\"\n\
        done\n\
        if [ -n \"$uvd\" ] && [ -d \"$uvd\" ]; then\n\
          b=$(du -sb -- \"$uvd\" 2>/dev/null | cut -f1)\n\
          printf 'uv\\tuv cache\\t%s\\t%s\\n' \"${b:-0}\" \"$uvd\"\n\
        fi\n\
        if [ -n \"$psd\" ] && [ -d \"$psd\" ]; then\n\
          b=$(du -sb -- \"$psd\" 2>/dev/null | cut -f1)\n\
          printf 'pnpm\\tpnpm store\\t%s\\t%s\\n' \"${b:-0}\" \"$psd\"\n\
        fi\n\
        true";

    let step = 0.5 / targets.len() as f64;
    let results: Vec<(&str, crate::util::CmdResult)> = thread::scope(|s| {
        let handles: Vec<_> = targets
            .iter()
            .map(|d| {
                s.spawn(move || {
                    let res = run_cmd("wsl.exe", &["-d", &d.name, "-e", "sh", "-c", script]);
                    tick(step);
                    (d.name.as_str(), res)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    let mut items = Vec::new();
    let mut errors = Vec::new();
    for (distro, res) in results {
        match res {
            Ok((0, out, _)) => {
                for line in out.lines().map(str::trim).filter(|l| !l.is_empty()) {
                    let mut parts = line.splitn(4, '\t');
                    let (Some(key), Some(lbl), Some(bytes_s), Some(path)) =
                        (parts.next(), parts.next(), parts.next(), parts.next())
                    else {
                        continue;
                    };
                    let bytes = bytes_s.trim().parse::<u64>().unwrap_or(0);
                    let note = match key {
                        "pnpm" => Some("Runs pnpm store prune.".into()),
                        "uv" => Some("Runs uv cache clean.".into()),
                        "gradle" => Some("Projects download it again on the next build.".into()),
                        "nuget" => Some("Projects download them again on the next restore.".into()),
                        "go_mod" => Some("Projects download them again on the next build.".into()),
                        "ollama" => Some("Models can take hours to download again.".into()),
                        _ => None,
                    };
                    items.push(Item {
                        id: format!("cache.wsl.{distro}.{key}"),
                        title: format!("{distro}: {lbl}"),
                        location: format!("wsl:{distro}:{path}"),
                        bytes,
                        size_unknown: false,
                        selected: wsl_cache_selected(key),
                        needs_admin: false,
                        note,
                    });
                }
            }
            Ok((code, out, err)) => {
                errors.push(format!(
                    "{distro}: caches scan exit {code}: {}",
                    err_text(&out, &err)
                ));
            }
            Err(e) => errors.push(format!("{distro}: caches scan failed: {e}")),
        }
    }
    (items, errors)
}

pub fn clean_cache_item(
    item: &Item,
    prot: &ProtectedWin,
    homes: &mut HashMap<String, Vec<String>>,
) -> CleanResult {
    match classify_cache_kind(item) {
        CacheKind::WinPnpm => {
            if !run_cmd("cmd", &["/C", "where pnpm >nul 2>nul"]).is_ok_and(|(c, _, _)| c == 0) {
                return err_result(&item.id, "pnpm not found");
            }
            let store_path = Path::new(&item.location);
            let before = dir_size(store_path);
            match run_cmd("cmd", &["/C", "pnpm store prune"]) {
                Ok((0, _, _)) => {
                    let after = dir_size(store_path);
                    CleanResult {
                        id: item.id.clone(),
                        freed_bytes: before.saturating_sub(after),
                        skipped: 0,
                        error: None,
                    }
                }
                Ok((c, o, e)) => err_result(&item.id, format!("exit {c}: {}", err_text(&o, &e))),
                Err(e) => err_result(&item.id, e),
            }
        }
        CacheKind::WinDir => {
            let path = match revalidate_win(&item.location, prot) {
                Ok(p) => p,
                Err(e) => return err_result(&item.id, e),
            };
            let st = clean_dir_contents(&path);
            CleanResult {
                id: item.id.clone(),
                freed_bytes: st.freed,
                skipped: st.skipped,
                error: None,
            }
        }
        CacheKind::WslPnpm(distro) => {
            let script = "export PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$HOME/.local/share/pnpm:$PATH\"\n\
                          ps=$(pnpm store path 2>/dev/null || true)\n\
                          b=0; [ -n \"$ps\" ] && [ -d \"$ps\" ] && b=$(du -sb -- \"$ps\" 2>/dev/null | cut -f1)\n\
                          pnpm store prune >/dev/null 2>&1 || exit $?\n\
                          a=0; [ -n \"$ps\" ] && [ -d \"$ps\" ] && a=$(du -sb -- \"$ps\" 2>/dev/null | cut -f1)\n\
                          b=${b:-0}; a=${a:-0}; [ \"$b\" -gt \"$a\" ] && echo $((b - a)) || echo 0";
            run_wsl_cache_cmd(&item.id, &distro, script, &[])
        }
        CacheKind::WslUv(distro) => {
            let script = "export PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$HOME/.local/share/pnpm:$PATH\"\n\
                          uvd=$(uv cache dir 2>/dev/null || true)\n\
                          b=0; [ -n \"$uvd\" ] && [ -d \"$uvd\" ] && b=$(du -sb -- \"$uvd\" 2>/dev/null | cut -f1)\n\
                          uv cache clean >/dev/null 2>&1 || exit $?\n\
                          a=0; [ -n \"$uvd\" ] && [ -d \"$uvd\" ] && a=$(du -sb -- \"$uvd\" 2>/dev/null | cut -f1)\n\
                          b=${b:-0}; a=${a:-0}; [ \"$b\" -gt \"$a\" ] && echo $((b - a)) || echo 0";
            run_wsl_cache_cmd(&item.id, &distro, script, &[])
        }
        CacheKind::WslDir => {
            let (distro, path) = match classify_target(&item.location) {
                Ok(Target::Wsl { distro, path }) => (distro, path),
                Ok(Target::Win(_)) => {
                    return err_result(&item.id, format!("expected WSL target: {}", item.location));
                }
                Err(e) => return err_result(&item.id, e),
            };
            let parent = match check_posix_clean_shape(&path) {
                Ok((p, _)) => p.to_string(),
                Err(e) => return err_result(&item.id, e),
            };
            let h = match wsl_homes(&distro, homes) {
                Ok(h) => h,
                Err(e) => return err_result(&item.id, e),
            };
            if let Err(e) = check_wsl(&parent, &h, false) {
                return err_result(&item.id, e);
            }
            let resolve_sh = "r=$(readlink -f -- \"$1\") && [ -d \"$r\" ] && printf '%s\\n' \"$r\"";
            let resolved_parent = match run_cmd(
                "wsl.exe",
                &["-d", &distro, "-e", "sh", "-c", resolve_sh, "sh", &parent],
            ) {
                Ok((0, out, _)) if !out.trim().is_empty() => {
                    out.lines().next().unwrap_or("").trim().to_string()
                }
                Ok((c, o, e)) => {
                    return err_result(&item.id, format!("exit {c}: {}", err_text(&o, &e)));
                }
                Err(e) => return err_result(&item.id, e),
            };
            if let Err(e) = check_wsl_cache_parent(&path, &resolved_parent, &h) {
                return err_result(&item.id, e);
            }
            let chmod_first = item.id == format!("cache.wsl.{distro}.go_mod");
            let script = wsl_dir_clean_script(chmod_first);
            run_wsl_cache_cmd(
                &item.id,
                &distro,
                &script,
                &["sh", &path, &parent, &resolved_parent],
            )
        }
    }
}

fn wsl_dir_clean_script(chmod_first: bool) -> String {
    let chmod = if chmod_first {
        "chmod -R u+w -- \"$1\" 2>/dev/null\n"
    } else {
        ""
    };
    format!(
        "rp=$(readlink -f -- \"$2\"); [ \"$rp\" = \"$3\" ] || {{ echo \"parent path changed\" >&2; exit 3; }}\n\
         [ ! -L \"$1\" ] || {{ echo \"refusing link: $1\" >&2; exit 3; }}\n\
         b=$(du -sb -- \"$1\" 2>/dev/null | cut -f1)\n\
         {chmod}\
         rm -rf -- \"$1\" 2>/dev/null\n\
         [ ! -e \"$1\" ] || {{ echo \"some files couldn't be deleted; they may belong to another user\" >&2; exit 4; }}\n\
         echo \"${{b:-0}}\""
    )
}

fn run_wsl_cache_cmd(id: &str, distro: &str, script: &str, extra_args: &[&str]) -> CleanResult {
    let mut args = vec!["-d", distro, "-e", "sh", "-c", script];
    args.extend_from_slice(extra_args);
    match run_cmd("wsl.exe", &args) {
        Ok((0, out, _)) => {
            let freed_bytes = out
                .lines()
                .rev()
                .find_map(|l| l.trim().parse::<u64>().ok())
                .unwrap_or(0);
            CleanResult {
                id: id.to_string(),
                freed_bytes,
                skipped: 0,
                error: None,
            }
        }
        Ok((code, out, err)) => err_result(id, format!("exit {code}: {}", err_text(&out, &err))),
        Err(e) => err_result(id, e),
    }
}

pub fn parse_docker_size(raw: &str) -> Option<u64> {
    let s = raw.split('(').next()?.trim();
    if s.is_empty() {
        return None;
    }
    let split_idx = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let num: f64 = s[..split_idx].trim().parse().ok()?;
    let unit = s[split_idx..].trim();
    let mult: f64 = match unit {
        "" | "B" => 1.0,
        "kB" | "KB" => 1_000.0,
        "MB" => 1_000_000.0,
        "GB" => 1_000_000_000.0,
        "TB" => 1_000_000_000_000.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((num * mult).round().max(0.0) as u64)
}

pub fn parse_docker_df(out: &str) -> u64 {
    let mut total = 0u64;
    for line in out.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let Some((kind, reclaimable)) = line.split_once('\t') else {
            continue;
        };
        if kind.trim().eq_ignore_ascii_case("Local Volumes") {
            continue;
        }
        if let Some(b) = parse_docker_size(reclaimable) {
            total += b;
        }
    }
    total
}

fn parse_labeled_size(out: &str, label: &str) -> u64 {
    out.lines()
        .find_map(|l| l.trim().strip_prefix(label))
        .and_then(|s| parse_docker_size(s.trim()))
        .unwrap_or(0)
}

/// Runs docker inside `distro`, or the Windows client when `None`. Non-zero exits are errors.
fn docker(distro: Option<&str>, args: &[&str]) -> Result<String, String> {
    let res = match distro {
        None => run_cmd("docker.exe", args),
        Some(d) => run_cmd("wsl.exe", &[&["-d", d, "-e", "docker"], args].concat()),
    };
    match res? {
        (0, out, _) => Ok(out),
        (code, out, err) => Err(format!("exit {code}: {}", err_text(&out, &err))),
    }
}

// `docker-container` buildx builders (Kiri's default) keep their cache in their own volume,
// which `docker system df` and `docker system prune` do not count as build cache.
const BUILDER_FILTER: &str = "name=^buildx_buildkit_";

fn builder_cache_bytes(distro: Option<&str>) -> u64 {
    let ids = docker(distro, &["ps", "-q", "--filter", BUILDER_FILTER]).unwrap_or_default();
    ids.split_whitespace()
        .filter_map(|id| docker(distro, &["exec", id, "buildctl", "du"]).ok())
        .map(|out| parse_labeled_size(&out, "Reclaimable:"))
        .sum()
}

fn prune_builder(distro: Option<&str>, id: &str) -> Result<u64, String> {
    // A stopped builder still holds its cache; starting a running one does nothing.
    docker(distro, &["start", id])?;
    let out = docker(
        distro,
        &["exec", id, "buildctl", "--wait", "prune", "--all"],
    )?;
    Ok(parse_labeled_size(&out, "Total:"))
}

pub fn scan_docker(
    distros: &[Distro],
    include_windows: bool,
    tick: &(dyn Fn(f64) + Sync),
) -> (Vec<Item>, Vec<String>) {
    let wsl_targets: Vec<&Distro> = distros
        .iter()
        .filter(|d| !d.name.starts_with("docker-desktop"))
        .collect();
    let step = 1.0 / (wsl_targets.len() as f64 + f64::from(include_windows)).max(1.0);

    let (win_res, wsl_res) = thread::scope(|s| {
        let h_win = s.spawn(|| {
            let res = include_windows.then(|| {
                run_cmd(
                    "docker.exe",
                    &["system", "df", "--format", "{{.Type}}\t{{.Reclaimable}}"],
                )
            });
            if include_windows {
                tick(step);
            }
            res
        });
        let h_wsl: Vec<_> = wsl_targets
            .iter()
            .map(|d| {
                s.spawn(move || {
                    let cmd = "command -v docker >/dev/null 2>&1 || { echo '__NO_DOCKER__'; exit 0; }; docker system df --format '{{.Type}}\t{{.Reclaimable}}'";
                    let res = run_cmd("wsl.exe", &["-d", &d.name, "-e", "sh", "-c", cmd]);
                    tick(step);
                    (d.name.as_str(), res)
                })
            })
            .collect();
        (
            h_win.join().unwrap(),
            h_wsl
                .into_iter()
                .map(|h| h.join().unwrap())
                .collect::<Vec<_>>(),
        )
    });

    let mut items = Vec::new();
    let mut errors = Vec::new();
    let note = Some("Removes unused images and build cache. Volumes are kept.".into());

    match win_res {
        None => {}
        Some(Ok((0, out, _))) => {
            items.push(Item {
                id: "docker.win".into(),
                title: "Docker (Windows)".into(),
                location: "docker.exe".into(),
                bytes: parse_docker_df(&out) + builder_cache_bytes(None),
                size_unknown: false,
                selected: false,
                needs_admin: false,
                note: note.clone(),
            });
        }
        Some(Ok((_, out, err))) => {
            let msg = err_text(&out, &err);
            let line = msg.lines().next().unwrap_or("unavailable").trim();
            errors.push(format!("Windows docker.exe: {line}"));
        }
        Some(Err(e)) => errors.push(format!("Windows docker.exe: {e}")),
    }

    for (distro, res) in wsl_res {
        match res {
            Ok((0, out, _)) => {
                if out.lines().any(|l| l.trim() == "__NO_DOCKER__") {
                    continue;
                }
                items.push(Item {
                    id: format!("docker.wsl.{distro}"),
                    title: format!("Docker ({distro})"),
                    location: format!("wsl:{distro}:docker"),
                    bytes: parse_docker_df(&out) + builder_cache_bytes(Some(distro)),
                    size_unknown: false,
                    selected: false,
                    needs_admin: false,
                    note: note.clone(),
                });
            }
            Ok((_, out, err)) => {
                let msg = err_text(&out, &err);
                let line = msg.lines().next().unwrap_or("unavailable").trim();
                errors.push(format!("{distro}: {line}"));
            }
            Err(e) => errors.push(format!("{distro}: {e}")),
        }
    }

    (items, errors)
}

pub fn clean_docker_item(item: &Item) -> CleanResult {
    let distro = if item.id == "docker.win" {
        None
    } else if let Some(distro) = item.id.strip_prefix("docker.wsl.") {
        Some(distro)
    } else {
        return err_result(&item.id, format!("unknown docker item id: {}", item.id));
    };

    let builders = match docker(distro, &["ps", "-aq", "--filter", BUILDER_FILTER]) {
        Ok(out) => out,
        Err(e) => return err_result(&item.id, e),
    };
    // Builders first: system prune removes stopped ones but leaves their cache volume behind.
    let mut results: Vec<Result<u64, String>> = builders
        .split_whitespace()
        .map(|id| prune_builder(distro, id).map_err(|e| format!("builder {id}: {e}")))
        .collect();
    results.push(
        docker(distro, &["system", "prune", "-af"])
            .map(|out| parse_labeled_size(&out, "Total reclaimed space:")),
    );

    let errors: Vec<&str> = results
        .iter()
        .filter_map(|r| r.as_ref().err().map(String::as_str))
        .collect();
    CleanResult {
        id: item.id.clone(),
        freed_bytes: results.iter().flatten().sum(),
        skipped: 0,
        error: (!errors.is_empty()).then(|| errors.join("; ")),
    }
}

pub fn clean_vmdisk_item(item: &Item, prot: &ProtectedWin) -> CleanResult {
    let path = match revalidate_win(&item.location, prot) {
        Ok(p) => p,
        Err(e) => return err_result(&item.id, e),
    };
    let mut stats = CleanStats::default();
    delete_entry(&path, &mut stats);
    CleanResult {
        id: item.id.clone(),
        freed_bytes: stats.freed,
        skipped: stats.skipped,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_docker_size_and_df_parsing() {
        assert_eq!(parse_docker_size("0B"), Some(0));
        assert_eq!(parse_docker_size("1.5GB (64%)"), Some(1_500_000_000));
        assert_eq!(parse_docker_size("512MiB"), Some(536_870_912));
        assert_eq!(parse_docker_size("10kB (100%)"), Some(10_000));

        let df = "Images\t1.5GB (64%)\nContainers\t10MB (100%)\nLocal Volumes\t200MB (40%)\nBuild Cache\t100MB\n";
        assert_eq!(parse_docker_df(df), 1_610_000_000);

        let pruned = "Deleted Images:\n...\nTotal reclaimed space: 1.25GB\n";
        assert_eq!(
            parse_labeled_size(pruned, "Total reclaimed space:"),
            1_250_000_000
        );

        let du = "ID\tRECLAIMABLE\tSIZE\tLAST ACCESSED\nReclaimable:\t417.2MB\nTotal:\t\t500MB\n";
        assert_eq!(parse_labeled_size(du, "Reclaimable:"), 417_200_000);
        assert_eq!(parse_labeled_size(du, "Total:"), 500_000_000);
    }

    fn dummy_item(id: &str, location: &str) -> Item {
        Item {
            id: id.into(),
            title: id.into(),
            location: location.into(),
            bytes: 0,
            size_unknown: false,
            selected: true,
            needs_admin: false,
            note: None,
        }
    }

    #[test]
    fn test_unknown_dotcache_items_are_not_selected() {
        for key in [
            "npm_cacache",
            "cargo_src",
            "uv",
            "pnpm",
            "dotcache:pip",
            "gradle",
            "nuget",
            "go_mod",
        ] {
            assert!(wsl_cache_selected(key), "{key}");
        }
        for key in ["ollama", "dotcache:jira-review.done", "dotcache:pip-tools"] {
            assert!(!wsl_cache_selected(key), "{key}");
        }
    }

    #[test]
    fn test_new_cache_ids_classify_and_pass_protected_checks() {
        let prot = ProtectedWin {
            ancestors_forbidden: vec![
                r"C:\Users\u".into(),
                r"C:\Users\u\AppData\Roaming".into(),
                r"C:\Users\u\AppData\Local".into(),
                r"C:\ProgramData".into(),
                r"C:\Users".into(),
            ],
            inside_forbidden: vec![
                r"C:\Windows".into(),
                r"C:\Program Files".into(),
                r"C:\Program Files (x86)".into(),
            ],
            reg_vhdxs: vec![],
        };
        let specs = win_cache_specs(Some(r"C:\Users\u\AppData\Local"), Some(r"C:\Users\u"));
        let expected_new: &[(&str, bool)] = &[
            ("cache.win.uv", true),
            ("cache.win.nuget", true),
            ("cache.win.nugetHttp", true),
            ("cache.win.gradle", true),
            ("cache.win.goBuild", true),
            ("cache.win.goMod", true),
            ("cache.win.playwright", false),
            ("cache.win.huggingface", false),
            ("cache.win.ollama", false),
        ];
        for &(id, want_selected) in expected_new {
            let sp = specs
                .iter()
                .find(|s| s.id == id)
                .unwrap_or_else(|| panic!("missing spec {id}"));
            assert_eq!(sp.selected, want_selected, "{id}");
            let loc = sp.path.to_string_lossy().into_owned();
            assert!(check_win(&loc, &prot).is_ok(), "{id}: {loc}");
            assert_eq!(
                classify_cache_kind(&dummy_item(id, &loc)),
                CacheKind::WinDir
            );
        }

        for (key, path) in [
            ("gradle", "/home/u/.gradle/caches"),
            ("nuget", "/home/u/.nuget/packages"),
            ("go_mod", "/home/u/go/pkg/mod"),
            ("ollama", "/home/u/.ollama/models"),
        ] {
            let item = dummy_item(
                &format!("cache.wsl.Ubuntu-24.04.{key}"),
                &format!("wsl:Ubuntu-24.04:{path}"),
            );
            assert_eq!(classify_cache_kind(&item), CacheKind::WslDir);
        }

        let go_script = wsl_dir_clean_script(true);
        let recheck_pos = go_script.find("readlink -f").unwrap();
        let chmod_pos = go_script.find("chmod -R u+w -- \"$1\"").unwrap();
        let rm_pos = go_script.find("rm -rf -- \"$1\"").unwrap();
        assert!(recheck_pos < chmod_pos && chmod_pos < rm_pos);
        assert!(!wsl_dir_clean_script(false).contains("chmod"));
    }

    #[test]
    fn test_cache_kind_dispatch_does_not_match_suffix() {
        let xpnpm = dummy_item(
            "cache.wsl.Ubuntu-24.04.dotcache:x.pnpm",
            "wsl:Ubuntu-24.04:/home/u/.cache/x.pnpm",
        );
        assert_eq!(classify_cache_kind(&xpnpm), CacheKind::WslDir);
        assert!(!is_pnpm_prune_item(&xpnpm));

        let xuv = dummy_item(
            "cache.wsl.Ubuntu-24.04.dotcache:foo.uv",
            "wsl:Ubuntu-24.04:/home/u/.cache/foo.uv",
        );
        assert_eq!(classify_cache_kind(&xuv), CacheKind::WslDir);

        let wsl_pnpm = dummy_item(
            "cache.wsl.Ubuntu-24.04.pnpm",
            "wsl:Ubuntu-24.04:/home/u/.local/share/pnpm/store",
        );
        assert_eq!(
            classify_cache_kind(&wsl_pnpm),
            CacheKind::WslPnpm("Ubuntu-24.04".into())
        );
        assert!(is_pnpm_prune_item(&wsl_pnpm));

        let wsl_uv = dummy_item(
            "cache.wsl.Ubuntu-24.04.uv",
            "wsl:Ubuntu-24.04:/home/u/.cache/uv",
        );
        assert_eq!(
            classify_cache_kind(&wsl_uv),
            CacheKind::WslUv("Ubuntu-24.04".into())
        );

        let win_pnpm = dummy_item("cache.win.pnpm", r"C:\Users\u\AppData\Local\pnpm\store");
        assert_eq!(classify_cache_kind(&win_pnpm), CacheKind::WinPnpm);
        assert!(is_pnpm_prune_item(&win_pnpm));
    }

    #[test]
    fn test_win_revalidation_refuses_canon_mismatch_and_reparse() {
        use crate::util::verify_win_canon;

        assert!(verify_win_canon(r"C:\Users\Me\Temp", r"C:\users\me\temp", false).is_ok());
        assert!(verify_win_canon(r"C:\Users\Me\Temp", r"\\?\C:\Users\Me\Temp", false).is_ok());
        assert!(verify_win_canon(r"C:\Users\Me\Temp", r"C:\Users\Me\Other", false).is_err());
        assert!(verify_win_canon(r"C:\Users\Me\Temp", r"C:\Users\Me\Temp", true).is_err());
    }

    #[test]
    fn test_wsl_dev_and_cache_revalidation() {
        let homes = vec!["/root".into(), "/home/u".into()];
        assert!(check_wsl_dev_item("/home/u", &homes).is_err());
        assert!(check_wsl_dev_item("/home", &homes).is_err());
        assert!(check_wsl_dev_item("/home/u/proj/src", &homes).is_err());
        assert!(check_wsl_dev_item("/home/u/proj/node_modules/", &homes).is_err());
        assert!(check_wsl_dev_item("/home/u/proj/node_modules", &homes).is_ok());
        assert!(check_wsl_dev_item("/home/u/proj/target", &homes).is_ok());

        assert!(check_wsl_cache_parent("/home/u/.cache", "/home/u", &homes).is_err());
        assert!(check_wsl_cache_parent("/home/u/.cache/foo", "/mnt/c/real", &homes).is_err());
        assert!(check_wsl_cache_parent("/home/u/.cache/x.pnpm", "/home/u/.cache", &homes).is_ok());

        for (path, parent) in [
            ("/home/u/.gradle/caches", "/home/u/.gradle"),
            ("/home/u/.nuget/packages", "/home/u/.nuget"),
            ("/home/u/go/pkg/mod", "/home/u/go/pkg"),
            ("/home/u/.ollama/models", "/home/u/.ollama"),
        ] {
            assert!(
                check_wsl_cache_parent(path, parent, &homes).is_ok(),
                "{path}"
            );
        }
        for near_miss in [
            "/home/u/.ollama",
            "/home/u/go",
            "/home/u/.nuget",
            "/home/u/.gradle",
        ] {
            assert!(
                check_wsl_cache_parent(near_miss, "/home/u", &homes).is_err(),
                "{near_miss} must be refused"
            );
        }
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static SEQ: AtomicUsize = AtomicUsize::new(0);
            let base = env::temp_dir()
                .canonicalize()
                .unwrap_or_else(|_| env::temp_dir());
            let dir = base.join(format!(
                "cleania-dev-{tag}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_with_mtime(path: &Path, data: &[u8], mtime: SystemTime) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let file = fs::File::create(path).unwrap();
        use std::io::Write;
        (&file).write_all(data).unwrap();
        file.set_modified(mtime).unwrap();
    }

    #[test]
    fn test_dev_age_status_boundaries_and_future() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let day = Duration::from_secs(SECS_PER_DAY);

        // 0 = off always ticks without note
        assert_eq!(dev_age_status(now, now, 0), (true, None));
        assert_eq!(dev_age_status(now, now + day, 0), (true, None));

        // Exactly N days old -> ticked
        assert_eq!(dev_age_status(now, now - day * 7, 7), (true, None));
        // 1 second less than N days -> unticked
        assert_eq!(
            dev_age_status(now, now - (day * 7 - Duration::from_secs(1)), 7),
            (false, Some("Project changed 6 days ago.".into()))
        );
        // 1 day ago -> singular
        assert_eq!(
            dev_age_status(now, now - day, 7),
            (false, Some("Project changed 1 day ago.".into()))
        );
        // Today & future timestamps -> "Project changed today."
        assert_eq!(
            dev_age_status(now, now - Duration::from_secs(3600), 7),
            (false, Some("Project changed today.".into()))
        );
        assert_eq!(
            dev_age_status(now, now + day * 3, 7),
            (false, Some("Project changed today.".into()))
        );
    }

    #[test]
    fn test_dev_age_filter_win_nested_shared_parent_and_off() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let tmp = TempDir::new("age");
        let now = SystemTime::now();
        let day = Duration::from_secs(SECS_PER_DAY);
        let old = now - day * 30;
        let recent = now - day * 2;

        // Project A: old source, recent nested artifact + recent .git -> must stay ticked
        let proj_a = tmp.path().join("proj_a");
        write_with_mtime(&proj_a.join("Cargo.toml"), b"[package]", old);
        write_with_mtime(&proj_a.join("src").join("lib.rs"), b"fn f(){}", old);
        write_with_mtime(
            &proj_a.join("target").join("debug").join("bin"),
            b"1",
            recent,
        );
        write_with_mtime(&proj_a.join("sub").join("package.json"), b"{}", old);
        write_with_mtime(
            &proj_a.join("sub").join("node_modules").join("a.js"),
            b"1",
            recent,
        );
        write_with_mtime(&proj_a.join(".git").join("HEAD"), b"ref", recent);

        // Project B: recent source, two artifacts sharing the same parent
        let proj_b = tmp.path().join("proj_b");
        write_with_mtime(&proj_b.join("package.json"), b"{}", recent);
        write_with_mtime(&proj_b.join("node_modules").join("x.js"), b"1234", old);
        write_with_mtime(&proj_b.join(".next").join("build"), b"5678", old);

        // Project C: parent has no non-skipped files -> falls back to artifact folder mtime
        let proj_c = tmp.path().join("proj_c");
        fs::create_dir_all(proj_c.join("__pycache__")).unwrap();
        let proj_c_art = proj_c.join("__pycache__");
        write_with_mtime(&proj_c_art.join("a.pyc"), b"1", old);
        let c_mtime = fs::symlink_metadata(&proj_c_art)
            .unwrap()
            .modified()
            .unwrap();

        // Two artifacts sharing proj_b must walk proj_b only once
        let walks = AtomicUsize::new(0);
        let artifacts = vec![proj_b.join("node_modules"), proj_b.join(".next")];
        let mtimes = collect_parent_mtimes(&artifacts, |p| {
            walks.fetch_add(1, Ordering::Relaxed);
            project_newest_mtime(p)
        });
        assert_eq!(walks.load(Ordering::Relaxed), 1);
        assert!(mtimes.get(&proj_b).and_then(|v| *v).is_some());

        // With min_age_days = 0 (off), everything is ticked with note = None
        let (off_items, off_errs) = scan_dev_win_at(tmp.path(), 0, now);
        assert!(off_errs.is_empty());
        assert!(off_items.len() >= 4);
        assert!(off_items.iter().all(|i| i.selected && i.note.is_none()));

        // With min_age_days = 14
        let (items, errs) = scan_dev_win_at(tmp.path(), 14, now);
        assert!(errs.is_empty());
        let find = |suffix: &str| {
            items
                .iter()
                .find(|i| Path::new(&i.location).ends_with(suffix))
                .unwrap_or_else(|| panic!("missing {suffix}"))
        };
        // proj_a/target ignores nested node_modules, target itself, and .git
        let a_target = find("proj_a/target");
        assert!(a_target.selected && a_target.note.is_none());

        // proj_b/node_modules and proj_b/.next are both unticked with the same recent note
        let b_nm = find("proj_b/node_modules");
        let b_next = find("proj_b/.next");
        assert!(!b_nm.selected);
        assert_eq!(b_nm.note.as_deref(), Some("Project changed 2 days ago."));
        assert!(!b_next.selected);
        assert_eq!(b_next.note.as_deref(), Some("Project changed 2 days ago."));

        // proj_c/__pycache__ falls back to its own folder mtime
        let (c_recent, _) = scan_dev_win_at(&proj_c, 7, c_mtime + day * 2);
        assert_eq!(c_recent.len(), 1);
        assert!(!c_recent[0].selected);
        assert_eq!(
            c_recent[0].note.as_deref(),
            Some("Project changed 2 days ago.")
        );
        let (c_old, _) = scan_dev_win_at(&proj_c, 7, c_mtime + day * 7);
        assert_eq!(c_old.len(), 1);
        assert!(c_old[0].selected && c_old[0].note.is_none());
    }

    #[test]
    fn test_parse_wsl_dev_output_spaces_tabs_and_missing_mtime() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let recent = 1_700_000_000 - 2 * SECS_PER_DAY;
        let old = 1_700_000_000 - 20 * SECS_PER_DAY;

        let out_off = "1024\t/home/u/my proj\t1/node_modules\n";
        let items_off = parse_wsl_dev_output("Ubuntu", out_off, 0, now);
        assert_eq!(items_off.len(), 1);
        assert_eq!(
            items_off[0].location,
            "wsl:Ubuntu:/home/u/my proj\t1/node_modules"
        );
        assert!(items_off[0].selected && items_off[0].note.is_none());

        let out_age = format!(
            "2048\t{recent}\t/home/u/my proj\t1/node_modules\0\
             4096\t{old}\t/home/u/old proj/target\0\
             512\t\t/home/u/no mtime\tdir/dist\0"
        );
        let items = parse_wsl_dev_output("Ubuntu", &out_age, 7, now);
        assert_eq!(items.len(), 3);
        assert_eq!(
            items[0].location,
            "wsl:Ubuntu:/home/u/my proj\t1/node_modules"
        );
        assert!(!items[0].selected);
        assert_eq!(
            items[0].note.as_deref(),
            Some("Project changed 2 days ago.")
        );
        assert!(items[1].selected && items[1].note.is_none());
        assert_eq!(items[2].location, "wsl:Ubuntu:/home/u/no mtime\tdir/dist");
        assert!(items[2].selected && items[2].note.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn test_wsl_dir_clean_script_reports_failures_and_refuses_links() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let tmp = TempDir::new("wslclean");
        let parent = tmp.path().to_string_lossy().into_owned();
        let clean = |dir: &Path, chmod_first: bool| {
            let script = wsl_dir_clean_script(chmod_first);
            let dir = dir.to_string_lossy();
            run_cmd("sh", &["-c", &script, "sh", &dir, &parent, &parent]).unwrap()
        };
        let make = |name: &str| {
            let dir = tmp.path().join(name);
            fs::create_dir_all(dir.join("locked")).unwrap();
            fs::write(dir.join("locked").join("f"), b"12345").unwrap();
            fs::set_permissions(dir.join("locked"), fs::Permissions::from_mode(0o555)).unwrap();
            dir
        };

        // Read-only folders are how Go stores modules: only the chmod variant can remove them.
        let go = make("go mod");
        let (code, out, err) = clean(&go, true);
        assert_eq!(code, 0, "{err}");
        assert!(out.trim().parse::<u64>().unwrap() >= 5);
        assert!(!go.exists());

        let stuck = make("stuck");
        let (code, _, err) = clean(&stuck, false);
        // Root ignores permissions, so there the delete simply works.
        if stuck.exists() {
            assert_eq!(code, 4);
            assert!(err.contains("couldn't be deleted"));
        }
        let _ = fs::set_permissions(stuck.join("locked"), fs::Permissions::from_mode(0o755));

        let target = tmp.path().join("target");
        fs::create_dir(&target).unwrap();
        let link = tmp.path().join("link");
        symlink(&target, &link).unwrap();
        assert_eq!(clean(&link, true).0, 3);
        assert!(link.is_symlink() && target.exists());
    }

    #[cfg(unix)]
    #[test]
    fn test_wsl_dev_scan_script_with_spaces_and_tabs() {
        let tmp = TempDir::new("wslscript");
        let now = SystemTime::now();
        let day = Duration::from_secs(SECS_PER_DAY);
        let old = now - day * 30;
        let recent = now - day * 2;

        let proj_old = tmp.path().join("old proj\tname");
        write_with_mtime(&proj_old.join("Cargo.toml"), b"[package]", old);
        write_with_mtime(&proj_old.join("target").join("a"), b"1234", recent);
        write_with_mtime(&proj_old.join(".git").join("HEAD"), b"ref", recent);

        let proj_new = tmp.path().join("new proj\tname");
        write_with_mtime(&proj_new.join("package.json"), b"{}", recent);
        write_with_mtime(&proj_new.join("node_modules").join("a.js"), b"1234", old);
        write_with_mtime(&proj_new.join(".next").join("b"), b"1234", old);

        let script = wsl_dev_scan_script(14);
        let root_str = tmp.path().to_string_lossy().into_owned();
        let (code, out, err) = run_cmd("sh", &["-c", &script, "sh", &root_str]).unwrap();
        assert_eq!(code, 0, "stderr: {err}");

        let items = parse_wsl_dev_output("Ubuntu", &out, 14, now);
        assert_eq!(items.len(), 3, "items: {items:?}");
        let old_item = items
            .iter()
            .find(|i| i.location.ends_with("old proj\tname/target"))
            .unwrap();
        assert!(old_item.selected && old_item.note.is_none());
        for suffix in ["new proj\tname/node_modules", "new proj\tname/.next"] {
            let it = items.iter().find(|i| i.location.ends_with(suffix)).unwrap();
            assert!(!it.selected);
            assert_eq!(it.note.as_deref(), Some("Project changed 2 days ago."));
        }
    }
}
