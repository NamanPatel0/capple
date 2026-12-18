//! Core packing library for Capple.
//!
//! This crate provides functionality for creating deterministic snapshots of codebases
//! with support for include/exclude globs, gitignore integration, binary detection,
//! and token estimation.

pub mod config;
pub mod error;
pub mod formatting;
pub mod tokens;
pub mod traversal;

pub use config::{
    JsonOptions, MarkdownOptions, OutputFormat, PackConfig, PackOutput, SkipReason, SkippedFile,
    SnapshotConfig, TextOptions,
};
pub use error::{PackError, PackResult};
pub use formatting::{format_snapshot, SnapshotEntry};
pub use tokens::{estimate_snapshot_tokens, estimate_tokens, TokenEstimate};
pub use traversal::{collect_files, collect_files_with_skips, FileEntry};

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
