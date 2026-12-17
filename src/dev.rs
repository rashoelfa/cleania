use crate::util::{
    CleanStats, Target, clean_dir_contents, delete_entry, dir_size, fmt_size,
    is_reparse_or_symlink, par_walk, run_cmd, single_thread_dir_size,
};
use crate::wsl::Distro;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::{env, fs, thread};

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
        "du -sh -- \"$1\" 2>/dev/null; if [ -d \"$1\" ]; then find \"$1\" -mindepth 1 -delete; else rm -f -- \"$1\"; fi"
    } else {
        "du -sh -- \"$1\""
    };
    match run_cmd(
        "wsl.exe",
        &[
            "-d", distro, "-u", "root", "-e", "sh", "-c", script, "sh", path,
        ],
    ) {
        Ok((0, out, _)) => {
            let line = out.lines().next().unwrap_or("").trim();
            let action = if apply { "cleaned" } else { "would clean" };
            println!("  wsl:{distro}:{path}  {action} ({line})");
        }
        Ok((code, out, err)) => {
            let msg = if err.trim().is_empty() { out } else { err };
            println!(
                "  wsl:{distro}:{path}  failed (exit {code}): {}",
                msg.trim()
            );
        }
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
        "node_modules" | ".next" | ".turbo" | "__pycache__" | ".pytest_cache" | ".mypy_cache"
        | ".ruff_cache" => true,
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
            true
        },
        |a, b| a.extend(b),
    );

    if matched.is_empty() {
        println!("  {display}: 0 artifacts, 0 B");
        return;
    }

    let max_t = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let n = matched.len().min(max_t).max(1);
    let queue = Mutex::new(matched);
    let sized = Mutex::new(Vec::new());
    let skipped = Mutex::new(0u64);

    thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| {
                let mut local = Vec::new();
                let mut local_skip = 0u64;
                while let Some(p) = queue.lock().unwrap().pop() {
                    let bytes = if apply {
                        let mut st = CleanStats::default();
                        delete_entry(&p, &mut st);
                        local_skip += st.skipped;
                        st.freed
                    } else {
                        single_thread_dir_size(&p)
                    };
                    local.push((bytes, p.to_string_lossy().into_owned()));
                }
                sized.lock().unwrap().extend(local);
                *skipped.lock().unwrap() += local_skip;
            });
        }
    });

    let items = sized.into_inner().unwrap();
    let skip_cnt = skipped.into_inner().unwrap();
    print_dev_summary(&display, items, apply, skip_cnt);
}

fn run_dev_wsl(distro: &str, root: &str, apply: bool) {
    let delete_part = if apply {
        "xargs -0 -r rm -rf -- < \"$tmp\"\n"
    } else {
        ""
    };
    let script = format!(
        "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin\n\
         [ -d \"$1\" ] || {{ echo \"not a directory: $1\" >&2; exit 1; }}\n\
         tmp=$(mktemp) || exit 1\n\
         trap 'rm -f \"$tmp\"' EXIT\n\
         find \"$1\" \\( \\\n\
           -type d \\( -name node_modules -o -name .next -o -name .turbo -o -name __pycache__ -o -name .pytest_cache -o -name .mypy_cache -o -name .ruff_cache \\) -prune -print0 \\\n\
           -o -type d \\( -name .venv -o -name venv \\) -exec test -f {{}}/pyvenv.cfg \\; -prune -print0 \\\n\
           -o -type d -name target -execdir test -f Cargo.toml \\; -prune -print0 \\\n\
           -o -type d -name dist -execdir test -f package.json \\; -prune -print0 \\\n\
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
        Ok((0, out, _)) => {
            let items: Vec<(u64, String)> = out
                .lines()
                .filter_map(|line| {
                    let (sz, path) = line.split_once('\t')?;
                    Some((sz.trim().parse::<u64>().ok()?, path.to_string()))
                })
                .collect();
            print_dev_summary(&label, items, apply, 0);
        }
        Ok((code, out, err)) => {
            let msg = if err.trim().is_empty() { out } else { err };
            println!("  {label}: failed (exit {code}): {}", msg.trim());
        }
        Err(e) => println!("  {label}: failed: {e}"),
    }
}

