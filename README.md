# cleanup

Zero-dependency Windows + WSL2 disk cleanup CLI written in Rust (std-only).

## What it does

1. **Windows junk**: cleans contents of `%TEMP%`, `%SystemRoot%\Temp`, `%SystemRoot%\SoftwareDistribution\Download`, `%LOCALAPPDATA%\CrashDumps`, `%LOCALAPPDATA%\npm-cache`, `%LOCALAPPDATA%\pip\Cache`, and empties the Recycle Bin.
2. **WSL2 distros**: cleans apt cache, systemd journal logs (older than 7 days), `/tmp` and `/var/tmp` (files not accessed in 7 days), and runs `fstrim` inside each WSL2 distro (skipping `docker-desktop`).
3. **VHDX compaction**: shuts down WSL and compacts each registered distro's `ext4.vhdx` via `diskpart` so freed WSL space is returned to `C:`, and reports other `*.vhdx` / `*.bundle` VM disks under `%LOCALAPPDATA%`.

## Build

Cross-compile from WSL for Windows:

```sh
cargo zigbuild --release --target x86_64-pc-windows-gnu
```

## Usage

Run from an **elevated (Administrator) PowerShell** on Windows (dry-run works without admin):

```powershell
# Dry-run (default: measures only, deletes nothing)
.\cleanup.exe

# Apply cleanup and compaction
.\cleanup.exe --apply

# Flags
.\cleanup.exe [--apply] [--skip-windows] [--skip-wsl] [--skip-compact] [-h|--help]
```

## Safety notes

- **Dry-run by default**: nothing is deleted and no side-effecting commands (`wsl --shutdown`, `diskpart`, `Clear-RecycleBin`, `apt-get clean`, etc.) run unless `--apply` is passed.
- **No symlink/junction traversal**: directory walks use `symlink_metadata` and skip symlinks, junctions, and Windows reparse points; deletions only remove the link itself.
- **In-use Windows files**: locked files in `%TEMP%` or system folders are counted and skipped safely.
- **WSL self-kill guard**: running `--apply` from a `\\wsl...` path or under a `wsl.exe` / `wslhost.exe` parent process skips Step 3 compaction because `wsl --shutdown` would terminate the parent WSL terminal. Copy `cleanup.exe` to a Windows drive (e.g. `C:\`) and run it from a Windows terminal to compact VHDXs.
- **Diskpart & non-ASCII paths**: `diskpart` scripts are written as plain bytes, so a non-ASCII `ext4.vhdx` path may fail compaction safely (any attached vdisk is detached before continuing).
- **Other VM disks**: `*.vhdx`, `*.vhd`, and `vm_bundles\*.bundle` entries outside the WSL registry (e.g. Docker Desktop, Claude VM, Kiri) are reported only and never compacted or deleted.
