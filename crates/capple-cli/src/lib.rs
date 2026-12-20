//! Headless Capple CLI core, used by the `capple-cli` binary.
//!
//! Snapshots are produced directly through `packer-core` so the CLI keeps the
//! same deterministic sorting, archive path sanitization, symlink-escape checks,
//! output self-exclusion, and control-character sanitization as the desktop app.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use packer_core::{
    collect_archive_entries, collect_files_with_skips_deferred_encoding, collect_snapshot_entries,
    estimate_snapshot_tokens, format_snapshot_with_config, ArchiveLimits, MarkdownOptions,
    OutputFormat, SkipReason, SkippedFile, SnapshotConfig,
};

pub mod context_menu;

/// Result type for CLI operations.
pub type CliResult<T> = Result<T, String>;

/// Supported right-click target kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    /// A folder; output is written as `<parent>/<folder-name>.md`.
    Directory,
    /// A `.zip` archive; output is written as `<parent>/<stem>.md`.
    ZipArchive,
    /// A `.rar` archive; output naming is `<parent>/<stem>.md`.
    RarArchive,
}

/// Resolved target and its sibling output path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTarget {
    pub target: PathBuf,
    pub output_path: PathBuf,
    pub kind: TargetKind,
}

/// Summary of a completed snapshot write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotOutcome {
    pub target: PathBuf,
    pub output_path: PathBuf,
    pub kind: TargetKind,
    pub file_count: usize,
    pub total_bytes: u64,
    pub token_estimate: u64,
    pub skipped_count: usize,
}

pub const USAGE: &str = "\
Capple CLI - headless codebase snapshots

USAGE:
    capple-cli <path>                       Snapshot a folder, .zip, or .rar alongside it
    capple-cli snapshot <path>              Same as above
    capple-cli install-context-menu [--icon <path.ico>] [--exe <path>]
                                            Add \"Snapshot codebase\" to Windows Explorer
                                            (HKCU only, no administrator required)
    capple-cli uninstall-context-menu       Remove the Explorer context-menu entries
    capple-cli --help | --version

OUTPUT NAMES:
    <folder>    -> <parent>/<folder-name>.md
    <file>.zip  -> <parent>/<stem>.md
    <file>.rar  -> <parent>/<stem>.md

NOTES:
    - Runs headlessly: no GUI window, no background service, no chunked output.
    - Errors are written to stderr and appended to %LOCALAPPDATA%\\Capple\\capple-cli.log
      (override with CAPPLE_CLI_LOG).
    - ZIP archives are supported. RAR archives are detected and rejected with a clear
      error instead of producing an empty output file.";
/// Normalize a path argument by trimming whitespace and a single pair of
/// matching surrounding quotes (Explorer/shell quoting).
pub fn normalize_path_arg(raw: &OsStr) -> PathBuf {
    if let Some(text) = raw.to_str() {
        let trimmed = text.trim();
        let unquoted = if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
            trimmed[1..trimmed.len() - 1].trim()
        } else {
            trimmed
        };
        PathBuf::from(unquoted)
    } else {
        PathBuf::from(raw)
    }
}

