//! Per-user Windows Explorer context-menu registration helpers.
//!
//! All registry entries live under `HKCU\Software\Classes`, so installation and
//! removal require no administrator privileges and no background service.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::CliResult;

/// Label shown in the Explorer right-click menu.
pub const MENU_LABEL: &str = "Snapshot codebase";

/// Registry keys (full paths including the `HKCU` hive) owned by Capple.
pub const CONTEXT_MENU_KEYS: &[&str] = &[
    r"HKCU\Software\Classes\Directory\shell\Capple",
    r"HKCU\Software\Classes\SystemFileAssociations\.zip\shell\Capple",
    r"HKCU\Software\Classes\SystemFileAssociations\.rar\shell\Capple",
];

/// A single context-menu registration plan entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenuEntry {
    /// Registry key including the `HKCU` hive.
    pub registry_key: String,
    /// Menu display label.
    pub label: String,
    /// Icon location value, e.g. `"C:\path\icon.ico"` or `"C:\path\app.exe",0`.
    pub icon: Option<String>,
    /// Shell command value, e.g. `"C:\path\capple-cli.exe" "%1"`.
    pub command: String,
}

/// Returns the exact registry keys installed for the context menu.
pub fn registry_keys() -> Vec<String> {
    CONTEXT_MENU_KEYS
        .iter()
        .map(|key| (*key).to_string())
        .collect()
}

/// Builds the shell command that invokes `executable` for `%1`.
pub fn command_value(executable: &Path) -> String {
    format!("\"{}\" \"%1\"", executable.display())
}

/// Formats a registry `Icon` value.
pub fn format_icon_value(icon: &Path) -> String {
    let path = icon.display().to_string();
    if path.to_ascii_lowercase().ends_with(".ico") {
        format!("\"{path}\"")
    } else {
        format!("\"{path}\",0")
    }
}

/// Builds the full set of registry entries for the current executable/icon.
pub fn build_context_menu_entries(executable: &Path, icon: Option<&Path>) -> Vec<ContextMenuEntry> {
    let icon_value = icon.map(format_icon_value);
    let command = command_value(executable);
    registry_keys()
        .into_iter()
        .map(|registry_key| ContextMenuEntry {
            registry_key,
            label: MENU_LABEL.to_string(),
            icon: icon_value.clone(),
            command: command.clone(),
        })
        .collect()
}

/// Resolve the icon to register. Prefers an explicit path, then icons shipped
/// next to the CLI binary, then the repository icon (verified at runtime).
pub fn resolve_icon_path(explicit: Option<&Path>, executable: &Path) -> CliResult<PathBuf> {
    if let Some(path) = explicit {
        let absolute = std::path::absolute(path).map_err(|error| {
            format!("Could not resolve icon path '{}': {error}", path.display())
        })?;
        if !absolute.is_file() {
            return Err(format!("Icon file not found: '{}'", absolute.display()));
        }
        return Ok(absolute);
    }

    let exe_dir = executable.parent().unwrap_or_else(|| Path::new("."));
    let mut candidates = vec![
        exe_dir.join("icon.ico"),
        exe_dir.join("icons").join("icon.ico"),
        exe_dir.join("icons").join("windows").join("icon.ico"),
        exe_dir
            .join("..")
            .join("src-tauri")
            .join("icons")
            .join("icon.ico"),
    ];
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("src-tauri")
            .join("icons")
            .join("icon.ico"),
    );

    for candidate in candidates {
        if candidate.is_file() {
            return Ok(std::path::absolute(&candidate).unwrap_or(candidate));
        }
    }

    // Fall back to the executable's own icon resource (index 0).
    Ok(executable.to_path_buf())
}

/// Resolve the executable path to store in the shell command.
pub fn resolve_executable_path(explicit: Option<&Path>) -> CliResult<PathBuf> {
    match explicit {
        Some(path) => {
            let absolute = std::path::absolute(path).map_err(|error| {
                format!(
                    "Could not resolve executable path '{}': {error}",
                    path.display()
                )
            })?;
            if !absolute.is_file() {
                return Err(format!("Executable not found: '{}'", absolute.display()));
            }
            Ok(absolute)
        }
        None => {
            let current = std::env::current_exe().map_err(|error| {
                format!("Could not determine the capple-cli executable path: {error}")
            })?;
            Ok(std::path::absolute(&current).unwrap_or(current))
        }
    }
}

