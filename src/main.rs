mod dev;
mod install;
mod util;
mod win;
mod wsl;

use std::env;
use std::process::ExitCode;
use util::{Target, classify_target, fmt_size, run_cmd, validate_target};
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

fn usage() -> &'static str {
    "Usage: cleanup.exe [--apply] [--skip-windows] [--skip-wsl] [--skip-compact] [--path <P>]... [--dev <ROOT>]... [--dev-caches] [--docker] [--unregister <distro>]... [--install] [-h|--help]"
}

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
            "--path" => {
                let v = it.next().ok_or("--path requires a value")?;
                parsed.paths.push(v.to_string());
            }
            "--dev" => {
                let v = it.next().ok_or("--dev requires a value")?;
                parsed.dev_roots.push(v.to_string());
            }
            "--unregister" => {
                let v = it.next().ok_or("--unregister requires a distro name")?;
                parsed.unregister.push(v.to_string());
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(parsed)
}

fn protected_win_dirs() -> Vec<String> {
    ["SystemRoot", "USERPROFILE", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(|k| env::var(k).ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .collect()
}

fn main() -> ExitCode {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let args = match parse_args(raw_args.iter().map(String::as_str)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n{}", usage());
            return ExitCode::from(2);
        }
    };
    if args.help {
        println!("{}", usage());
        return ExitCode::SUCCESS;
    }
    if args.install {
        return match install::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("install failed: {e}");
                ExitCode::from(1)
            }
        };
    }

    let path_targets: Vec<Target> = match args.paths.iter().map(|s| classify_target(s)).collect() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let dev_targets: Vec<Target> = match args.dev_roots.iter().map(|s| classify_target(s)).collect()
    {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };

    let need_distros = !args.skip_wsl
        || !args.skip_compact
        || !args.unregister.is_empty()
        || args.dev_caches
        || args.docker
        || path_targets.iter().any(|t| matches!(t, Target::Win(_)));

    let mut distros = if need_distros {
        match wsl::discover_distros() {
            Ok(d) => d,
            Err(e) => {
                if !args.unregister.is_empty() {
                    eprintln!("WSL discovery failed: {e}");
                    return ExitCode::from(2);
                }
                eprintln!("WSL discovery failed: {e}");
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };

    let prot_dirs = protected_win_dirs();
    let reg_vhdxs: Vec<String> = distros
        .iter()
        .filter(|d| d.has_vhdx)
        .map(|d| d.vhdx_path.clone())
        .collect();

    for t in path_targets.iter().chain(dev_targets.iter()) {
        if let Err(e) = validate_target(t, &prot_dirs, &reg_vhdxs) {
            eprintln!("Refusing dangerous target: {e}");
            return ExitCode::from(2);
        }
    }

    let running_distro = env::current_exe()
        .ok()
        .and_then(|p| wsl::running_wsl_distro(&p));
    for name in &args.unregister {
        if !distros.iter().any(|d| d.name == *name) {
            eprintln!("Refusing --unregister: '{name}' is not an exact registered WSL distro");
            return ExitCode::from(2);
        }
        if running_distro
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case(name))
        {
            eprintln!("Refusing --unregister: cannot unregister running distro '{name}'");
            return ExitCode::from(2);
        }
    }

    if !args.apply {
        println!("DRY RUN - pass --apply to actually clean");
    } else if !matches!(run_cmd("fltmc", &[]), Ok((0, _, _))) {
        eprintln!("--apply needs an elevated (admin) terminal");
        return ExitCode::from(1);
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
    ExitCode::SUCCESS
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
        Some(w) if args.apply => {
            println!("  Windows freed: {}", fmt_size(w.total_bytes));
            w.total_bytes
        }
        Some(w) => {
            println!("  Windows reclaimable: {}", fmt_size(w.total_bytes));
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
    let total = if args.apply {
        win_bytes + vhdx_saved + unreg_bytes
    } else {
        win_bytes + unreg_bytes
    };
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
    use std::path::{Path, PathBuf};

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
                "--dev",
                "D:\\work",
                "--dev-caches",
                "--docker",
                "--unregister",
                "Debian",
                "--unregister",
                "Kali",
                "--install",
            ]),
            Ok(Args {
                apply: true,
                skip_windows: true,
                skip_wsl: true,
                skip_compact: true,
                paths: vec!["C:\\tmp".into(), "wsl:Ubuntu:/tmp/a".into()],
                dev_roots: vec!["C:\\code".into(), "D:\\work".into()],
                dev_caches: true,
                docker: true,
                unregister: vec!["Debian".into(), "Kali".into()],
                install: true,
                help: false,
            })
        );
        assert_eq!(
            parse_args(["-h"]),
            Ok(Args {
                help: true,
                ..Args::default()
            })
        );
        assert!(parse_args(["--bogus"]).is_err());
        assert!(parse_args(["--path"]).is_err());
        assert!(parse_args(["--dev"]).is_err());
        assert!(parse_args(["--unregister"]).is_err());
        assert!(parse_args(["positional"]).is_err());
    }

    #[test]
    fn test_classify_target() {
        assert_eq!(
            classify_target(r"C:\Users\me\foo"),
            Ok(Target::Win(PathBuf::from(r"C:\Users\me\foo")))
        );
        assert_eq!(
            classify_target("wsl:Ubuntu-24.04:/home/me/proj"),
            Ok(Target::Wsl {
                distro: "Ubuntu-24.04".into(),
                path: "/home/me/proj".into(),
            })
        );
        assert_eq!(
            classify_target(r"\\wsl.localhost\Ubuntu-24.04\home\me\proj"),
            Ok(Target::Wsl {
                distro: "Ubuntu-24.04".into(),
                path: "/home/me/proj".into(),
            })
        );
        assert_eq!(
            classify_target(r"\\wsl$\Debian\var\tmp"),
            Ok(Target::Wsl {
                distro: "Debian".into(),
                path: "/var/tmp".into(),
            })
        );
        assert!(classify_target("wsl:Ubuntu:relative").is_err());
        assert!(classify_target("wsl::/abs").is_err());
    }

    #[test]
    fn test_validate_target_danger() {
        let prot = vec![
            r"C:\WINDOWS".to_string(),
            r"C:\Users\me".to_string(),
            r"C:\Users\me\AppData\Local".to_string(),
        ];
        let vhdxs = vec![r"C:\Users\me\AppData\Local\wsl\{guid}\ext4.vhdx".to_string()];

        assert!(validate_target(&classify_target(r"C:\").unwrap(), &prot, &vhdxs).is_err());
        assert!(validate_target(&classify_target("D:").unwrap(), &prot, &vhdxs).is_err());
        assert!(
            validate_target(&classify_target(r"C:\foo\..\bar").unwrap(), &prot, &vhdxs).is_err()
        );
        assert!(validate_target(&classify_target(r"C:\Windows").unwrap(), &prot, &vhdxs).is_err());
        assert!(validate_target(&classify_target(r"C:\Users\me").unwrap(), &prot, &vhdxs).is_err());
        assert!(
            validate_target(
                &classify_target(r"C:\Users\me\AppData\Local").unwrap(),
                &prot,
                &vhdxs
            )
            .is_err()
        );
        assert!(
            validate_target(
                &classify_target(r"C:\Users\me\AppData\Local\wsl\{guid}\ext4.vhdx").unwrap(),
                &prot,
                &vhdxs
            )
            .is_err()
        );

        assert!(validate_target(&classify_target("wsl:Ubuntu:/").unwrap(), &prot, &vhdxs).is_err());
        assert!(
            validate_target(&classify_target("wsl:Ubuntu:/home").unwrap(), &prot, &vhdxs).is_err()
        );
        assert!(
            validate_target(&classify_target("wsl:Ubuntu:/usr").unwrap(), &prot, &vhdxs).is_err()
        );
        assert!(
            validate_target(
                &classify_target("wsl:Ubuntu:/home/me/..").unwrap(),
                &prot,
                &vhdxs
            )
            .is_err()
        );
        assert!(
            validate_target(
                &classify_target(r"\\wsl.localhost\Ubuntu\home").unwrap(),
                &prot,
                &vhdxs
            )
            .is_err()
        );

        assert!(
            validate_target(
                &classify_target("wsl:Ubuntu:/home/me/Projects").unwrap(),
                &prot,
                &vhdxs
            )
            .is_ok()
        );
        assert!(
            validate_target(
                &classify_target(r"C:\Users\me\AppData\Local\Kiri\wsl\kiri\ext4.vhdx").unwrap(),
                &prot,
                &vhdxs
            )
            .is_ok()
        );
        assert!(
            validate_target(
                &classify_target(
                    r"C:\Users\me\AppData\Local\Claude-Data\1\vm_bundles\claudevm.bundle"
                )
                .unwrap(),
                &prot,
                &vhdxs
            )
            .is_ok()
        );
    }

    #[test]
    fn test_parse_registry_lines() {
        let raw = concat!(
            "Ubuntu|\\\\?\\C:\\Users\\me\\AppData\\Local\\Packages\\Ubuntu\\LocalState\r\n",
            "malformed-line\r\n",
            "|C:\\empty\\name\r\n",
            "EmptyBase|\r\n",
            "  docker-desktop | C:\\Users\\me\\AppData\\Local\\Docker\\wsl\\main \r\n",
        );
        let parsed = wsl::parse_registry_lines(raw);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "Ubuntu");
        assert_eq!(
            parsed[0].vhdx_path,
            r"C:\Users\me\AppData\Local\Packages\Ubuntu\LocalState\ext4.vhdx"
        );
        assert_eq!(parsed[1].name, "docker-desktop");
        assert_eq!(
            parsed[1].vhdx_path,
            r"C:\Users\me\AppData\Local\Docker\wsl\main\ext4.vhdx"
        );
    }

    #[test]
    fn test_fmt_size() {
        assert_eq!(fmt_size(0), "0 B");
        assert_eq!(fmt_size(512), "512 B");
        assert_eq!(fmt_size(1024), "1.0 KiB");
        assert_eq!(fmt_size(1536 * 1024), "1.5 MiB");
        assert_eq!(fmt_size(2 * 1024 * 1024 * 1024), "2.0 GiB");
    }

    #[test]
    fn test_wsl_guards() {
        assert!(wsl::is_wsl_path(Path::new(
            r"\\wsl.localhost\Ubuntu\home\cleanup.exe"
        )));
        assert!(wsl::is_wsl_path(Path::new(
            r"\\?\UNC\wsl$\Ubuntu\cleanup.exe"
        )));
        assert!(!wsl::is_wsl_path(Path::new(r"C:\Tools\cleanup.exe")));
        assert_eq!(
            wsl::running_wsl_distro(Path::new(r"\\wsl.localhost\Ubuntu-24.04\home\cleanup.exe")),
            Some("Ubuntu-24.04".into())
        );
        assert_eq!(
            wsl::running_wsl_distro(Path::new(r"C:\Tools\cleanup.exe")),
            None
        );
        assert!(wsl::has_wsl_ancestor("cleanup.exe\r\nwsl.exe\r\n"));
        assert!(wsl::has_wsl_ancestor("wslhost.exe\n"));
        assert!(!wsl::has_wsl_ancestor("cleanup.exe\npowershell.exe\n"));
    }
}
