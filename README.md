# Cleania

Cleania is a Windows disk space analyzer and junk cleaner with WSL2 support. It includes a desktop app (`cleania-gui.exe`, built with Tauri v2, React, and Fluent UI in a Windows 11 Mica look that follows your light or dark theme) and a command-line tool (`cleania.exe`).

## Download and install

Download the latest release from [GitHub Releases](https://github.com/rashoelfa/cleania/releases/latest):

| File | Use | Notes |
| --- | --- | --- |
| `Cleania_<version>_x64-setup.exe` | Desktop installer (recommended) | Per-user install, no admin required |
| `Cleania_<version>_x64_en-US.msi` | MSI installer | Alternative Windows installer |
| `cleania.exe` | Command-line tool | Run directly or install to PATH |

Cleania requires WebView2, which is built into Windows 10 and 11. Builds are not code-signed, so Windows SmartScreen may prompt on first launch; choose **More info** and then **Run anyway**.

To install the CLI to `%LOCALAPPDATA%\Programs\cleania`, add it to your user `PATH`, and create a **Cleania** Start Menu shortcut, run:

```powershell
.\cleania.exe --install
```

Settings are stored in `%LOCALAPPDATA%\cleania\settings.json`.

For full NTFS MFT scanning, admin-only cleaner items, and WSL2 disk compaction, click **Restart as administrator** in the app's left footer. Open the app from Windows rather than a WSL terminal when compacting WSL disks, because shutting down WSL closes any terminal running inside it.

## What it does

### Analyze

Scan any drive or folder to see what is using space:

- **Fast NTFS scan**: When run as administrator on a whole NTFS drive (such as `C:\`), Cleania reads the Master File Table directly like WizTree (a full `C:` scan of ~670k files took a few seconds on the author's machine). Without admin rights, or on other file systems, it walks folders in parallel. Hard-linked files count once, and symlinks or junctions are never followed.
- **Views**: Folder tree sorted by size with percentage bars, file and folder counts, and modified time; a treemap colored by file type (click to locate in the tree, double-click to zoom, use the breadcrumb to go back); **File types** and **Largest files** panes; and search by name.
- **Actions**: Right-click any item to **Open**, **Show in Explorer**, **Copy path**, **Move to Recycle Bin**, or **Delete permanently**. You can also tick any files or folders anywhere and delete them in one batch. Deletions go to the Recycle Bin by default; permanent delete is a separate confirmed action. Recycled items continue to use disk space until the Recycle Bin is emptied.

### Duplicates

Find files with identical content under the scanned folder. Cleania groups files by size, then compares a BLAKE3 hash of the first 64 KiB, then verifies with a full BLAKE3 hash. You can filter by minimum file size, click **Select all but newest in each group**, and delete using the same Recycle Bin or permanent delete flow.

### Cleaner

Scan and clean common sources of clutter:

- **Windows**: User temp files (`%TEMP%`), system temp and Windows Update downloads (admin), crash dumps (`%LOCALAPPDATA%\CrashDumps`), and the Recycle Bin (off by default).
- **WSL2**: `apt` cache, systemd journal logs older than 7 days, `/tmp` and `/var/tmp` files not accessed in 7 days, and `fstrim`.
- **WSL2 disk compaction**: Shuts down WSL and compacts registered `ext4.vhdx` disks (admin, closes WSL windows) to return freed space to `C:`.
- **Developer folders and caches**: Project build folders (`node_modules`, `target`, `.venv`, `.next`, and similar folders next to their project files) under root folders you add; package caches (npm, pip, Cargo, pnpm, uv, and WSL `~/.cache`); Docker (`docker system prune -af`, volumes kept); and custom paths.

### Safety

In the analyzer, Cleania refuses to delete drive roots, network share roots, the scanned folder itself, anything inside `C:\Windows` or Program Files, the user profile, `AppData`, `LocalAppData`, `ProgramData`, `C:\Users` (or any of their parent folders), and registered WSL disks. Links and junctions are checked by their target; deleting an allowed link removes only the link itself.

## Updates

The desktop app checks for updates on startup and offers **Restart and update** when a new version is available. Every push to `main` triggers GitHub Actions to run tests, build the installers and CLI on `windows-latest`, and publish release `v0.1.<run number>` with signed updater metadata (`latest.json`).

## Command line

Run from an elevated (Administrator) PowerShell on Windows (dry-run and `--install` work without admin):

```powershell
# Dry-run (default: measures only, deletes nothing)
.\cleania.exe

# Machine-readable JSON scan report
.\cleania.exe --json

# Install cleania.exe (and cleania-gui.exe if present) to %LOCALAPPDATA%\Programs\cleania,
# add to user PATH, and create a Start Menu shortcut for Cleania
.\cleania.exe --install

# Full syntax
.\cleania.exe [--apply] [--json] [--skip-windows] [--skip-wsl] [--skip-compact] [--recycle-bin] `
  [--path <P>]... [--dev <ROOT>]... [--dev-caches] [--docker] `
  [--unregister <distro>]... [--install] [-h|--help]
```

### Path formats (`--path`, `--dev`)

- **Windows path**: `C:\...`, `D:\...` (`--path` deletes a file or `.bundle` directory itself, or the contents of a regular directory).
- **WSL path**: `wsl:<distro>:/abs/path` or `\\wsl.localhost\<distro>\...` / `\\wsl$\<distro>\...` (runs natively inside the distro, never walking the 9P share).

### Safety notes

- **Dry-run by default**: Nothing is deleted and no side-effecting commands (`wsl --shutdown`, `diskpart`, `Clear-RecycleBin`, `apt-get clean`, `docker system prune`, `wsl --unregister`, etc.) run unless `--apply` is passed (`--install` is the only flag that writes without `--apply`).
- **Dangerous target refusal**: Targets are resolved first (Windows `canonicalize`, WSL `readlink -f`), then checked. Refused: drive roots and `C:\X`; anything equal to or above `%USERPROFILE%`, `%APPDATA%`, `%LOCALAPPDATA%`, `%ProgramData%`, `C:\Users`, or a registered distro's folder; anything inside `%SystemRoot%` or Program Files; Linux `/`, top-level directories, anything inside `/mnt`, `/proc`, `/sys`, `/dev`, `/run`, `/usr`, `/etc`, `/bin`, `/sbin`, `/lib*`, `/boot`, `/snap`, `/var/lib`, and any home directory or its parents (`--dev` may scan inside a home); and registered distro `ext4.vhdx` files (use `--unregister`).
- **`--dev` matches project artifacts only**: `node_modules` and `dist` next to a `package.json`, `target` next to a `Cargo.toml`, `.venv` or `venv` containing `pyvenv.cfg`, plus `.next`, `.turbo`, `__pycache__`, `.pytest_cache`, `.mypy_cache`, and `.ruff_cache`. It never descends into dot-directories, `AppData`, or an unmatched `node_modules`, so installed tools (`~/.nvm`, `~/.vscode-server`, global npm) are left alone.
- **Docker safety**: `--docker` runs `docker system prune -af` and never passes `--volumes`.
- **No symlink or junction traversal**: Directory walks use `symlink_metadata` and skip symlinks, junctions, and Windows reparse points; deletions only remove the link itself.
- **In-use Windows files**: Locked files are counted and skipped safely.
- **WSL self-kill guard**: Running `--apply` from a `\\wsl...` path or under a `wsl.exe` or `wslhost.exe` parent process skips VHDX compaction because `wsl --shutdown` would terminate the parent WSL terminal; `--unregister` refuses the distro the executable runs from.
- **Diskpart and non-ASCII paths**: `diskpart` scripts are written as plain bytes, so a non-ASCII `ext4.vhdx` path may fail compaction safely (any attached vdisk is detached before continuing).
- **Execution order**: `--unregister`, then `--path`, then `--dev`, then `--dev-caches` (`pnpm store prune` last), then `--docker`, then core Windows and WSL, then VHDX compaction.

## Build from source

Cross-compile from WSL or Linux for Windows:

1. Build the React UI (`ui/`):

```sh
pnpm --dir ui install && pnpm --dir ui build
```

1. Cross-compile `cleania.exe` and `cleania-gui.exe`:

```sh
cargo zigbuild --release --target x86_64-pc-windows-gnu --workspace
```

Both binaries are written to `target/x86_64-pc-windows-gnu/release/cleania-gui.exe` and `target/x86_64-pc-windows-gnu/release/cleania.exe` (`.cargo/config.toml` and `tools/windres-zig` let `tauri-build` use `zig rc`). For frontend-only iteration outside Tauri, `pnpm --dir ui dev` serves the UI on `http://localhost:5173` with mock data.

## Project layout

- [`src/`](src/): Core engine, disk analyzer, and `cleania` CLI (crate `cleania`).
- [`src-tauri/`](src-tauri/): Desktop host for `cleania-gui.exe` (crate `cleania-app`).
- [`ui/`](ui/): React and Fluent UI frontend.
