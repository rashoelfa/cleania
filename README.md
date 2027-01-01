<div align="center">

<img src="assets/icon-256.png" width="96" alt="Cleania logo">

# Cleania

**See what's filling your Windows drive, then clean it up safely.**

A fast disk space analyzer and junk cleaner for Windows 10 and 11, with WSL2 support.

[![Latest release](https://img.shields.io/github/v/release/rashoelfa/cleania?label=release)](https://github.com/rashoelfa/cleania/releases/latest)
[![Build](https://img.shields.io/github/actions/workflow/status/rashoelfa/cleania/release.yml?branch=main&label=build)](https://github.com/rashoelfa/cleania/actions/workflows/release.yml)
[![Downloads](https://img.shields.io/github/downloads/rashoelfa/cleania/total)](https://github.com/rashoelfa/cleania/releases)
![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4)
![Built with Tauri](https://img.shields.io/badge/built%20with-Tauri%20v2-24C8DB)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

[Download](#download) · [Features](#features) · [Safety](#safety) · [Command line](#command-line) · [Build from source](#build-from-source)

<img src="docs/screenshots/analyze-dark.png" alt="Cleania Analyze view: folder tree, file types and treemap" width="860">

</div>

## Features

- **Fast scanning:** As administrator on an NTFS drive, Cleania reads the Master File Table directly, like WizTree. A full `C:` scan with about 670,000 files took a few seconds on the author's machine. Without admin rights, it scans folders in parallel instead.
- **Clear view of what uses space:** A folder tree sorted by space on disk, a treemap colored by file type, a file types breakdown and a list of the largest files. Cloud-only, compressed and sparse files count for what they really use.
- **See what grew:** Compare any drive scan with earlier scans in the **Changes** tab to spot new, deleted, grown or shrunk folders. Only folder names and sizes are stored, on this PC, for the last 10 scans per drive, in `%LOCALAPPDATA%\cleania\history`.
- **Advanced search:** Find files by wildcard, size, date, path or regular expression, for example `*.mp4 >=500m <2025/01/01`. See [Search](#search).
- **Delete from anywhere:** Tick any files or folders on the drive, not just preset junk locations, and move them to the Recycle Bin or delete them permanently.
- **Junk cleaner:** Clears Windows temp files, crash dumps, update downloads, package caches, project build folders and Docker leftovers.
- **WSL2 aware:** Cleans the apt cache, old logs and `/tmp` inside your distros, and compacts their `ext4.vhdx` disks so the freed space goes back to `C:`.
- **Safe by default:** Deletions go to the Recycle Bin, and permanent delete asks you to confirm. Windows folders, Program Files, your user profile and drive roots can't be deleted.
- **Native Windows look:** A Fluent 2 interface with a Mica background that follows your light or dark theme.
- **Automatic updates:** The app checks for new versions at startup and installs them on restart.

<table>
  <tr>
    <td><img src="docs/screenshots/analyze-light.png" alt="Analyze view in light theme"></td>
    <td><img src="docs/screenshots/cleaner-light.png" alt="Cleaner view"></td>
  </tr>
  <tr>
    <td align="center"><b>Analyze</b> (light theme)</td>
    <td align="center"><b>Cleaner</b></td>
  </tr>
</table>

## Download

Get the latest version from **[GitHub Releases](https://github.com/rashoelfa/cleania/releases/latest)**.

| File | What it is |
| --- | --- |
| `Cleania_<version>_x64-setup.exe` | **Recommended.** Installer for the desktop app. Installs for your user only and doesn't need admin rights |
| `Cleania_<version>_x64_en-US.msi` | The same app as an MSI installer, for managed or scripted installs |
| `cleania.exe` | Command-line cleaner, no install needed |

Cleania needs WebView2, which comes with Windows 10 and 11.

> [!NOTE]
> The builds aren't code-signed yet, so Windows SmartScreen may warn you the first time you run Cleania. Choose **More info**, then **Run anyway**.

### Uninstall

Remove the desktop app in **Settings > Apps > Installed apps**. If you ran `cleania.exe --install`, delete `%LOCALAPPDATA%\Programs\cleania` and its entry in your user `Path`. Settings are kept in `%LOCALAPPDATA%\cleania`; delete that folder too if you don't need them.

### Privacy

Cleania sends no data about you or your files. The desktop app connects only to GitHub, to check for and download updates.

## Using Cleania

### Analyze

1. Pick a drive or choose a folder, then click **Scan**.
2. Explore the folder tree, the treemap and the **File types** and **Largest files** panes. In the treemap, click a block to find it in the tree, double-click to zoom in, and use the breadcrumb to go back.
3. Tick the items you want to remove, then choose **Move to Recycle Bin** or **Delete permanently**. You can also right-click any item to open it, show it in File Explorer or copy its path.

Scanning in Analyze also runs a Cleaner scan, so junk results are ready when you open the Cleaner tab.

> [!TIP]
> For the fast NTFS scan, click **Restart as administrator** at the bottom left. You also need admin rights to clean system folders and compact WSL disks.

To update one folder without scanning the whole drive again, right-click it and choose **Rescan folder**. To save the results as a spreadsheet, choose **Export to CSV…**, which lists every file and folder inside it. Both are also next to the folder path, for the folder you're viewing. After each full scan, Cleania saves a compact folder-level snapshot (folder names and sizes only, on this PC, keeping the last 10 scans per drive in `%LOCALAPPDATA%\cleania\history`) so the **Changes** tab can show what grew or shrank since an earlier scan.

### Search

Search looks inside the folder you're viewing. Separate terms with spaces to match all of them.

| Type | To find |
| --- | --- |
| `report` | Names that contain "report" |
| `"my file"` | Exact text, including spaces and symbols |
| `*.mp4` | Names that match a wildcard. `*` is any text, `?` is one character |
| `*.` | Files without an extension |
| `*.mp3\|*.wav` | Either one |
| `!draft` | Names that don't contain "draft" |
| `>=500m <=1g` | A file size range. Units are `k`, `m`, `g` and `t` |
| `a>1g` | More than 1 GB of space on disk |
| `<2025/01/01`, `>=today-7` | Modified before a date, or in the last 7 days |
| `=file`, `=folder` | Only files or only folders |
| `\Downloads\` | Text anywhere in the full path |
| `/\d{4}` | A regular expression |

### Cleaner

The Cleaner never scans on its own. Click **Scan** on the Cleaner tab, or start a scan in Analyze. Package caches, Docker and project folders are chosen in **Settings**, and changes apply to your next scan. Then choose what to clean:

| Group | What it cleans |
| --- | --- |
| Windows | Your temp folder, crash dumps, Internet cache, GPU shader caches (off by default) and the Recycle Bin (off by default). With admin rights, also system temp files, Windows Update downloads, Delivery Optimization files, error reports, CBS/DISM logs and old Windows update files (off by default; on the command line, add `--component-cleanup`) |
| Browsers | Disposable caches for Google Chrome, Microsoft Edge, Brave, Vivaldi and Firefox (off by default; on the command line, add `--browsers`) |
| Applications | Disposable caches for Discord, Slack, Visual Studio Code and Steam |
| WSL2 | apt cache, system logs older than 7 days, `/tmp` and `/var/tmp` files unused for 7 days, then `fstrim` |
| WSL2 disks | Runs `fstrim` in each distro, shuts down WSL and compacts each `ext4.vhdx` so `C:` gets the space back (needs admin rights; closes open WSL windows) |
| Developer | Build folders such as `node_modules`, `target`, `.venv` and `.next` under project folders you add (recently changed projects can be left unticked), plus npm, pip, Cargo, pnpm, uv, NuGet, Gradle and Go caches. Playwright browsers, Hugging Face and Ollama models, and anything else in WSL's `~/.cache` are listed but off by default |
| Docker | `docker system prune -af`, plus the build cache of `docker buildx` builders, such as the one Kiri uses. Your volumes are kept |

**Clean and compact** cleans what you ticked, then compacts the WSL disks in one go; it needs admin rights and closes WSL.

Browser and app cleaning only removes disposable caches. Cookies, history, logins and saved sessions are never touched. Close browsers and apps before cleaning; files in use are skipped.

Settings are saved to `%LOCALAPPDATA%\cleania\settings.json`.

> [!IMPORTANT]
> Compacting WSL disks shuts down WSL. Start Cleania from Windows, not from a WSL terminal, or the terminal will close along with WSL.

## Safety

Cleania checks every delete before it happens:

- **Protected locations:** Drive roots, network share roots, the scanned folder itself, `C:\Windows`, Program Files, `C:\Users`, your profile, `AppData`, `ProgramData` and registered WSL disks are refused. So are folders that contain any of them.
- **Links:** Symbolic links and junctions are checked against where they point. Deleting one removes only the link, never its target.
- **Cloud files:** Cleania warns you before you delete anything that syncs with OneDrive or a similar service, because that also deletes the cloud copy.
- **Locked files:** Files that are in use are skipped and counted, not forced.
- **Recycle Bin first:** Permanent delete is a separate action that you have to confirm. Files in the Recycle Bin still take up disk space until you empty it.

## Command line

`cleania.exe` runs the same cleaner without the desktop app. It only measures by default. Pass `--apply` to delete anything.

```powershell
.\cleania.exe                    # dry run: shows what would be freed
.\cleania.exe --apply            # clean (run from an admin PowerShell)
.\cleania.exe --json             # machine-readable report
.\cleania.exe --install          # install to %LOCALAPPDATA%\Programs\cleania, add to PATH and the Start Menu
```

<details>
<summary>All options and safety rules</summary>

```powershell
.\cleania.exe [--apply] [--json] [--skip-windows] [--skip-wsl] [--skip-compact] [--recycle-bin] `
  [--browsers] [--component-cleanup] [--path <P>]... [--dev <ROOT>]... [--dev-min-age <days>] `
  [--dev-caches] [--docker] [--unregister <distro>]... [--install] [-h|--help]
```

**Path formats** for `--path` and `--dev`:

- Windows: `C:\...`. `--path` deletes a file or `.bundle` folder itself, or the contents of a regular folder.
- WSL: `wsl:<distro>:/abs/path`, `\\wsl.localhost\<distro>\...` or `\\wsl$\<distro>\...`. These run inside the distro instead of over the network share.

**Rules:**

- Without `--apply`, Cleania deletes nothing and runs no commands that change anything: no `wsl --shutdown`, `diskpart`, `Clear-RecycleBin`, `Dism.exe`, `Delete-DeliveryOptimizationCache`, `apt-get clean`, `docker system prune` or `wsl --unregister`. `--install` is the only flag that writes without `--apply`.
- Each target is resolved first (`canonicalize` on Windows, `readlink -f` in WSL) and then checked against the protected-location rules in [Safety](#safety). The CLI also refuses Linux `/`, top-level folders, system folders (`/usr`, `/etc`, `/proc`, `/mnt`, `/var/lib`, and similar), and home folders or their parents.
- `--dev` only matches real project build folders: `node_modules` and `dist` next to a `package.json`, `target` next to a `Cargo.toml`, `.venv` or `venv` containing `pyvenv.cfg`, and `.next`, `.turbo`, `__pycache__`, `.pytest_cache`, `.mypy_cache` and `.ruff_cache`. It skips dot-folders, `AppData` and global tool installs. Pass `--dev-min-age <days>` to keep the build folders of projects that changed within that many days.
- `--docker` never passes `--volumes`.
- With `--apply`, VHDX compaction is skipped when Cleania runs from WSL, because `wsl --shutdown` would kill its own terminal. `--unregister` refuses the distro Cleania is running from.
- Steps run in this order: `--unregister`, `--path`, `--dev`, `--dev-caches`, `--docker`, the Windows and WSL cleanup, then VHDX compaction.

</details>

## Build from source

Requirements: Rust (2024 edition), Node.js with pnpm, and either Windows or [`cargo-zigbuild`](https://github.com/rust-cross/cargo-zigbuild) to cross-compile from Linux or WSL.

```sh
# 1. Build the UI
pnpm --dir ui install
pnpm --dir ui build

# 2a. On Windows
cargo build --release --workspace

# 2b. Or cross-compile from Linux/WSL
cargo zigbuild --release --target x86_64-pc-windows-gnu --workspace
```

This builds `cleania-gui.exe` (desktop app) and `cleania.exe` (CLI). To work on the UI alone, run `pnpm --dir ui dev`. It serves the app with mock data at `http://localhost:5173`.

Run the checks:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm --dir ui typecheck
pnpm --dir ui test
```

### Releases

Every pull request merged into `main` runs [GitHub Actions](.github/workflows/release.yml). It runs the tests, builds the installers and CLI on `windows-latest`, and publishes release `v0.1.<run number>` with signed update metadata (`latest.json`). The desktop app uses that metadata to update itself. Changes that only touch docs, templates or CI settings don't publish a release.

## Tech stack

- **Engine:** Rust, with a raw NTFS MFT reader and a parallel folder scanner
- **Desktop app:** [Tauri v2](https://v2.tauri.app/) with the updater and process plugins
- **UI:** React 19, [Fluent UI React v9](https://react.fluentui.dev/) (Fluent 2), TanStack Virtual and Vite

## Project layout

```
src/         Core engine, disk analyzer and the cleania CLI (crate cleania)
src-tauri/   Desktop app host for cleania-gui.exe (crate cleania-app)
ui/          React + Fluent UI frontend
assets/      App icon
docs/        Screenshots and a sample report
```

## Contributing

Bug reports and pull requests are welcome. Please [open an issue](https://github.com/rashoelfa/cleania/issues) before starting a large change. `main` is protected, so every change goes through a pull request. [CI](.github/workflows/ci.yml) runs the checks from [Build from source](#build-from-source) on each one, and they must pass before it can be merged.

## License

Cleania is released under the [MIT License](LICENSE).
