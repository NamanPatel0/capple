#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::Write;

fn main() {
    match capple_cli::run_with_args(std::env::args_os().skip(1)) {
        Ok(message) => {
            if !message.is_empty() {
                // Explorer launches the release binary as a GUI-subsystem process
                // with no attached console; never panic if stdout is unavailable.
                let _ = writeln!(std::io::stdout(), "{message}");
                let _ = std::io::stdout().flush();
            }
        }
        Err(error) => {
            let line = format!("Capple: {error}");
            let _ = writeln!(std::io::stderr(), "{line}");
            let _ = std::io::stderr().flush();
            // Best-effort minimal log for Explorer launches where stderr is not
            // visible. Logging must never block or open a window.
            let _ = capple_cli::log_cli_error(&line);
            std::process::exit(1);
        }
    }
}
