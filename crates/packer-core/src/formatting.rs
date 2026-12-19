//! Deterministic snapshot formatting for various output formats.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::{
    JsonOptions, MarkdownOptions, OutputFormat, PackConfig, SkipReason, SkippedFile,
    SnapshotConfig, TextOptions,
};

/// A snapshot entry with content and metadata for formatting.
#[derive(Debug, Clone)]
pub struct SnapshotEntry {
    /// Relative path from snapshot root.
    pub relative_path: PathBuf,
    /// File content as string.
    pub content: String,
    /// File size in bytes.
    pub size: u64,
    /// Estimated token count (if computed).
    pub token_estimate: Option<u64>,
    /// Blake3 hash (if computed).
    pub hash: Option<String>,
}

#[inline]
fn is_disallowed_control(ch: char) -> bool {
    ch == '\r'
        || (ch != '\n'
            && ch != '\t'
            && (ch.is_control()
                || matches!(
                    ch,
                    '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
                )))
}

/// Fast check whether any character needs control/bidi sanitization or CR normalization.
#[inline]
fn needs_control_sanitization(input: &str) -> bool {
    if input.is_ascii() {
        input
            .bytes()
            .any(|byte| (byte < 0x20 && byte != b'\n' && byte != b'\t') || byte == 0x7f)
    } else {
        input.chars().any(is_disallowed_control)
    }
}

/// Write a sanitized copy of `input` into `out`, reusing `out`'s allocation.
fn sanitize_control_characters_into(input: &str, out: &mut String) {
    out.clear();
    if !needs_control_sanitization(input) {
        out.push_str(input);
        return;
    }
    out.reserve(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else if ch == '\n' || ch == '\t' {
            out.push(ch);
        } else if is_disallowed_control(ch) {
            out.push('\u{FFFD}');
        } else {
            out.push(ch);
        }
    }
}

fn sanitize_cow(input: &str) -> Cow<'_, str> {
    if needs_control_sanitization(input) {
        Cow::Owned(sanitize_control_characters(input))
    } else {
        Cow::Borrowed(input)
    }
}

fn push_sanitized(out: &mut String, input: &str, scratch: &mut String) {
    if needs_control_sanitization(input) {
        sanitize_control_characters_into(input, scratch);
        out.push_str(scratch);
    } else {
        out.push_str(input);
    }
}

/// Append sanitized content directly to `out`; returns whether it ends with `\n`.
fn append_sanitized_content(out: &mut String, content: &str, scratch: &mut String) -> bool {
    if needs_control_sanitization(content) {
        sanitize_control_characters_into(content, scratch);
        let ends_with_newline = scratch.ends_with('\n');
        out.push_str(scratch);
        ends_with_newline
    } else {
        out.push_str(content);
        content.ends_with('\n')
    }
}

/// Sanitize control characters for formatted snapshot output.
///
/// Normalizes CRLF and lone CR to LF, preserves tabs and newlines, and replaces
/// every other control character (including terminal escape/CSV control bytes)
/// and bidi formatting override with U+FFFD.
pub fn sanitize_control_characters(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    sanitize_control_characters_into(input, &mut out);
    out
}

fn sanitized_path_cow(path: &Path) -> Cow<'_, str> {
    match path.to_str() {
        Some(text) => sanitize_cow(text),
        None => Cow::Owned(sanitize_control_characters(&path.to_string_lossy())),
    }
}

struct PreparedEntry<'a> {
    entry: &'a SnapshotEntry,
    relative_path: Cow<'a, str>,
    hash: Option<Cow<'a, str>>,
}

struct PreparedSkipped<'a> {
    path: Cow<'a, str>,
    reason: &'a SkipReason,
}

fn static_skip_reason(reason: &SkipReason) -> Option<&'static str> {
    match reason {
        SkipReason::ExcludedByGlob => Some("Excluded by glob pattern"),
        SkipReason::GitIgnored => Some("Ignored by .gitignore"),
        SkipReason::TooLarge => Some("File too large"),
        SkipReason::Binary => Some("Binary file"),
        SkipReason::SymlinkOutsideRoot => Some("Symlink points outside root"),
        SkipReason::IoError(_) => None,
        SkipReason::Hidden => Some("Hidden file"),
        SkipReason::InvalidEncoding => Some("Invalid UTF-8 encoding"),
        SkipReason::UnsafeArchivePath => Some("Unsafe archive path"),
        SkipReason::ArchiveLimitExceeded => Some("Archive safety limit exceeded"),
        SkipReason::OutputArtifact => Some("Snapshot output excluded"),
        SkipReason::UnsupportedEntry => Some("Unsupported archive entry"),
    }
}