/// Install the per-user context-menu entries (Windows only, no admin needed).
pub fn install_context_menu(executable: &Path, icon: &Path) -> CliResult<()> {
    #[cfg(not(windows))]
    {
        let _ = (executable, icon);
        Err("Windows Explorer context-menu integration is only available on Windows.".to_string())
    }

    #[cfg(windows)]
    {
        let entries = build_context_menu_entries(executable, Some(icon));
        for entry in &entries {
            reg_add_string(&entry.registry_key, None, &entry.label)?;
            if let Some(icon_value) = &entry.icon {
                reg_add_string(&entry.registry_key, Some("Icon"), icon_value)?;
            }
            let command_key = format!("{}\\command", entry.registry_key);
            reg_add_string(&command_key, None, &entry.command)?;
        }
        Ok(())
    }
}

/// Remove every Capple context-menu registry key (Windows only).
pub fn uninstall_context_menu() -> CliResult<()> {
    #[cfg(not(windows))]
    {
        Err("Windows Explorer context-menu integration is only available on Windows.".to_string())
    }

    #[cfg(windows)]
    {
        for key in registry_keys() {
            if reg_key_exists(&key)? {
                reg_delete_key(&key)?;
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn reg_add_string(key: &str, value_name: Option<&str>, value: &str) -> CliResult<()> {
    use std::process::Command;

    let mut command = Command::new("reg");
    command.arg("add").arg(key);
    match value_name {
        Some(name) => {
            command.arg("/v").arg(name);
        }
        None => {
            command.arg("/ve");
        }
    }
    command.arg("/d").arg(value).arg("/f");
    let output = command
        .output()
        .map_err(|error| format!("Failed to run reg.exe: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Could not update registry key '{}': {}",
            key,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

#[cfg(windows)]
fn reg_key_exists(key: &str) -> CliResult<bool> {
    use std::process::Command;

    let output = Command::new("reg")
        .args(["query", key])
        .output()
        .map_err(|error| format!("Failed to run reg.exe: {error}"))?;
    Ok(output.status.success())
}

#[cfg(windows)]
fn reg_delete_key(key: &str) -> CliResult<()> {
    use std::process::Command;

    let output = Command::new("reg")
        .args(["delete", key, "/f"])
        .output()
        .map_err(|error| format!("Failed to run reg.exe: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Could not remove registry key '{}': {}",
            key,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// Helper used by CLI parsing for `--icon`/`--exe` style arguments.
pub fn path_arg(raw: &OsStr) -> PathBuf {
    crate::normalize_path_arg(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_keys_cover_folders_zip_and_rar() {
        let keys = registry_keys();
        assert_eq!(keys.len(), 3);
        assert_eq!(keys[0], r"HKCU\Software\Classes\Directory\shell\Capple");
        assert_eq!(
            keys[1],
            r"HKCU\Software\Classes\SystemFileAssociations\.zip\shell\Capple"
        );
        assert_eq!(
            keys[2],
            r"HKCU\Software\Classes\SystemFileAssociations\.rar\shell\Capple"
        );
    }

    #[test]
    fn context_menu_plan_quotes_paths_and_sets_label() {
        let exe = Path::new(r"C:\Program Files\Capple\capple-cli.exe");
        let icon = Path::new(r"C:\Program Files\Capple\icons\icon.ico");
        let entries = build_context_menu_entries(exe, Some(icon));
        assert_eq!(entries.len(), 3);
        for entry in &entries {
            assert_eq!(entry.label, "Snapshot codebase");
            assert_eq!(
                entry.command,
                r#""C:\Program Files\Capple\capple-cli.exe" "%1""#
            );
            assert_eq!(
                entry.icon.as_deref(),
                Some(r#""C:\Program Files\Capple\icons\icon.ico""#)
            );
        }
    }

    #[test]
    fn icon_values_include_index_for_executables() {
        assert_eq!(
            format_icon_value(Path::new(r"C:\Apps\Capple\capple-cli.exe")),
            r#""C:\Apps\Capple\capple-cli.exe",0"#
        );
        assert_eq!(
            format_icon_value(Path::new(r"C:\Apps\Capple\icon.ICO")),
            r#""C:\Apps\Capple\icon.ICO""#
        );
    }

    #[test]
    fn explicit_icon_must_exist() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.ico");
        let err = resolve_icon_path(Some(&missing), Path::new("capple-cli.exe")).unwrap_err();
        assert!(err.contains("Icon file not found"));
    }

    #[test]
    fn resolves_repo_icon_from_manifest_when_present() {
        let repo_icon = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("src-tauri")
            .join("icons")
            .join("icon.ico");
        assert!(
            repo_icon.is_file(),
            "expected repo icon at {}",
            repo_icon.display()
        );
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("capple-cli.exe");
        let resolved = resolve_icon_path(None, &exe).unwrap();
        assert_eq!(
            resolved.file_name().and_then(|name| name.to_str()),
            Some("icon.ico")
        );
    }
}
