use cleania::engine::{
    self, CompactEvent, CompactResult, Item, ItemEvent, ScanOptions, ScanReport,
};
use cleania::install;
use cleania::util::fmt_size;
use cleania::{win, wsl};
use std::collections::HashMap;
use std::env;
use std::process::ExitCode;

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    apply: bool,
    json: bool,
    skip_windows: bool,
    skip_wsl: bool,
    skip_compact: bool,
    recycle_bin: bool,
    browsers: bool,
    component_cleanup: bool,
    paths: Vec<String>,
    dev_roots: Vec<String>,
    dev_min_age_days: u32,
    dev_caches: bool,
    docker: bool,
    unregister: Vec<String>,
    install: bool,
    help: bool,
}

const USAGE: &str = "Usage: cleania.exe [--apply] [--json] [--skip-windows] [--skip-wsl] [--skip-compact] [--recycle-bin] [--browsers] [--component-cleanup] [--path <P>]... [--dev <ROOT>]... [--dev-min-age <days>] [--dev-caches] [--docker] [--unregister <distro>]... [--install] [-h|--help]";

fn parse_args<'a>(args: impl IntoIterator<Item = &'a str>) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut has_dev_min_age = false;
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg {
            "--apply" => parsed.apply = true,
            "--json" => parsed.json = true,
            "--skip-windows" => parsed.skip_windows = true,
            "--skip-wsl" => parsed.skip_wsl = true,
            "--skip-compact" => parsed.skip_compact = true,
            "--recycle-bin" => parsed.recycle_bin = true,
            "--browsers" => parsed.browsers = true,
            "--component-cleanup" => parsed.component_cleanup = true,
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
            "--dev-min-age" => {
                let raw = it.next().ok_or("--dev-min-age requires a number of days")?;
                parsed.dev_min_age_days = raw.parse::<u32>().map_err(|_| {
                    format!("--dev-min-age requires a non-negative integer, got '{raw}'")
                })?;
                has_dev_min_age = true;
            }
            "--unregister" => parsed
                .unregister
                .push(it.next().ok_or("--unregister requires a distro")?.into()),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    let has_other = parsed.apply
        || parsed.json
        || parsed.skip_windows
        || parsed.skip_wsl
        || parsed.skip_compact
        || parsed.recycle_bin
        || parsed.browsers
        || parsed.component_cleanup
        || has_dev_min_age
        || parsed.dev_caches
        || parsed.docker
        || parsed.help
        || !parsed.paths.is_empty()
        || !parsed.dev_roots.is_empty()
        || !parsed.unregister.is_empty();
    if parsed.install && has_other {
        return Err("--install cannot be combined with other flags".into());
    }
    if parsed.json && parsed.apply {
        return Err("--json cannot be combined with --apply".into());
    }
    Ok(parsed)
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
    let mut distros = if strict {
        wsl::discover_distros().map_err(|e| (2, format!("WSL discovery failed: {e}")))?
    } else {
        Vec::new()
    };

    let validated = engine::validate_targets(&args.paths, &args.dev_roots, &distros)
        .map_err(|e| (2, format!("Refusing target: {e}")))?;

    if !args.unregister.is_empty() {
        let running = env::current_exe()
            .ok()
            .and_then(|p| wsl::running_wsl_distro(&p));
        for name in &args.unregister {
            if !distros.iter().any(|d| d.name == *name) {
                return Err((
                    2,
                    format!(
                        "Refusing --unregister: '{name}' is not an exact registered WSL distro"
                    ),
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
        if args.apply && wsl::launched_from_wsl() {
            return Err((
                2,
                "Refusing --unregister with --apply when launched from WSL".into(),
            ));
        }
    }

    if args.apply && !engine::is_admin() {
        return Err((1, "--apply needs an elevated (admin) terminal".into()));
    }

    let opts = ScanOptions {
        dev_roots: args.dev_roots.clone(),
        paths: args.paths.clone(),
        dev_caches: args.dev_caches,
        docker: args.docker,
        skip_windows: args.skip_windows,
        skip_wsl: args.skip_wsl,
        dev_min_age_days: args.dev_min_age_days,
    };
    let scan = |known_distros: Option<&[wsl::Distro]>| {
        let mut report = engine::scan_with_validated(&opts, known_distros, validated);
        if args.browsers {
            select_browsers(&mut report);
        }
        if args.component_cleanup {
            select_component_cleanup(&mut report);
        }
        report
    };

    if args.json {
        let report = scan(strict.then_some(distros.as_slice()));
        let json = serde_json::to_string_pretty(&report)
            .map_err(|e| (1, format!("JSON serialization failed: {e}")))?;
        println!("{json}");
        return Ok(());
    }

    let mut win_bytes = 0u64;
    let mut compact_results = Vec::new();
    let mut compacted = false;
    let unreg_bytes;
    let report;

    if !args.apply {
        println!("DRY RUN - pass --apply to actually clean");
        report = scan(strict.then_some(distros.as_slice()));
        println!(
            "C: free (start): {}",
            if report.drive.total_bytes > 0 {
                fmt_size(report.drive.free_bytes)
            } else {
                "N/A".into()
            }
        );
        unreg_bytes = wsl::unregister_distros(&args.unregister, &mut distros, false);
        print_dry_run(&args, &report);
        win_bytes = selected_win_bytes(&report, args.recycle_bin);
        if !args.skip_compact {
            compact_results = report
                .wsl_disks
                .iter()
                .map(|d| CompactResult {
                    distro: d.distro.clone(),
                    before_bytes: d.file_bytes,
                    after_bytes: d.file_bytes,
                    error: None,
                })
                .collect();
        }
    } else {
        let start_drive = engine::drive_info();
        println!(
            "C: free (start): {}",
            if start_drive.total_bytes > 0 {
                fmt_size(start_drive.free_bytes)
            } else {
                "N/A".into()
            }
        );
        unreg_bytes = wsl::unregister_distros(&args.unregister, &mut distros, true);
        let known_distros = (strict && args.unregister.is_empty()).then_some(distros.as_slice());
        report = scan(known_distros);

        let mut ids = Vec::new();
        let mut item_lookup: HashMap<&str, (&str, &Item)> = HashMap::new();
        for g in &report.groups {
            let force_group =
                (g.id == "docker" && args.docker) || (g.id == "custom" && !args.paths.is_empty());
            for item in &g.items {
                if item.selected || force_group || (item.id == "win.recycleBin" && args.recycle_bin)
                {
                    ids.push(item.id.clone());
                    item_lookup.insert(item.id.as_str(), (g.id.as_str(), item));
                }
            }
        }

        let mut last_section = "";
        engine::clean(&report, &ids, |ev| match ev {
            ItemEvent::ItemStarted { .. } => {}
            ItemEvent::ItemDone { result } => {
                let (gid, title, loc) = item_lookup
                    .get(result.id.as_str())
                    .map(|&(gid, it)| (gid, it.title.as_str(), it.location.as_str()))
                    .unwrap_or(("", "", ""));
                let section = match gid {
                    "custom" => "== Custom paths ==",
                    "dev" => "== Dev artifacts ==",
                    "caches" => "== Dev caches ==",
                    "docker" => "== Docker ==",
                    "windows" => "== Step 1: Windows junk ==",
                    "browsers" => "== Browsers ==",
                    "apps" => "== Applications ==",
                    s if s.starts_with("wsl:") => "== Step 2: WSL distros ==",
                    _ => "",
                };
                if !section.is_empty() && section != last_section {
                    println!("{section}");
                    last_section = section;
                }
                if matches!(gid, "windows" | "browsers" | "apps") {
                    win_bytes += result.freed_bytes;
                }
                if let Some(err) = &result.error {
                    println!("  {loc} ({title}): failed ({err})");
                } else if result.id == "win.recycleBin" {
                    println!("  Recycle Bin: emptied");
                } else if result.skipped > 0 {
                    println!(
                        "  {loc}  freed {}, {} items skipped (in use)",
                        fmt_size(result.freed_bytes),
                        result.skipped
                    );
                } else {
                    println!("  {loc}  freed {}", fmt_size(result.freed_bytes));
                }
            }
        });

        if !args.skip_compact {
            println!("== Step 3: Compact VHDX ==");
            compact_results = engine::compact(|ev| match ev {
                CompactEvent::ShuttingDownWsl { round: 1 } => {
                    println!("  Shutting down WSL (all distros and WSL terminals will close)");
                }
                CompactEvent::ShuttingDownWsl { .. } => {
                    println!("  WSL was restarted by another program, shutting it down again");
                }
                CompactEvent::DiskLocked { .. }
                | CompactEvent::DiskStarted { .. }
                | CompactEvent::DiskProgress { .. } => {}
                CompactEvent::DiskDone { result } => {
                    let path = report
                        .wsl_disks
                        .iter()
                        .find(|d| d.distro == result.distro)
                        .map(|d| d.path.as_str())
                        .unwrap_or(result.distro.as_str());
                    if let Some(err) = &result.error {
                        println!("  {path}: {err}");
                    } else {
                        let saved = result.before_bytes.saturating_sub(result.after_bytes);
                        println!(
                            "  {path}: {} -> {} (saved {})",
                            fmt_size(result.before_bytes),
                            fmt_size(result.after_bytes),
                            fmt_size(saved)
                        );
                    }
                }
            });
            compacted = compact_results.iter().any(|r| r.error.is_none());
            print_other_vm_disks(&report);
        }
    }

    for err in &report.errors {
        eprintln!("  warning: {err}");
    }

    let end_drive = if args.apply {
        engine::drive_info()
    } else {
        report.drive.clone()
    };
    println!(
        "C: free (end): {}",
        if end_drive.total_bytes > 0 {
            fmt_size(end_drive.free_bytes)
        } else {
            "N/A".into()
        }
    );

    print_summary(
        &args,
        &report,
        win_bytes,
        unreg_bytes,
        &compact_results,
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

fn select_browsers(report: &mut ScanReport) {
    for g in report.groups.iter_mut().filter(|g| g.id == "browsers") {
        for item in &mut g.items {
            item.selected = true;
        }
    }
}

fn select_component_cleanup(report: &mut ScanReport) {
    for g in report.groups.iter_mut().filter(|g| g.id == "windows") {
        for item in &mut g.items {
            if item.id == "win.componentStore" {
                item.selected = true;
            }
        }
    }
}

fn selected_win_bytes(report: &ScanReport, recycle_bin: bool) -> u64 {
    report
        .groups
        .iter()
        .filter(|g| matches!(g.id.as_str(), "windows" | "browsers" | "apps"))
        .flat_map(|g| &g.items)
        .filter(|i| i.selected || (i.id == "win.recycleBin" && recycle_bin))
        .map(|i| i.bytes)
        .sum()
}

fn print_other_vm_disks(report: &ScanReport) {
    println!("  Other VM disks (report only):");
    let vmdisks = report.groups.iter().find(|g| g.id == "vmdisks");
    match vmdisks {
        Some(g) if !g.items.is_empty() => {
            for item in &g.items {
                println!("    {} ({})", item.location, fmt_size(item.bytes));
            }
        }
        _ => println!("    (none)"),
    }
}

fn print_dry_run(args: &Args, report: &ScanReport) {
    if !args.paths.is_empty() {
        println!("== Custom paths ==");
        if let Some(g) = report.groups.iter().find(|g| g.id == "custom") {
            for item in &g.items {
                println!(
                    "  {}  would clean ({})",
                    item.location,
                    fmt_size(item.bytes)
                );
            }
        }
    }

    if !args.dev_roots.is_empty() {
        println!("== Dev artifacts ==");
        if let Some(g) = report.groups.iter().find(|g| g.id == "dev") {
            let total: u64 = g.items.iter().filter(|i| i.selected).map(|i| i.bytes).sum();
            println!("  {} artifacts, total {}", g.items.len(), fmt_size(total));
            for item in g.items.iter().take(10) {
                if item.selected {
                    println!("    {:>9}  {}", fmt_size(item.bytes), item.location);
                } else if let Some(note) = &item.note {
                    println!(
                        "    {:>9}  {} (skipped: {})",
                        fmt_size(item.bytes),
                        item.location,
                        note
                    );
                } else {
                    println!(
                        "    {:>9}  {} (skipped)",
                        fmt_size(item.bytes),
                        item.location
                    );
                }
            }
        } else {
            println!("  0 artifacts, 0 B");
        }
    }

    if args.dev_caches {
        println!("== Dev caches ==");
        if let Some(g) = report.groups.iter().find(|g| g.id == "caches") {
            for item in &g.items {
                if item.selected {
                    println!("  {}  {}", item.location, fmt_size(item.bytes));
                } else {
                    println!("  {}  {} (skipped)", item.location, fmt_size(item.bytes));
                }
            }
        } else {
            println!("  (none present)");
        }
    }

    if args.docker {
        println!("== Docker ==");
        if let Some(g) = report.groups.iter().find(|g| g.id == "docker") {
            for item in &g.items {
                println!("  {}: reclaimable {}", item.title, fmt_size(item.bytes));
            }
        }
    }

    if !args.skip_windows {
        println!("== Step 1: Windows junk ==");
        if let Some(g) = report.groups.iter().find(|g| g.id == "windows") {
            for item in &g.items {
                let size_str = if item.size_unknown {
                    "size unknown".to_string()
                } else {
                    fmt_size(item.bytes)
                };
                if item.id == "win.recycleBin" {
                    if args.recycle_bin {
                        println!("  Recycle Bin: would be emptied ({})", fmt_size(item.bytes));
                    } else {
                        println!(
                            "  Recycle Bin: {} (skipped; pass --recycle-bin to empty)",
                            fmt_size(item.bytes)
                        );
                    }
                } else if item.id == "win.componentStore" {
                    if item.selected {
                        println!("  {}  {}", item.location, size_str);
                    } else {
                        println!(
                            "  {}  {} (skipped; pass --component-cleanup to clean)",
                            item.location, size_str
                        );
                    }
                } else if item.selected {
                    println!("  {}  {}", item.location, size_str);
                } else {
                    println!("  {}  {} (skipped)", item.location, size_str);
                }
            }
        }
        for (gid, heading) in [
            ("browsers", "== Browsers =="),
            ("apps", "== Applications =="),
        ] {
            if let Some(g) = report.groups.iter().find(|g| g.id == gid) {
                println!("{heading}");
                for item in &g.items {
                    if item.selected {
                        println!("  {}  {}", item.location, fmt_size(item.bytes));
                    } else {
                        println!(
                            "  {}  {} (skipped; pass --browsers to clean)",
                            item.location,
                            fmt_size(item.bytes)
                        );
                    }
                }
            }
        }
    }

    if !args.skip_wsl {
        println!("== Step 2: WSL distros ==");
        let non_docker: Vec<_> = report
            .wsl_disks
            .iter()
            .filter(|d| !d.distro.starts_with("docker-desktop"))
            .collect();
        if non_docker.is_empty() {
            println!("  (no WSL2 distros found)");
        } else {
            for disk in non_docker {
                println!("  {}: root used {}", disk.distro, fmt_size(disk.used_bytes));
                let gid = format!("wsl:{}", disk.distro);
                if let Some(g) = report.groups.iter().find(|g| g.id == gid) {
                    for item in &g.items {
                        println!("    {:>9}  {}", fmt_size(item.bytes), item.title);
                    }
                }
            }
        }
    }

    if !args.skip_compact {
        println!("== Step 3: Compact VHDX ==");
        for disk in &report.wsl_disks {
            println!(
                "  would compact {} ({})",
                disk.path,
                fmt_size(disk.file_bytes)
            );
        }
        print_other_vm_disks(report);
    }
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
    report: &ScanReport,
    win_bytes: u64,
    unreg_bytes: u64,
    compact_results: &[CompactResult],
    compacted: bool,
) {
    println!("== Summary ==");
    let win_total = if args.skip_windows {
        println!("  Windows: skipped");
        0
    } else {
        let lbl = if args.apply {
            "Windows freed"
        } else {
            "Windows reclaimable"
        };
        println!("  {lbl}: {}", fmt_size(win_bytes));
        win_bytes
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
    if !compact_results.is_empty() {
        println!("  VHDX compaction:");
        for v in compact_results {
            let path = report
                .wsl_disks
                .iter()
                .find(|d| d.distro == v.distro)
                .map(|d| d.path.as_str())
                .unwrap_or(v.distro.as_str());
            if let Some(err) = &v.error {
                println!("    {path}: {err}");
            } else if args.apply {
                let saved = v.before_bytes.saturating_sub(v.after_bytes);
                vhdx_saved += saved;
                println!("    {path}: saved {}", fmt_size(saved));
            } else {
                println!("    {path}: {} (dry-run)", fmt_size(v.before_bytes));
            }
        }
    }
    let total = win_total + if args.apply { vhdx_saved } else { 0 } + unreg_bytes;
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
    use cleania::util::{
        ProtectedWin, Target, check_win, check_wsl, classify_target, precheck_win_raw,
    };
    use std::path::Path;

    #[test]
    fn test_parse_args() {
        assert_eq!(parse_args([]), Ok(Args::default()));
        assert_eq!(
            parse_args([
                "--apply",
                "--skip-windows",
                "--skip-wsl",
                "--skip-compact",
                "--recycle-bin",
                "--browsers",
                "--component-cleanup",
                "--path",
                "C:\\tmp",
                "--path",
                "wsl:Ubuntu:/tmp/a",
                "--dev",
                "C:\\code",
                "--dev-min-age",
                "14",
                "--dev-caches",
                "--docker",
                "--unregister",
                "Debian",
            ]),
            Ok(Args {
                apply: true,
                json: false,
                skip_windows: true,
                skip_wsl: true,
                skip_compact: true,
                recycle_bin: true,
                browsers: true,
                component_cleanup: true,
                paths: vec!["C:\\tmp".into(), "wsl:Ubuntu:/tmp/a".into()],
                dev_roots: vec!["C:\\code".into()],
                dev_min_age_days: 14,
                dev_caches: true,
                docker: true,
                unregister: vec!["Debian".into()],
                install: false,
                help: false,
            })
        );
        assert_eq!(
            parse_args(["--json", "--dev-caches"]),
            Ok(Args {
                json: true,
                dev_caches: true,
                ..Args::default()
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
            &["--install", "--json"],
            &["--install", "--browsers"],
            &["--install", "--component-cleanup"],
            &["--install", "--dev-min-age", "0"],
            &["--dev-min-age"],
            &["--dev-min-age", "abc"],
            &["--dev-min-age", "-1"],
            &["--json", "--apply"],
            &["--bogus"],
            &["--path"],
        ] {
            assert!(parse_args(bad.iter().copied()).is_err());
        }
    }

    #[test]
    fn test_select_component_cleanup_only_ticks_component_store() {
        let mut report: ScanReport =
            serde_json::from_str(include_str!("../docs/sample-report.json")).unwrap();
        report
            .groups
            .iter_mut()
            .find(|g| g.id == "windows")
            .unwrap()
            .items
            .push(Item {
                id: "win.componentStore".into(),
                title: "Old Windows update files".into(),
                location: "Windows component store".into(),
                bytes: 0,
                size_unknown: true,
                selected: false,
                needs_admin: true,
                note: None,
            });
        let before = report.clone();
        select_component_cleanup(&mut report);
        for (g, old) in report.groups.iter().zip(&before.groups) {
            for (it, old_it) in g.items.iter().zip(&old.items) {
                if it.id == "win.componentStore" {
                    assert!(!old_it.selected && it.selected);
                } else {
                    assert_eq!(it, old_it);
                }
            }
        }
    }

    #[test]
    fn test_select_browsers_only_ticks_browsers() {
        let mut report: ScanReport =
            serde_json::from_str(include_str!("../docs/sample-report.json")).unwrap();
        let before = report.clone();
        select_browsers(&mut report);
        for (g, old) in report.groups.iter().zip(&before.groups) {
            if g.id == "browsers" {
                assert!(old.items.iter().all(|i| !i.selected));
                assert!(g.items.iter().all(|i| i.selected));
            } else {
                assert_eq!(g, old);
            }
        }
        let browser_bytes = 684_195_840 + 312_475_648 + 198_180_864;
        assert_eq!(
            selected_win_bytes(&report, false),
            selected_win_bytes(&before, false) + browser_bytes
        );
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
    fn test_fmt_and_wsl_detection() {
        assert_eq!(fmt_size(0), "0 B");
        assert_eq!(fmt_size(1536 * 1024), "1.5 MiB");
        assert!(wsl::is_wsl_path(Path::new(
            r"\\wsl.localhost\Ubuntu\home\cleania.exe"
        )));
        assert!(wsl::has_wsl_ancestor("cleania.exe\nwsl.exe\n"));
    }
}
