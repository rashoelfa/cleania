# cleanup

Zero-dependency Windows + WSL2 disk cleanup CLI written in Rust (std-only).

## What it does

1. **Windows junk**: cleans contents of `%TEMP%`, `%SystemRoot%\Temp`, `%SystemRoot%\SoftwareDistribution\Download`, `%LOCALAPPDATA%\CrashDumps`. The Recycle Bin is unselected by default (`--apply` empties it only if you tick it in the GUI, or pass `--recycle-bin` in the CLI).
2. **WSL2 distros**: cleans apt cache, systemd journal logs (older than 7 days), `/tmp` and `/var/tmp` (files not accessed in 7 days), and runs `fstrim` inside each WSL2 distro (skipping `docker-desktop`).
3. **VHDX compaction**: shuts down WSL and compacts each registered distro's `ext4.vhdx` via `diskpart` so freed WSL space is returned to `C:`, and reports other `*.vhdx` / `*.vhd` / `vm_bundles\*.bundle` VM disks under `%LOCALAPPDATA%`.
4. **Custom paths (`--path`)**, **dev artifacts (`--dev`)**, **global package caches (`--dev-caches` — needed for `%LOCALAPPDATA%\npm-cache`, `%LOCALAPPDATA%\pip\Cache`, Cargo, pnpm, uv, and WSL `~/.cache`)**, **Docker (`--docker`)**, **distro removal (`--unregister`)**, and **self-install (`--install`)**.

## Build

Cross-compile both `cleanup.exe` and `cleanup-gui.exe` from WSL for Windows:

```sh
cargo zigbuild --release --target x86_64-pc-windows-gnu
```

Both binaries are written to `target/x86_64-pc-windows-gnu/release/`.

## GUI

Launch `cleanup-gui.exe` from Windows Explorer, PowerShell (`.\cleanup-gui.exe`), or the **Cleanup** Start Menu shortcut created by `--install`.

- **Administrator rights**: if any items require elevation or you want to compact WSL disks, click **Restart as administrator** in the window footer.
- **WSL compaction**: open `cleanup-gui.exe` from Windows (not from a WSL terminal) so shutting down WSL does not close the launching session.
- **Settings & WebView2 data**: stored under `%LOCALAPPDATA%\cleanup` (`settings.json` and `webview\`).
- **Icon**: `assets/cleanup.ico` is embedded into both exes by `build.rs` (via `zig rc`). Regenerate it with `python3 assets/make_icon.py` (needs Pillow).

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
