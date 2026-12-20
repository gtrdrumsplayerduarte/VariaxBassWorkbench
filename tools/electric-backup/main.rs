//! Owner-run, read-only library backup of an electric Variax 500/700 through
//! the standalone Variax USB Interface.
//!
//! It sends only the messages of the synthetic 500/700 read
//! (`line6_devices::family::variax::electric_read`): identity, session on,
//! one program change and the bounded span reads per preset, session off.
//! It never writes to the guitar. The switch
//! `ELECTRIC_500_700_HARDWARE_READ_LOCKED` is committed closed.

use std::path::{Path, PathBuf};

mod save;

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = run(&args);
    match &result {
        Ok(folder) => println!("\nDone. Backup folder: {}", folder.display()),
        Err(error) => eprintln!("\nSTOP: {error}"),
    }
    if args.is_empty() {
        // Started by a double click: keep the console open.
        println!("\nPress Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    if result.is_err() {
        std::process::exit(1);
    }
}

fn run(args: &[std::ffi::OsString]) -> Result<PathBuf, String> {
    let root = match args {
        [] => std::env::current_dir().map_err(|error| format!("current folder: {error}"))?,
        [folder] => PathBuf::from(folder),
        _ => return Err("Usage: variax-electric-backup [output folder]".into()),
    };
    if variax_workbench::hardware_gates::ELECTRIC_500_700_HARDWARE_READ_LOCKED {
        return Err(
            variax_workbench::hardware_gates::ELECTRIC_500_700_HARDWARE_READ_LOCK_REASON.into(),
        );
    }
    live(&root)
}

#[cfg(any(test, feature = "test-support"))]
fn live(_root: &Path) -> Result<PathBuf, String> {
    Err("Test builds do not open a USB device.".into())
}

#[cfg(not(any(test, feature = "test-support")))]
fn live(root: &Path) -> Result<PathBuf, String> {
    use line6_devices::{
        device_lock::DeviceLock,
        family::variax::{electric_read, procedures},
        gate::{GatePolicy, Operation},
        session::{Quiet, Session},
        transport::usb::variax_interface,
    };
    use variax_workbench::hardware_gates::{Gate, run_if_unlocked};

    /// Identity, reads and the program change. Every store, buffer write,
    /// DSP or bridge message is refused before it is sent.
    struct ReadOnly;
    impl GatePolicy for ReadOnly {
        fn allows(&self, operation: Operation) -> bool {
            matches!(
                operation,
                Operation::VariaxIdentity | Operation::VariaxRead | Operation::VariaxPresetSwitch
            )
        }
    }

    println!("Variax 500/700 read-only backup through the Variax USB Interface.");
    println!("The guitar switches through its 60 presets. Nothing is written to it.");
    println!("Keep the guitar connected and do not move its selector until the end.\n");

    let attachments = run_if_unlocked(Gate::OsDiscovery, variax_interface::attachments)?;
    let attachment = match attachments.as_slice() {
        [] => {
            return Err(
                "No Variax USB Interface found. Check the cable and the WinUSB driver.".into(),
            );
        }
        [one] => one,
        _ => return Err("Several Variax USB Interfaces are connected. Connect one.".into()),
    };
    let rig = DeviceLock::acquire().map_err(|error| error.to_string())?;
    let mut link = variax_workbench::usb::check_variax_interface(
        &rig,
        (&attachment.path, attachment.address),
        attachment.registry_id,
        || false,
    )?;
    let mut quiet = Quiet;
    let mut session = Session::new(&mut link, &ReadOnly, &mut quiet);
    let read = (|| {
        let identified = procedures::identify_reported(&mut session)?;
        let identity = identified.identity;
        println!(
            "Guitar: {} firmware {}",
            line6_devices::family::variax::member_name(identity.member),
            identity.version_text()
        );
        let mut done = 0;
        let library = electric_read::read_editable_library(
            &mut session,
            &identity,
            || false,
            |preset| {
                done += 1;
                println!(
                    "  {done:2}/60  {} {}",
                    preset.bank_name(),
                    preset.slot() + 1
                );
            },
        )?;
        Ok::<_, String>((identified.reply, library))
    })();
    drop(session);
    let released = link.finish();
    let (identity_reply, library) = read?;
    released.map_err(|error| format!("The interface was not released cleanly: {error}"))?;
    let folder = save::write_backup(root, &identity_reply, &library)?;
    if let Some(stopped) = &library.stopped {
        return Err(format!(
            "Stopped after {} programs: {stopped}. The programs read so far are in {}",
            library.programs.len(),
            folder.display()
        ));
    }
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_committed_switch_is_closed_or_a_test_build_opens_nothing() {
        let error = run(&[std::env::temp_dir().into_os_string()]).unwrap_err();
        assert!(
            error == variax_workbench::hardware_gates::ELECTRIC_500_700_HARDWARE_READ_LOCK_REASON
                || error == "Test builds do not open a USB device.",
            "{error}"
        );
    }

    #[test]
    fn extra_arguments_are_refused() {
        let args = ["a", "b"].map(std::ffi::OsString::from);
        assert!(run(&args).unwrap_err().starts_with("Usage:"));
    }
}
