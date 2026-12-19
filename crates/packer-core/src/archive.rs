//! Sandboxed archive ingestion.
//!
//! ZIP archives are read in memory with explicit entry, size, and compression
//! limits. Entries are never extracted to disk and unsafe paths are rejected.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use zip::ZipArchive;

use crate::config::{SkipReason, SnapshotConfig};
use crate::encoding::{into_text, EncodingRejection};
use crate::error::{PackError, PackResult};
use crate::formatting::SnapshotEntry;
use crate::output::{is_excluded_output, resolve_archive_output_exclusions};
use crate::tokens::estimate_tokens;
use crate::traversal::{
    compile_globs, is_artifact_path, is_hidden, matches_any, matches_include,
};

/// Default maximum number of entries accepted in a single archive.
pub const DEFAULT_MAX_ARCHIVE_ENTRIES: usize = 10_000;

/// Default maximum uncompressed size for a single archive entry (64 MiB).
pub const DEFAULT_MAX_ARCHIVE_ENTRY_BYTES: u64 = 64 * 1024 * 1024;

/// Default maximum total uncompressed bytes read from one archive (256 MiB).
pub const DEFAULT_MAX_ARCHIVE_TOTAL_BYTES: u64 = 256 * 1024 * 1024;

/// Default maximum uncompressed/compressed ratio for a single entry.
pub const DEFAULT_MAX_COMPRESSION_RATIO: u64 = 1_000;

/// Explicit safety limits for archive ingestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveLimits {
    /// Maximum number of entries inspected in an archive.
    pub max_entries: usize,
    /// Maximum uncompressed size of a single entry in bytes.
    pub max_entry_bytes: u64,
    /// Maximum total uncompressed bytes read from the archive.
    pub max_total_bytes: u64,
    /// Maximum allowed uncompressed/compressed ratio for one entry.
    pub max_compression_ratio: u64,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_entries: DEFAULT_MAX_ARCHIVE_ENTRIES,
            max_entry_bytes: DEFAULT_MAX_ARCHIVE_ENTRY_BYTES,
            max_total_bytes: DEFAULT_MAX_ARCHIVE_TOTAL_BYTES,
            max_compression_ratio: DEFAULT_MAX_COMPRESSION_RATIO,
        }
    }
}

/// Validate and normalize an archive entry name into a safe relative path.
///
/// Rejects absolute paths, parent traversal (`..`), NUL bytes, control
/// characters, and drive/alternate-data-stream colons. Backslashes are treated
/// as path separators so Windows-style traversal cannot slip through.
pub fn sanitize_archive_entry_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains('\0') {
        return None;
    }
    if name.starts_with('/') || name.starts_with('\\') {
        return None;
    }

    let mut path = PathBuf::new();
    for component in name.split(|ch| ch == '/' || ch == '\\') {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".." {
            return None;
        }
        if component.contains(':') || component.chars().any(|ch| ch.is_control()) {
            return None;
        }
        path.push(component);
    }

    if path.as_os_str().is_empty() {
        None
    } else {
        Some(path)
    }
}

/// Collect snapshot entries from a `.zip`, `.rar`, or unsupported archive path.
///
/// ZIP archives are read with the supplied limits. RAR archives are gated with
/// a clear unsupported/coming-soon diagnostic.
pub fn collect_archive_entries(
    archive_path: &Path,
    config: &SnapshotConfig,
    limits: &ArchiveLimits,
) -> PackResult<(Vec<SnapshotEntry>, Vec<(PathBuf, SkipReason)>)> {
    match archive_path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .as_deref()
    {
        Some("zip") => collect_zip_entries(archive_path, config, limits),
        Some("rar") => Err(PackError::UnsupportedArchive(
            "RAR archives are coming soon and are not supported yet. Extract the archive or convert it to .zip.".to_string(),
        )),
        Some(other) => Err(PackError::UnsupportedArchive(format!(
            "Unsupported archive format '.{other}'. Only .zip archives are supported (RAR coming soon)."
        ))),
        None => Err(PackError::UnsupportedArchive(
            "Unsupported source file. Choose a folder or a .zip archive (RAR coming soon)."
                .to_string(),
        )),
    }
}

