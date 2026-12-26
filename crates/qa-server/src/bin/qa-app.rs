//! The double-click launcher (docs/specs/windows-installer.md, criteria 1): runs `qa app` with no
//! console window and shows its error in a message box if it fails.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

fn main() -> ExitCode {
    let qa = std::env::current_exe().map_or_else(
        |_| PathBuf::from("qa"),
        |exe| exe.with_file_name(format!("qa{}", std::env::consts::EXE_SUFFIX)),
    );
    let mut command = Command::new(&qa);
    command
        .arg("app")
        .args(std::env::args_os().skip(1))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: qa.exe and the browsers it starts get a console nobody can see
        command.creation_flags(0x0800_0000);
    }
    let message = match command.output() {
        Ok(output) if output.status.success() => return ExitCode::SUCCESS,
        Ok(output) => String::from_utf8_lossy(&output.stderr)
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map_or_else(
                || format!("qa.exe stopped ({}).", output.status),
                str::to_owned,
            ),
        Err(error) => format!("Could not start {}: {error}", qa.display()),
    };
    show(&message);
    ExitCode::from(2)
}

/// A message box (PowerShell is on every Windows 10 and 11), or stderr where there is no Windows.
fn show(message: &str) {
    if std::env::var_os("QA_APP_NO_DIALOG").is_some() {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
        let _ = Command::new(format!(r"{root}\System32\WindowsPowerShell\v1.0\powershell.exe"))
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName PresentationFramework; \
                 [void][System.Windows.MessageBox]::Show($env:QA_APP_MESSAGE, 'Website QA', 'OK', 'Error')",
            ])
            .env("QA_APP_MESSAGE", message)
            .creation_flags(0x0800_0000)
            .status();
    }
    #[cfg(not(windows))]
    eprintln!("qa-app: {message}");
}