/// Resolve a target path to its absolute path and sibling `.md` output path.
pub fn resolve_target(raw: &OsStr) -> CliResult<ResolvedTarget> {
    let raw_path = normalize_path_arg(raw);
    if raw_path.as_os_str().is_empty() {
        return Err("No target path was provided.".to_string());
    }

    let target = std::path::absolute(&raw_path)
        .map_err(|error| format!("Could not resolve path '{}': {error}", raw_path.display()))?;
    let metadata = fs::metadata(&target)
        .map_err(|error| format!("Path is not accessible: '{}' ({error})", target.display()))?;

    if metadata.is_dir() {
        let name = target.file_name().ok_or_else(|| {
            format!(
                "Cannot snapshot a filesystem root directory: '{}'",
                target.display()
            )
        })?;
        let parent = target.parent().ok_or_else(|| {
            format!(
                "Target folder has no parent directory: '{}'",
                target.display()
            )
        })?;
        let mut file_name = name.to_os_string();
        file_name.push(".md");
        return Ok(ResolvedTarget {
            output_path: parent.join(file_name),
            target,
            kind: TargetKind::Directory,
        });
    }

    if metadata.is_file() {
        let extension = target
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase());
        let kind = match extension.as_deref() {
            Some("zip") => TargetKind::ZipArchive,
            Some("rar") => TargetKind::RarArchive,
            Some(other) => {
                return Err(format!(
                    "Unsupported source file format '.{other}'. Capple can snapshot folders, .zip archives, and .rar archives."
                ));
            }
            None => {
                return Err(
                    "Unsupported source file. Capple can snapshot folders, .zip archives, and .rar archives."
                        .to_string(),
                );
            }
        };
        let stem = target
            .file_stem()
            .filter(|stem| !stem.is_empty())
            .ok_or_else(|| {
                format!(
                    "Could not determine an output name for archive: '{}'",
                    target.display()
                )
            })?;
        let parent = target.parent().ok_or_else(|| {
            format!(
                "Target archive has no parent directory: '{}'",
                target.display()
            )
        })?;
        let mut file_name = stem.to_os_string();
        file_name.push(".md");
        return Ok(ResolvedTarget {
            output_path: parent.join(file_name),
            target,
            kind,
        });
    }

    Err(format!(
        "Source path is neither a folder nor a supported archive: '{}'",
        target.display()
    ))
}

/// Build the `packer-core` snapshot configuration for a CLI run.
///
/// Markdown output is always complete (no chunking/partitioning). The output
/// path is registered as an excluded output path so `packer-core`'s
/// self-exclusion invariant is preserved if it ever falls inside the root.
pub fn build_snapshot_config(target: &Path, output_path: &Path) -> SnapshotConfig {
    SnapshotConfig {
        root: target.to_path_buf(),
        include_globs: Vec::new(),
        exclude_globs: Vec::new(),
        respect_gitignore: true,
        max_file_size: 10 * 1024 * 1024,
        follow_symlinks: false,
        output: OutputFormat::Markdown(MarkdownOptions {
            include_tree: true,
            include_token_estimate: true,
            tree_max_depth: 0,
            use_relative_paths: true,
        }),
        output_paths: vec![output_path.to_path_buf()],
    }
}

fn map_skipped(skipped: Vec<(PathBuf, SkipReason)>) -> Vec<SkippedFile> {
    skipped
        .into_iter()
        .map(|(path, reason)| SkippedFile {
            path: path.to_string_lossy().replace('\\', "/"),
            reason,
        })
        .collect()
}

/// Snapshot a folder, `.zip`, or `.rar` target into a sibling Markdown file.
///
/// The output file is only written after the snapshot succeeds; failures leave
/// no partial/empty `.md` file behind.
pub fn snapshot_target(raw: &OsStr) -> CliResult<SnapshotOutcome> {
    let resolved = resolve_target(raw)?;
    let config = build_snapshot_config(&resolved.target, &resolved.output_path);

    let (mut entries, skipped_files, total_bytes) = match resolved.kind {
        TargetKind::Directory => {
            let (files, mut skipped) = collect_files_with_skips_deferred_encoding(&config)
                .map_err(|error| {
                    format!(
                        "Failed to scan folder '{}': {error}",
                        resolved.target.display()
                    )
                })?;
            let (entries, read_skipped) = collect_snapshot_entries(&files, config.max_file_size);
            skipped.extend(read_skipped);
            let total_bytes: u64 = entries.iter().map(|entry| entry.content.len() as u64).sum();
            (entries, map_skipped(skipped), total_bytes)
        }
        TargetKind::ZipArchive | TargetKind::RarArchive => {
            let (entries, skipped) =
                collect_archive_entries(&resolved.target, &config, &ArchiveLimits::default())
                    .map_err(|error| {
                        format!(
                            "Failed to snapshot archive '{}': {error}",
                            resolved.target.display()
                        )
                    })?;
            let total_bytes: u64 = entries.iter().map(|entry| entry.size).sum();
            (entries, map_skipped(skipped), total_bytes)
        }
    };

    entries.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    let mut skipped_files = skipped_files;
    skipped_files.sort_by(|left, right| left.path.cmp(&right.path));

    let token_estimate = estimate_snapshot_tokens(&entries, &config.output).total;
    let content = format_snapshot_with_config(
        &entries,
        &config,
        &skipped_files,
        Some(token_estimate),
        total_bytes,
    );

    // Write the complete Markdown document in one shot: no chunk files, no
    // preview truncation, and no output written on earlier failure paths.
    fs::write(&resolved.output_path, content.as_bytes()).map_err(|error| {
        format!(
            "Could not write snapshot to '{}': {error}",
            resolved.output_path.display()
        )
    })?;

    Ok(SnapshotOutcome {
        target: resolved.target,
        output_path: resolved.output_path,
        kind: resolved.kind,
        file_count: entries.len(),
        total_bytes,
        token_estimate,
        skipped_count: skipped_files.len(),
    })
}

