//! Configuration types for packing a codebase snapshot.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Configuration for creating a codebase snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SnapshotConfig {
    /// Root directory to snapshot (must be absolute or will be canonicalized).
    pub root: PathBuf,

    /// Glob patterns for files to include (relative to root).
    /// If empty, all files are included (subject to exclusions).
    #[serde(default)]
    pub include_globs: Vec<String>,

    /// Glob patterns for files to exclude (relative to root).
    /// These are applied after include_globs.
    #[serde(default)]
    pub exclude_globs: Vec<String>,

    /// Whether to respect .gitignore files (and .ignore, .git/info/exclude).
    #[serde(default = "default_true")]
    pub respect_gitignore: bool,

    /// Maximum file size in bytes. Files larger than this are skipped.
    #[serde(default = "default_max_file_size")]
    pub max_file_size: u64,

    /// Whether to follow symbolic links.
    /// WARNING: Enabling this can lead to path traversal if links point outside root.
    #[serde(default)]
    pub follow_symlinks: bool,

    /// Output format configuration.
    #[serde(default)]
    pub output: OutputFormat,

    /// Caller-configured output paths (absolute or relative to root) that must
    /// never be re-ingested on subsequent runs.
    #[serde(default)]
    pub output_paths: Vec<PathBuf>,
}

fn default_true() -> bool {
    true
}

fn default_max_file_size() -> u64 {
    10 * 1024 * 1024 // 10 MB default
}

impl Default for SnapshotConfig {
    fn default() -> Self {
        Self {
            root: PathBuf::from("."),
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            respect_gitignore: true,
            max_file_size: default_max_file_size(),
            follow_symlinks: false,
            output: OutputFormat::default(),
            output_paths: Vec::new(),
        }
    }
}

/// Output format for the snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "format", rename_all = "lowercase")]
pub enum OutputFormat {
    /// Markdown format with file tree and contents.
    Markdown(MarkdownOptions),
    /// JSON format with structured metadata.
    Json(JsonOptions),
    /// Plain text concatenation.
    Text(TextOptions),
}

impl Default for OutputFormat {
    fn default() -> Self {
        Self::Markdown(MarkdownOptions::default())
    }
}

/// Options for Markdown output format.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MarkdownOptions {
    /// Include a file tree at the beginning.
    #[serde(default = "default_true")]
    pub include_tree: bool,

    /// Include token estimate in output.
    #[serde(default = "default_true")]
    pub include_token_estimate: bool,

    /// Maximum depth for the file tree (0 = unlimited).
    #[serde(default)]
    pub tree_max_depth: usize,

    /// Whether to use relative paths in the output.
    #[serde(default = "default_true")]
    pub use_relative_paths: bool,
}

impl Default for MarkdownOptions {
    fn default() -> Self {
        Self {
            include_tree: true,
            include_token_estimate: true,
            tree_max_depth: 0,
            use_relative_paths: true,
        }
    }
}

/// Options for JSON output format.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JsonOptions {
    /// Include file contents in the output.
    #[serde(default = "default_true")]
    pub include_contents: bool,

    /// Include token estimates per file.
    #[serde(default = "default_true")]
    pub include_token_estimates: bool,

    /// Pretty-print the JSON output.
    #[serde(default = "default_true")]
    pub pretty: bool,
}

impl Default for JsonOptions {
    fn default() -> Self {
        Self {
            include_contents: true,
            include_token_estimates: true,
            pretty: true,
        }
    }
}

/// Options for plain text output format.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TextOptions {
    /// Separator between files.
    #[serde(default = "default_text_separator")]
    pub separator: String,

    /// Include file paths as headers.
    #[serde(default = "default_true")]
    pub include_headers: bool,
}

fn default_text_separator() -> String {
    "\n\n".to_string()
}

impl Default for TextOptions {
    fn default() -> Self {
        Self {
            separator: default_text_separator(),
            include_headers: true,
        }
    }
}

/// Complete packing configuration combining snapshot config with runtime options.
#[derive(Debug, Clone)]
pub struct PackConfig {
    /// Snapshot configuration.
    pub snapshot: SnapshotConfig,

