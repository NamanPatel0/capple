<div align="center">

<img src="icon.png" alt="Capple icon" width="128" />

# Capple

Offline codebase snapshot app built on Rust and Tauri 2.

[![release](https://img.shields.io/badge/release-v0.1.0-blue)](https://github.com/NamanPatel0/capple/releases)
[![platform](https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-informational)](https://github.com/NamanPatel0/capple/releases)
[![license](https://img.shields.io/badge/license-MIT-green)](#license)

</div>

---

Capple is a Rust-based alternative to Repomix for turning local codebases into clean snapshots for chatbots without requiring Node.js on the user's machine, a browser app, or a third-party GUI wrapper (unlike Repomix's CLI).

## Structure

- `crates/packer-core/` - Rust packing & asset engine
- `src-tauri/` - Tauri 2 shell & IPC
- `src/` - React + TypeScript UI (bundled at build time)

## Building from Source

- **Rust core only:** `cargo test` / `cargo build` (no Node.js needed)
- **Full desktop app:** Node.js (v18+) + Rust/Tauri deps, then `npm run tauri build`

## License

MIT
