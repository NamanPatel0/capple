use std::fs;
use std::io::Write;
use std::process::Command;

use tempfile::tempdir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_capple-cli")
}

fn write_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
    let file = fs::File::create(path).unwrap();
    let mut writer = ZipWriter::new(file);
    for (name, content) in entries {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file(*name, options).unwrap();
        writer.write_all(content).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn binary_snapshots_folder_with_spaces_unicode_and_literal_quotes() {
    let dir = tempdir().unwrap();
    let folder = dir.path().join("My Café Project");
    fs::create_dir_all(folder.join("src")).unwrap();
    fs::write(
        folder.join("src").join("main.rs"),
        "fn main() { println!(\"héllo\"); }\n",
    )
    .unwrap();

    let quoted = format!("\"{}\"", folder.display());
    let output = Command::new(binary()).arg(quoted).output().unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let expected = dir.path().join("My Café Project.md");
    let content = fs::read_to_string(&expected).unwrap();
    assert!(content.contains("src/main.rs") || content.contains("src\\main.rs"));
    assert!(content.contains("héllo"));
    assert!(!folder.join("My Café Project.md").exists());
}

#[test]
fn binary_snapshots_zip_with_path_sanitization_and_output_exclusion() {
    let dir = tempdir().unwrap();
    let zip_path = dir.path().join("Release Bundle.zip");
    write_zip(
        &zip_path,
        &[
            ("src/main.rs", b"fn main() {}\n"),
            ("../escape.txt", b"secret"),
            ("capple-output.md", b"OLD ZIP SNAPSHOT"),
            ("binary.bin", b"prefix\0suffix"),
        ],
    );

    let output = Command::new(binary()).arg(&zip_path).output().unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let expected = dir.path().join("Release Bundle.md");
    let content = fs::read_to_string(&expected).unwrap();
    assert!(content.contains("src/main.rs") || content.contains("src\\main.rs"));
    assert!(content.contains("fn main() {}"));
    assert!(content.contains("Unsafe archive path"));
    assert!(content.contains("Snapshot output excluded"));
    assert!(content.contains("Binary file"));
    assert!(!content.contains("secret"));
    assert!(!content.contains("OLD ZIP SNAPSHOT"));
}

#[test]
fn binary_rar_error_goes_to_stderr_and_log_without_empty_output() {
    let dir = tempdir().unwrap();
    let rar_path = dir.path().join("project.rar");
    fs::write(&rar_path, b"corrupt rar bytes").unwrap();
    let log_path = dir.path().join("logs").join("capple-cli.log");

    let output = Command::new(binary())
        .arg(&rar_path)
        .env("CAPPLE_CLI_LOG", &log_path)
        .output()
        .unwrap();
    assert!(!output.status.success());

    let stderr = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
    assert!(stderr.contains("rar"));
    assert!(stderr.contains("not supported"));
    assert!(!dir.path().join("project.md").exists());

    let log = fs::read_to_string(&log_path).unwrap();
    let log_lower = log.to_lowercase();
    assert!(log_lower.contains("rar"));
    assert!(log_lower.contains("not supported"));
}

#[test]
fn binary_rejects_unknown_file_type_without_creating_output() {
    let dir = tempdir().unwrap();
    let text = dir.path().join("notes.txt");
    fs::write(&text, b"hello").unwrap();

    let output = Command::new(binary()).arg(&text).output().unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Unsupported source file format"));
    assert!(!dir.path().join("notes.md").exists());
}
