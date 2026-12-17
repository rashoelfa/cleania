use crate::util::{
    CleanStats, CmdResult, Target, clean_dir_contents, delete_entry, dir_size, err_text, fmt_size,
    is_reparse_or_symlink, par_walk, run_cmd, single_thread_dir_size,
};
use crate::wsl::Distro;
use std::path::{Path, PathBuf};
use std::{env, fs, thread};

const WSL_RECHECK: &str =
    "r=$(readlink -f -- \"$1\"); [ \"$r\" = \"$1\" ] || { echo \"path changed\" >&2; exit 3; }";

pub fn run_paths(targets: &[Target], apply: bool) {
    if targets.is_empty() {
        return;
    }
    println!("== Custom paths ==");
    for target in targets {
        match target {
            Target::Win(path) => run_win_path(path, apply),
            Target::Wsl { distro, path } => run_wsl_path(distro, path, apply),
        }
    }
}

fn run_win_path(path: &Path, apply: bool) {
    let display = path.to_string_lossy();
    let Ok(meta) = fs::symlink_metadata(path) else {
        println!("  {display}  (not found)");
        return;
    };
    let is_bundle = meta.is_dir()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|s| s.to_ascii_lowercase().ends_with(".bundle"));
    let delete_self = !meta.is_dir() || is_bundle || is_reparse_or_symlink(&meta);

    if apply {
        let mut stats = CleanStats::default();
        if delete_self {
            if delete_entry(path, &mut stats) {
                println!("  {display}  deleted ({})", fmt_size(stats.freed));
            } else {
                println!(
                    "  {display}  in use, close the app first (freed {}, {} skipped)",
                    fmt_size(stats.freed),
                    stats.skipped
                );
            }
        } else {
            stats = clean_dir_contents(path);
            if stats.skipped == 0 {
                println!("  {display}  freed {} (contents)", fmt_size(stats.freed));
            } else {
                println!(
                    "  {display}  freed {}, {} items skipped (in use, close the app first)",
                    fmt_size(stats.freed),
                    stats.skipped
                );
            }
        }
    } else {
        let sz = if meta.is_dir() {
            dir_size(path)
        } else {
            meta.len()
        };
        let kind = if delete_self {
            "would delete"
        } else {
            "would clean contents"
        };
        println!("  {display}  {kind} ({})", fmt_size(sz));
    }
}

fn run_wsl_path(distro: &str, path: &str, apply: bool) {
    let script = if apply {
        format!(
            "{WSL_RECHECK}\ndu -sh -- \"$1\" 2>/dev/null; if [ -d \"$1\" ]; then find \"$1\" -mindepth 1 -delete; else rm -f -- \"$1\"; fi"
        )
    } else {
        format!("{WSL_RECHECK}\ndu -sh -- \"$1\"")
    };
    match run_cmd(
        "wsl.exe",
        &[
            "-d", distro, "-u", "root", "-e", "sh", "-c", &script, "sh", path,
        ],
    ) {
        Ok((0, out, _)) => {
            let line = out.lines().next().unwrap_or("").trim();
            println!(
                "  wsl:{distro}:{path}  {} ({line})",
                if apply { "cleaned" } else { "would clean" }
            );
        }
        Ok((code, out, err)) => println!(
            "  wsl:{distro}:{path}  failed (exit {code}): {}",
            err_text(&out, &err)
        ),
        Err(e) => println!("  wsl:{distro}:{path}  failed: {e}"),
    }
}

