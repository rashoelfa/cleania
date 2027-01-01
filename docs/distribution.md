# Distribution

Notes for the maintainer. Nothing here runs automatically.

## Code signing

Apply for a free certificate at [SignPath Foundation](https://signpath.org/apply). Its [terms](https://signpath.org/terms) ask for:

- An OSI license, public source, an active project and a verifiable reputation. A new project may be refused.
- Multi-factor authentication on GitHub for every maintainer.
- A "Code signing policy" section in the README with the text SignPath provides. Add it only after the project is accepted.
- Product name and version in the metadata of every signed file. The installers and the desktop app have them. `cleania.exe`, the command-line tool, doesn't yet.
- Manual approval for each signed release, so signing can't run on every merge as releases do now.

After approval, sign the Windows files before `tauri-action` creates the updater signatures. Signing a file afterwards changes it, and automatic updates would then reject it.