fn skip_reason_cow(reason: &SkipReason) -> Cow<'_, str> {
    match reason {
        SkipReason::IoError(message) => {
            let mut out = String::with_capacity("I/O error: ".len() + message.len());
            out.push_str("I/O error: ");
            let mut scratch = String::new();
            push_sanitized(&mut out, message, &mut scratch);
            Cow::Owned(out)
        }
        _ => Cow::Borrowed(static_skip_reason(reason).unwrap_or_default()),
    }
}

fn write_skip_reason(out: &mut String, reason: &SkipReason, scratch: &mut String) {
    match reason {
        SkipReason::IoError(message) => {
            out.push_str("I/O error: ");
            push_sanitized(out, message, scratch);
        }
        _ => out.push_str(static_skip_reason(reason).unwrap_or_default()),
    }
}

/// Format a snapshot according to the output format configuration.
pub fn format_snapshot(
    entries: &[SnapshotEntry],
    config: &PackConfig,
    skipped: &[SkippedFile],
    token_estimate: Option<u64>,
    total_bytes: u64,
) -> String {
    format_snapshot_with_config(
        entries,
        &config.snapshot,
        skipped,
        token_estimate,
        total_bytes,
    )
}

/// Format a snapshot directly from a borrowed snapshot configuration.
///
/// This avoids cloning the full `SnapshotConfig` (and every entry's content)
/// when packing through the desktop IPC layer.
pub fn format_snapshot_with_config(
    entries: &[SnapshotEntry],
    snapshot_config: &SnapshotConfig,
    skipped: &[SkippedFile],
    token_estimate: Option<u64>,
    total_bytes: u64,
) -> String {
    // Sanitize metadata once and sort borrowed entries so caller order never
    // changes the byte-for-byte output; content is sanitized while streaming.
    let mut prepared_entries: Vec<PreparedEntry<'_>> = entries
        .iter()
        .map(|entry| PreparedEntry {
            entry,
            relative_path: sanitized_path_cow(&entry.relative_path),
            hash: entry.hash.as_deref().map(sanitize_cow),
        })
        .collect();
    prepared_entries.sort_by(|left, right| {
        Path::new(left.relative_path.as_ref()).cmp(Path::new(right.relative_path.as_ref()))
    });

    let mut prepared_skipped: Vec<PreparedSkipped<'_>> = skipped
        .iter()
        .map(|skip| PreparedSkipped {
            path: sanitize_cow(&skip.path),
            reason: &skip.reason,
        })
        .collect();
    prepared_skipped.sort_by(|left, right| left.path.as_ref().cmp(right.path.as_ref()));

    match &snapshot_config.output {
        OutputFormat::Markdown(opts) => format_markdown(
            &prepared_entries,
            opts,
            &prepared_skipped,
            token_estimate,
            total_bytes,
            &snapshot_config.root,
        ),
        OutputFormat::Json(opts) => format_json(
            &prepared_entries,
            opts,
            &prepared_skipped,
            token_estimate,
            total_bytes,
            &snapshot_config.root,
        ),
        OutputFormat::Text(opts) => format_text(&prepared_entries, opts, &prepared_skipped),
    }
}

