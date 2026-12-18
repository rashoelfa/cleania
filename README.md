# cleanup

Windows + WSL2 disk space analyzer and cleaner written in Rust: a CLI (`cleanup.exe`) and a Tauri desktop app (`cleanup-gui.exe`).

## What it does

1. **Windows junk**: cleans contents of `%TEMP%`, `%SystemRoot%\Temp`, `%SystemRoot%\SoftwareDistribution\Download`, `%LOCALAPPDATA%\CrashDumps`. The Recycle Bin is unselected by default (`--apply` empties it only if you tick it in the GUI, or pass `--recycle-bin` in the CLI).
2. **WSL2 distros**: cleans apt cache, systemd journal logs (older than 7 days), `/tmp` and `/var/tmp` (files not accessed in 7 days), and runs `fstrim` inside each WSL2 distro (skipping `docker-desktop`).
3. **VHDX compaction**: shuts down WSL and compacts each registered distro's `ext4.vhdx` via `diskpart` so freed WSL space is returned to `C:`, and reports other `*.vhdx` / `*.vhd` / `vm_bundles\*.bundle` VM disks under `%LOCALAPPDATA%`.
4. **Custom paths (`--path`)**, **dev artifacts (`--dev`)**, **global package caches (`--dev-caches` — needed for `%LOCALAPPDATA%\npm-cache`, `%LOCALAPPDATA%\pip\Cache`, Cargo, pnpm, uv, and WSL `~/.cache`)**, **Docker (`--docker`)**, **distro removal (`--unregister`)**, and **self-install (`--install`)**.

## Build

1. Build the React UI (`ui/`):

```sh
pnpm --dir ui install && pnpm --dir ui build
```

2. Cross-compile both `cleanup.exe` and `cleanup-gui.exe` from WSL for Windows:

```sh
cargo zigbuild --release --target x86_64-pc-windows-gnu --workspace
```

Both binaries are written to `target/x86_64-pc-windows-gnu/release/` (`.cargo/config.toml` and `tools/windres-zig` wire `zig rc` for `tauri-build`). For frontend-only iteration outside Tauri, `pnpm --dir ui dev` serves the UI on `http://localhost:5173` backed by mock data.

## GUI

`cleanup-gui.exe` is a Tauri v2 desktop app (`src-tauri/`) wrapping the `cleanup` engine and serving `ui/`. Launch it from Windows Explorer, PowerShell (`.\cleanup-gui.exe`), or the **Cleanup** Start Menu shortcut created by `--install`.

