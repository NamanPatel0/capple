# Capple

Capple is a cross-platform desktop application built with **Tauri 2**, **Rust**, and **TypeScript + React (Vite)**, backed by the `packer-core` workspace crate.

## Overview

Capple runs as a native desktop window (no browser tab required) with a Rust backend split into:

- `src-tauri/` — Tauri v2 application shell, window management, and IPC command bindings.
- `crates/packer-core/` — Core Rust library crate for packing logic and shared domain primitives.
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