fn snapshot_message(raw: &OsStr) -> CliResult<String> {
    let outcome = snapshot_target(raw)?;
    Ok(format!(
        "Snapshot written: {}\n{} files, {} bytes, ~{} tokens, {} skipped",
        outcome.output_path.display(),
        outcome.file_count,
        outcome.total_bytes,
        outcome.token_estimate,
        outcome.skipped_count
    ))
}

/// Returns the path where CLI error logs are appended.
pub fn error_log_path() -> PathBuf {
    if let Some(custom) = std::env::var_os("CAPPLE_CLI_LOG") {
        if !custom.is_empty() {
            return PathBuf::from(custom);
        }
    }
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        if !local.is_empty() {
            return PathBuf::from(local).join("Capple").join("capple-cli.log");
        }
    }
    std::env::temp_dir().join("capple-cli.log")
}

/// Append a single-line error record to `path`, creating parent folders.
pub fn append_error_log(path: &Path, message: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let single_line = message.replace('\r', " ").replace('\n', " ");
    writeln!(file, "[{timestamp}] {single_line}")
}

/// Best-effort minimal error log for headless/Explorer launches.
pub fn log_cli_error(message: &str) -> Option<PathBuf> {
    let path = error_log_path();
    match append_error_log(&path, message) {
        Ok(()) => Some(path),
        Err(_) => None,
    }
}

fn install_from_args(args: &[OsString]) -> CliResult<String> {
    let mut icon_arg: Option<PathBuf> = None;
    let mut exe_arg: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        match arg.to_str() {
            Some("--icon") => {
                let Some(value) = args.get(index + 1) else {
                    return Err("--icon requires a path to a .ico file.".to_string());
                };
                icon_arg = Some(normalize_path_arg(value));
                index += 2;
            }
            Some("--exe") => {
                let Some(value) = args.get(index + 1) else {
                    return Err("--exe requires a path to capple-cli.exe.".to_string());
                };
                exe_arg = Some(normalize_path_arg(value));
                index += 2;
            }
            _ => {
                return Err(format!(
                    "Unknown option for install-context-menu: '{}'",
                    arg.to_string_lossy()
                ));
            }
        }
    }

    let executable = context_menu::resolve_executable_path(exe_arg.as_deref())?;
    let icon = context_menu::resolve_icon_path(icon_arg.as_deref(), &executable)?;
    context_menu::install_context_menu(&executable, &icon)?;

    Ok(format!(
        "Installed Capple Explorer context menu (\"{}\"):\n{}\nExecutable: {}\nIcon: {}",
        context_menu::MENU_LABEL,
        context_menu::registry_keys().join("\n"),
        executable.display(),
        icon.display()
    ))
}

