//! Error types for packer-core.

use thiserror::Error;

/// Result type alias for packer-core operations.
pub type PackResult<T> = Result<T, PackError>;

/// Errors that can occur during packing operations.
#[derive(Error, Debug)]
pub enum PackError {
    /// The provided root path does not exist or is not a directory.
    #[error("root path does not exist or is not a directory: {0}")]
    InvalidRootPath(String),

    /// A path traversal attempt was detected (symlink or relative path escaping root).
    #[error("path traversal detected: attempted to access path outside root: {0}")]
    PathTraversal(String),

    /// I/O error during file operations.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Error parsing glob patterns.
    #[error("invalid glob pattern: {0}")]
    GlobPattern(#[from] glob::PatternError),

    /// Error from the ignore crate (gitignore parsing).
    #[error("ignore error: {0}")]
    Ignore(#[from] ignore::Error),

    /// File size exceeds the configured maximum.
    #[error("file size exceeds maximum allowed size: {path} ({size} bytes > {max} bytes)")]
    FileTooLarge { path: String, size: u64, max: u64 },

    /// UTF-8 decoding error when reading a text file.
    #[error("UTF-8 decoding error in file {path}: {source}")]
    Utf8Error {
        path: String,
        #[source]
        source: std::str::Utf8Error,
    },

    /// Walkdir error during traversal.
    #[error("walkdir error: {0}")]
    Walkdir(#[from] walkdir::Error),

    /// ZIP archive parsing or reading error.
    #[error("zip archive error: {0}")]
    Zip(#[from] zip::result::ZipError),

    /// Archive format or feature is not supported.
    #[error("{0}")]
    UnsupportedArchive(String),

    /// Archive exceeded explicit safety limits.
    #[error("archive safety limit exceeded: {0}")]
    ArchiveLimitExceeded(String),

    /// Generic error with context.
    #[error("{0}")]
    Other(String),
}

impl PackError {
    /// Create a new `PathTraversal` error with the given path.
    pub fn path_traversal(path: impl Into<String>) -> Self {
        Self::PathTraversal(path.into())
    }

    /// Create a new `InvalidRootPath` error.
    pub fn invalid_root_path(path: impl Into<String>) -> Self {
        Self::InvalidRootPath(path.into())
    }

    /// Create a new `FileTooLarge` error.
    pub fn file_too_large(path: impl Into<String>, size: u64, max: u64) -> Self {
        Self::FileTooLarge {
            path: path.into(),
            size,
            max,
        }
    }

    /// Create a new `Other` error.
    pub fn other(msg: impl Into<String>) -> Self {
        Self::Other(msg.into())
    }

    /// Create a new `ArchiveLimitExceeded` error.
    pub fn archive_limit_exceeded(msg: impl Into<String>) -> Self {
        Self::ArchiveLimitExceeded(msg.into())
    }
}

/// Trait for adding path context to errors.
pub trait PathContext<T> {
    /// Add path context to an error.
    fn with_path(self, path: &str) -> PackResult<T>;
}

impl<T, E> PathContext<T> for Result<T, E>
where
    E: Into<PackError>,
{
    fn with_path(self, path: &str) -> PackResult<T> {
        self.map_err(|e| {
            let err: PackError = e.into();
            match err {
                PackError::Io(io_err) => PackError::Io(std::io::Error::new(
                    io_err.kind(),
                    format!("{}: {}", path, io_err),
                )),
                PackError::Utf8Error { path: _, source } => PackError::Utf8Error {
                    path: path.to_string(),
                    source,
                },
                other => PackError::other(format!("{}: {}", path, other)),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_display() {
        let err = PackError::invalid_root_path("/nonexistent");
        assert_eq!(
            err.to_string(),
            "root path does not exist or is not a directory: /nonexistent"
        );

        let err = PackError::path_traversal("/etc/passwd");
        assert_eq!(
            err.to_string(),
            "path traversal detected: attempted to access path outside root: /etc/passwd"
        );

        let err = PackError::file_too_large("large.bin", 1000, 500);
        assert_eq!(
            err.to_string(),
            "file size exceeds maximum allowed size: large.bin (1000 bytes > 500 bytes)"
        );
    }

    #[test]
    fn test_path_context() {
        let result: Result<(), std::io::Error> = Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "file not found",
        ));
        let with_context = result.with_path("test.txt");
        assert!(with_context.is_err());
        let err_str = with_context.unwrap_err().to_string();
        assert!(err_str.contains("test.txt"));
        assert!(err_str.contains("file not found"));
    }
}