fn print_dev_summary(label: &str, mut items: Vec<(u64, String)>, apply: bool, skipped: u64) {
    let total: u64 = items.iter().map(|(b, _)| *b).sum();
    let count = items.len();
    let verb = if apply { "freed" } else { "total" };
    if skipped > 0 {
        println!(
            "  {label}: {count} artifacts, {verb} {} ({skipped} items skipped)",
            fmt_size(total)
        );
    } else {
        println!("  {label}: {count} artifacts, {verb} {}", fmt_size(total));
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

    let results: Vec<(String, u64, u64, Option<String>)> = thread::scope(|s| {
        present
            .iter()
            .map(|(path, is_pnpm)| {
                s.spawn(move || {
                    let disp = path.to_string_lossy().into_owned();
                    if !apply {
                        return (disp, dir_size(path), 0, None);
                    }
                    if *is_pnpm
                        && run_cmd("cmd", &["/C", "where pnpm >nul 2>nul"])
                            .is_ok_and(|(c, _, _)| c == 0)
                    {
                        return match run_cmd("cmd", &["/C", "pnpm store prune"]) {
                            Ok((0, _, _)) => (disp, 0, 0, Some("pnpm store pruned".into())),
                            Ok((c, _, e)) => (
                                disp,
                                0,
                                0,
                                Some(format!("pnpm store prune exit {c}: {}", e.trim())),
                            ),
                            Err(e) => (disp, 0, 0, Some(e)),
                        };
                    }
                    let st = clean_dir_contents(path);
                    (disp, st.freed, st.skipped, None)
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });

    for (disp, bytes, skip, note) in results {
        if let Some(msg) = note {
            println!("  {disp}  {msg}");
        } else if apply {
            println!("  {disp}  freed {}, {skip} skipped", fmt_size(bytes));
        } else {
            println!("  {disp}  {}", fmt_size(bytes));
        }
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
         if command -v uv >/dev/null 2>&1; then\n\
           uvd=$(uv cache dir 2>/dev/null); [ -d \"$uvd\" ] && echo \"uv cache: $(du -sh \"$uvd\" 2>/dev/null | cut -f1)\"\n\
         fi\n\
         if command -v pnpm >/dev/null 2>&1; then\n\
           ps=$(pnpm store path 2>/dev/null); [ -d \"$ps\" ] && echo \"pnpm store: $(du -sh \"$ps\" 2>/dev/null | cut -f1)\"\n\
         fi\n\
         true"
    };

    let results: Vec<(&str, crate::util::CmdResult)> = thread::scope(|s| {
        targets
            .iter()
            .map(|d| {
                s.spawn(move || {
                    (
                        d.name.as_str(),
                        run_cmd("wsl.exe", &["-d", &d.name, "-e", "sh", "-c", script]),
                    )
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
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
                let msg = if err.trim().is_empty() { out } else { err };
                println!("  WSL {name}: failed (exit {c}): {}", msg.trim());
            }
            Err(e) => println!("  WSL {name}: failed: {e}"),
        }
    }
}

pub fn run_docker(distros: &[Distro], apply: bool) {
    println!("== Docker ==");
    let targets: Vec<&Distro> = distros
        .iter()
        .filter(|d| !d.name.starts_with("docker-desktop"))
        .collect();

    let wsl_cmd = if apply {
        "command -v docker >/dev/null 2>&1 || exit 0; docker system prune -af"
    } else {
        "command -v docker >/dev/null 2>&1 || exit 0; docker system df"
    };

    let (win_res, wsl_res) = thread::scope(|s| {
        let win_h = s.spawn(|| {
            let args: &[&str] = if apply {
                &["system", "prune", "-af"]
            } else {
                &["system", "df"]
            };
            run_cmd("docker.exe", args)
        });
        let wsl_handles: Vec<_> = targets
            .iter()
            .map(|d| {
                s.spawn(move || {
                    (
                        d.name.as_str(),
                        run_cmd("wsl.exe", &["-d", &d.name, "-e", "sh", "-c", wsl_cmd]),
                    )
                })
            })
            .collect();
        let wsl_out: Vec<_> = wsl_handles.into_iter().map(|h| h.join().unwrap()).collect();
        (win_h.join().unwrap(), wsl_out)
    });

    print_docker_res("Windows docker.exe", win_res, true);
    for (name, res) in wsl_res {
        print_docker_res(&format!("WSL {name}"), res, false);
    }
}

fn print_docker_res(label: &str, res: Result<(i32, String, String), String>, is_win: bool) {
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
            let msg = if err.trim().is_empty() { out } else { err };
            println!(
                "  {label}: unavailable ({})",
                msg.lines().next().unwrap_or("").trim()
            );
        }
        Err(e) => {
            if is_win {
                println!("  {label}: not found ({e})");
            } else {
                println!("  {label}: failed ({e})");
            }
        }
    }
}
