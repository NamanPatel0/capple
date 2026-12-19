//! Bounded parallel reading and token estimation for snapshot candidates.

use std::path::PathBuf;

use crate::config::SkipReason;
use crate::encoding::{read_text_file_bounded, ReadTextError};
use crate::formatting::SnapshotEntry;
use crate::tokens::estimate_tokens;
use crate::traversal::{bounded_worker_count, FileEntry};

type Skipped = Vec<(PathBuf, SkipReason)>;

struct ProcessedChunk {
    entries: Vec<SnapshotEntry>,
    skipped: Skipped,
}

fn process_file(file: &FileEntry, max_file_size: u64) -> Result<SnapshotEntry, SkipReason> {
    match read_text_file_bounded(&file.absolute_path, max_file_size) {
        Ok(content) => {
            let token_estimate = Some(estimate_tokens(&content));
            Ok(SnapshotEntry {
                relative_path: file.relative_path.clone(),
                content,
                size: file.size,
                token_estimate,
                hash: None,
            })
        }
        Err(ReadTextError::Rejected(rejection)) => Err(match rejection {
            crate::encoding::EncodingRejection::Binary => SkipReason::Binary,
            crate::encoding::EncodingRejection::InvalidEncoding => SkipReason::InvalidEncoding,
        }),
        Err(ReadTextError::TooLarge) => Err(SkipReason::TooLarge),
        Err(ReadTextError::Io(error)) => Err(SkipReason::IoError(error.to_string())),
    }
}

fn process_chunk(files: &[FileEntry], max_file_size: u64) -> ProcessedChunk {
    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    for file in files {
        match process_file(file, max_file_size) {
            Ok(entry) => entries.push(entry),
            Err(reason) => skipped.push((file.relative_path.clone(), reason)),
        }
    }
    ProcessedChunk { entries, skipped }
}

/// Read and decode candidate files in parallel into deterministic snapshot entries.
///
/// Results and skipped paths are sorted lexically by relative path regardless of
/// worker scheduling, and each read is bounded by `max_file_size`.
pub fn collect_snapshot_entries(
    files: &[FileEntry],
    max_file_size: u64,
) -> (Vec<SnapshotEntry>, Skipped) {
    let workers = bounded_worker_count().min(files.len().max(1));
    collect_snapshot_entries_with_workers(files, max_file_size, workers)
}

/// Same as [`collect_snapshot_entries`] with an explicit worker count for tests
/// and callers that need tighter concurrency bounds.
pub fn collect_snapshot_entries_with_workers(
    files: &[FileEntry],
    max_file_size: u64,
    workers: usize,
) -> (Vec<SnapshotEntry>, Skipped) {
    if files.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let workers = workers.max(1).min(files.len());
    let mut entries = Vec::with_capacity(files.len());
    let mut skipped = Vec::new();

    if workers == 1 {
        let chunk = process_chunk(files, max_file_size);
        entries.extend(chunk.entries);
        skipped.extend(chunk.skipped);
    } else {
        let chunk_size = files.len().div_ceil(workers).max(1);
        let chunks: Vec<ProcessedChunk> = std::thread::scope(|scope| {
            let handles: Vec<_> = files
                .chunks(chunk_size)
                .map(|chunk| scope.spawn(move || process_chunk(chunk, max_file_size)))
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("snapshot worker panicked"))
                .collect()
        });
        for chunk in chunks {
            entries.extend(chunk.entries);
            skipped.extend(chunk.skipped);
        }
    }

    entries.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    skipped.sort_by(|left, right| left.0.cmp(&right.0));
    (entries, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn file_entry(root: &std::path::Path, relative: &str) -> FileEntry {
        let path = root.join(relative);
        let size = fs::metadata(&path).map(|metadata| metadata.len()).unwrap_or(0);
        FileEntry {
            absolute_path: path,
            relative_path: PathBuf::from(relative),
            size,
            is_symlink: false,
            symlink_target: None,
        }
    }

    #[test]
    fn parallel_entry_collection_is_deterministic_for_unsorted_inputs() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("nested")).unwrap();
        for (name, content) in [
            ("z.rs", "fn z() {}\n"),
            ("a.rs", "fn a() {}\n"),
            ("nested/m.rs", "fn m() {}\n"),
            ("b.txt", "plain text\n"),
            ("binary.bin", "prefix\0suffix"),
            ("invalid.txt", "\u{fffd} raw bytes"),
        ] {
            if name == "invalid.txt" {
                fs::write(dir.path().join(name), [0xff, 0xfe, 0xfd]).unwrap();
            } else {
                fs::write(dir.path().join(name), content).unwrap();
            }
        }
        fs::write(dir.path().join("too-large.txt"), "x".repeat(40)).unwrap();

        let files: Vec<FileEntry> = [
            "z.rs",
            "binary.bin",
            "too-large.txt",
            "nested/m.rs",
            "invalid.txt",
            "a.rs",
            "b.txt",
        ]
        .iter()
        .map(|name| file_entry(dir.path(), name))
        .collect();

        let baseline =
            collect_snapshot_entries_with_workers(&files, 32, 1);
        let baseline_paths: Vec<_> = baseline
            .0
            .iter()
            .map(|entry| entry.relative_path.clone())
            .collect();
        let baseline_skipped: Vec<_> = baseline
            .1
            .iter()
            .map(|(path, reason)| (path.clone(), reason.clone()))
            .collect();

        assert_eq!(
            baseline_paths,
            vec![
                PathBuf::from("a.rs"),
                PathBuf::from("b.txt"),
                PathBuf::from("nested/m.rs"),
                PathBuf::from("z.rs"),
            ]
        );
        assert_eq!(
            baseline_skipped,
            vec![
                (PathBuf::from("binary.bin"), SkipReason::Binary),
                (PathBuf::from("invalid.txt"), SkipReason::InvalidEncoding),
                (PathBuf::from("too-large.txt"), SkipReason::TooLarge),
            ]
        );

        for workers in [2, 3, 4, 8] {
            for _ in 0..3 {
                let concurrent = collect_snapshot_entries_with_workers(&files, 32, workers);
                let paths: Vec<_> = concurrent
                    .0
                    .iter()
                    .map(|entry| entry.relative_path.clone())
                    .collect();
                let skipped: Vec<_> = concurrent
                    .1
                    .iter()
                    .map(|(path, reason)| (path.clone(), reason.clone()))
                    .collect();
                assert_eq!(paths, baseline_paths, "workers: {workers}");
                assert_eq!(skipped, baseline_skipped, "workers: {workers}");
            }
        }
    }

    #[test]
    fn size_cap_wins_before_encoding_classification() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("large.bin"), b"binary\0payload").unwrap();
        let path = dir.path().join("large.bin");
        // The metadata size check rejects before reading or sniffing contents.
        assert!(matches!(
            read_text_file_bounded(&path, 4),
            Err(ReadTextError::TooLarge)
        ));

        let files = vec![file_entry(dir.path(), "large.bin")];
        let (entries, skipped) = collect_snapshot_entries_with_workers(&files, 4, 4);
        assert!(entries.is_empty());
        assert_eq!(
            skipped,
            vec![(PathBuf::from("large.bin"), SkipReason::TooLarge)]
        );
    }
}
