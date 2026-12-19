//! Safe directory traversal and filtering for codebase snapshots.

use std::fs;
use std::path::{Path, PathBuf};

use glob::Pattern;
use ignore::{DirEntry, WalkBuilder};

use crate::config::{SkipReason, SnapshotConfig};
use crate::encoding::{self, EncodingRejection};
use crate::error::{PackError, PackResult, PathContext};
use crate::output::{is_excluded_output, resolve_output_exclusions};

/// Represents a file entry collected during traversal.
#[derive(Debug, Clone)]
pub struct FileEntry {
    /// Absolute path to the file.
    pub absolute_path: PathBuf,
    /// Path relative to the snapshot root.
    pub relative_path: PathBuf,
    /// File size in bytes.
    pub size: u64,
    /// Whether the file is a symlink.
    pub is_symlink: bool,
    /// Symlink target (if applicable).
    pub symlink_target: Option<PathBuf>,
}

/// Paths which are almost always generated artifacts, not source code.
const ARTIFACT_NAMES: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "dist",
    "build",
    "out",
    "coverage",
    ".next",
    ".nuxt",
    ".output",
    ".venv",
    "venv",
    "__pycache__",
];

pub(crate) fn is_hidden(path: &Path) -> bool {
    path.components()
        .any(|component| component.as_os_str().to_string_lossy().starts_with('.'))
}

pub(crate) fn is_artifact_path(path: &Path) -> bool {
    path.components().any(|component| {
        let name = component.as_os_str().to_string_lossy();
        ARTIFACT_NAMES.contains(&name.as_ref())
            || matches!(name.as_ref(), ".DS_Store" | "Thumbs.db" | "desktop.ini")
    })
}

fn slash_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub(crate) fn compile_globs(patterns: &[String]) -> PackResult<Vec<Pattern>> {
    patterns
        .iter()
        .map(|pattern| Pattern::new(pattern).map_err(Into::into))
        .collect()
}

pub(crate) fn matches_any(path: &Path, patterns: &[Pattern]) -> bool {
    let path = slash_path(path);
    patterns.iter().any(|pattern| pattern.matches(&path))
}

pub(crate) fn matches_include(path: &Path, patterns: &[Pattern]) -> bool {
    patterns.is_empty() || matches_any(path, patterns)
}

/// Validate that a path resolves within the canonical snapshot root.
fn canonical_path_within_root(root: &Path, path: &Path) -> PackResult<PathBuf> {
    let root_canonical = root.canonicalize().with_path(&root.to_string_lossy())?;
    let path_canonical = path.canonicalize().with_path(&path.to_string_lossy())?;
    if !path_canonical.starts_with(&root_canonical) {
        return Err(PackError::path_traversal(path.to_string_lossy()));
    }
    Ok(path_canonical)
}

fn canonical_root(config: &SnapshotConfig) -> PackResult<PathBuf> {
    let root = config
        .root
        .canonicalize()
        .with_path(&config.root.to_string_lossy())?;
    if !root.is_dir() {
        return Err(PackError::invalid_root_path(root.to_string_lossy()));
    }
    Ok(root)
}

fn walker(
    root: &Path,
    config: &SnapshotConfig,
    output_exclusions: &[PathBuf],
) -> impl Iterator<Item = Result<DirEntry, ignore::Error>> {
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false)
        .follow_links(config.follow_symlinks)
        .git_ignore(config.respect_gitignore)
        .git_global(config.respect_gitignore)
        .git_exclude(config.respect_gitignore)
        .ignore(config.respect_gitignore)
        .parents(config.respect_gitignore);
    let root_for_filter = root.to_path_buf();
    let output_for_filter = output_exclusions.to_vec();
    builder.filter_entry(move |entry| {
        let relative = entry
            .path()
            .strip_prefix(&root_for_filter)
            .unwrap_or(entry.path());
        !entry.file_type().is_some_and(|kind| {
            kind.is_dir()
                && (is_artifact_path(relative)
                    || is_excluded_output(relative, &output_for_filter))
        })
    });
    builder.build()
}

