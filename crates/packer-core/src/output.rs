//! Output self-exclusion rules.
//!
//! Snapshot outputs and their prefixes must never be re-ingested into a later
//! snapshot. Both well-known Capple output names and caller-configured output
//! paths are excluded.

use std::path::{Component, Path, PathBuf};

/// Well-known output file prefixes emitted by Capple.
const OUTPUT_ARTIFACT_PREFIXES: &[&str] = &["capple-output", "capple-snapshot"];

/// Well-known output directories emitted by Capple.
const OUTPUT_ARTIFACT_DIRS: &[&str] = &[".capple"];

/// Returns true when any component of `path` names a Capple output artifact.
pub fn is_output_artifact_path(path: &Path) -> bool {
    path.components().any(|component| {
        let name = component.as_os_str().to_string_lossy().to_ascii_lowercase();
        OUTPUT_ARTIFACT_DIRS.contains(&name.as_str())
            || OUTPUT_ARTIFACT_PREFIXES
                .iter()
                .any(|prefix| name.starts_with(prefix))
    })
}

/// Lexically normalize a path without touching the filesystem.
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() {
                    result.push("..");
                }
            }
            other => result.push(other.as_os_str()),
        }
    }
    result
}

fn safe_relative(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        return None;
    }
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => result.push(part),
            _ => return None,
        }
    }
    if result.as_os_str().is_empty() {
        None
    } else {
        Some(result)
    }
}

/// Resolve configured output paths into root-relative exclusions.
///
/// Paths outside the root and paths that normalize to the root itself are
/// ignored so a bad configuration cannot hide the entire snapshot.
pub fn resolve_output_exclusions(
    canonical_root: &Path,
    configured_root: &Path,
    output_paths: &[PathBuf],
) -> Vec<PathBuf> {
    let canonical_root = lexical_normalize(canonical_root);
    let configured_root = lexical_normalize(configured_root);
    let mut exclusions = Vec::new();

    for output_path in output_paths {
        let normalized = lexical_normalize(output_path);
        let relative = if normalized.is_absolute() {
            normalized
                .strip_prefix(&canonical_root)
                .or_else(|_| normalized.strip_prefix(&configured_root))
                .ok()
                .and_then(safe_relative)
        } else {
            safe_relative(&normalized)
        };
        if let Some(relative) = relative {
            if !exclusions.contains(&relative) {
                exclusions.push(relative);
            }
        }
    }

    exclusions
}

/// Resolve configured output paths for an archive root directory.
pub fn resolve_archive_output_exclusions(
    archive_path: &Path,
    output_paths: &[PathBuf],
) -> Vec<PathBuf> {
    let base = archive_path.parent().unwrap_or_else(|| Path::new("."));
    let base = base.canonicalize().unwrap_or_else(|_| lexical_normalize(base));
    resolve_output_exclusions(&base, base.as_path(), output_paths)
}

/// Returns true when a root-relative path matches an output artifact or
/// configured output path/prefix.
pub fn is_excluded_output(path: &Path, configured_exclusions: &[PathBuf]) -> bool {
    is_output_artifact_path(path)
        || configured_exclusions
            .iter()
            .any(|excluded| path == excluded || path.starts_with(excluded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_default_output_artifact_names_and_prefixes() {
        assert!(is_output_artifact_path(Path::new("capple-output.md")));
        assert!(is_output_artifact_path(Path::new(
            "nested/capple-output-2026.json"
        )));
        assert!(is_output_artifact_path(Path::new(".capple/snapshot.txt")));
        assert!(is_output_artifact_path(Path::new(
            "CAPPLE-SNAPSHOT.md"
        )));
        assert!(!is_output_artifact_path(Path::new("src/main.rs")));
        assert!(!is_output_artifact_path(Path::new("docs/snapshot.md")));
    }

    #[test]
    fn resolves_configured_relative_and_absolute_output_paths() {
        let root = if cfg!(windows) {
            Path::new(r"C:\tmp\project")
        } else {
            Path::new("/tmp/project")
        };
        let absolute = root.join("build").join("out.md");
        let outside = if cfg!(windows) {
            PathBuf::from(r"D:\outside\secret.md")
        } else {
            PathBuf::from("/outside/secret.md")
        };
        let exclusions = resolve_output_exclusions(
            root,
            root,
            &[
                PathBuf::from("exports/snapshot.txt"),
                absolute,
                outside,
                PathBuf::from("."),
            ],
        );
        assert_eq!(
            exclusions,
            vec![
                PathBuf::from("exports/snapshot.txt"),
                PathBuf::from("build").join("out.md")
            ]
        );
        assert!(is_excluded_output(
            Path::new("exports/snapshot.txt"),
            &exclusions
        ));
        assert!(is_excluded_output(
            &PathBuf::from("exports/snapshot.txt").join("child"),
            &exclusions
        ));
        assert!(!is_excluded_output(
            Path::new("exports/other.txt"),
            &exclusions
        ));
    }
}
