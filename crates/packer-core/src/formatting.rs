//! Deterministic snapshot formatting for various output formats.

use std::path::{Path, PathBuf};

use crate::config::{
    JsonOptions, MarkdownOptions, OutputFormat, PackConfig, SkipReason, SkippedFile, TextOptions,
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

/// Sanitize control characters for formatted snapshot output.
///
/// Normalizes CRLF and lone CR to LF, preserves tabs and newlines, and replaces
/// every other control character (including terminal escape/CSV control bytes)
/// and bidi formatting override with U+FFFD.
pub fn sanitize_control_characters(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else if ch == '\n' || ch == '\t' {
            out.push(ch);
        } else if ch.is_control()
            || matches!(
                ch,
                '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
            )
        {
            out.push('\u{FFFD}');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Format a snapshot according to the output format configuration.
pub fn format_snapshot(
    entries: &[SnapshotEntry],
    config: &PackConfig,
    skipped: &[SkippedFile],
    token_estimate: Option<u64>,
    total_bytes: u64,
) -> String {
    // Sanitize before formatting so every output format emits safe text.
    let mut entries = entries.to_vec();
    for entry in &mut entries {
        entry.content = sanitize_control_characters(&entry.content);
        let path_text = entry.relative_path.to_string_lossy().into_owned();
        let sanitized_path = sanitize_control_characters(&path_text);
        if sanitized_path != path_text {
            entry.relative_path = PathBuf::from(sanitized_path);
        }
        if let Some(hash) = &mut entry.hash {
            *hash = sanitize_control_characters(hash);
        }
    }
    // Normalize input order at the formatting boundary so callers receive the same
    // byte-for-byte output even if traversal or upstream code supplied another order.
    entries.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    let mut skipped = skipped.to_vec();
    for skip in &mut skipped {
        skip.path = sanitize_control_characters(&skip.path);
        if let SkipReason::IoError(message) = &mut skip.reason {
            *message = sanitize_control_characters(message);
        }
    }
    skipped.sort_by(|left, right| left.path.cmp(&right.path));

    match &config.snapshot.output {
        OutputFormat::Markdown(opts) => format_markdown(
            &entries,
            opts,
            &skipped,
            token_estimate,
            total_bytes,
            &config.snapshot.root,
        ),
        OutputFormat::Json(opts) => format_json(
            &entries,
            opts,
            &skipped,
            token_estimate,
            total_bytes,
            &config.snapshot.root,
        ),
        OutputFormat::Text(opts) => format_text(&entries, opts, &skipped),
    }
}

/// Format as Markdown with file tree and contents.
fn format_markdown(
    entries: &[SnapshotEntry],
    opts: &MarkdownOptions,
    skipped: &[SkippedFile],
    token_estimate: Option<u64>,
    total_bytes: u64,
    root: &Path,
) -> String {
    let mut out = String::new();

    // Header
    out.push_str("# Codebase Snapshot\n\n");
    out.push_str(&format!(
        "**Root:** `{}`\n",
        sanitize_control_characters(&root.display().to_string())
    ));
    out.push_str(&format!("**Files:** {}\n", entries.len()));
    out.push_str(&format!("**Total Size:** {} bytes\n", total_bytes));
    if opts.include_token_estimate {
        if let Some(tokens) = token_estimate {
            out.push_str(&format!("**Estimated Tokens:** ~{}\n", tokens));
        }
    }
    out.push('\n');

    // File tree
    if opts.include_tree {
        out.push_str("## File Tree\n\n");
        out.push_str("```\n");
        out.push_str(&build_tree(entries, opts.tree_max_depth));
        out.push_str("```\n\n");
    }

    // File contents
    out.push_str("## File Contents\n\n");

    for entry in entries {
        let display_path = if opts.use_relative_paths {
            sanitize_control_characters(&entry.relative_path.to_string_lossy())
        } else {
            sanitize_control_characters(&root.join(&entry.relative_path).display().to_string())
        };

        out.push_str(&format!("### `{}`\n\n", display_path));

        // Metadata line
        let mut meta = vec![format!("**Size:** {} bytes", entry.size)];
        if opts.include_token_estimate {
            if let Some(tokens) = entry.token_estimate {
                meta.push(format!("**Tokens:** ~{}", tokens));
            }
        }
        if let Some(ref hash) = entry.hash {
            meta.push(format!("**Hash:** {}", hash));
        }
        out.push_str(&format!("{}\n\n", meta.join(" | ")));

        // Content in code block
        let lang = detect_language(&entry.relative_path);
        out.push_str(&format!("```{}\n", lang));
        out.push_str(&entry.content);
        if !entry.content.ends_with('\n') {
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
            out.push_str(&format!(
                "| `{}` | {} |\n",
                skip.path,
                sanitize_control_characters(&format_skip_reason(&skip.reason))
            ));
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

/// Format as JSON.
fn format_json(
    entries: &[SnapshotEntry],
    opts: &JsonOptions,
    skipped: &[SkippedFile],
    token_estimate: Option<u64>,
    total_bytes: u64,
    root: &Path,
) -> String {
    use serde_json::{Map, Value};

    let mut files = Vec::new();

    for entry in entries {
        let mut file_obj = Map::new();
        file_obj.insert(
            "path".to_string(),
            Value::String(entry.relative_path.to_string_lossy().to_string()),
        );
        file_obj.insert("size".to_string(), Value::Number(entry.size.into()));

        if opts.include_contents {
            file_obj.insert("content".to_string(), Value::String(entry.content.clone()));
        }

        if opts.include_token_estimates {
            if let Some(tokens) = entry.token_estimate {
                file_obj.insert("token_estimate".to_string(), Value::Number(tokens.into()));
            }
        }

        if let Some(ref hash) = entry.hash {
            file_obj.insert("hash".to_string(), Value::String(hash.clone()));
        }

        files.push(Value::Object(file_obj));
    }

    let mut skipped_arr = Vec::new();
    for skip in skipped {
        let mut skip_obj = Map::new();
        skip_obj.insert("path".to_string(), Value::String(skip.path.clone()));
        skip_obj.insert(
            "reason".to_string(),
            Value::String(sanitize_control_characters(&format_skip_reason(
                &skip.reason,
            ))),
        );
        skipped_arr.push(Value::Object(skip_obj));
    }

    let mut root_obj = Map::new();
    root_obj.insert(
        "root".to_string(),
        Value::String(sanitize_control_characters(&root.to_string_lossy())),
    );
    root_obj.insert(
        "file_count".to_string(),
        Value::Number(entries.len().into()),
    );
    root_obj.insert("total_bytes".to_string(), Value::Number(total_bytes.into()));
    if let Some(tokens) = token_estimate {
        root_obj.insert("token_estimate".to_string(), Value::Number(tokens.into()));
    }
    root_obj.insert("files".to_string(), Value::Array(files));
    root_obj.insert("skipped".to_string(), Value::Array(skipped_arr));

    let value = Value::Object(root_obj);

    if opts.pretty {
        serde_json::to_string_pretty(&value).unwrap()
    } else {
        serde_json::to_string(&value).unwrap()
    }
}

/// Format as plain text.
fn format_text(entries: &[SnapshotEntry], opts: &TextOptions, skipped: &[SkippedFile]) -> String {
    let mut out = String::new();

    for (i, entry) in entries.iter().enumerate() {
        if opts.include_headers {
            out.push_str(&format!(
                "=== {} ===\n",
                sanitize_control_characters(&entry.relative_path.to_string_lossy())
            ));
        }
        out.push_str(&entry.content);
        if !entry.content.ends_with('\n') {
            out.push('\n');
        }

        if i < entries.len() - 1 {
            out.push_str(&opts.separator);
        }
    }

    if !skipped.is_empty() && opts.include_headers {
        out.push_str(&opts.separator);
        out.push_str("=== SKIPPED FILES ===\n");
        for skip in skipped {
            out.push_str(&format!(
                "{}: {}\n",
                skip.path,
                sanitize_control_characters(&format_skip_reason(&skip.reason))
            ));
        }
    }

    out
}

/// Build a tree representation of the file structure.
fn build_tree(entries: &[SnapshotEntry], max_depth: usize) -> String {
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Node {
        files: Vec<String>,
        dirs: BTreeMap<String, Node>,
    }

    let mut root = Node::default();

    for entry in entries {
        let mut current = &mut root;
        let components: Vec<_> = entry.relative_path.components().collect();

        for (i, comp) in components.iter().enumerate() {
            let name = comp.as_os_str().to_string_lossy().to_string();

            if i == components.len() - 1 {
                // File
                current.files.push(name);
            } else {
                // Directory
                current = current.dirs.entry(name).or_default();
            }

            // Check depth limit
            if max_depth > 0 && i >= max_depth - 1 && i < components.len() - 1 {
                // Don't go deeper
                break;
            }
        }
    }

    fn render_node(
        node: &Node,
        prefix: &str,
        is_last: bool,
        max_depth: usize,
        current_depth: usize,
    ) -> String {
        let mut out = String::new();
        let (branch, child_prefix) = if is_last {
            ("└── ", "    ")
        } else {
            ("├── ", "│   ")
        };

        // Render directories first
        let dirs: Vec<_> = node.dirs.iter().collect();
        for (i, (name, child)) in dirs.iter().enumerate() {
            let is_last_dir = i == dirs.len() - 1 && node.files.is_empty();
            out.push_str(&format!("{}{}{}/\n", prefix, branch, name));
            if max_depth == 0 || current_depth < max_depth {
                out.push_str(&render_node(
                    child,
                    &format!("{}{}", prefix, child_prefix),
                    is_last_dir,
                    max_depth,
                    current_depth + 1,
                ));
            }
        }

        // Render files
        for (i, file) in node.files.iter().enumerate() {
            let is_last_file = i == node.files.len() - 1;
            let (branch, _) = if is_last_file {
                ("└── ", "    ")
            } else {
                ("├── ", "│   ")
            };
            out.push_str(&format!("{}{}{}\n", prefix, branch, file));
        }

        out
    }

    render_node(&root, "", true, max_depth, 0)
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
fn format_skip_reason(reason: &SkipReason) -> String {
    match reason {
        SkipReason::ExcludedByGlob => "Excluded by glob pattern".to_string(),
        SkipReason::GitIgnored => "Ignored by .gitignore".to_string(),
        SkipReason::TooLarge => "File too large".to_string(),
        SkipReason::Binary => "Binary file".to_string(),
        SkipReason::SymlinkOutsideRoot => "Symlink points outside root".to_string(),
        SkipReason::IoError(msg) => format!("I/O error: {}", msg),
        SkipReason::Hidden => "Hidden file".to_string(),
        SkipReason::InvalidEncoding => "Invalid UTF-8 encoding".to_string(),
        SkipReason::UnsafeArchivePath => "Unsafe archive path".to_string(),
        SkipReason::ArchiveLimitExceeded => "Archive safety limit exceeded".to_string(),
        SkipReason::OutputArtifact => "Snapshot output excluded".to_string(),
        SkipReason::UnsupportedEntry => "Unsupported archive entry".to_string(),
    }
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
