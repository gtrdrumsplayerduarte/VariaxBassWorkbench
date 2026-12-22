//! Diagnostics messages and desktop folder action shared by the CLI and GUI.

use super::SinkState;
use std::{io, path::Path};

pub fn status_message(state: Option<SinkState>) -> &'static str {
    match state {
        None => "Session logging is inactive.",
        Some(SinkState::Starting) => "Starting the session log…",
        Some(SinkState::Recording) => "Recording to the session log.",
        Some(SinkState::SizeLimit) => "The session log recorded a size limit.",
        Some(SinkState::Unavailable) => "Workbench cannot write the session log.",
        Some(SinkState::Closed) => "The session log is closed.",
    }
}

pub fn export_error(error: io::Error) -> String {
    match error.kind() {
        io::ErrorKind::AlreadyExists => "That file already exists. Choose a new file name.".into(),
        io::ErrorKind::WouldBlock => "The session log is busy. Try exporting again.".into(),
        _ => format!("Could not export session log: {error}"),
    }
}

pub fn open_folder(folder: &Path) -> io::Result<()> {
    let folder = std::path::absolute(folder)?;
    if !folder.metadata()?.is_dir() {
        return Err(io::Error::other("The selected path is not a directory."));
    }
    open_desktop_path(&folder)
}

#[cfg(not(target_os = "windows"))]
fn open_desktop_path(path: &Path) -> io::Result<()> {
    use std::process::{Command, Stdio};

    #[cfg(target_os = "macos")]
    let program = "/usr/bin/open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";

    let mut command = Command::new(program);
    command
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    launch(program, move || command.spawn())
}

#[cfg(not(target_os = "windows"))]
fn launch(
    program: &'static str,
    spawn: impl FnOnce() -> io::Result<std::process::Child> + Send + 'static,
) -> io::Result<()> {
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    const STARTUP_WINDOW: Duration = Duration::from_millis(250);
    const POLL_INTERVAL: Duration = Duration::from_millis(10);

    let (sender, result) = mpsc::channel();
    thread::Builder::new()
        .name("workbench-desktop-launcher".into())
        .spawn(move || {
            let mut child = match spawn() {
                Ok(child) => child,
                Err(error) => {
                    let _ = sender.send(Err(error));
                    return;
                }
            };

            let deadline = Instant::now() + STARTUP_WINDOW;
            let outcome = loop {
                match child.try_wait() {
                    Ok(Some(status)) if status.success() => break Ok(()),
                    Ok(Some(status)) => {
                        break Err(io::Error::other(format!("{program} returned {status}")));
                    }
                    Err(error) => break Err(error),
                    Ok(None) => {}
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break Ok(());
                }
                thread::sleep(remaining.min(POLL_INTERVAL));
            };
            let _ = sender.send(outcome);

            // Some desktop launchers stay alive alongside the window they open.
            // This worker keeps ownership and reaps the child when it exits.
            let _ = child.wait();
        })?;
    result
        .recv()
        .map_err(|_| io::Error::other("The desktop launcher worker stopped."))?
}

#[cfg(target_os = "windows")]
fn open_desktop_path(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null;
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // Use a fresh thread so the shell can initialize its required COM apartment.
    std::thread::Builder::new()
        .name("workbench-desktop-launcher".into())
        .spawn(move || {
            // SAFETY: The reserved pointer is null. Successful initialization is
            // balanced on this thread, and the path is valid and NUL-terminated.
            let status = unsafe {
                let initialized = CoInitializeEx(
                    null(),
                    (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                );
                if initialized < 0 {
                    return Err(io::Error::other(format!(
                        "Could not initialize the Windows shell ({initialized:#x})."
                    )));
                }
                let status = ShellExecuteW(
                    std::ptr::null_mut(),
                    null(),
                    path.as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                ) as isize;
                CoUninitialize();
                status
            };
            if status > 32 {
                Ok(())
            } else {
                Err(io::Error::other(format!(
                    "The Windows shell could not open the path (code {status})."
                )))
            }
        })?
        .join()
        .map_err(|_| io::Error::other("The desktop launcher worker stopped."))?
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn desktop_launcher_returns_while_child_is_running() {
        let (pipe_sender, pipe_receiver) = mpsc::channel();
        let (result_sender, result_receiver) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = launch("fake launcher", move || {
                let mut child = Command::new("/bin/sh")
                    .args(["-c", "read -r line"])
                    .stdin(Stdio::piped())
                    .spawn()?;
                pipe_sender.send(child.stdin.take().unwrap()).unwrap();
                Ok(child)
            });
            result_sender.send(result).unwrap();
        });
        let input = pipe_receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        let result = result_receiver.recv_timeout(Duration::from_secs(5));
        drop(input);
        worker.join().unwrap();
        result
            .expect("launcher waited for the child to exit")
            .unwrap();
    }

    #[test]
    fn desktop_launcher_reports_immediate_exit_error() {
        let error = launch("fake launcher", || {
            Command::new("/bin/sh").args(["-c", "exit 7"]).spawn()
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "fake launcher returned exit status: 7");
    }

    #[test]
    fn desktop_launcher_reports_spawn_error() {
        let error = launch("fake launcher", || Err(io::ErrorKind::NotFound.into())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
