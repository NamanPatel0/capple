//! Core packing library for Capple.
//!
//! This crate provides functionality for creating deterministic snapshots of codebases
//! with support for include/exclude globs, gitignore integration, binary detection,
//! and token estimation.

pub mod archive;
pub mod config;
pub mod encoding;
pub mod entries;
pub mod error;
pub mod formatting;
pub mod output;
pub mod tokens;
pub mod traversal;

pub use archive::{
    collect_archive_entries, collect_zip_entries, sanitize_archive_entry_path, ArchiveLimits,
};
pub use config::{
    JsonOptions, MarkdownOptions, OutputFormat, PackConfig, PackOutput, SkipReason, SkippedFile,
    SnapshotConfig, TextOptions,
};
pub use encoding::{
    classify_prefix, decode_text, into_text, read_text_file, read_text_file_bounded, sniff_file,
    EncodingRejection, ReadTextError,
};
pub use entries::{collect_snapshot_entries, collect_snapshot_entries_with_workers};
pub use error::{PackError, PackResult};
pub use formatting::{
    format_snapshot, format_snapshot_with_config, sanitize_control_characters, SnapshotEntry,
};
pub use output::is_output_artifact_path;
pub use tokens::{estimate_snapshot_tokens, estimate_tokens, TokenEstimate};
pub use traversal::{
    collect_files, collect_files_with_skips, collect_files_with_skips_deferred_encoding,
    FileEntry,
};

/// Returns a basic health-check response from `packer-core`.
pub fn ping() -> &'static str {
    "pong from packer-core"
}

#[cfg(test)]
mod tests {
    use super::ping;

    #[test]
    fn ping_returns_expected_message() {
        assert_eq!(ping(), "pong from packer-core");
    }
}
