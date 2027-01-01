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
use std::{env, fs, thread};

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

pub fn scan_dev(roots: &[Target], tick: &(dyn Fn(f64) + Sync)) -> (Vec<Item>, Vec<String>) {
    let step = 1.0 / roots.len().max(1) as f64;
    let results: Vec<(Vec<Item>, Vec<String>)> = thread::scope(|s| {
        let handles: Vec<_> = roots
            .iter()
            .map(|root| {
                s.spawn(move || {
                    let res = match root {
                        Target::Win(path) => scan_dev_win(path),
                        Target::Wsl { distro, path } => scan_dev_wsl(distro, path),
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

fn scan_dev_win(root: &Path) -> (Vec<Item>, Vec<String>) {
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
    let items = matched
        .into_par_iter()
        .map(|p| {
            let bytes = single_thread_dir_size(&p);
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
                selected: true,
                needs_admin: false,
                note: None,
            }
        })
        .collect();
    (items, Vec::new())
}

fn scan_dev_wsl(distro: &str, root: &str) -> (Vec<Item>, Vec<String>) {
    let script = format!(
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
    let label = format!("wsl:{distro}:{root}");
    match run_cmd(
        "wsl.exe",
        &[
            "-d", distro, "-u", "root", "-e", "sh", "-c", &script, "sh", root,
        ],
    ) {
        Ok((0, out, _)) => {
            let items = out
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
                        selected: true,
                        needs_admin: false,
                        note: None,
                    })
                })
                .collect();
            (items, Vec::new())
        }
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

fn scan_win_caches(tick: &(dyn Fn(f64) + Sync)) -> Vec<Item> {
    struct Spec {
        id: &'static str,
        title: &'static str,
        path: PathBuf,
        note: Option<&'static str>,
    }
    let local = env::var("LOCALAPPDATA")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let profile = env::var("USERPROFILE")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let mut specs = Vec::new();
    if let Some(l) = &local {
        specs.push(Spec {
            id: "cache.win.npm",
            title: "npm cache",
            path: PathBuf::from(l).join("npm-cache"),
            note: None,
        });
        specs.push(Spec {
            id: "cache.win.pip",
            title: "pip cache",
            path: PathBuf::from(l).join("pip").join("Cache"),
            note: None,
        });
    }
    if let Some(u) = &profile {
        specs.push(Spec {
            id: "cache.win.cargo",
            title: "Cargo registry cache",
            path: PathBuf::from(u)
                .join(".cargo")
                .join("registry")
                .join("cache"),
            note: None,
        });
    }
    if let Some(l) = &local {
        specs.push(Spec {
            id: "cache.win.pnpm",
            title: "pnpm store",
            path: PathBuf::from(l).join("pnpm").join("store"),
            note: Some("Runs pnpm store prune."),
        });
    }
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
                        selected: true,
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
/// folders in it are selected by default.
fn wsl_cache_selected(key: &str) -> bool {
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
          [ -e \"$d\" ] || continue\n\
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
          \"cargo_git:Cargo git checkouts:$HOME/.cargo/git/checkouts\"; do\n\
          key=${spec%%:*}; rest=${spec#*:}; lbl=${rest%%:*}; p=${rest#*:}\n\
          [ -e \"$p\" ] || continue\n\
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
                        _ => None,
                    };
                    items.push(Item {
                        id: format!("cache.wsl.{distro}.{key}"),
                        title: format!("{distro}: {lbl}"),
                        location: format!("wsl:{distro}:{path}"),
                        bytes,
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
            let script = "rp=$(readlink -f -- \"$2\"); [ \"$rp\" = \"$3\" ] || { echo \"parent path changed\" >&2; exit 3; }\n\
                          b=$(du -sb -- \"$1\" 2>/dev/null | cut -f1)\n\
                          rm -rf -- \"$1\"\n\
                          [ ! -e \"$1\" ] && [ ! -L \"$1\" ] && echo \"${b:-0}\" || echo 0";
            run_wsl_cache_cmd(
                &item.id,
                &distro,
                script,
                &["sh", &path, &parent, &resolved_parent],
            )
        }
    }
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
            selected: true,
            needs_admin: false,
            note: None,
        }
    }

    #[test]
    fn test_unknown_dotcache_items_are_not_selected() {
        for key in ["npm_cacache", "cargo_src", "uv", "pnpm", "dotcache:pip"] {
            assert!(wsl_cache_selected(key), "{key}");
        }
        for key in ["dotcache:jira-review.done", "dotcache:pip-tools"] {
            assert!(!wsl_cache_selected(key), "{key}");
        }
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
    }
}
