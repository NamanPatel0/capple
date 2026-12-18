//! Token estimation utilities.
//!
//! Provides rough token estimation for text content. This is an **estimate only**,
//! not an exact count. Actual token counts depend on the specific tokenizer used
//! by each model (e.g., GPT-4, Claude, etc.) and can vary significantly.

/// Rough token estimation based on character count.
///
/// This uses the heuristic that 1 token ≈ 4 UTF-8 bytes for mostly-English text.
/// This is a **very rough estimate** and should not be relied upon for precise token counting.
///
/// For accurate token counts, use the tokenizer of the specific model you're targeting
/// (e.g., `tiktoken` for OpenAI models, or the respective tokenizer for other models).
///
/// # Arguments
/// * `text` - The text to estimate tokens for
///
/// # Returns
/// Estimated token count as `u64`
pub fn estimate_tokens(text: &str) -> u64 {
    // Common heuristic: 1 token ≈ 4 UTF-8 bytes for mostly-English text.
    // Use ceiling division to avoid rounding down small snippets to zero.
    text.len().div_ceil(4) as u64
}

/// Estimate tokens for a file's content.
///
/// Reads the file and estimates tokens. Returns `None` if the file cannot be read.
pub fn estimate_tokens_for_file(path: &std::path::Path) -> Option<u64> {
    std::fs::read_to_string(path)
        .ok()
        .map(|content| estimate_tokens(&content))
}

/// Token estimation result with breakdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenEstimate {
    /// Total estimated tokens.
    pub total: u64,
    /// Estimated tokens for code/content.
    pub content: u64,
    /// Estimated tokens for metadata (file paths, headers, etc.).
    pub metadata: u64,
    /// Number of files included.
    pub file_count: usize,
}

/// Estimate tokens for a full snapshot output.
///
/// This estimates tokens for the formatted output, including file contents,
/// headers, separators, and metadata. The estimate varies by output format.
pub fn estimate_snapshot_tokens(
    entries: &[crate::formatting::SnapshotEntry],
    format: &crate::config::OutputFormat,
) -> TokenEstimate {
    let mut content_tokens = 0u64;
    let mut metadata_tokens = 0u64;

    for entry in entries {
        content_tokens += entry
            .token_estimate
            .unwrap_or_else(|| estimate_tokens(&entry.content));

        // Estimate metadata: file path + size + formatting overhead
        let path_str = entry.relative_path.to_string_lossy();
        metadata_tokens += estimate_tokens(&path_str);
        metadata_tokens += 20; // Rough overhead for headers, code fences, etc.
    }

    // Add format-specific overhead
    match format {
        crate::config::OutputFormat::Markdown(opts) => {
            metadata_tokens += 100; // Header, tree, etc.
            if opts.include_tree {
                metadata_tokens += entries.len() as u64 * 10; // Tree structure
            }
            if opts.include_token_estimate {
                metadata_tokens += 50; // Disclaimer
            }
        }
        crate::config::OutputFormat::Json(_) => {
            metadata_tokens += 50; // JSON structure overhead
        }
        crate::config::OutputFormat::Text(opts) => {
            metadata_tokens += (entries.len() as u64) * estimate_tokens(&opts.separator) as u64;
            metadata_tokens += 20; // Minimal overhead
        }
    }

    TokenEstimate {
        total: content_tokens + metadata_tokens,
        content: content_tokens,
        metadata: metadata_tokens,
        file_count: entries.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{MarkdownOptions, OutputFormat};

    #[test]
    fn test_estimate_tokens_empty() {
        assert_eq!(estimate_tokens(""), 0);
    }

    #[test]
    fn test_estimate_tokens_short() {
        // "hello" = 5 chars -> 2 tokens (ceiling)
        assert_eq!(estimate_tokens("hello"), 2);
        // "test" = 4 chars -> 1 token
        assert_eq!(estimate_tokens("test"), 1);
        // "12345" = 5 chars -> 2 tokens
        assert_eq!(estimate_tokens("12345"), 2);
    }

    #[test]
    fn test_estimate_tokens_longer() {
        let text = "x".repeat(100);
        assert_eq!(estimate_tokens(&text), 25); // 100/4 = 25
    }

    #[test]
    fn test_estimate_tokens_unicode_uses_utf8_bytes() {
        // "café" is five UTF-8 bytes, so this estimate returns two.
        assert_eq!(estimate_tokens("café"), 2);
        assert_eq!(estimate_tokens("café!"), 2);
    }

    #[test]
    fn test_estimate_snapshot_tokens_markdown() {
        let entries = vec![
            crate::formatting::SnapshotEntry {
                relative_path: std::path::PathBuf::from("src/main.rs"),
                content: "fn main() {}".to_string(),
                size: 12,
                token_estimate: Some(3),
                hash: None,
            },
            crate::formatting::SnapshotEntry {
                relative_path: std::path::PathBuf::from("src/lib.rs"),
                content: "pub fn lib() {}".to_string(),
                size: 15,
                token_estimate: Some(4),
                hash: None,
            },
        ];

        let format = OutputFormat::Markdown(MarkdownOptions::default());
        let estimate = estimate_snapshot_tokens(&entries, &format);

        assert_eq!(estimate.file_count, 2);
        assert_eq!(estimate.content, 7); // 3 + 4
        assert!(estimate.metadata > 0);
        assert_eq!(estimate.total, estimate.content + estimate.metadata);
    }

    #[test]
    fn test_estimate_snapshot_tokens_json() {
        let entries = vec![crate::formatting::SnapshotEntry {
            relative_path: std::path::PathBuf::from("src/main.rs"),
            content: "fn main() {}".to_string(),
            size: 12,
            token_estimate: Some(3),
            hash: None,
        }];

        let format = OutputFormat::Json(crate::config::JsonOptions::default());
        let estimate = estimate_snapshot_tokens(&entries, &format);

        assert_eq!(estimate.file_count, 1);
        assert_eq!(estimate.content, 3);
        assert!(estimate.metadata > 0);
    }

    #[test]
    fn test_estimate_snapshot_tokens_text() {
        let entries = vec![crate::formatting::SnapshotEntry {
            relative_path: std::path::PathBuf::from("src/main.rs"),
            content: "fn main() {}".to_string(),
            size: 12,
            token_estimate: Some(3),
            hash: None,
        }];

        let format = OutputFormat::Text(crate::config::TextOptions::default());
        let estimate = estimate_snapshot_tokens(&entries, &format);

        assert_eq!(estimate.file_count, 1);
        assert_eq!(estimate.content, 3);
        assert!(estimate.metadata > 0);
    }
}