/// Format as Markdown with file tree and contents.
fn format_markdown(
    entries: &[PreparedEntry<'_>],
    opts: &MarkdownOptions,
    skipped: &[PreparedSkipped<'_>],
    token_estimate: Option<u64>,
    total_bytes: u64,
    root: &Path,
) -> String {
    let content_bytes: usize = entries.iter().map(|item| item.entry.content.len()).sum();
    let skipped_bytes: usize = skipped.iter().map(|skip| skip.path.len() + 48).sum();
    let mut out = String::with_capacity(
        content_bytes
            .saturating_add(entries.len().saturating_mul(128))
            .saturating_add(skipped_bytes)
            .saturating_add(1024),
    );
    let mut scratch = String::new();

    // Header
    out.push_str("# Codebase Snapshot\n\n");
    out.push_str("**Root:** `");
    push_sanitized(&mut out, &root.to_string_lossy(), &mut scratch);
    out.push_str("`\n");
    let _ = writeln!(out, "**Files:** {}", entries.len());
    let _ = writeln!(out, "**Total Size:** {} bytes", total_bytes);
    if opts.include_token_estimate {
        if let Some(tokens) = token_estimate {
            let _ = writeln!(out, "**Estimated Tokens:** ~{}", tokens);
        }
    }
    out.push('\n');

    // File tree
    if opts.include_tree {
        out.push_str("## File Tree\n\n```\n");
        write_tree(&mut out, entries, opts.tree_max_depth);
        out.push_str("```\n\n");
    }

    // File contents
    out.push_str("## File Contents\n\n");

    for item in entries {
        let entry = item.entry;
        out.push_str("### `");
        if opts.use_relative_paths {
            out.push_str(&item.relative_path);
        } else {
            let joined = root.join(Path::new(item.relative_path.as_ref()));
            push_sanitized(&mut out, &joined.to_string_lossy(), &mut scratch);
        }
        out.push_str("`\n\n");

        // Metadata line
        out.push_str("**Size:** ");
        let _ = write!(out, "{} bytes", entry.size);
        if opts.include_token_estimate {
            if let Some(tokens) = entry.token_estimate {
                let _ = write!(out, " | **Tokens:** ~{}", tokens);
            }
        }
        if let Some(hash) = &item.hash {
            let _ = write!(out, " | **Hash:** {}", hash);
        }
        out.push_str("\n\n");

        // Content in code block
        let lang = detect_language(Path::new(item.relative_path.as_ref()));
        out.push_str("```");
        out.push_str(lang);
        out.push('\n');
        if !append_sanitized_content(&mut out, &entry.content, &mut scratch) {
            out.push('\n');
        }
        out.push_str("```\n\n");
    }

    // Skipped files
    if !skipped.is_empty() {
        out.push_str("## Skipped Files\n\n");
        out.push_str("| Path | Reason |\n");
        out.push_str("|------|--------|\n");
        for skip in skipped {
            out.push_str("| `");
            out.push_str(&skip.path);
            out.push_str("` | ");
            write_skip_reason(&mut out, skip.reason, &mut scratch);
            out.push_str(" |\n");
        }
        out.push('\n');
    }

    // Token estimation disclaimer
    if opts.include_token_estimate && token_estimate.is_some() {
        out.push_str("---\n\n");
        out.push_str("*Token estimates are rough approximations based on UTF-8 byte count (about 4 bytes per token). ");
        out.push_str("Actual token counts vary by tokenizer and model.*\n");
    }

    out
}

#[derive(Serialize)]
struct JsonFile<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<Cow<'a, str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hash: Option<&'a str>,
    path: &'a str,
    size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    token_estimate: Option<u64>,
}

#[derive(Serialize)]
struct JsonSkipped<'a> {
    path: &'a str,
    reason: Cow<'a, str>,
}

// Fields are ordered like serde_json's default sorted Map keys so serialized
// bytes remain identical to the previous Value-based formatting.
#[derive(Serialize)]
struct JsonDocument<'a> {
    file_count: usize,
    files: Vec<JsonFile<'a>>,
    root: Cow<'a, str>,
    skipped: Vec<JsonSkipped<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    token_estimate: Option<u64>,
    total_bytes: u64,
}

/// Format as JSON.
fn format_json<'a>(
    entries: &'a [PreparedEntry<'_>],
    opts: &JsonOptions,
    skipped: &'a [PreparedSkipped<'_>],
    token_estimate: Option<u64>,
    total_bytes: u64,
    root: &'a Path,
) -> String {
    let mut files = Vec::with_capacity(entries.len());
    let mut content_bytes = 0usize;

    for item in entries {
        let entry: &'a SnapshotEntry = item.entry;
        let content = if opts.include_contents {
            content_bytes = content_bytes.saturating_add(entry.content.len());
            Some(sanitize_cow(&entry.content))
        } else {
            None
        };
        let mut token_value = None;
        if opts.include_token_estimates {
            if let Some(tokens) = entry.token_estimate {
                token_value = Some(tokens);
            }
        }
        files.push(JsonFile {
            content,
            hash: item.hash.as_deref(),
            path: item.relative_path.as_ref(),
            size: entry.size,
            token_estimate: token_value,
        });
    }

    let mut skipped_arr = Vec::with_capacity(skipped.len());
    for skip in skipped {
        skipped_arr.push(JsonSkipped {
            path: skip.path.as_ref(),
            reason: skip_reason_cow(skip.reason),
        });
    }

    let document = JsonDocument {
        file_count: entries.len(),
        files,
        root: sanitized_path_cow(root),
        skipped: skipped_arr,
        token_estimate,
        total_bytes,
    };

    let capacity = content_bytes
        .saturating_add(entries.len().saturating_mul(96))
        .saturating_add(skipped.len().saturating_mul(48))
        .saturating_add(256);
    let mut out = Vec::with_capacity(capacity);
    if opts.pretty {
        serde_json::to_writer_pretty(&mut out, &document).unwrap();
    } else {
        serde_json::to_writer(&mut out, &document).unwrap();
    }
    String::from_utf8(out).expect("serde_json emits valid UTF-8")
}

