use std::fs;
use std::path::PathBuf;

use packer_core::{
    collect_files_with_skips, estimate_snapshot_tokens, estimate_tokens, format_snapshot,
    JsonOptions, MarkdownOptions, OutputFormat, PackConfig, SkipReason, SkippedFile,
    SnapshotConfig, SnapshotEntry, TextOptions,
};
use serde::{Deserialize, Serialize};

#[tauri::command]
fn ping() -> String {
    packer_core::ping().to_string()
}

/// Snapshot options accepted by the frontend. Defaults preserve the core's safe,
/// offline behavior: respect ignore files and never follow symlinks.
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SnapshotRequest {
    root: String,
    include_globs: Vec<String>,
    exclude_globs: Vec<String>,
    respect_gitignore: bool,
    max_file_size: u64,
    format: String,
    include_tree: bool,
    tree_max_depth: usize,
    include_token_estimate: bool,
    json_include_contents: bool,
    json_pretty: bool,
    text_separator: String,
    text_include_headers: bool,
}

impl Default for SnapshotRequest {
    fn default() -> Self {
        Self {
            root: String::new(),
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            respect_gitignore: true,
            max_file_size: 10 * 1024 * 1024,
            format: "markdown".to_string(),
            include_tree: true,
            tree_max_depth: 0,
            include_token_estimate: true,
            json_include_contents: true,
            json_pretty: true,
            text_separator: "\n\n".to_string(),
            text_include_headers: true,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotFilePreview {
    path: String,
    size: u64,
    estimated_tokens: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotPreview {
    root: String,
    files: Vec<SnapshotFilePreview>,
    file_count: usize,
    total_bytes: u64,
    estimated_tokens: u64,
    skipped_files: Vec<SkippedFile>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotResponse {
    content: String,
    token_estimate: u64,
    file_count: usize,
    total_bytes: u64,
    skipped_files: Vec<SkippedFile>,
    root: String,
}

struct PreparedSnapshot {
    config: SnapshotConfig,
    entries: Vec<SnapshotEntry>,
    skipped_files: Vec<SkippedFile>,
    total_bytes: u64,
    estimated_tokens: u64,
}

fn prepare_snapshot(request: SnapshotRequest) -> Result<PreparedSnapshot, String> {
    let root = request.root.trim();
    if root.is_empty() {
        return Err("Choose a snapshot root directory first.".to_string());
    }

    let output = match request.format.to_lowercase().as_str() {
        "markdown" | "md" => OutputFormat::Markdown(MarkdownOptions {
            include_tree: request.include_tree,
            include_token_estimate: request.include_token_estimate,
            tree_max_depth: request.tree_max_depth,
            use_relative_paths: true,
        }),
        "json" => OutputFormat::Json(JsonOptions {
            include_contents: request.json_include_contents,
            include_token_estimates: request.include_token_estimate,
            pretty: request.json_pretty,
        }),
        "text" => OutputFormat::Text(TextOptions {
            separator: request.text_separator,
            include_headers: request.text_include_headers,
        }),
        other => return Err(format!("Unsupported snapshot format: {other}")),
    };

    let config = SnapshotConfig {
        root: PathBuf::from(root),
        include_globs: request.include_globs,
        exclude_globs: request.exclude_globs,
        respect_gitignore: request.respect_gitignore,
        max_file_size: request.max_file_size,
        follow_symlinks: false,
        output,
    };

    let (files, mut skipped) =
        collect_files_with_skips(&config).map_err(|error| error.to_string())?;
    let mut entries = Vec::with_capacity(files.len());
    let mut total_bytes = 0u64;

    for file in files {
        match fs::read_to_string(&file.absolute_path) {
            Ok(content) => {
                total_bytes = total_bytes.saturating_add(file.size);
                entries.push(SnapshotEntry {
                    relative_path: file.relative_path,
                    token_estimate: Some(estimate_tokens(&content)),
                    content,
                    size: file.size,
                    hash: None,
                });
            }
            Err(error) => skipped.push((
                file.relative_path,
                SkipReason::IoError(error.to_string()),
            )),
        }
    }

    entries.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    skipped.sort_by(|left, right| left.0.cmp(&right.0));
    let skipped_files = skipped
        .into_iter()
        .map(|(path, reason)| SkippedFile {
            path: path.to_string_lossy().replace('\\', "/"),
            reason,
        })
        .collect();
    let estimated_tokens = estimate_snapshot_tokens(&entries, &config.output).total;

    Ok(PreparedSnapshot {
        config,
        entries,
        skipped_files,
        total_bytes,
        estimated_tokens,
    })
}

#[tauri::command]
fn preview_snapshot(request: SnapshotRequest) -> Result<SnapshotPreview, String> {
    let snapshot = prepare_snapshot(request)?;
    let files = snapshot
        .entries
        .iter()
        .map(|entry| SnapshotFilePreview {
            path: entry.relative_path.to_string_lossy().replace('\\', "/"),
            size: entry.size,
            estimated_tokens: entry
                .token_estimate
                .unwrap_or_else(|| estimate_tokens(&entry.content)),
        })
        .collect();

    Ok(SnapshotPreview {
        root: snapshot.config.root.to_string_lossy().into_owned(),
        file_count: snapshot.entries.len(),
        total_bytes: snapshot.total_bytes,
        estimated_tokens: snapshot.estimated_tokens,
        files,
        skipped_files: snapshot.skipped_files,
    })
}

#[tauri::command]
fn pack_snapshot(request: SnapshotRequest) -> Result<SnapshotResponse, String> {
    let snapshot = prepare_snapshot(request)?;
    let content = format_snapshot(
        &snapshot.entries,
        &PackConfig::from(snapshot.config.clone()),
        &snapshot.skipped_files,
        Some(snapshot.estimated_tokens),
        snapshot.total_bytes,
    );

    Ok(SnapshotResponse {
        content,
        token_estimate: snapshot.estimated_tokens,
        file_count: snapshot.entries.len(),
        total_bytes: snapshot.total_bytes,
        skipped_files: snapshot.skipped_files,
        root: snapshot.config.root.to_string_lossy().into_owned(),
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            ping,
            preview_snapshot,
            pack_snapshot
        ])
        .run(tauri::generate_context!())
        .expect("error while running Capple");
}