pub fn run_dev(roots: &[Target], apply: bool) {
    if roots.is_empty() {
        return;
    }
    println!("== Dev artifacts ==");
    for root in roots {
        match root {
            Target::Win(path) => run_dev_win(path, apply),
            Target::Wsl { distro, path } => run_dev_wsl(distro, path, apply),
        }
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

fn run_dev_win(root: &Path, apply: bool) {
    let display = root.to_string_lossy();
    if fs::symlink_metadata(root).is_err() {
        println!("  {display}: (not found)");
        return;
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
    if matched.is_empty() {
        println!("  {display}: 0 artifacts, 0 B");
        return;
    }

    let (mut items, mut skip_cnt) = (Vec::with_capacity(matched.len()), 0u64);
    for p in matched {
        let bytes = if apply {
            let mut st = CleanStats::default();
            delete_entry(&p, &mut st);
            skip_cnt += st.skipped;
            st.freed
        } else {
            single_thread_dir_size(&p)
        };
        items.push((bytes, p.to_string_lossy().into_owned()));
    }
    print_dev_summary(&display, items, apply, skip_cnt);
}

fn run_dev_wsl(distro: &str, root: &str, apply: bool) {
    let delete_part = if apply {
        "xargs -0 -r rm -rf -- < \"$tmp\" || true\n"
    } else {
        ""
    };
    let script = format!(
        "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\n\
         {WSL_RECHECK}\n\
         [ -d \"$1\" ] || {{ echo \"not a directory: $1\" >&2; exit 1; }}\n\
         tmp=$(mktemp) || exit 1\n\
         trap 'rm -f \"$tmp\"' EXIT\n\
         find \"$1\" \\( \\\n\
           -type d \\( -name .next -o -name .turbo -o -name __pycache__ -o -name .pytest_cache -o -name .mypy_cache -o -name .ruff_cache \\) -prune -print0 \\\n\
           -o -type d -name node_modules -execdir test -f package.json \\; -prune -print0 \\\n\
           -o -type d \\( -name .venv -o -name venv \\) -exec test -f {{}}/pyvenv.cfg \\; -prune -print0 \\\n\
           -o -type d -name target -execdir test -f Cargo.toml \\; -prune -print0 \\\n\
           -o -type d -name dist -execdir test -f package.json \\; -prune -print0 \\\n\
           -o -type d \\( -name '.*' -o -name AppData -o -name node_modules \\) ! -path \"$1\" -prune \\\n\
         \\) > \"$tmp\"\n\
         xargs -0 -r du -sb < \"$tmp\"\n\
         {delete_part}"
    );
    let label = format!("wsl:{distro}:{root}");
    match run_cmd(
        "wsl.exe",
        &[
            "-d", distro, "-u", "root", "-e", "sh", "-c", &script, "sh", root,
        ],
    ) {
        Ok((0, out, err)) => {
            if !err.trim().is_empty() {
                eprintln!("  warning ({label}): {}", err.trim());
            }
            let items = out
                .lines()
                .filter_map(|l| {
                    let (sz, path) = l.split_once('\t')?;
                    Some((sz.trim().parse::<u64>().ok()?, path.to_string()))
                })
                .collect();
            print_dev_summary(&label, items, apply, 0);
        }
        Ok((code, out, err)) => {
            println!("  {label}: failed (exit {code}): {}", err_text(&out, &err))
        }
        Err(e) => println!("  {label}: failed: {e}"),
    }
}

fn print_dev_summary(label: &str, mut items: Vec<(u64, String)>, apply: bool, skipped: u64) {
    let total: u64 = items.iter().map(|(b, _)| *b).sum();
    let verb = if apply { "freed" } else { "total" };
    if skipped > 0 {
        println!(
            "  {label}: {} artifacts, {verb} {} ({skipped} items skipped)",
            items.len(),
            fmt_size(total)
        );
    } else {
        println!(
            "  {label}: {} artifacts, {verb} {}",
            items.len(),
            fmt_size(total)
        );
    }
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (sz, path) in items.into_iter().take(10) {
        println!("    {:>9}  {path}", fmt_size(sz));
    }
}

pub fn run_dev_caches(distros: &[Distro], apply: bool) {
    println!("== Dev caches ==");
    run_win_dev_caches(apply);
    run_wsl_dev_caches(distros, apply);
}

fn run_win_dev_caches(apply: bool) {
    let local = env::var("LOCALAPPDATA")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let profile = env::var("USERPROFILE")
        .ok()
        .filter(|v| !v.trim().is_empty());
    let mut paths: Vec<(PathBuf, bool)> = Vec::new();
    if let Some(l) = &local {
        paths.push((PathBuf::from(l).join("npm-cache"), false));
        paths.push((PathBuf::from(l).join("pip").join("Cache"), false));
    }
    if let Some(u) = &profile {
        paths.push((
            PathBuf::from(u)
                .join(".cargo")
                .join("registry")
                .join("cache"),
            false,
        ));
    }
    if let Some(l) = &local {
        paths.push((PathBuf::from(l).join("pnpm").join("store"), true));
    }
    let present: Vec<(PathBuf, bool)> = paths
        .into_iter()
        .filter(|(p, _)| fs::symlink_metadata(p).is_ok())
        .collect();
    if present.is_empty() {
        println!("  Windows: (none present)");
        return;
    }

    let results: Vec<(String, String)> = thread::scope(|s| {
        let hs: Vec<_> = present
            .iter()
            .map(|(path, is_pnpm)| {
                s.spawn(move || {
                    let disp = path.to_string_lossy().into_owned();
                    let msg = if !apply {
                        fmt_size(dir_size(path))
                    } else if *is_pnpm {
                        if run_cmd("cmd", &["/C", "where pnpm >nul 2>nul"])
                            .is_ok_and(|(c, _, _)| c == 0)
                        {
                            match run_cmd("cmd", &["/C", "pnpm store prune"]) {
                                Ok((0, _, _)) => "pnpm store pruned".into(),
                                Ok((c, o, e)) => {
                                    format!("pnpm store prune exit {c}: {}", err_text(&o, &e))
                                }
                                Err(e) => e,
                            }
                        } else {
                            "pnpm not found, skipped".into()
                        }
                    } else {
                        let st = clean_dir_contents(path);
                        format!("freed {}, {} skipped", fmt_size(st.freed), st.skipped)
                    };
                    (disp, msg)
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (disp, msg) in results {
        println!("  {disp}  {msg}");
    }
}

fn run_wsl_dev_caches(distros: &[Distro], apply: bool) {
    let targets: Vec<&Distro> = distros
        .iter()
        .filter(|d| !d.name.starts_with("docker-desktop"))
        .collect();
    if targets.is_empty() {
        return;
    }
    let script = if apply {
        "export PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$HOME/.local/share/pnpm:$PATH\"\n\
         for d in \"$HOME\"/.cache/* \"$HOME/.npm/_cacache\" \"$HOME/.npm/_npx\" \
                  \"$HOME/.cargo/registry/cache\" \"$HOME/.cargo/registry/src\" \"$HOME/.cargo/git/checkouts\"; do\n\
           [ -e \"$d\" ] || continue\n\
           sz=$(du -sh \"$d\" 2>/dev/null | cut -f1)\n\
           rm -rf -- \"$d\" && echo \"cleaned $d ($sz)\"\n\
         done\n\
         if command -v uv >/dev/null 2>&1; then uv cache clean 2>&1; fi\n\
         if command -v pnpm >/dev/null 2>&1; then pnpm store prune 2>&1; fi\n\
         true"
    } else {
        "export PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$HOME/.local/share/pnpm:$PATH\"\n\
         for d in \"$HOME\"/.cache/* \"$HOME/.npm/_cacache\" \"$HOME/.npm/_npx\" \
                  \"$HOME/.cargo/registry/cache\" \"$HOME/.cargo/registry/src\" \"$HOME/.cargo/git/checkouts\"; do\n\
           [ -e \"$d\" ] && du -sh -- \"$d\" 2>/dev/null\n\
         done\n\
         if command -v uv >/dev/null 2>&1; then uvd=$(uv cache dir 2>/dev/null); [ -d \"$uvd\" ] && echo \"uv cache: $(du -sh \"$uvd\" 2>/dev/null | cut -f1)\"; fi\n\
         if command -v pnpm >/dev/null 2>&1; then ps=$(pnpm store path 2>/dev/null); [ -d \"$ps\" ] && echo \"pnpm store: $(du -sh \"$ps\" 2>/dev/null | cut -f1)\"; fi\n\
         true"
    };

    let results: Vec<(&str, CmdResult)> = thread::scope(|s| {
        let hs: Vec<_> = targets
            .iter()
            .map(|d| {
                s.spawn(move || {
                    (
                        d.name.as_str(),
                        run_cmd("wsl.exe", &["-d", &d.name, "-e", "sh", "-c", script]),
                    )
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (name, res) in results {
        match res {
            Ok((0, out, _)) => {
                println!("  WSL {name}:");
                let lines: Vec<&str> = out
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect();
                if lines.is_empty() {
                    println!("    (none)");
                } else {
                    for l in lines {
                        println!("    {l}");
                    }
                }
            }
            Ok((c, out, err)) => {
                println!("  WSL {name}: failed (exit {c}): {}", err_text(&out, &err))
            }
            Err(e) => println!("  WSL {name}: failed: {e}"),
        }
    }
}

pub fn run_docker(distros: &[Distro], apply: bool) {
    println!("== Docker ==");
    let win_args: &[&str] = if apply {
        &["system", "prune", "-af"]
    } else {
        &["system", "df"]
    };
    print_docker_res("Windows docker.exe", run_cmd("docker.exe", win_args));

    let wsl_cmd = if apply {
        "command -v docker >/dev/null 2>&1 || exit 0; docker system prune -af"
    } else {
        "command -v docker >/dev/null 2>&1 || exit 0; docker system df"
    };
    for d in distros
        .iter()
        .filter(|d| !d.name.starts_with("docker-desktop"))
    {
        print_docker_res(
            &format!("WSL {}", d.name),
            run_cmd("wsl.exe", &["-d", &d.name, "-e", "sh", "-c", wsl_cmd]),
        );
    }
}

fn print_docker_res(label: &str, res: CmdResult) {
    match res {
        Ok((0, out, _)) => {
            let lines: Vec<&str> = out
                .lines()
                .map(str::trim_end)
                .filter(|l| !l.trim().is_empty())
                .collect();
            if lines.is_empty() {
                return;
            }
            println!("  {label}:");
            for l in lines {
                println!("    {l}");
            }
        }
        Ok((_, out, err)) => {
            let msg = err_text(&out, &err);
            println!(
                "  {label}: unavailable ({})",
                msg.lines().next().unwrap_or("").trim()
            );
        }
        Err(e) => println!("  {label}: unavailable ({e})"),
    }
}
