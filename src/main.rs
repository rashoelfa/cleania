mod dev;
mod install;
mod util;
mod win;
mod wsl;

use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use util::{
    ProtectedWin, Target, canon_win, check_win, check_wsl, classify_target, err_text, fmt_size,
    precheck_win_raw, run_cmd, strip_win_verbatim,
};
use wsl::VhdxResult;

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    apply: bool,
    skip_windows: bool,
    skip_wsl: bool,
    skip_compact: bool,
    paths: Vec<String>,
    dev_roots: Vec<String>,
    dev_caches: bool,
    docker: bool,
    unregister: Vec<String>,
    install: bool,
    help: bool,
}

const USAGE: &str = "Usage: cleanup.exe [--apply] [--skip-windows] [--skip-wsl] [--skip-compact] [--path <P>]... [--dev <ROOT>]... [--dev-caches] [--docker] [--unregister <distro>]... [--install] [-h|--help]";

fn parse_args<'a>(args: impl IntoIterator<Item = &'a str>) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg {
            "--apply" => parsed.apply = true,
            "--skip-windows" => parsed.skip_windows = true,
            "--skip-wsl" => parsed.skip_wsl = true,
            "--skip-compact" => parsed.skip_compact = true,
            "--dev-caches" => parsed.dev_caches = true,
            "--docker" => parsed.docker = true,
            "--install" => parsed.install = true,
            "-h" | "--help" => parsed.help = true,
            "--path" => parsed
                .paths
                .push(it.next().ok_or("--path requires a value")?.into()),
            "--dev" => parsed
                .dev_roots
                .push(it.next().ok_or("--dev requires a value")?.into()),
            "--unregister" => parsed
                .unregister
                .push(it.next().ok_or("--unregister requires a distro")?.into()),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    let has_other = parsed.apply
        || parsed.skip_windows
        || parsed.skip_wsl
        || parsed.skip_compact
        || parsed.dev_caches
        || parsed.docker
        || parsed.help
        || !parsed.paths.is_empty()
        || !parsed.dev_roots.is_empty()
        || !parsed.unregister.is_empty();
    if parsed.install && has_other {
        return Err("--install cannot be combined with other flags".into());
    }
    Ok(parsed)
}

