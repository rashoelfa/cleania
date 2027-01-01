# Distribution

Notes for the maintainer. Nothing here runs automatically.

## winget

`docs/winget/` holds the first submission, for the version named in the files. Check the files, then open a pull request that copies them to `manifests/r/rashoelfa/Cleania/<version>/` in [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs):

```powershell
winget validate --manifest docs\winget
winget settings --enable LocalManifestFiles   # once, from an admin terminal
winget install --manifest docs\winget
```

After the first version is accepted, update it with [wingetcreate](https://github.com/microsoft/winget-create):

```powershell
wingetcreate update rashoelfa.Cleania --version <version> --submit `
  --urls https://github.com/rashoelfa/cleania/releases/download/v<version>/Cleania_<version>_x64-setup.exe
```

Every merge to `main` publishes a release, so submit only the versions worth announcing. Installed copies update themselves.

## Code signing

Apply for a free certificate at [SignPath Foundation](https://signpath.org/apply). Its [terms](https://signpath.org/terms) ask for:

- An OSI license, public source, an active project and a verifiable reputation. A new project may be refused.
- Multi-factor authentication on GitHub for every maintainer.
- A "Code signing policy" section in the README with the text SignPath provides. Add it only after the project is accepted.
- Product name and version in the metadata of every signed file. The installers and the desktop app have them. `cleania.exe`, the command-line tool, doesn't yet.
- Manual approval for each signed release, so signing can't run on every merge as releases do now.

After approval, sign the Windows files before `tauri-action` creates the updater signatures. Signing a file afterwards changes it, and automatic updates would then reject it.
