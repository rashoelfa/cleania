use crate::util::run_cmd;
use std::path::PathBuf;
use std::{env, fs};

pub fn run() -> Result<(), String> {
    let local = env::var("LOCALAPPDATA")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .ok_or("LOCALAPPDATA is not set")?;

    let install_dir = PathBuf::from(local).join("Programs").join("cleanup");
    fs::create_dir_all(&install_dir)
        .map_err(|e| format!("mkdir {}: {e}", install_dir.display()))?;
    let dst = install_dir.join("cleanup.exe");

    let src = env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let same_file = fs::canonicalize(&src)
        .ok()
        .zip(fs::canonicalize(&dst).ok())
        .is_some_and(|(a, b)| a == b)
        || src
            .to_string_lossy()
            .eq_ignore_ascii_case(&dst.to_string_lossy());

    if !same_file {
        fs::copy(&src, &dst).map_err(|e| format!("copy to {}: {e}", dst.display()))?;
    }
    println!("Installed {}", dst.display());

    let dir_str = install_dir.to_string_lossy().into_owned();
    let read_ps = "$k = Get-Item HKCU:\\Environment -ErrorAction SilentlyContinue; \
                   if ($k) { $k.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames) }";
    let (code, cur_path, err) = run_cmd("powershell", &["-NoProfile", "-Command", read_ps])?;
    if code != 0 {
        return Err(format!(
            "reading user PATH failed (exit {code}): {}",
            err.trim()
        ));
    }

    let norm_target = dir_str.trim_end_matches(['\\', '/']);
    let already_in_path = cur_path
        .split(';')
        .map(|s| s.trim().trim_end_matches(['\\', '/']))
        .any(|s| s.eq_ignore_ascii_case(norm_target));

    if !already_in_path {
        let trimmed = cur_path.trim().trim_end_matches(';');
        let updated = if trimmed.is_empty() {
            dir_str.clone()
        } else {
            format!("{trimmed};{dir_str}")
        };
        let escaped = updated.replace('\'', "''");
        let write_ps = format!(
            "if (-not (Test-Path HKCU:\\Environment)) {{ New-Item HKCU:\\Environment -Force | Out-Null }}; \
             Set-ItemProperty -Path HKCU:\\Environment -Name Path -Type ExpandString -Value '{escaped}'"
        );
        let (code, _, err) = run_cmd("powershell", &["-NoProfile", "-Command", &write_ps])?;
        if code != 0 {
            return Err(format!(
                "updating user PATH failed (exit {code}): {}",
                err.trim()
            ));
        }
        println!("Added {dir_str} to user PATH");
    } else {
        println!("{dir_str} already in user PATH");
    }

    println!("open a new terminal, then run cleanup --help");
    Ok(())
}