fn build_protected_win(reg_vhdxs: &[String]) -> ProtectedWin {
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

fn wsl_homes(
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

fn resolve_and_validate(
    raws: &[String],
    is_dev: bool,
    prot: &ProtectedWin,
    homes_cache: &mut HashMap<String, Vec<String>>,
) -> Result<Vec<Target>, String> {
    let mut out = Vec::with_capacity(raws.len());
    for raw in raws {
        match classify_target(raw)? {
            Target::Win(p) => {
                let s = p.to_string_lossy();
                precheck_win_raw(&s)?;
                let canon = canon_win(&s).ok_or_else(|| format!("does not exist: {raw}"))?;
                check_win(&canon, prot)?;
                out.push(Target::Win(PathBuf::from(canon)));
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
                out.push(Target::Wsl {
                    distro,
                    path: resolved,
                });
            }
        }
    }
    Ok(out)
}

fn run() -> Result<(), (u8, String)> {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let args = parse_args(raw_args.iter().map(String::as_str))
        .map_err(|e| (2, format!("{e}\n{USAGE}")))?;
    if args.help {
        println!("{USAGE}");
        return Ok(());
    }
    if args.install {
        return install::run().map_err(|e| (1, format!("install failed: {e}")));
    }

    let strict =
        !args.paths.is_empty() || !args.dev_roots.is_empty() || !args.unregister.is_empty();
    let need_distros =
        strict || !args.skip_wsl || !args.skip_compact || args.dev_caches || args.docker;
    let mut distros = if need_distros {
        match wsl::discover_distros() {
            Ok(d) => d,
            Err(e) if strict => return Err((2, format!("WSL discovery failed: {e}"))),
            Err(e) => {
                eprintln!("WSL discovery failed: {e}");
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };

    let reg_vhdxs: Vec<String> = distros
        .iter()
        .filter(|d| d.has_vhdx)
        .map(|d| d.vhdx_path.clone())
        .collect();
    let prot = build_protected_win(&reg_vhdxs);
    let mut homes = HashMap::new();
    let path_targets = resolve_and_validate(&args.paths, false, &prot, &mut homes)
        .map_err(|e| (2, format!("Refusing target: {e}")))?;
    let dev_targets = resolve_and_validate(&args.dev_roots, true, &prot, &mut homes)
        .map_err(|e| (2, format!("Refusing target: {e}")))?;

    let running = env::current_exe()
        .ok()
        .and_then(|p| wsl::running_wsl_distro(&p));
    for name in &args.unregister {
        if !distros.iter().any(|d| d.name == *name) {
            return Err((
                2,
                format!("Refusing --unregister: '{name}' is not an exact registered WSL distro"),
            ));
        }
        if running
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case(name))
        {
            return Err((
                2,
                format!("Refusing --unregister: cannot unregister running distro '{name}'"),
            ));
        }
    }
    if args.apply && !args.unregister.is_empty() && wsl::launched_from_wsl() {
        return Err((
            2,
            "Refusing --unregister with --apply when launched from WSL".into(),
        ));
    }
    if !args.apply {
        println!("DRY RUN - pass --apply to actually clean");
    } else if !matches!(run_cmd("fltmc", &[]), Ok((0, _, _))) {
        return Err((1, "--apply needs an elevated (admin) terminal".into()));
    }

    println!(
        "C: free (start): {}",
        win::c_drive_free()
            .map(fmt_size)
            .unwrap_or_else(|| "N/A".into())
    );
    let unreg_bytes = wsl::unregister_distros(&args.unregister, &mut distros, args.apply);
    dev::run_paths(&path_targets, args.apply);
    dev::run_dev(&dev_targets, args.apply);
    if args.dev_caches {
        dev::run_dev_caches(&distros, args.apply);
    }
    if args.docker {
        dev::run_docker(&distros, args.apply);
    }
    let win_report = (!args.skip_windows).then(|| win::run(args.apply));
    if !args.skip_wsl {
        wsl::clean_distros(&distros, args.apply);
    }
    let (vhdx_results, compacted) = if args.skip_compact {
        (Vec::new(), false)
    } else {
        wsl::compact_and_scan_disks(&distros, args.apply)
    };
    println!(
        "C: free (end): {}",
        win::c_drive_free()
            .map(fmt_size)
            .unwrap_or_else(|| "N/A".into())
    );

    print_summary(
        &args,
        win_report.as_ref(),
        unreg_bytes,
        &vhdx_results,
        compacted,
    );
    if let Some(hiber) = win::hiberfil_size() {
        println!(
            "Hint: C:\\hiberfil.sys is {} ('powercfg /h off' frees it)",
            fmt_size(hiber)
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, msg)) => {
            eprintln!("{msg}");
            ExitCode::from(code)
        }
    }
}

fn print_summary(
    args: &Args,
    win_report: Option<&win::WinReport>,
    unreg_bytes: u64,
    vhdxs: &[VhdxResult],
    compacted: bool,
) {
    println!("== Summary ==");
    let win_bytes = match win_report {
        Some(w) => {
            let lbl = if args.apply {
                "Windows freed"
            } else {
                "Windows reclaimable"
            };
            println!("  {lbl}: {}", fmt_size(w.total_bytes));
            w.total_bytes
        }
        None => {
            println!("  Windows: skipped");
            0
        }
    };
    if unreg_bytes > 0 {
        let lbl = if args.apply {
            "Unregistered WSL distros freed"
        } else {
            "Unregistered WSL distros reclaimable"
        };
        println!("  {lbl}: {}", fmt_size(unreg_bytes));
    }
    let mut vhdx_saved = 0u64;
    if !vhdxs.is_empty() {
        println!("  VHDX compaction:");
        for v in vhdxs {
            if let Some(err) = &v.error {
                println!("    {}: {err}", v.path);
            } else if let Some(after) = v.after {
                let saved = v.before.saturating_sub(after);
                vhdx_saved += saved;
                println!("    {}: saved {}", v.path, fmt_size(saved));
            } else {
                println!("    {}: {} (dry-run)", v.path, fmt_size(v.before));
            }
        }
    }
    let total = win_bytes + if args.apply { vhdx_saved } else { 0 } + unreg_bytes;
    let label = if args.apply {
        "Total freed on C:"
    } else {
        "Total Windows reclaimable"
    };
    println!("  {label}: {}", fmt_size(total));
    if !compacted {
        println!("  Note: space freed inside WSL only reaches C: after compaction.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_args() {
        assert_eq!(parse_args([]), Ok(Args::default()));
        assert_eq!(
            parse_args([
                "--apply",
                "--skip-windows",
                "--skip-wsl",
                "--skip-compact",
                "--path",
                "C:\\tmp",
                "--path",
                "wsl:Ubuntu:/tmp/a",
                "--dev",
                "C:\\code",
                "--dev-caches",
                "--docker",
                "--unregister",
                "Debian",
            ]),
            Ok(Args {
                apply: true,
                skip_windows: true,
                skip_wsl: true,
                skip_compact: true,
                paths: vec!["C:\\tmp".into(), "wsl:Ubuntu:/tmp/a".into()],
                dev_roots: vec!["C:\\code".into()],
                dev_caches: true,
                docker: true,
                unregister: vec!["Debian".into()],
                install: false,
                help: false,
            })
        );
        assert_eq!(
            parse_args(["--install"]),
            Ok(Args {
                install: true,
                ..Args::default()
            })
        );
        for bad in [
            &["--install", "--apply"][..],
            &["--install", "--skip-windows"],
            &["--bogus"],
            &["--path"],
        ] {
            assert!(parse_args(bad.iter().copied()).is_err());
        }
    }

    #[test]
    fn test_classify_and_precheck() {
        assert_eq!(
            classify_target("wsl:Ubuntu-24.04:/home/me/proj"),
            Ok(Target::Wsl {
                distro: "Ubuntu-24.04".into(),
                path: "/home/me/proj".into()
            })
        );
        assert_eq!(
            classify_target(r"\\wsl.localhost\Ubuntu-24.04\home\me\proj"),
            Ok(Target::Wsl {
                distro: "Ubuntu-24.04".into(),
                path: "/home/me/proj".into()
            })
        );
        for bad in [
            r"C:\Windows.",
            r"C:\Windows\.",
            r"C:\Windows ",
            "C:..",
            "C:foo",
            r"C:\foo\..\bar",
        ] {
            assert!(precheck_win_raw(bad).is_err(), "{bad}");
        }
        assert!(precheck_win_raw(r"C:\Users\me\Temp").is_ok());
    }

    #[test]
    fn test_check_win() {
        let prot = ProtectedWin {
            ancestors_forbidden: vec![
                r"C:\Users\me".into(),
                r"C:\Users\me\AppData\Roaming".into(),
                r"C:\Users\me\AppData\Local".into(),
                r"C:\ProgramData".into(),
                r"C:\Users".into(),
                r"C:\Users\me\AppData\Local\wsl\{guid}".into(),
            ],
            inside_forbidden: vec![
                r"C:\Windows".into(),
                r"C:\Program Files".into(),
                r"C:\Program Files (x86)".into(),
            ],
            reg_vhdxs: vec![r"C:\Users\me\AppData\Local\wsl\{guid}\ext4.vhdx".into()],
        };
        for bad in [
            r"C:\",
            r"C:\Foo",
            r"C:\Users",
            r"C:\Users\me",
            r"C:\Users\me\AppData",
            r"C:\Users\me\AppData\Local\wsl\{guid}",
            r"C:\Windows",
            r"C:\Windows\System32",
            r"C:\Program Files\x",
            r"C:\Users\me\AppData\Local\wsl\{guid}\ext4.vhdx",
        ] {
            assert!(check_win(bad, &prot).is_err(), "{bad}");
        }
        for ok in [
            r"C:\Foo\Bar",
            r"C:\Users\me\AppData\Local\Temp",
            r"C:\Users\me\AppData\Local\Kiri\wsl\kiri\ext4.vhdx",
        ] {
            assert!(check_win(ok, &prot).is_ok(), "{ok}");
        }
    }

    #[test]
    fn test_check_wsl() {
        let homes = vec!["/root".into(), "/home/u".into()];
        for (p, dev) in [
            ("/", false),
            ("/home", false),
            ("/home", true),
            ("/home/u", false),
            ("/mnt/c/x", false),
            ("/mnt/c/x", true),
            ("/var/lib/docker", false),
        ] {
            assert!(check_wsl(p, &homes, dev).is_err(), "{p} dev={dev}");
        }
        for (p, dev) in [
            ("/home/u", true),
            ("/home/u/proj/node_modules", false),
            ("/opt/thing/cache", false),
        ] {
            assert!(check_wsl(p, &homes, dev).is_ok(), "{p} dev={dev}");
        }
    }

    #[test]
    fn test_parse_registry_and_fmt() {
        let parsed = wsl::parse_registry_lines(
            "Ubuntu|\\\\?\\C:\\Users\\me\\AppData\\Local\\Packages\\Ubuntu\\LocalState\r\nbad\r\n",
        );
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "Ubuntu");
        assert_eq!(fmt_size(0), "0 B");
        assert_eq!(fmt_size(1536 * 1024), "1.5 MiB");
        assert!(wsl::is_wsl_path(Path::new(
            r"\\wsl.localhost\Ubuntu\home\cleanup.exe"
        )));
        assert!(wsl::has_wsl_ancestor("cleanup.exe\nwsl.exe\n"));
    }
}
