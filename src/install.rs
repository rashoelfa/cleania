use crate::util::{err_text, run_cmd};
use std::path::{Path, PathBuf};
use std::{env, fs};

fn copy_if_different(src: &Path, dst: &Path) -> Result<(), String> {
    let same_file = fs::canonicalize(src)
        .ok()
        .zip(fs::canonicalize(dst).ok())
        .is_some_and(|(a, b)| a == b)
        || src
            .to_string_lossy()
            .eq_ignore_ascii_case(&dst.to_string_lossy());
    if !same_file {
        fs::copy(src, dst).map_err(|e| format!("copy to {}: {e}", dst.display()))?;
    }
    Ok(())
}

fn create_start_menu_shortcut(target: &Path, work_dir: &Path) -> Result<(), String> {
    let appdata = env::var("APPDATA")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .ok_or("APPDATA is not set")?;
    let programs_dir = PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs");
    fs::create_dir_all(&programs_dir)
        .map_err(|e| format!("mkdir {}: {e}", programs_dir.display()))?;
    let lnk = programs_dir.join("Cleania.lnk");
    let lnk_esc = lnk.to_string_lossy().replace('\'', "''");
    let target_esc = target.to_string_lossy().replace('\'', "''");
    let work_esc = work_dir.to_string_lossy().replace('\'', "''");
    let ps = format!(
        "$ws = New-Object -ComObject WScript.Shell; \
         $s = $ws.CreateShortcut('{lnk_esc}'); \
         $s.TargetPath = '{target_esc}'; \
         $s.WorkingDirectory = '{work_esc}'; \
         $s.Save()"
    );
    let (code, out, err) = run_cmd("powershell", &["-NoProfile", "-Command", &ps])?;
    if code != 0 {
        return Err(format!(
            "creating Start Menu shortcut failed (exit {code}): {}",
            err_text(&out, &err)
        ));
    }
    println!("Created Start Menu shortcut {}", lnk.display());
    Ok(())
}

pub fn run() -> Result<(), String> {
    let local = env::var("LOCALAPPDATA")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .ok_or("LOCALAPPDATA is not set")?;

    let install_dir = PathBuf::from(local).join("Programs").join("cleania");
    fs::create_dir_all(&install_dir)
        .map_err(|e| format!("mkdir {}: {e}", install_dir.display()))?;
    let dst = install_dir.join("cleania.exe");

    let src = env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    copy_if_different(&src, &dst)?;
    println!("Installed {}", dst.display());

    let gui_src = src.with_file_name("cleania-gui.exe");
    let gui_dst = install_dir.join("cleania-gui.exe");
    if gui_src.is_file() {
        copy_if_different(&gui_src, &gui_dst)?;
        println!("Installed {}", gui_dst.display());
    }
    if gui_dst.is_file() {
        create_start_menu_shortcut(&gui_dst, &install_dir)?;
    }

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

    println!("open a new terminal, then run cleania --help");
    Ok(())
}
