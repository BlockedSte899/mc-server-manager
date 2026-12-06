//! Deprecated ZincMC entry point; only executes the adjacent BrassMC binary.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use std::process::Command;

fn main() {
    let result: Result<std::process::ExitStatus, String> = std::env::current_exe()
        .map_err(|e| e.to_string())
        .and_then(|current| {
            let parent = current.parent().ok_or("Missing executable directory")?;
            let mut command = Command::new(parent.join(if cfg!(windows) {
                "brassmc.exe"
            } else {
                "brassmc"
            }));
            command.args(std::env::args_os().skip(1));
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                Err(format!("Cannot launch BrassMC: {}", command.exec()))
            }
            #[cfg(not(unix))]
            {
                command.status().map_err(|e| e.to_string())
            }
        });
    match result {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