/// Format as plain text.
fn format_text(
    entries: &[PreparedEntry<'_>],
    opts: &TextOptions,
    skipped: &[PreparedSkipped<'_>],
) -> String {
    let content_bytes: usize = entries.iter().map(|item| item.entry.content.len()).sum();
    let header_bytes: usize = entries
        .iter()
        .map(|item| item.relative_path.len() + 12)
        .sum();
    let separator_bytes = opts
        .separator
        .len()
        .saturating_mul(entries.len().saturating_add(1));
    let mut out = String::with_capacity(
        content_bytes
            .saturating_add(header_bytes)
            .saturating_add(separator_bytes)
            .saturating_add(skipped.len().saturating_mul(48))
            .saturating_add(256),
    );
    let mut scratch = String::new();

    for (i, item) in entries.iter().enumerate() {
        let entry = item.entry;
        if opts.include_headers {
            out.push_str("=== ");
            out.push_str(&item.relative_path);
            out.push_str(" ===\n");
        }
        if !append_sanitized_content(&mut out, &entry.content, &mut scratch) {
            out.push('\n');
        }

        if i + 1 < entries.len() {
            out.push_str(&opts.separator);
        }
    }

    if !skipped.is_empty() && opts.include_headers {
        out.push_str(&opts.separator);
        out.push_str("=== SKIPPED FILES ===\n");
        for skip in skipped {
            out.push_str(&skip.path);
            out.push_str(": ");
            write_skip_reason(&mut out, skip.reason, &mut scratch);
            out.push('\n');
        }
    }

    out
}

/// Build a tree representation of the file structure.
#[cfg(test)]
fn build_tree(entries: &[SnapshotEntry], max_depth: usize) -> String {
    let prepared: Vec<PreparedEntry<'_>> = entries
        .iter()
        .map(|entry| PreparedEntry {
            entry,
            relative_path: sanitized_path_cow(&entry.relative_path),
            hash: None,
        })
        .collect();
    let mut out = String::new();
    write_tree(&mut out, &prepared, max_depth);
    out
}

#[derive(Default)]
struct TreeNode {
    files: Vec<String>,
    dirs: std::collections::BTreeMap<String, TreeNode>,
}

fn write_tree(out: &mut String, entries: &[PreparedEntry<'_>], max_depth: usize) {
    let mut root = TreeNode::default();

    for item in entries {
        let mut current = &mut root;
        let path = Path::new(item.relative_path.as_ref());
        let components: Vec<_> = path.components().collect();

        for (i, comp) in components.iter().enumerate() {
            let name = comp.as_os_str().to_string_lossy().into_owned();

            if i == components.len() - 1 {
                // File
                current.files.push(name);
            } else {
                // Directory
                current = current
                    .dirs
                    .entry(name)
                    .or_insert_with(TreeNode::default);
            }

            // Check depth limit
            if max_depth > 0 && i >= max_depth - 1 && i < components.len() - 1 {
                // Don't go deeper
                break;
            }
        }
    }

    fn write_node(
        node: &TreeNode,
        prefix: &mut String,
        out: &mut String,
        max_depth: usize,
        current_depth: usize,
        is_last: bool,
    ) {
        let (branch, child_prefix) = if is_last {
            ("└── ", "    ")
        } else {
            ("├── ", "│   ")
        };

        // Render directories first, preserving the original branch semantics.
        let dirs: Vec<_> = node.dirs.iter().collect();
        let dir_count = dirs.len();
        let prefix_len = prefix.len();
        for (i, (name, child)) in dirs.into_iter().enumerate() {
            let is_last_dir = i + 1 == dir_count && node.files.is_empty();
            out.push_str(prefix);
            out.push_str(branch);
            out.push_str(name);
            out.push_str("/\n");
            if max_depth == 0 || current_depth < max_depth {
                prefix.push_str(child_prefix);
                write_node(
                    child,
                    prefix,
                    out,
                    max_depth,
                    current_depth + 1,
                    is_last_dir,
                );
                prefix.truncate(prefix_len);
            }
        }

        // Render files
        let file_count = node.files.len();
        for (i, file) in node.files.iter().enumerate() {
            let is_last_file = i + 1 == file_count;
            out.push_str(prefix);
            out.push_str(if is_last_file { "└── " } else { "├── " });
            out.push_str(file);
            out.push('\n');
        }
    }

    let mut prefix = String::new();
    write_node(&root, &mut prefix, out, max_depth, 0, true);
}

/// Detect language from file extension for syntax highlighting.
fn detect_language(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("rs") => "rust",
        Some("py") => "python",
        Some("js") | Some("jsx") => "javascript",
        Some("ts") | Some("tsx") => "typescript",
        Some("json") => "json",
        Some("toml") => "toml",
        Some("yaml") | Some("yml") => "yaml",
        Some("md") | Some("markdown") => "markdown",
        Some("html") | Some("htm") => "html",
        Some("css") => "css",
        Some("sh") | Some("bash") => "bash",
        Some("sql") => "sql",
        Some("go") => "go",
        Some("java") => "java",
        Some("cpp") | Some("cc") | Some("cxx") | Some("hpp") | Some("h") => "cpp",
        Some("c") => "c",
        Some("cs") => "csharp",
        Some("rb") => "ruby",
        Some("php") => "php",
        Some("swift") => "swift",
        Some("kt") | Some("kts") => "kotlin",
        Some("scala") => "scala",
        Some("clj") | Some("cljs") | Some("cljc") => "clojure",
        Some("hs") => "haskell",
        Some("ml") | Some("mli") => "ocaml",
        Some("fs") | Some("fsi") | Some("fsx") => "fsharp",
        Some("lua") => "lua",
        Some("r") => "r",
        Some("dart") => "dart",
        Some("ex") | Some("exs") => "elixir",
        Some("erl") | Some("hrl") => "erlang",
        Some("pl") | Some("pm") => "perl",
        Some("vim") => "vim",
        Some("dockerfile") => "dockerfile",
        Some("tf") | Some("tfvars") => "hcl",
        Some("proto") => "protobuf",
        Some("graphql") | Some("gql") => "graphql",
        Some("vue") => "vue",
        Some("svelte") => "svelte",
        Some("astro") => "astro",
        Some("zig") => "zig",
        Some("nim") => "nim",
        Some("cr") => "crystal",
        Some("d") => "d",
        Some("jl") => "julia",
        Some("v") | Some("vh") | Some("sv") | Some("svh") => "systemverilog",
        _ => "",
    }
}

/// Format a skip reason for display.
#[cfg(test)]
fn format_skip_reason(reason: &SkipReason) -> String {
    skip_reason_cow(reason).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_format_markdown_basic() {
        let entries = vec![
            SnapshotEntry {
                relative_path: PathBuf::from("src/main.rs"),
                content: "fn main() {\n    println!(\"Hello\");\n}".to_string(),
                size: 38,
                token_estimate: Some(10),
                hash: None,
            },
            SnapshotEntry {
                relative_path: PathBuf::from("README.md"),
                content: "# Project\n\nDescription".to_string(),
                size: 21,
                token_estimate: Some(5),
                hash: None,
            },
        ];

        let config = PackConfig::from(crate::config::SnapshotConfig::default());
        let skipped = vec![];
        let output = format_snapshot(&entries, &config, &skipped, Some(15), 59);

        assert!(output.contains("# Codebase Snapshot"));
        assert!(output.contains("src/main.rs"));
        assert!(output.contains("README.md"));
        assert!(output.contains("fn main()"));
        assert!(output.contains("rust")); // language detection
        assert!(output.contains("markdown")); // language detection
    }

    #[test]
    fn test_format_json() {
        let entries = vec![SnapshotEntry {
            relative_path: PathBuf::from("src/main.rs"),
            content: "fn main() {}".to_string(),
            size: 12,
            token_estimate: Some(3),
            hash: Some("abc123".to_string()),
        }];

        let mut config = PackConfig::from(crate::config::SnapshotConfig::default());
        config.snapshot.output =
            crate::config::OutputFormat::Json(crate::config::JsonOptions::default());

        let output = format_snapshot(&entries, &config, &[], Some(3), 12);

        let parsed: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(parsed["file_count"], 1);
        assert_eq!(parsed["files"][0]["path"], "src/main.rs");
        assert_eq!(parsed["files"][0]["content"], "fn main() {}");
        assert_eq!(parsed["files"][0]["token_estimate"], 3);
        assert_eq!(parsed["files"][0]["hash"], "abc123");
    }

    #[test]
    fn test_format_json_without_contents() {
        let entries = vec![SnapshotEntry {
            relative_path: PathBuf::from("src/main.rs"),
            content: "fn main() {}".to_string(),
            size: 12,
            token_estimate: Some(3),
            hash: None,
        }];

        let mut config = PackConfig::from(crate::config::SnapshotConfig::default());
        config.snapshot.output = crate::config::OutputFormat::Json(crate::config::JsonOptions {
            include_contents: false,
            ..Default::default()
        });

        let output = format_snapshot(&entries, &config, &[], Some(3), 12);

        let parsed: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert!(!parsed["files"][0]
            .as_object()
            .unwrap()
            .contains_key("content"));
    }

    #[test]
    fn test_format_text() {
        let entries = vec![
            SnapshotEntry {
                relative_path: PathBuf::from("src/main.rs"),
                content: "fn main() {}".to_string(),
                size: 12,
                token_estimate: None,
                hash: None,
            },
            SnapshotEntry {
                relative_path: PathBuf::from("src/lib.rs"),
                content: "pub fn lib() {}".to_string(),
                size: 15,
                token_estimate: None,
                hash: None,
            },
        ];

        let mut config = PackConfig::from(crate::config::SnapshotConfig::default());
        config.snapshot.output =
            crate::config::OutputFormat::Text(crate::config::TextOptions::default());

        let output = format_snapshot(&entries, &config, &[], None, 27);

        assert!(output.contains("=== src/main.rs ==="));
        assert!(output.contains("fn main() {}"));
        assert!(output.contains("=== src/lib.rs ==="));
        assert!(output.contains("pub fn lib() {}"));
        assert!(output.contains("\n\n")); // separator
    }

    #[test]
    fn formatting_is_deterministic_for_unsorted_inputs() {
        let first = SnapshotEntry {
            relative_path: PathBuf::from("z.rs"),
            content: "z".into(),
            size: 1,
            token_estimate: None,
            hash: None,
        };
        let second = SnapshotEntry {
            relative_path: PathBuf::from("a.rs"),
            content: "a".into(),
            size: 1,
            token_estimate: None,
            hash: None,
        };
        let config = PackConfig::from(crate::config::SnapshotConfig::default());

        let forward = format_snapshot(&[first.clone(), second.clone()], &config, &[], None, 2);
        let reverse = format_snapshot(&[second, first], &config, &[], None, 2);
        assert_eq!(forward, reverse);
        assert!(forward.find("a.rs").unwrap() < forward.find("z.rs").unwrap());
    }

    #[test]
    fn test_build_tree() {
        let entries = vec![
            SnapshotEntry {
                relative_path: PathBuf::from("src/main.rs"),
                content: String::new(),
                size: 0,
                token_estimate: None,
                hash: None,
            },
            SnapshotEntry {
                relative_path: PathBuf::from("src/lib.rs"),
                content: String::new(),
                size: 0,
                token_estimate: None,
                hash: None,
            },
            SnapshotEntry {
                relative_path: PathBuf::from("tests/integration.rs"),
                content: String::new(),
                size: 0,
                token_estimate: None,
                hash: None,
            },
            SnapshotEntry {
                relative_path: PathBuf::from("Cargo.toml"),
                content: String::new(),
                size: 0,
                token_estimate: None,
                hash: None,
            },
        ];

        let tree = build_tree(&entries, 0);
        assert!(tree.contains("Cargo.toml"));
        assert!(tree.contains("src/"));
        assert!(tree.contains("main.rs"));
        assert!(tree.contains("lib.rs"));
        assert!(tree.contains("tests/"));
        assert!(tree.contains("integration.rs"));
    }

    #[test]
    fn test_build_tree_max_depth() {
        let entries = vec![SnapshotEntry {
            relative_path: PathBuf::from("a/b/c/d/file.rs"),
            content: String::new(),
            size: 0,
            token_estimate: None,
            hash: None,
        }];

        let tree = build_tree(&entries, 2);
        assert!(tree.contains("a/"));
        assert!(tree.contains("b/"));
        // Should not show c/ or d/ or file.rs at depth 2
    }

    #[test]
    fn test_detect_language() {
        assert_eq!(detect_language(Path::new("test.rs")), "rust");
        assert_eq!(detect_language(Path::new("test.py")), "python");
        assert_eq!(detect_language(Path::new("test.js")), "javascript");
        assert_eq!(detect_language(Path::new("test.tsx")), "typescript");
        assert_eq!(detect_language(Path::new("test.json")), "json");
        assert_eq!(detect_language(Path::new("test.toml")), "toml");
        assert_eq!(detect_language(Path::new("test.md")), "markdown");
        assert_eq!(detect_language(Path::new("test.unknown")), "");
    }

    #[test]
    fn test_format_skip_reason() {
        assert_eq!(
            format_skip_reason(&SkipReason::ExcludedByGlob),
            "Excluded by glob pattern"
        );
        assert_eq!(
            format_skip_reason(&SkipReason::GitIgnored),
            "Ignored by .gitignore"
        );
        assert_eq!(format_skip_reason(&SkipReason::TooLarge), "File too large");
        assert_eq!(format_skip_reason(&SkipReason::Binary), "Binary file");
        assert_eq!(
            format_skip_reason(&SkipReason::SymlinkOutsideRoot),
            "Symlink points outside root"
        );
        assert_eq!(
            format_skip_reason(&SkipReason::IoError("test".to_string())),
            "I/O error: test"
        );
        assert_eq!(format_skip_reason(&SkipReason::Hidden), "Hidden file");
        assert_eq!(
            format_skip_reason(&SkipReason::InvalidEncoding),
            "Invalid UTF-8 encoding"
        );
        assert_eq!(
            format_skip_reason(&SkipReason::UnsafeArchivePath),
            "Unsafe archive path"
        );
        assert_eq!(
            format_skip_reason(&SkipReason::ArchiveLimitExceeded),
            "Archive safety limit exceeded"
        );
        assert_eq!(
            format_skip_reason(&SkipReason::OutputArtifact),
            "Snapshot output excluded"
        );
        assert_eq!(
            format_skip_reason(&SkipReason::UnsupportedEntry),
            "Unsupported archive entry"
        );
    }

    #[test]
    fn sanitization_removes_control_characters_from_formatted_output() {
        assert_eq!(
            sanitize_control_characters("a\r\nb\rc\td\u{0000}e\u{001b}[31mf\u{007f}g"),
            "a\nb\nc\td\u{FFFD}e\u{FFFD}[31mf\u{FFFD}g"
        );

        let entries = vec![SnapshotEntry {
            relative_path: PathBuf::from("src/evil\u{0007}.rs"),
            content: "fn main() {\u{0000}\u{001b}[31mred\u{001b}[0m}\r\n".to_string(),
            size: 20,
            token_estimate: None,
            hash: None,
        }];
        let skipped = vec![SkippedFile {
            path: "bad\u{0008}.txt".to_string(),
            reason: SkipReason::IoError("broken\u{001b} stream".to_string()),
        }];
        let config = PackConfig::from(crate::config::SnapshotConfig::default());
        let output = format_snapshot(&entries, &config, &skipped, None, 20);

        assert!(output.contains('\u{FFFD}'));
        assert!(output.contains("red"));
        assert!(!output.contains('\u{0000}'));
        assert!(!output.contains('\u{001b}'));
        assert!(!output.contains('\u{0007}'));
        assert!(!output.contains('\u{0008}'));
        assert!(!output.contains('\u{007f}'));

        let mut json_config = PackConfig::from(crate::config::SnapshotConfig::default());
        json_config.snapshot.output = crate::config::OutputFormat::Json(
            crate::config::JsonOptions::default(),
        );
        let json_output = format_snapshot(&entries, &json_config, &skipped, None, 20);
        let parsed: serde_json::Value = serde_json::from_str(&json_output).unwrap();
        assert!(parsed["files"][0]["content"]
            .as_str()
            .unwrap()
            .contains('\u{FFFD}'));
        assert!(!json_output.contains('\u{001b}'));
    }
}
