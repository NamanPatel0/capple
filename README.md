# Capple

Capple is a cross-platform desktop application built with **Tauri 2**, **Rust**, and **TypeScript + React (Vite)**, backed by the `packer-core` workspace crate.

## Overview

Capple runs as a native desktop window (no browser tab required) with a Rust backend split into:

- `src-tauri/` — Tauri v2 application shell, window management, and IPC command bindings.
- `crates/packer-core/` — Core Rust library crate for packing logic and shared domain primitives.
- `crates/capple-cli/` — Headless CLI for Explorer right-click snapshots and context-menu registration.
- `src/` — TypeScript + React frontend rendered inside the native webview.

## Planned Features

- Native desktop UI for configuring and running packing jobs via `packer-core`
- Fast, deterministic asset/package processing in Rust
- Real-time progress reporting and structured diagnostics over Tauri IPC
- Cross-platform builds for Windows, macOS, and Linux

## Prerequisites

- **Node.js** (v18+ recommended) and **npm**
- **Rust** (`rustc` and `cargo` via [rustup](https://rustup.rs/))
- Platform native prerequisites for Tauri 2:
  - **Windows:** Visual Studio C++ Build Tools (MSVC + Windows 10/11 SDK) and Microsoft Edge WebView2
  - **macOS:** Xcode Command Line Tools
  - **Linux:** WebKitGTK and system build libraries (see Tauri 2 prerequisites)

## Local Development

Install frontend dependencies:

```bash
npm install
```

Launch the native desktop dev window:

```bash
npm run tauri dev
```

Build the headless CLI:

```bash
cargo build --release -p capple-cli
```

## Windows Explorer: "Snapshot codebase"

The `capple-cli` binary provides a headless, per-user Explorer context-menu action
for **folders**, **`.zip`**, and **`.rar`** files. It requires no administrator
privileges, no background service, and no running Capple app.

Installed NSIS builds register the context menu automatically after install and
re-register it on upgrade; uninstall removes the entries automatically. Registration
is per-user under `HKCU` and failures are logged to
`%LOCALAPPDATA%\Capple\installer.log` without aborting installation.

Portable builds do not run installer hooks. From the portable folder, install the
context menu manually:

```powershell
.\capple-cli.exe install-context-menu
```

If you move a portable folder after installing, run the command again so the registry
command points to the new `capple-cli.exe` path. Remove the portable registration with:

```powershell
.\capple-cli.exe uninstall-context-menu
```

Optional overrides for direct CLI registration:

```powershell
.\target\release\capple-cli.exe install-context-menu --icon .\src-tauri\icons\icon.ico --exe .\target\release\capple-cli.exe
```

Remove all context-menu entries:

```powershell
.\target\release\capple-cli.exe uninstall-context-menu
```

Registry keys used (all per-user under `HKCU\Software\Classes`):

- `HKCU\Software\Classes\Directory\shell\Capple`
- `HKCU\Software\Classes\SystemFileAssociations\.zip\shell\Capple`
- `HKCU\Software\Classes\SystemFileAssociations\.rar\shell\Capple`

Each entry has a `command` subkey containing `"<path-to-capple-cli.exe>" "%1"`. If
the repository icon is found (`src-tauri/icons/icon.ico`, or an `icon.ico` next to
the executable / in `icons/`), it is registered as the menu icon; otherwise the
executable icon is used.

Right-click a folder, `.zip`, or `.rar` and choose **Snapshot codebase**. Output is
written next to the target as a complete single Markdown file with no chunking or
preview truncation:

- folder `C:\work\project` → `C:\work\project.md`
- archive `C:\work\project.zip` → `C:\work\project.md`
- archive `C:\work\project.rar` → `C:\work\project.md`

The same snapshot pipeline can be run directly from a terminal:

```powershell
.\target\release\capple-cli.exe "C:\path\with spaces\My Project"
```

### Behavior and error handling

- Runs headlessly: no GUI window, no console flash in release builds, and no
  background process left behind.
- Errors are written to stderr and appended to `%LOCALAPPDATA%\Capple\capple-cli.log`
  (override the path with `CAPPLE_CLI_LOG`). No blocking dialog is shown.
- Preserves `packer-core` invariants: deterministic sorting, archive entry path
  sanitization, symlink-escape checks, output self-exclusion, and control-character
  sanitization.
- **`.rar` caveat:** `packer-core` currently supports `.zip` archives only. A `.rar`
  right-click is registered, but snapshotting it fails with a clear unsupported-format
  error and does **not** create an empty `.md` file. Extract the `.rar` or convert it
  to `.zip` to snapshot its contents.
- Windows 11 may show the entry under **Show more options** (classic context menu).

See [CHANGELOG.md](CHANGELOG.md) for release notes.