    /// Whether to compute and include token estimates.
    pub compute_tokens: bool,

    /// Whether to compute file hashes (blake3).
    pub compute_hashes: bool,
}

impl From<SnapshotConfig> for PackConfig {
    fn from(snapshot: SnapshotConfig) -> Self {
        Self {
            snapshot,
            compute_tokens: true,
            compute_hashes: false,
        }
    }
}

/// Output of a packing operation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackOutput {
    /// Formatted snapshot content.
    pub content: String,

    /// Estimated total tokens (if computed).
    pub token_estimate: Option<u64>,

    /// Number of files included in the snapshot.
    pub file_count: usize,

    /// Total bytes of included files.
    pub total_bytes: u64,

    /// Files that were skipped (with reasons).
    pub skipped_files: Vec<SkippedFile>,

    /// Root path used for the snapshot.
    pub root: PathBuf,
}

/// Information about a skipped file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkippedFile {
    /// Relative path of the skipped file.
    pub path: String,

    /// Reason for skipping.
    pub reason: SkipReason,
}

/// Reason a file was skipped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// File matched an exclude glob.
    ExcludedByGlob,
    /// File was ignored by gitignore.
    GitIgnored,
    /// File exceeded maximum size.
    TooLarge,
    /// File is a binary file.
    Binary,
    /// File is a symlink pointing outside root (when follow_symlinks is false).
    SymlinkOutsideRoot,
    /// I/O error reading the file.
    IoError(String),
    /// File is hidden (starts with .) and not explicitly included.
    Hidden,
    /// File content is not valid UTF-8 text.
    InvalidEncoding,
    /// Archive entry path is absolute, traverses outside root, or is invalid.
    UnsafeArchivePath,
    /// Archive entry or archive exceeded explicit safety limits.
    ArchiveLimitExceeded,
    /// Snapshot output artifact or configured output path excluded from input.
    OutputArtifact,
    /// Archive entry type or feature is not supported (e.g. symlink/encrypted).
    UnsupportedEntry,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_snapshot_config_default() {
        let config = SnapshotConfig::default();
        assert_eq!(config.root, PathBuf::from("."));
        assert!(config.include_globs.is_empty());
        assert!(config.exclude_globs.is_empty());
        assert!(config.respect_gitignore);
        assert_eq!(config.max_file_size, 10 * 1024 * 1024);
        assert!(!config.follow_symlinks);
        assert!(matches!(config.output, OutputFormat::Markdown(_)));
        assert!(config.output_paths.is_empty());
    }

    #[test]
    fn test_output_format_default() {
        let format = OutputFormat::default();
        assert!(matches!(format, OutputFormat::Markdown(_)));
    }

    #[test]
    fn test_markdown_options_default() {
        let opts = MarkdownOptions::default();
        assert!(opts.include_tree);
        assert!(opts.include_token_estimate);
        assert_eq!(opts.tree_max_depth, 0);
        assert!(opts.use_relative_paths);
    }

    #[test]
    fn test_json_options_default() {
        let opts = JsonOptions::default();
        assert!(opts.include_contents);
        assert!(opts.include_token_estimates);
        assert!(opts.pretty);
    }

    #[test]
    fn test_text_options_default() {
        let opts = TextOptions::default();
        assert_eq!(opts.separator, "\n\n");
        assert!(opts.include_headers);
    }

    #[test]
    fn test_pack_config_from_snapshot() {
        let snapshot = SnapshotConfig::default();
        let pack = PackConfig::from(snapshot.clone());
        assert_eq!(pack.snapshot, snapshot);
        assert!(pack.compute_tokens);
        assert!(!pack.compute_hashes);
    }

    #[test]
    fn test_skip_reason_serialization() {
        let reason = SkipReason::TooLarge;
        let json = serde_json::to_string(&reason).unwrap();
        assert_eq!(json, "\"too_large\"");

        let reason = SkipReason::GitIgnored;
        let json = serde_json::to_string(&reason).unwrap();
        assert_eq!(json, "\"git_ignored\"");
    }
}
