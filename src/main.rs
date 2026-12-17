mod util;
mod win;
mod wsl;

use std::env;
use std::process::ExitCode;
use util::{fmt_size, run_cmd};
use wsl::{DistroResult, VhdxResult};

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    apply: bool,
    skip_windows: bool,
    skip_wsl: bool,
    skip_compact: bool,
    help: bool,
}

fn usage() -> &'static str {
    "Usage: cleanup.exe [--apply] [--skip-windows] [--skip-wsl] [--skip-compact] [-h|--help]"
}

fn parse_args<'a>(args: impl IntoIterator<Item = &'a str>) -> Result<Args, String> {
    let mut parsed = Args::default();
    for arg in args {
        match arg {
            "--apply" => parsed.apply = true,
            "--skip-windows" => parsed.skip_windows = true,
            "--skip-wsl" => parsed.skip_wsl = true,
            "--skip-compact" => parsed.skip_compact = true,
            "-h" | "--help" => parsed.help = true,
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(parsed)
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

    if !args.apply {
        println!("DRY RUN - pass --apply to actually clean");
    } else if !matches!(run_cmd("fltmc", &[]), Ok((0, _, _))) {
        eprintln!("--apply needs an elevated (admin) terminal");
        return ExitCode::from(1);
    }

    let c_start = win::c_drive_free();
    println!(
        "C: free (start): {}",
        c_start.map(fmt_size).unwrap_or_else(|| "N/A".to_string())
    );

    let win_report = if args.skip_windows {
        None
    } else {
        Some(win::run(args.apply))
    };

    let distros = if args.skip_wsl && args.skip_compact {
        Vec::new()
    } else {
        match wsl::discover_distros() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("WSL discovery failed: {e}");
                Vec::new()
            }
        }
    };

    let distro_results: Vec<DistroResult> = if args.skip_wsl {
        Vec::new()
    } else {
        wsl::clean_distros(&distros, args.apply)
    };

    let (vhdx_results, compacted): (Vec<VhdxResult>, bool) = if args.skip_compact {
        (Vec::new(), false)
    } else {
        wsl::compact_and_scan_disks(&distros, args.apply)
    };

    let c_end = win::c_drive_free();
    println!(
        "C: free (end): {}",
        c_end.map(fmt_size).unwrap_or_else(|| "N/A".to_string())
    );

    print_summary(
        &args,
        win_report.as_ref(),
        &distro_results,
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
    distros: &[DistroResult],
    vhdxs: &[VhdxResult],
    compacted: bool,
) {
    println!("== Summary ==");
    let win_bytes = match win_report {
        Some(w) if args.apply => {
            println!("  Windows freed: {}", fmt_size(w.total_freed));
            w.total_freed
        }
        Some(w) => {
            println!("  Windows reclaimable: {}", fmt_size(w.total_size));
            w.total_size
        }
        None => {
            println!("  Windows: skipped");
            0
        }
    };

    if !distros.is_empty() {
        println!("  WSL distros:");
        for d in distros {
            if let Some(err) = &d.error {
                println!("    {}: failed ({err})", d.name);
            } else if args.apply {
                let b = d.before.map(fmt_size).unwrap_or_else(|| "N/A".into());
                let a = d.after.map(fmt_size).unwrap_or_else(|| "N/A".into());
                println!("    {}: {b} -> {a}", d.name);
            } else {
                let b = d.before.map(fmt_size).unwrap_or_else(|| "N/A".into());
                println!("    {}: {b} used", d.name);
            }
        }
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
        win_bytes + vhdx_saved
    } else {
        win_bytes
    };
    let label = if args.apply { "Total freed on C:" } else { "Total Windows reclaimable" };
    println!("  {label}: {}", fmt_size(total));

    if !compacted {
        println!("  Note: space freed inside WSL only reaches C: after compaction.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn test_parse_args() {
        assert_eq!(parse_args([]), Ok(Args::default()));
        assert_eq!(
            parse_args(["--apply", "--skip-windows", "--skip-wsl", "--skip-compact"]),
            Ok(Args {
                apply: true,
                skip_windows: true,
                skip_wsl: true,
                skip_compact: true,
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
        assert!(parse_args(["positional"]).is_err());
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
            parsed[0].base_path,
            r"C:\Users\me\AppData\Local\Packages\Ubuntu\LocalState"
        );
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
    fn test_is_wsl_path() {
        assert!(wsl::is_wsl_path(Path::new(r"\\wsl.localhost\Ubuntu\home\cleanup.exe")));
        assert!(wsl::is_wsl_path(Path::new(r"\\?\UNC\wsl$\Ubuntu\cleanup.exe")));
        assert!(!wsl::is_wsl_path(Path::new(r"C:\Tools\cleanup.exe")));
    }
}