/// Collect files from the root directory according to the snapshot configuration.
///
/// Paths are sorted lexically by their root-relative path. Hidden paths are omitted
/// unless an include glob explicitly matches them. Common generated artifact paths
/// are omitted regardless of gitignore configuration.
pub fn collect_files(config: &SnapshotConfig) -> PackResult<Vec<FileEntry>> {
    collect_files_with_skips(config).map(|(files, _)| files)
}

/// Collect files and report paths rejected by explicit filters or safety checks.
/// Files excluded by gitignore are pruned by the ignore-aware walker and therefore
/// are not enumerated in `skipped`.
pub fn collect_files_with_skips(
    config: &SnapshotConfig,
) -> PackResult<(Vec<FileEntry>, Vec<(PathBuf, SkipReason)>)> {
    let root = canonical_root(config)?;
    let include_patterns = compile_globs(&config.include_globs)?;
    let exclude_patterns = compile_globs(&config.exclude_globs)?;
    let output_exclusions =
        resolve_output_exclusions(&root, &config.root, &config.output_paths);
    let mut files = Vec::new();
    let mut skipped = Vec::new();

    for item in walker(&root, config, &output_exclusions) {
        let entry = match item {
            Ok(entry) => entry,
            // A transient or unreadable entry must not make us panic or silently
            // include anything. Walk errors have no reliable root-relative path.
            Err(_) => continue,
        };
        let path = entry.path();
        let relative = match path.strip_prefix(&root) {
            Ok(relative) if !relative.as_os_str().is_empty() => relative.to_path_buf(),
            _ => continue, // The walker also yields the root directory itself.
        };

        if is_excluded_output(&relative, &output_exclusions) {
            if path.is_file() || path.is_symlink() {
                skipped.push((relative, SkipReason::OutputArtifact));
            }
            continue;
        }

        let Some(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            // WalkBuilder cannot prune using this post-entry filter, but doing so
            // here still excludes artifact contents from the snapshot.
            if is_artifact_path(&relative) {
                skipped.push((relative, SkipReason::ExcludedByGlob));
            }
            continue;
        }
        if !file_type.is_file() && !file_type.is_symlink() {
            continue;
        }

        if is_artifact_path(&relative) {
            skipped.push((relative, SkipReason::ExcludedByGlob));
            continue;
        }
        if is_hidden(&relative) && !matches_any(&relative, &include_patterns) {
            skipped.push((relative, SkipReason::Hidden));
            continue;
        }
        if !matches_include(&relative, &include_patterns) {
            continue;
        }
        if matches_any(&relative, &exclude_patterns) {
            skipped.push((relative, SkipReason::ExcludedByGlob));
            continue;
        }

        let is_symlink = file_type.is_symlink();
        if is_symlink && !config.follow_symlinks {
            skipped.push((relative, SkipReason::SymlinkOutsideRoot));
            continue;
        }
        let resolved_path = match canonical_path_within_root(&root, path) {
            Ok(resolved) => resolved,
            Err(_) => {
                skipped.push((relative, SkipReason::SymlinkOutsideRoot));
                continue;
            }
        };

        let metadata = match fs::metadata(&resolved_path) {
            Ok(metadata) => metadata,
            Err(error) => {
                skipped.push((relative, SkipReason::IoError(error.to_string())));
                continue;
            }
        };
        if !metadata.is_file() {
            continue;
        }
        if metadata.len() > config.max_file_size {
            skipped.push((relative, SkipReason::TooLarge));
            continue;
        }
        match encoding::sniff_file(&resolved_path) {
            Ok(Ok(())) => {}
            Ok(Err(EncodingRejection::Binary)) => {
                skipped.push((relative, SkipReason::Binary));
                continue;
            }
            Ok(Err(EncodingRejection::InvalidEncoding)) => {
                skipped.push((relative, SkipReason::InvalidEncoding));
                continue;
            }
            Err(error) => {
                skipped.push((relative, SkipReason::IoError(error.to_string())));
                continue;
            }
        }

        let symlink_target = if is_symlink {
            match fs::read_link(path) {
                Ok(target) => Some(target),
                Err(error) => {
                    skipped.push((relative, SkipReason::IoError(error.to_string())));
                    continue;
                }
            }
        } else {
            None
        };

        files.push(FileEntry {
            // Store the resolved in-root path rather than the symlink spelling so
            // consumers do not later follow a link that was swapped after checking.
            absolute_path: resolved_path,
            relative_path: relative,
            size: metadata.len(),
            is_symlink,
            symlink_target,
        });
    }

    files.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    skipped.sort_by(|left, right| left.0.cmp(&right.0));
    Ok((files, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn setup_test_dir() -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("target/debug")).unwrap();
        fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        fs::write(root.join("src/lib.rs"), "pub fn lib() {}").unwrap();
        fs::write(root.join("Cargo.toml"), "[package]\nname = \"test\"").unwrap();
        fs::write(root.join("target/debug/artifact.txt"), "generated").unwrap();
        fs::write(root.join("node_modules/pkg/index.js"), "generated").unwrap();
        fs::write(root.join(".gitignore"), "ignored.txt\n").unwrap();
        fs::write(root.join("ignored.txt"), "ignored").unwrap();
        fs::write(root.join(".hidden"), "secret").unwrap();
        fs::write(root.join("README.md"), "# Test").unwrap();
        fs::write(root.join("binary.bin"), b"\x00\x01\x02").unwrap();
        dir
    }

    fn paths(entries: &[FileEntry]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| slash_path(&entry.relative_path))
            .collect()
    }

    #[test]
    fn traversal_skips_hidden_ignored_and_build_artifacts() {
        let dir = setup_test_dir();
        let config = SnapshotConfig {
            root: dir.path().to_path_buf(),
            ..Default::default()
        };
        let found = collect_files(&config).unwrap();
        assert_eq!(
            paths(&found),
            ["Cargo.toml", "README.md", "src/lib.rs", "src/main.rs"]
        );
    }

    #[test]
    fn traversal_can_include_explicit_hidden_files() {
        let dir = setup_test_dir();
        let config = SnapshotConfig {
            root: dir.path().to_path_buf(),
            include_globs: vec![".hidden".into()],
            ..Default::default()
        };
        assert_eq!(paths(&collect_files(&config).unwrap()), [".hidden"]);
    }

    #[test]
    fn traversal_applies_include_exclude_and_gitignore_options() {
        let dir = setup_test_dir();
        let config = SnapshotConfig {
            root: dir.path().to_path_buf(),
            include_globs: vec!["src/*.rs".into()],
            exclude_globs: vec!["src/lib.rs".into()],
            ..Default::default()
        };
        assert_eq!(paths(&collect_files(&config).unwrap()), ["src/main.rs"]);

        let config = SnapshotConfig {
            root: dir.path().to_path_buf(),
            respect_gitignore: false,
            ..Default::default()
        };
        let found = paths(&collect_files(&config).unwrap());
        assert!(found.contains(&"ignored.txt".to_string()));
        assert!(!found
            .iter()
            .any(|path| path.starts_with("target/") || path.starts_with("node_modules/")));
    }

    #[test]
    fn traversal_rejects_symlink_escape_even_when_following_links() {
        let dir = tempdir().unwrap();
        let outside = tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "secret").unwrap();
        let link = dir.path().join("outside.txt");

        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path().join("secret.txt"), &link).unwrap();
        #[cfg(windows)]
        if std::os::windows::fs::symlink_file(outside.path().join("secret.txt"), &link).is_err() {
            // Symlink creation may be disabled for unprivileged Windows test runners.
            return;
        }

        let config = SnapshotConfig {
            root: dir.path().to_path_buf(),
            follow_symlinks: true,
            respect_gitignore: false,
            ..Default::default()
        };
        let (found, skipped) = collect_files_with_skips(&config).unwrap();
        assert!(found.is_empty());
        assert!(skipped.iter().any(|(path, reason)| {
            path == Path::new("outside.txt") && *reason == SkipReason::SymlinkOutsideRoot
        }));
    }

    #[test]
    fn traversal_rejects_parent_traversal_in_direct_validation() {
        let dir = tempdir().unwrap();
        let outside = tempdir().unwrap();
        assert!(canonical_path_within_root(dir.path(), outside.path()).is_err());
        assert!(canonical_path_within_root(dir.path(), &dir.path().join("..")).is_err());
    }

    #[test]
    fn traversal_order_is_deterministic() {
        let dir = setup_test_dir();
        let config = SnapshotConfig {
            root: dir.path().to_path_buf(),
            ..Default::default()
        };
        assert_eq!(
            paths(&collect_files(&config).unwrap()),
            paths(&collect_files(&config).unwrap())
        );
    }

    #[test]
    fn collect_files_with_skips_reports_filter_reasons() {
        let dir = setup_test_dir();
        let config = SnapshotConfig {
            root: dir.path().to_path_buf(),
            ..Default::default()
        };
        let (_, skipped) = collect_files_with_skips(&config).unwrap();
        assert!(skipped
            .iter()
            .any(|(path, reason)| path == Path::new(".hidden") && *reason == SkipReason::Hidden));
        assert!(
            skipped
                .iter()
                .any(|(path, reason)| path == Path::new("binary.bin")
                    && *reason == SkipReason::Binary)
        );
        // Artifact directories are pruned from the walk; their contents are not
        // enumerated as individual skipped files.
    }

    #[test]
    fn encoding_sniffing_is_bounded_and_distinguishes_errors() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("text"), "hello café\n").unwrap();
        fs::write(dir.path().join("binary"), b"valid prefix\0binary").unwrap();
        fs::write(dir.path().join("invalid"), [0xff, 0xfe, 0xfd]).unwrap();
        assert_eq!(
            encoding::sniff_file(&dir.path().join("text")).unwrap(),
            Ok(())
        );
        assert_eq!(
            encoding::sniff_file(&dir.path().join("binary")).unwrap(),
            Err(EncodingRejection::Binary)
        );
        assert_eq!(
            encoding::sniff_file(&dir.path().join("invalid")).unwrap(),
            Err(EncodingRejection::InvalidEncoding)
        );
    }

    #[test]
    fn traversal_skips_invalid_encoding_with_specific_reason() {
        let dir = setup_test_dir();
        fs::write(dir.path().join("latin1.txt"), [0xff, 0xfe, 0xfd]).unwrap();
        let config = SnapshotConfig {
            root: dir.path().to_path_buf(),
            ..Default::default()
        };
        let (found, skipped) = collect_files_with_skips(&config).unwrap();
        assert!(!paths(&found).contains(&"latin1.txt".to_string()));
        assert!(skipped.iter().any(|(path, reason)| {
            path == Path::new("latin1.txt") && *reason == SkipReason::InvalidEncoding
        }));
    }

    #[test]
    fn traversal_excludes_output_artifacts_and_configured_outputs() {
        let dir = setup_test_dir();
        let root = dir.path();
        fs::write(root.join("capple-output.md"), "old snapshot").unwrap();
        fs::write(root.join("capple-snapshot.json"), "{}").unwrap();
        fs::create_dir_all(root.join(".capple")).unwrap();
        fs::write(root.join(".capple/state.txt"), "state").unwrap();
        fs::create_dir_all(root.join("exports")).unwrap();
        fs::write(root.join("exports/snapshot.txt"), "old export").unwrap();
        fs::write(root.join("exports/keep.txt"), "keep").unwrap();

        let config = SnapshotConfig {
            root: root.to_path_buf(),
            output_paths: vec![
                PathBuf::from("exports/snapshot.txt"),
                root.join("exports").join("snapshot.txt"),
            ],
            ..Default::default()
        };
        let (found, skipped) = collect_files_with_skips(&config).unwrap();
        let found = paths(&found);
        assert!(!found.contains(&"capple-output.md".to_string()));
        assert!(!found.contains(&"capple-snapshot.json".to_string()));
        assert!(!found.contains(&".capple/state.txt".to_string()));
        assert!(!found.contains(&"exports/snapshot.txt".to_string()));
        assert!(found.contains(&"exports/keep.txt".to_string()));
        assert!(skipped.iter().any(|(path, reason)| {
            path == Path::new("capple-output.md") && *reason == SkipReason::OutputArtifact
        }));
        assert!(skipped.iter().any(|(path, reason)| {
            path == Path::new("exports/snapshot.txt") && *reason == SkipReason::OutputArtifact
        }));
    }
}