/// Collect snapshot entries from a ZIP archive without extracting it to disk.
pub fn collect_zip_entries(
    archive_path: &Path,
    config: &SnapshotConfig,
    limits: &ArchiveLimits,
) -> PackResult<(Vec<SnapshotEntry>, Vec<(PathBuf, SkipReason)>)> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)?;

    if archive.len() > limits.max_entries {
        return Err(PackError::ArchiveLimitExceeded(format!(
            "archive has {} entries, exceeding the limit of {}",
            archive.len(),
            limits.max_entries
        )));
    }

    let include_patterns = compile_globs(&config.include_globs)?;
    let exclude_patterns = compile_globs(&config.exclude_globs)?;
    let output_exclusions =
        resolve_archive_output_exclusions(archive_path, &config.output_paths);
    let per_entry_limit = limits.max_entry_bytes.min(config.max_file_size);

    let mut entries = Vec::with_capacity(archive.len().min(1024));
    let mut skipped = Vec::with_capacity(archive.len().min(1024));
    let mut total_read = 0u64;

    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let raw_name = entry.name().to_string();
        let Some(relative) = sanitize_archive_entry_path(&raw_name) else {
            skipped.push((PathBuf::from(&raw_name), SkipReason::UnsafeArchivePath));
            continue;
        };

        let is_dir = entry.is_dir();
        let is_symlink = entry.is_symlink();
        let is_encrypted = entry.encrypted();
        let declared_size = entry.size();
        let compressed_size = entry.compressed_size();

        if is_dir {
            continue;
        }
        if is_symlink || is_encrypted {
            skipped.push((relative, SkipReason::UnsupportedEntry));
            continue;
        }
        if is_excluded_output(&relative, &output_exclusions) {
            skipped.push((relative, SkipReason::OutputArtifact));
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
        if declared_size > per_entry_limit {
            skipped.push((relative, SkipReason::TooLarge));
            continue;
        }
        if compressed_size > 0
            && declared_size
                > compressed_size.saturating_mul(limits.max_compression_ratio)
        {
            skipped.push((relative, SkipReason::ArchiveLimitExceeded));
            continue;
        }
        if total_read.saturating_add(declared_size) > limits.max_total_bytes {
            return Err(PackError::ArchiveLimitExceeded(format!(
                "archive uncompressed size exceeds the limit of {} bytes",
                limits.max_total_bytes
            )));
        }

        let initial_capacity = usize::try_from(
            declared_size
                .min(per_entry_limit.saturating_add(1))
                .min(8 * 1024 * 1024),
        )
        .unwrap_or(0);
        let mut bytes = Vec::with_capacity(initial_capacity);
        let read_result = (&mut entry)
            .take(per_entry_limit.saturating_add(1))
            .read_to_end(&mut bytes);
        if let Err(error) = read_result {
            skipped.push((relative, SkipReason::IoError(error.to_string())));
            continue;
        }
        if bytes.len() as u64 > per_entry_limit {
            skipped.push((relative, SkipReason::TooLarge));
            continue;
        }
        if total_read.saturating_add(bytes.len() as u64) > limits.max_total_bytes {
            return Err(PackError::ArchiveLimitExceeded(format!(
                "archive uncompressed size exceeds the limit of {} bytes",
                limits.max_total_bytes
            )));
        }
        total_read = total_read.saturating_add(bytes.len() as u64);
        let size = bytes.len() as u64;

        match into_text(bytes) {
            Ok(content) => {
                entries.push(SnapshotEntry {
                    relative_path: relative,
                    token_estimate: Some(estimate_tokens(&content)),
                    content,
                    size,
                    hash: None,
                });
            }
            Err(EncodingRejection::Binary) => {
                skipped.push((relative, SkipReason::Binary));
            }
            Err(EncodingRejection::InvalidEncoding) => {
                skipped.push((relative, SkipReason::InvalidEncoding));
            }
        }
    }

    entries.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    skipped.sort_by(|left, right| left.0.cmp(&right.0));
    Ok((entries, skipped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = fs::File::create(path).unwrap();
        let mut writer = ZipWriter::new(file);
        for (name, content) in entries {
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored);
            writer.start_file(*name, options).unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap();
    }

    fn config_for(path: &Path) -> SnapshotConfig {
        SnapshotConfig {
            root: path.to_path_buf(),
            ..Default::default()
        }
    }

    #[test]
    fn archive_path_sanitization_rejects_escapes_and_platform_tricks() {
        assert_eq!(
            sanitize_archive_entry_path("src/main.rs"),
            Some(PathBuf::from("src/main.rs"))
        );
        assert_eq!(
            sanitize_archive_entry_path("./src/./lib.rs"),
            Some(PathBuf::from("src/lib.rs"))
        );
        assert_eq!(
            sanitize_archive_entry_path("src\\win\\file.rs"),
            Some(PathBuf::from("src/win/file.rs"))
        );
        for unsafe_name in [
            "",
            "/absolute.txt",
            "../escape.txt",
            "nested/../../escape.txt",
            "..\\escape.txt",
            "C:/drive.txt",
            "dir/file.txt:stream",
            "dir/bad\u{0000}.txt",
            "dir/bad\u{001b}.txt",
        ] {
            assert_eq!(
                sanitize_archive_entry_path(unsafe_name),
                None,
                "expected unsafe path to be rejected: {unsafe_name:?}"
            );
        }
    }

    #[test]
    fn zip_collection_skips_unsafe_entries_and_keeps_safe_files() {
        let dir = tempdir().unwrap();
        let zip_path = dir.path().join("project.zip");
        write_zip(
            &zip_path,
            &[
                ("src/main.rs", b"fn main() {}\n"),
                ("../escape.txt", b"secret"),
                ("nested/../../evil.txt", b"evil"),
                ("/absolute.txt", b"absolute"),
            ],
        );

        let (entries, skipped) =
            collect_zip_entries(&zip_path, &config_for(&zip_path), &ArchiveLimits::default())
                .unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].relative_path, PathBuf::from("src/main.rs"));
        assert_eq!(entries[0].content, "fn main() {}\n");

        let unsafe_skips: Vec<_> = skipped
            .iter()
            .filter(|(_, reason)| *reason == SkipReason::UnsafeArchivePath)
            .collect();
        assert_eq!(unsafe_skips.len(), 3);
    }

    #[test]
    fn zip_collection_enforces_entry_count_limit() {
        let dir = tempdir().unwrap();
        let zip_path = dir.path().join("many.zip");
        write_zip(&zip_path, &[("a.txt", b"a"), ("b.txt", b"b")]);
        let limits = ArchiveLimits {
            max_entries: 1,
            ..ArchiveLimits::default()
        };
        let error =
            collect_zip_entries(&zip_path, &config_for(&zip_path), &limits).unwrap_err();
        assert!(matches!(error, PackError::ArchiveLimitExceeded(_)));
    }

    #[test]
    fn zip_collection_enforces_entry_and_total_size_limits() {
        let dir = tempdir().unwrap();
        let zip_path = dir.path().join("sizes.zip");
        write_zip(&zip_path, &[("data.txt", b"0123456789")]);

        let small_entry_limits = ArchiveLimits {
            max_entry_bytes: 5,
            ..ArchiveLimits::default()
        };
        let (entries, skipped) = collect_zip_entries(
            &zip_path,
            &config_for(&zip_path),
            &small_entry_limits,
        )
        .unwrap();
        assert!(entries.is_empty());
        assert!(skipped
            .iter()
            .any(|(path, reason)| path == Path::new("data.txt") && *reason == SkipReason::TooLarge));

        let small_total_limits = ArchiveLimits {
            max_entry_bytes: 100,
            max_total_bytes: 5,
            ..ArchiveLimits::default()
        };
        let error = collect_zip_entries(
            &zip_path,
            &config_for(&zip_path),
            &small_total_limits,
        )
        .unwrap_err();
        assert!(matches!(error, PackError::ArchiveLimitExceeded(_)));
    }

    #[test]
    fn zip_collection_enforces_compression_ratio_limit() {
        let dir = tempdir().unwrap();
        let zip_path = dir.path().join("ratio.zip");
        let file = fs::File::create(&zip_path).unwrap();
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated);
        writer.start_file("repeated.txt", options).unwrap();
        writer.write_all(&vec![b'a'; 16 * 1024]).unwrap();
        writer.finish().unwrap();

        let limits = ArchiveLimits {
            max_entry_bytes: 1024 * 1024,
            max_total_bytes: 1024 * 1024,
            max_compression_ratio: 2,
            ..ArchiveLimits::default()
        };
        let (entries, skipped) =
            collect_zip_entries(&zip_path, &config_for(&zip_path), &limits).unwrap();
        assert!(entries.is_empty());
        assert!(skipped.iter().any(|(path, reason)| {
            path == Path::new("repeated.txt")
                && *reason == SkipReason::ArchiveLimitExceeded
        }));
    }

    #[test]
    fn zip_collection_excludes_snapshot_outputs_and_reports_encoding_skips() {
        let dir = tempdir().unwrap();
        let zip_path = dir.path().join("outputs.zip");
        write_zip(
            &zip_path,
            &[
                ("capple-output.md", b"old snapshot"),
                ("exports/result.txt", b"old export"),
                ("src/main.rs", b"fn main() {}\n"),
                ("latin1.txt", &[0xff, 0xfe, 0xfd]),
                ("binary.bin", b"prefix\0suffix"),
            ],
        );
        let config = SnapshotConfig {
            root: zip_path.clone(),
            output_paths: vec![PathBuf::from("exports/result.txt")],
            ..Default::default()
        };
        let (entries, skipped) =
            collect_zip_entries(&zip_path, &config, &ArchiveLimits::default()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].relative_path, PathBuf::from("src/main.rs"));
        assert!(skipped.iter().any(|(path, reason)| {
            path == Path::new("capple-output.md") && *reason == SkipReason::OutputArtifact
        }));
        assert!(skipped.iter().any(|(path, reason)| {
            path == Path::new("exports/result.txt") && *reason == SkipReason::OutputArtifact
        }));
        assert!(skipped.iter().any(|(path, reason)| {
            path == Path::new("latin1.txt") && *reason == SkipReason::InvalidEncoding
        }));
        assert!(skipped.iter().any(|(path, reason)| {
            path == Path::new("binary.bin") && *reason == SkipReason::Binary
        }));
    }

    #[test]
    fn rar_archives_are_gated_with_a_clear_coming_soon_diagnostic() {
        let dir = tempdir().unwrap();
        let rar_path = dir.path().join("project.RAR");
        fs::write(&rar_path, b"not really a rar").unwrap();
        let error = collect_archive_entries(
            &rar_path,
            &config_for(&rar_path),
            &ArchiveLimits::default(),
        )
        .unwrap_err();
        match error {
            PackError::UnsupportedArchive(message) => {
                assert!(message.contains("RAR"));
                assert!(message.contains("coming soon"));
                assert!(message.contains("not supported"));
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }
}
