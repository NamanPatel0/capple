# Changelog

## v0.1.1

### Windows Explorer right-click integration
- Added the headless `capple-cli` binary (`crates/capple-cli`), built directly on
  `packer-core`.
- Registered a per-user **Capple** context-menu entry with the action
  **"Snapshot codebase"** for:
  - folders (`Directory\shell\Capple`)
  - `.zip` archives (`SystemFileAssociations\.zip\shell\Capple`)
  - `.rar` archives (`SystemFileAssociations\.rar\shell\Capple`)
- Output is written next to the target without opening the Capple app:
  - folder `C:\work\project` → `C:\work\project.md`
  - archive `C:\work\project.zip` → `C:\work\project.md`
  - archive `C:\work\project.rar` → `C:\work\project.md`

### Headless execution
- No background daemon or service is installed; the context-menu command launches
  `capple-cli` directly and exits when the snapshot is written.
- No GUI window is opened. On Windows the release binary uses the GUI subsystem so
  Explorer does not flash a console window.
- Errors are written to stderr and appended to `%LOCALAPPDATA%\Capple\capple-cli.log`
  (override with `CAPPLE_CLI_LOG`), without blocking or opening an app window.
- Generated Markdown is written in full as a single file: no chunking, partitioning,
  preview truncation, or split output files.

### Installer registration (per-user, no administrator required)
- Installed Windows builds bundle `capple-cli.exe` beside the app and automatically
  register the Explorer entries after install and upgrade. Uninstall runs cleanup
  before removing files; missing/failing CLI cases are logged and do not block setup.
- Portable builds do not run installer hooks. Run `capple-cli.exe install-context-menu`
  manually from the portable folder, and run it again if you move that folder so the
  stored command uses the new path. Use `capple-cli.exe uninstall-context-menu` to
  remove portable registrations.
- Installer hook warnings are appended to `%LOCALAPPDATA%\Capple\installer.log`.

Registry keys used (all under `HKCU\Software\Classes`):
- `HKCU\Software\Classes\Directory\shell\Capple`
- `HKCU\Software\Classes\SystemFileAssociations\.zip\shell\Capple`
- `HKCU\Software\Classes\SystemFileAssociations\.rar\shell\Capple`

Each key has a `command` subkey containing `"<path-to-capple-cli.exe>" "%1"` and an
`Icon` value pointing at the repository icon (`src-tauri/icons/icon.ico`) when
available. Windows 11 may place the entry under **Show more options**.

### `.rar` caveat
- `packer-core` currently reads `.zip` archives only. `.rar` is registered in the
  context menu as requested, but snapshotting a `.rar` is explicitly rejected with a
  clear unsupported-format error (written to stderr and the CLI log). No `.md` file
  is created, so it never silently produces empty output.
- Workaround: extract the `.rar` or repack it as `.zip` before snapshotting.

### Versioning
- Bumped workspace manifests and app metadata to `0.1.1` (`Cargo.toml` crates,
  `src-tauri/tauri.conf.json`, `package.json`, `package-lock.json`).

## v0.1.0

- Initial Capple desktop application with offline codebase snapshots, Markdown/JSON/text
  formatting, `.gitignore`-aware traversal, archive ingestion for `.zip`, deterministic
  sorting, and snapshot output self-exclusion.