/// Run the CLI with an argument list (without argv[0]).
pub fn run_with_args<I>(args: I) -> CliResult<String>
where
    I: IntoIterator<Item = OsString>,
{
    let args: Vec<OsString> = args.into_iter().collect();
    let Some(first) = args.first() else {
        return Err(format!("No arguments provided.\n\n{USAGE}"));
    };

    match first.to_str() {
        Some("--help") | Some("-h") | Some("help") => Ok(USAGE.to_string()),
        Some("--version") | Some("-V") | Some("version") => {
            Ok(format!("capple-cli {}", env!("CARGO_PKG_VERSION")))
        }
        Some("install-context-menu") | Some("--install-context-menu") => {
            install_from_args(&args[1..])
        }
        Some("uninstall-context-menu") | Some("--uninstall-context-menu") => {
            if args.len() > 1 {
                return Err("uninstall-context-menu does not accept arguments.".to_string());
            }
            context_menu::uninstall_context_menu()?;
            Ok(format!(
                "Removed the Capple Explorer context menu entries:\n{}",
                context_menu::registry_keys().join("\n")
            ))
        }
        Some("snapshot") => {
            let rest = &args[1..];
            if rest.len() != 1 {
                return Err(format!(
                    "snapshot expects exactly one target path.\n\n{USAGE}"
                ));
            }
            snapshot_message(&rest[0])
        }
        _ => {
            if args.len() != 1 {
                return Err(format!(
                    "Expected exactly one target path (quote paths containing spaces).\n\n{USAGE}"
                ));
            }
            if let Some(text) = first.to_str() {
                if text.starts_with('-') && text != "-" {
                    return Err(format!(
                        "Unknown option '{text}'. Run capple-cli --help for usage."
                    ));
                }
            }
            snapshot_message(first)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn normalizes_quoted_and_padded_paths() {
        assert_eq!(
            normalize_path_arg(OsStr::new("  \"C:\\My Folder\\proj\"  ")),
            PathBuf::from("C:\\My Folder\\proj")
        );
        assert_eq!(
            normalize_path_arg(OsStr::new("C:\\Users\\O'Brien\\proj")),
            PathBuf::from("C:\\Users\\O'Brien\\proj")
        );
        assert_eq!(
            normalize_path_arg(OsStr::new("C:\\My Café\\proj")),
            PathBuf::from("C:\\My Café\\proj")
        );
    }

    #[test]
    fn resolves_output_names_for_folders_zip_and_rar() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("My Café Project");
        fs::create_dir_all(&folder).unwrap();
        let resolved = resolve_target(folder.as_os_str()).unwrap();
        assert_eq!(resolved.kind, TargetKind::Directory);
        assert_eq!(resolved.output_path, dir.path().join("My Café Project.md"));

        let zip_path = dir.path().join("Release Bundle.ZIP");
        fs::write(&zip_path, b"placeholder").unwrap();
        let resolved = resolve_target(zip_path.as_os_str()).unwrap();
        assert_eq!(resolved.kind, TargetKind::ZipArchive);
        assert_eq!(resolved.output_path, dir.path().join("Release Bundle.md"));

        let rar_path = dir.path().join("Archive.tar.RAR");
        fs::write(&rar_path, b"placeholder").unwrap();
        let resolved = resolve_target(rar_path.as_os_str()).unwrap();
        assert_eq!(resolved.kind, TargetKind::RarArchive);
        assert_eq!(resolved.output_path, dir.path().join("Archive.tar.md"));
    }

    #[test]
    fn resolves_quoted_directory_argument_and_trailing_separator() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("Folder With Spaces");
        fs::create_dir_all(&folder).unwrap();
        let mut raw = folder.as_os_str().to_os_string();
        raw.push(std::path::MAIN_SEPARATOR.to_string());
        let quoted = OsString::from(format!("\"{}\"", raw.to_string_lossy()));
        let resolved = resolve_target(&quoted).unwrap();
        assert_eq!(
            resolved.output_path,
            dir.path().join("Folder With Spaces.md")
        );
        assert_eq!(resolved.target, folder);
    }

    #[test]
    fn rejects_unsupported_files_and_missing_paths() {
        let dir = tempdir().unwrap();
        let text = dir.path().join("notes.txt");
        fs::write(&text, b"hello").unwrap();
        let err = resolve_target(text.as_os_str()).unwrap_err();
        assert!(err.contains("Unsupported source file format"));

        let missing = dir.path().join("missing");
        let err = resolve_target(missing.as_os_str()).unwrap_err();
        assert!(err.contains("not accessible"));
    }

    #[test]
    fn snapshots_unicode_spaces_folder_with_full_markdown_and_self_exclusion() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("My Café Project");
        fs::create_dir_all(folder.join("src")).unwrap();
        fs::write(
            folder.join("src").join("main.rs"),
            "fn main() { println!(\"héllo\"); }\n",
        )
        .unwrap();
        fs::write(folder.join("capple-output.md"), "OLD SNAPSHOT CONTENT").unwrap();
        fs::write(folder.join("capple-snapshot-2026.md"), "OLD SNAPSHOT 2").unwrap();

        let outcome = snapshot_target(folder.as_os_str()).unwrap();
        assert_eq!(outcome.kind, TargetKind::Directory);
        assert_eq!(outcome.output_path, dir.path().join("My Café Project.md"));
        assert_eq!(outcome.file_count, 1);

        let first = fs::read_to_string(&outcome.output_path).unwrap();
        assert!(first.contains("src/main.rs") || first.contains("src\\main.rs"));
        assert!(first.contains("héllo"));
        assert!(!first.contains("OLD SNAPSHOT CONTENT"));
        assert!(!first.contains("OLD SNAPSHOT 2"));
        assert!(first.contains("Snapshot output excluded"));
        // Output is written alongside the folder, never inside it.
        assert!(!folder.join("My Café Project.md").exists());

        let outcome_again = snapshot_target(folder.as_os_str()).unwrap();
        let second = fs::read_to_string(&outcome_again.output_path).unwrap();
        assert_eq!(first, second);
        assert_eq!(second.matches("# Codebase Snapshot").count(), 1);
    }

    #[test]
    fn snapshot_config_registers_output_self_exclusion() {
        let target = Path::new(r"C:\work\project");
        let output = Path::new(r"C:\work\project.md");
        let config = build_snapshot_config(target, output);
        assert_eq!(config.root, target);
        assert_eq!(config.output_paths, vec![output.to_path_buf()]);
        assert!(config.respect_gitignore);
        assert!(!config.follow_symlinks);
        assert!(matches!(config.output, OutputFormat::Markdown(_)));
    }

    #[test]
    fn writes_complete_large_output_without_truncation() {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("large");
        fs::create_dir_all(&folder).unwrap();
        let body = format!("{}END_MARKER_TAIL\n", "a".repeat(512 * 1024));
        fs::write(folder.join("blob.txt"), &body).unwrap();

        let outcome = snapshot_target(folder.as_os_str()).unwrap();
        let output = fs::read_to_string(&outcome.output_path).unwrap();
        assert!(output.len() > body.len());
        assert!(output.contains("END_MARKER_TAIL"));
        // Only the single .md output exists alongside the target.
        let md_files: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("md"))
            .collect();
        assert_eq!(md_files, vec![outcome.output_path]);
    }

    #[test]
    fn rar_snapshot_fails_clearly_without_creating_output() {
        let dir = tempdir().unwrap();
        let rar_path = dir.path().join("project.rar");
        fs::write(&rar_path, b"not a real rar file").unwrap();

        let resolved = resolve_target(rar_path.as_os_str()).unwrap();
        assert_eq!(resolved.kind, TargetKind::RarArchive);
        assert_eq!(resolved.output_path, dir.path().join("project.md"));

        let err = snapshot_target(rar_path.as_os_str()).unwrap_err();
        let lower = err.to_ascii_lowercase();
        assert!(lower.contains("rar"));
        assert!(lower.contains("not supported"));
        assert!(!dir.path().join("project.md").exists());
    }

    #[test]
    fn error_log_is_appended_and_single_lined() {
        let dir = tempdir().unwrap();
        let log = dir.path().join("nested").join("capple-cli.log");
        append_error_log(&log, "first\nline").unwrap();
        append_error_log(&log, "second").unwrap();
        let content = fs::read_to_string(&log).unwrap();
        assert_eq!(content.lines().count(), 2);
        assert!(content.contains("first line"));
        assert!(content.contains("second"));
    }

    #[test]
    fn help_and_version_subcommands() {
        let version = run_with_args([OsString::from("--version")]).unwrap();
        assert_eq!(version, format!("capple-cli {}", env!("CARGO_PKG_VERSION")));
        let help = run_with_args([OsString::from("--help")]).unwrap();
        assert!(help.contains("install-context-menu"));
        assert!(help.contains("Snapshot codebase"));
    }
}