- **Analyzer**: scans a drive or folder in parallel (skipping symlinks, junctions, and Windows reparse points) and provides a size-sorted tree, treemap, extension summary, largest-files list, and name search.
- **Fast NTFS scan**: when run as administrator, scanning a whole NTFS drive (`C:\`) reads its Master File Table directly, like WizTree, instead of walking folders. Hard-linked files count once and alternate data streams are not counted. Without admin rights, or on other file systems, the normal folder walk is used.
- **Duplicates**: finds duplicate files under the active folder using size grouping, a 64 KiB BLAKE3 prefix pass, and full BLAKE3 verification.
- **Cleaner**: scans and cleans Windows junk, WSL2 distro caches, dev build folders, package caches, Docker, and custom paths, and compacts WSL2 `ext4.vhdx` disks.
- **Recycle Bin vs permanent delete**: Analyzer and Duplicates deletions move items to the OS Recycle Bin by default; permanent delete removes files and directories directly without following symlinks or junctions.
- **Paths the Analyzer refuses to delete** (links and junctions are checked by their target; deleting an allowed link removes only the link): the scanned root folder itself; drive roots (`C:\`) and UNC share roots (`\\server\share`); `%USERPROFILE%`, `%APPDATA%`, `%LOCALAPPDATA%`, `%ProgramData%`, `C:\Users`, and any of their ancestors; anything inside `%SystemRoot%`, `%ProgramFiles%`, or `%ProgramFiles(x86)%`; and registered WSL2 distro `ext4.vhdx` files or their ancestor folders.
- **Administrator rights**: if any items require elevation or you want to compact WSL disks, click **Restart as administrator** in the window footer.
- **WSL compaction**: open `cleanup-gui.exe` from Windows (not from a WSL terminal) so shutting down WSL does not close the launching session.
- **Settings & icon**: cleaner settings are stored under `%LOCALAPPDATA%\cleanup\settings.json`; `src-tauri/icons/` holds the Tauri app icons (`icon.ico`, `icon.png`) copied from `assets/`.

## Usage

Run from an **elevated (Administrator) PowerShell** on Windows (dry-run and `--install` work without admin):

```powershell
# Dry-run (default: measures only, deletes nothing)
.\cleanup.exe

# Machine-readable JSON scan report
.\cleanup.exe --json

# Install cleanup.exe (and cleanup-gui.exe if present) to %LOCALAPPDATA%\Programs\cleanup,
# add to user PATH, and create a Start Menu shortcut for Cleanup
.\cleanup.exe --install

# Full syntax
.\cleanup.exe [--apply] [--json] [--skip-windows] [--skip-wsl] [--skip-compact] [--recycle-bin] `
  [--path <P>]... [--dev <ROOT>]... [--dev-caches] [--docker] `
  [--unregister <distro>]... [--install] [-h|--help]
```

### Path formats (`--path`, `--dev`)

- Windows path: `C:\...`, `D:\...` (`--path` deletes file or `.bundle` dir itself, or contents of a regular directory).
- WSL path: `wsl:<distro>:/abs/path` or `\\wsl.localhost\<distro>\...` / `\\wsl$\<distro>\...` (runs natively inside the distro, never walking the 9P share).

## Safety notes

- **Dry-run by default**: nothing is deleted and no side-effecting commands (`wsl --shutdown`, `diskpart`, `Clear-RecycleBin`, `apt-get clean`, `docker system prune`, `wsl --unregister`, etc.) run unless `--apply` is passed (`--install` is the only flag that writes without `--apply`).
- **Dangerous target refusal**: targets are resolved first (Windows `canonicalize`, WSL `readlink -f`), then checked. Refused: drive roots and `C:\X`; anything equal to or above `%USERPROFILE%`, `%APPDATA%`, `%LOCALAPPDATA%`, `%ProgramData%`, `C:\Users` or a registered distro's folder; anything inside `%SystemRoot%` or Program Files; Linux `/`, top-level dirs, anything inside `/mnt`, `/proc`, `/sys`, `/dev`, `/run`, `/usr`, `/etc`, `/bin`, `/sbin`, `/lib*`, `/boot`, `/snap`, `/var/lib`, and any home dir or its parents (`--dev` may scan inside a home); registered distro `ext4.vhdx` files (use `--unregister`).
- **`--dev` matches project artifacts only**: `node_modules` and `dist` next to a `package.json`, `target` next to a `Cargo.toml`, `.venv`/`venv` containing `pyvenv.cfg`, plus `.next`, `.turbo`, `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`. It never descends into dot-dirs, `AppData` or an unmatched `node_modules`, so installed tools (`~/.nvm`, `~/.vscode-server`, global npm) are left alone.
- **Docker safety**: `--docker` runs `docker system prune -af` and never passes `--volumes`.
- **No symlink/junction traversal**: directory walks use `symlink_metadata` and skip symlinks, junctions, and Windows reparse points; deletions only remove the link itself.
- **In-use Windows files**: locked files are counted and skipped safely.
- **WSL self-kill guard**: running `--apply` from a `\\wsl...` path or under a `wsl.exe` / `wslhost.exe` parent process skips Step 3 compaction because `wsl --shutdown` would terminate the parent WSL terminal; `--unregister` refuses the distro the exe runs from.
- **Diskpart & non-ASCII paths**: `diskpart` scripts are written as plain bytes, so a non-ASCII `ext4.vhdx` path may fail compaction safely (any attached vdisk is detached before continuing).
- **Execution order**: `--unregister` → `--path` → `--dev` → `--dev-caches` (`pnpm store prune` last) → `--docker` → core Windows/WSL → VHDX compact.
