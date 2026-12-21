//! Device-check library backups for the Variax and the PODxt Live.
//!
//! The Variax backup sends a program change for each stored preset, reads it,
//! then tries to switch back to the preset that was active. The PODxt Live
//! backup reads stored tones and setups by memory location and does not change
//! the current tone. Neither backup stores anything onto a device. A test
//! build returns before either link is opened.

#![cfg(feature = "usb")]

use std::path::Path;

use crate::hardware_gates::{self, Gate};
use crate::variax_library::BackupResult;
use line6_devices::session::RouteClass;

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
use crate::variax_library::BackupIdentity;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use crate::variax_library::{BackupSource, CompletedVariaxBackup};

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
use line6_devices::{
    backup::BackupFolder,
    identity::Identity,
    session::{Link, Log},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Variax,
    Podxt,
}

/// Whether Device Check can show either backup choice.
pub fn offered() -> bool {
    offered_for(Which::Variax) || offered_for(Which::Podxt)
}

/// Backups are offered only on transports that support that family.
pub fn offered_for(which: Which) -> bool {
    !hardware_gates::is_locked(Gate::DeviceCheckBackup)
        && match which {
            Which::Variax => variax_backup_route().variax_library_backup(),
            Which::Podxt => crate::podxt_live::workbench_link_available(),
        }
}

fn variax_backup_route() -> RouteClass {
    if cfg!(target_os = "linux") {
        RouteClass::LinuxVariaxViaPodxtUsb
    } else if cfg!(target_os = "macos") {
        RouteClass::MacVariaxViaPodxtUsb
    } else if crate::windows_usb_available() {
        RouteClass::WindowsVariaxUsbInterface
    } else {
        RouteClass::Unspecified
    }
}

/// The separate full-program Device Check extension uses the Linux route and
/// the Windows standalone Variax USB Interface route.
pub fn full_variax_offered() -> bool {
    (cfg!(target_os = "linux") || crate::windows_usb_available()) && offered_for(Which::Variax)
}

/// Address and optional registry ID of a verified standalone Variax route.
type StandaloneVariax<'a> = (&'a str, u8, Option<u64>);

pub fn run(
    which: Which,
    root: &Path,
    standalone: Option<StandaloneVariax<'_>>,
    progress: impl FnMut(&str),
    saved: impl FnMut(&Path),
) -> Result<BackupResult, String> {
    hardware_gates::run_if_unlocked(Gate::DeviceCheckBackup, || {
        hardware_gates::run_if_unlocked(Gate::OsDiscovery, || {
            run_if_supported(which, root, standalone, progress, saved)
        })
    })
}

/// Full byte-level Variax backup for an attachment verified by automatic identity.
/// Cancellation is checked between requests and still allows switch-back and cleanup.
pub fn run_full_variax(
    root: &Path,
    attachment: (&str, u8),
    cancelled: &std::sync::atomic::AtomicBool,
    progress: impl FnMut(&str),
    saved: impl FnMut(&Path),
) -> Result<BackupResult, String> {
    hardware_gates::run_if_unlocked(Gate::DeviceCheckBackup, || {
        hardware_gates::run_if_unlocked(Gate::CurrentSettingsRead, || {
            #[cfg(all(not(test), target_os = "linux"))]
            {
                backup_full_variax(root, attachment, cancelled, progress, saved)
            }
            #[cfg(any(test, not(target_os = "linux")))]
            {
                let _ = (root, attachment, cancelled, progress, saved);
                Err("this build does not open a device for a backup; nothing was sent".into())
            }
        })
    })
}

#[cfg(all(not(test), target_os = "linux"))]
fn backup_full_variax(
    root: &Path,
    attachment: (&str, u8),
    cancelled: &std::sync::atomic::AtomicBool,
    progress: impl FnMut(&str),
    saved: impl FnMut(&Path),
) -> Result<BackupResult, String> {
    use line6_devices::device_lock::DeviceLock;
    use std::sync::atomic::Ordering;

    let stopping = || cancelled.load(Ordering::Relaxed);
    if stopping() {
        return Err("Full backup cancelled before opening the guitar.".into());
    }
    let rig = DeviceLock::acquire().map_err(|error| error.to_string())?;
    let mut folder = begin_full_variax_capture(root)?;
    let direct = line6_devices::transport::usb::variax_interface::attachments()?
        .into_iter()
        .find(|found| found.path == attachment.0 && found.address == attachment.1);
    let mut link = match if direct.is_some() {
        crate::usb::check_variax_interface(&rig, attachment, None, stopping)
    } else {
        crate::usb::open_variax_bridge_borrowed(&rig, attachment)
    } {
        Ok(link) => link,
        Err(error) => {
            folder.line(format!("STOPPED: {error}"));
            return Err(close_folder_path(folder, false, Err(error), saved).unwrap_err());
        }
    };
    let read = read_full_variax_on(&mut link, &mut folder, stopping, progress);
    let cleanup = link.finish();
    folder.line(match &cleanup {
        Ok(()) if direct.is_some() => "Variax USB Interface released".to_owned(),
        Ok(()) => "interface 1 released and given back to the kernel driver".to_owned(),
        Err(error) => format!("CLEANUP FAILED: {error}"),
    });
    drop(link);
    drop(rig);
    let mut complete = false;
    let mut identity = None;
    let mut result = read.and_then(|library| {
        let text = full_variax_summary(&library);
        library
            .save(&mut folder)
            .map_err(|error| format!("{text} Saving the backup failed: {error}"))?;
        complete = library.complete();
        identity = Some(backup_identity(&library.settings, attachment.0.to_owned()));
        Ok(text)
    });
    if let Err(error) = cleanup {
        complete = false;
        let text = match result {
            Ok(text) | Err(text) => text,
        };
        result = Err(format!(
            "{text} The guitar driver was not given back: {error}"
        ));
    }
    match &result {
        Ok(text) if complete => folder.line(text.clone()),
        Ok(text) | Err(text) => folder.line(format!("PARTIAL FULL BACKUP: {text}")),
    }
    close_variax_folder(
        folder,
        complete,
        result,
        identity,
        BackupSource::FullBackup,
        saved,
    )
    .map_err(|text| format!("Partial full backup. {text}"))
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn begin_full_variax_capture(root: &Path) -> Result<BackupFolder, String> {
    let (stamp, when) = stamp();
    let mut folder = BackupFolder::create(root, &format!("variax-full-library-{stamp}"))?;
    folder.line(format!("Variax full program backup at {when}. The guitar changes presets. Nothing is stored on the guitar."));
    Ok(folder)
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn read_full_variax_on(
    link: &mut dyn Link,
    folder: &mut BackupFolder,
    stopping: impl Fn() -> bool,
    mut progress: impl FnMut(&str),
) -> Result<line6_devices::family::variax::backup::FullLibrary, String> {
    use line6_devices::{family::variax::backup::read_full_library_in_session, session::Session};

    progress("Reading 60 programs in 2,100 chunks. The guitar will change presets.");
    let mut session = Session::new(link, &BackupPolicy, folder);
    session.log_packets = false;
    let mut count = 0;
    read_full_library_in_session(&mut session, stopping, |stored| {
        count += 1;
        progress(&format!(
            "Full program {count} of 60 verified. {} {}.",
            stored.preset.bank_name(),
            stored.preset.slot() + 1
        ));
    })
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn full_variax_summary(
    library: &line6_devices::family::variax::backup::FullLibrary,
) -> String {
    format!(
        "Full programs verified: {} of 60. {}",
        library.programs_read(),
        variax_summary(&library.settings)
    )
}

fn run_if_supported(
    which: Which,
    root: &Path,
    standalone: Option<StandaloneVariax<'_>>,
    progress: impl FnMut(&str),
    saved: impl FnMut(&Path),
) -> Result<BackupResult, String> {
    #[cfg(any(
        test,
        not(any(target_os = "linux", target_os = "macos", target_os = "windows"))
    ))]
    {
        let _ = (which, root, standalone, progress, saved);
        Err("this build does not open a device for a backup; nothing was sent".into())
    }
    #[cfg(all(
        not(test),
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    {
        if !offered_for(which) {
            return Err("this build does not open a device for a backup; nothing was sent".into());
        }
        let rig =
            line6_devices::device_lock::DeviceLock::acquire().map_err(|error| error.to_string())?;
        match which {
            Which::Variax => backup_variax(&rig, root, standalone, progress, saved),
            #[cfg(not(target_os = "windows"))]
            Which::Podxt => backup_podxt(&rig, root, progress, saved),
            #[cfg(target_os = "windows")]
            Which::Podxt => Err("Windows has no PODxt Live route; nothing was sent.".into()),
        }
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
fn stamp() -> (String, String) {
    use std::time::{SystemTime, UNIX_EPOCH};
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    line6_devices::backup::utc(seconds)
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
struct BackupPolicy;

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
impl line6_devices::gate::GatePolicy for BackupPolicy {
    fn allows(&self, operation: line6_devices::gate::Operation) -> bool {
        if hardware_gates::is_locked(Gate::DeviceCheckBackup) {
            return false;
        }
        match operation {
            line6_devices::gate::Operation::VariaxIdentity => {
                !hardware_gates::is_locked(Gate::IdentityRequest)
            }
            line6_devices::gate::Operation::VariaxRead
            | line6_devices::gate::Operation::VariaxBankNameRead
            | line6_devices::gate::Operation::VariaxLibraryBridge
            | line6_devices::gate::Operation::VariaxPresetSwitch
            | line6_devices::gate::Operation::PodxtIdentity
            | line6_devices::gate::Operation::PodxtRead
            | line6_devices::gate::Operation::PodxtLibraryRead
            | line6_devices::gate::Operation::PodxtPackQuery => true,
            // Edits, channel and Variax control, globals and the tuner are not
            // part of a library backup; they stay closed in the app.
            line6_devices::gate::Operation::PodxtEditBufferWrite
            | line6_devices::gate::Operation::PodxtAdditionalEditBufferWrite
            | line6_devices::gate::Operation::PodxtKeepEditBufferChanges
            | line6_devices::gate::Operation::PodxtChannelSwitch
            | line6_devices::gate::Operation::PodxtVariaxControlRelease
            | line6_devices::gate::Operation::PodxtLinkedVariaxModelEdit
            | line6_devices::gate::Operation::PodxtGlobalRead
            | line6_devices::gate::Operation::PodxtTunerMode
            | line6_devices::gate::Operation::VariaxEditBufferWrite
            | line6_devices::gate::Operation::VariaxSlotRead
            | line6_devices::gate::Operation::PodxtStoreRestore
            | line6_devices::gate::Operation::SpiderV30Identity
            | line6_devices::gate::Operation::SpiderVIdentity
            | line6_devices::gate::Operation::WorkbenchHdIdentity
            | line6_devices::gate::Operation::WorkbenchHdPresetSwitch
            | line6_devices::gate::Operation::WorkbenchHdLibraryRead
            | line6_devices::gate::Operation::VariaxStoreRestore => false,
        }
    }
}

/// Silence after the identity question, or a lost first packet that a second
/// question on that same open still did not complete. Preset reads are not
/// included: those already changed the guitar.
#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn identity_miss(error: &str) -> bool {
    error.contains("nothing arrived from the guitar")
        || error.contains("No complete identity reply after the second request")
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn begin_capture(which: Which, root: &Path) -> Result<BackupFolder, String> {
    let (stamp, when) = stamp();
    let (family, description) = match which {
        Which::Variax => (
            "variax",
            format!(
                "Variax library backup at {when}. The guitar changes preset while this runs, then this tries to switch back. Nothing is stored."
            ),
        ),
        Which::Podxt => (
            "podxt",
            format!(
                "PODxt Live library backup at {when}. Stored tones and setups are read by location. The current tone is not changed on purpose. Nothing is stored."
            ),
        ),
    };
    let mut folder = BackupFolder::create(root, &format!("{family}-library-{stamp}"))?;
    folder.line(description);
    Ok(folder)
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn retry_variax_connection(folder: &mut BackupFolder, why: &str) {
    folder.line(format!(
        "The guitar did not answer ({why}). Trying one fresh connection after checked release."
    ));
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) struct CaptureChecks<'a> {
    pub stopping: &'a dyn Fn() -> bool,
    pub identity: &'a dyn Fn(&Identity) -> Result<(), String>,
    pub cleanup_failed: &'a std::cell::Cell<bool>,
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
impl CaptureChecks<'_> {
    fn check_stop(&self) -> Result<(), String> {
        if (self.stopping)() {
            Err("Library backup cancelled.".into())
        } else {
            Ok(())
        }
    }

    fn check_identity(&self, identity: &Identity) -> Result<(), String> {
        self.check_stop()?;
        (self.identity)(identity)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn close_folder_path(
    folder: line6_devices::backup::BackupFolder,
    complete: bool,
    summary: Result<String, String>,
    mut saved: impl FnMut(&Path),
) -> Result<(std::path::PathBuf, String), String> {
    let text = match summary {
        Ok(text) | Err(text) => text,
    };
    let path = folder
        .finish(complete)
        .map_err(|error| format!("{text} The folder could not be closed: {error}"))?;
    saved(&path);
    let text = format!("{text} Saved in {}.", path.display());
    if complete {
        Ok((path, text))
    } else {
        Err(text)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn close_variax_folder(
    folder: line6_devices::backup::BackupFolder,
    complete: bool,
    summary: Result<String, String>,
    identity: Option<BackupIdentity>,
    source: BackupSource,
    saved: impl FnMut(&Path),
) -> Result<BackupResult, String> {
    let (path, notice) = close_folder_path(folder, complete, summary, saved)?;
    let identity =
        identity.ok_or_else(|| format!("{notice} The backup USB path could not be identified."))?;
    let backup =
        CompletedVariaxBackup::verify(path, source, std::time::SystemTime::now(), identity)
            .map_err(|error| format!("{notice} Backup manifest verification failed: {error}"))?;
    Ok(BackupResult::Variax { backup, notice })
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn backup_identity(
    library: &line6_devices::family::variax::Library,
    usb_path: String,
) -> BackupIdentity {
    let identity = &library.identified.identity;
    BackupIdentity {
        device: if identity.member == 4 {
            "Variax 300/600"
        } else {
            "Variax"
        }
        .into(),
        firmware: identity.version_text(),
        usb_path,
        product_id: (u32::from(identity.family) << 16) | u32::from(identity.member),
    }
}

#[cfg(all(
    not(test),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn backup_variax(
    rig: &line6_devices::device_lock::DeviceLock,
    root: &Path,
    standalone: Option<StandaloneVariax<'_>>,
    progress: impl FnMut(&str),
    saved: impl FnMut(&Path),
) -> Result<BackupResult, String> {
    use line6_devices::transport::usb::{UsbInterfaceLink, VARIAX_VIA_PODXT_LIVE};

    let observed;
    let standalone = if standalone.is_some() {
        standalone
    } else {
        #[cfg(target_os = "linux")]
        let podxt_present = {
            use crate::device_probe::{LinuxSysfs, OsMetadataSource, PODXT_LIVE_USB};
            LinuxSysfs::new()
                .usb_devices()
                .map_err(|error| error.to_string())?
                .iter()
                .any(|device| (device.vendor_id, device.product_id) == PODXT_LIVE_USB)
        };
        #[cfg(target_os = "macos")]
        let podxt_present =
            !line6_devices::transport::usb::macos_inventory::inventory()?.is_empty();
        // Windows offers only the standalone Variax USB Interface.
        #[cfg(target_os = "windows")]
        let podxt_present = false;
        if podxt_present {
            None
        } else {
            observed = line6_devices::transport::usb::variax_interface::attachments()?;
            match observed.as_slice() {
                [] => None,
                [device] => Some((device.path.as_str(), device.address, device.registry_id)),
                _ => return Err("Several Variax USB Interfaces are available. Select a unit in the CLI or connect one.".into()),
            }
        }
    };
    if let Some((path, address, registry_id)) = standalone {
        return backup_variax_with(
            root,
            |folder| {
                let link =
                    crate::usb::check_variax_interface(rig, (path, address), registry_id, || {
                        false
                    })?;
                folder.line("Variax USB Interface 0 alternate 1 claimed".to_owned());
                Ok((link, Some(path.to_owned())))
            },
            UsbInterfaceLink::finish,
            progress,
            saved,
        );
    }

    #[cfg(target_os = "linux")]
    let open = || {
        let _ = rig;
        UsbInterfaceLink::open(VARIAX_VIA_PODXT_LIVE)
    };
    #[cfg(target_os = "macos")]
    let open = {
        use line6_devices::transport::usb::{macos, macos_inventory};

        let inventory = macos_inventory::inventory()?;
        let observed = macos::single_podxt(&inventory)?;
        let expected = macos::ready_attachment(observed, &inventory)?;
        let registry_id = observed.registry_id;
        // Keep the same ready generation even if the identity miss warrants a
        // fresh connection. The foreground lease outlives both link attempts.
        move || {
            macos::open_ready_attachment(rig, VARIAX_VIA_PODXT_LIVE, registry_id, &expected, || {
                Ok(())
            })
        }
    };

    #[cfg(target_os = "windows")]
    let open = || -> Result<UsbInterfaceLink<&line6_devices::device_lock::DeviceLock>, String> {
        let _ = (rig, VARIAX_VIA_PODXT_LIVE);
        Err("No Variax USB Interface is available. Windows has no PODxt Live route.".into())
    };

    backup_variax_with(
        root,
        |folder| {
            let link = open()?;
            let (detached, claimed) = link.state();
            folder.line(format!(
                "interface 1: kernel driver detached={detached}, claimed={claimed}, altsetting 1"
            ));
            let path = link.usb_port_path().ok();
            Ok((link, path))
        },
        UsbInterfaceLink::finish,
        progress,
        saved,
    )
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn backup_variax_with<L: Link>(
    root: &Path,
    mut open: impl FnMut(&mut BackupFolder) -> Result<(L, Option<String>), String>,
    finish: impl Fn(&mut L) -> Result<(), String>,
    mut progress: impl FnMut(&str),
    saved: impl FnMut(&Path),
) -> Result<BackupResult, String> {
    use line6_devices::backup;

    let mut folder = begin_capture(Which::Variax, root)?;
    progress("Starting the Variax backup. The guitar will change preset.");
    let cleanup_failed = std::cell::Cell::new(false);
    let checks = CaptureChecks {
        stopping: &|| false,
        identity: &|_| Ok(()),
        cleanup_failed: &cleanup_failed,
    };
    let mut read = |folder: &mut BackupFolder, progress: &mut _| {
        let (mut link, usb_path) = open(folder)?;
        let route = link.route_class();
        let library = if route.variax_library_backup() {
            read_variax_on(&mut link, folder, &checks, progress)
        } else {
            Err("The active route does not support a Variax library backup.".into())
        };
        let cleanup = finish(&mut link);
        folder.line(match &cleanup {
            Ok(()) if route == RouteClass::LinuxVariaxViaPodxtUsb => {
                "interface 1 released and given back to the kernel driver".to_owned()
            }
            Ok(()) => "interface 1 released".to_owned(),
            Err(error) => format!("CLEANUP FAILED: {error}"),
        });
        let cleanup = cleanup.map_err(|error| {
            if route == RouteClass::LinuxVariaxViaPodxtUsb {
                format!("The guitar driver was not given back: {error}")
            } else {
                format!("The guitar interface was not released: {error}")
            }
        });
        Ok::<_, String>((library, cleanup, usb_path))
    };
    let (mut library, mut cleanup, mut usb_path) = match read(&mut folder, &mut progress) {
        Ok(capture) => capture,
        Err(error) => {
            folder.line(format!("STOPPED: {error}"));
            return Err(close_folder_path(folder, false, Err(error), saved).unwrap_err());
        }
    };
    if cleanup.is_ok()
        && !cleanup_failed.get()
        && let Err(why) = &library
        && identity_miss(why)
    {
        retry_variax_connection(&mut folder, why);
        progress("The guitar did not answer. Trying the backup once more.");
        std::thread::sleep(std::time::Duration::from_secs(1));
        match read(&mut folder, &mut progress) {
            Ok(capture) => (library, cleanup, usb_path) = capture,
            Err(error) => {
                folder.line(format!("STOPPED: {error}"));
                library = Err(error);
            }
        }
    }
    let sweep_complete = library
        .as_ref()
        .is_ok_and(|library| library.stopped.is_none() && library.release_error.is_none());
    let identity = library
        .as_ref()
        .ok()
        .zip(usb_path)
        .map(|(library, path)| backup_identity(library, path));
    let summary = match library {
        Ok(library) => {
            let text = variax_summary(&library);
            match backup::save_variax_library(&mut folder, &library) {
                Ok(()) => Ok(text),
                Err(error) => Err(format!("{text} Saving the backup failed: {error}")),
            }
        }
        Err(error) => Err(format!("Variax backup stopped: {error}")),
    };
    let sweep_complete = sweep_complete && summary.is_ok();
    match &summary {
        Ok(text) => folder.line(text.clone()),
        Err(error) => folder.line(format!("STOPPED: {error}")),
    }
    let cleanup_ok = cleanup.is_ok();
    let summary = match cleanup {
        Ok(()) => summary,
        Err(error) => Err(match summary {
            Ok(text) | Err(text) => format!("{text} {error}"),
        }),
    };
    close_variax_folder(
        folder,
        sweep_complete && cleanup_ok,
        summary,
        identity,
        BackupSource::DeviceCheck,
        saved,
    )
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn variax_summary(library: &line6_devices::family::variax::Library) -> String {
    use line6_devices::family::variax;
    let mut text = format!(
        "Variax backup. Original preset {}. Presets read: {} of 60. Bank names read: {} of 12.",
        library.original.name,
        library.presets.len(),
        library.bank_names.len()
    );
    if let Some(why) = &library.stopped {
        text.push_str(&format!(" Stopped early at {why}."));
    }
    text.push(' ');
    text.push_str(&match &library.restore {
        variax::Restore::Switched { to, verified: true } => format!(
            "Switched back to {} {}. A read afterwards matched the original.",
            to.bank_name(),
            to.slot() + 1
        ),
        variax::Restore::Switched { to, verified: false } => format!(
            "Switched back to {} {}, but the check read did not match. Move the pickup selector or model knob to reselect your preset.",
            to.bank_name(),
            to.slot() + 1
        ),
        variax::Restore::NoUniqueMatch { matches } => format!(
            "Not switched back: {matches} stored presets match the original. Move the pickup selector or model knob to reselect your preset."
        ),
        variax::Restore::Failed(error) => format!(
            "Switch back failed: {error}. Move the pickup selector or model knob to reselect your preset."
        ),
    });
    if let Some(error) = &library.release_error {
        text.push_str(&format!(" Cleanup failed: {error}."));
    }
    text.push_str(" Nothing was stored.");
    text
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
fn remember_preset(
    count: &mut u16,
    lines: &mut Vec<String>,
    progress: &mut impl FnMut(&str),
    stored: &line6_devices::family::variax::StoredPreset,
) {
    use line6_devices::backup;
    *count += 1;
    let line = format!(
        "Variax {count} of 60. {}",
        backup::variax_index_line(stored.preset, &stored.metadata)
    );
    lines.push(line.clone());
    progress(&line);
}

/// Ask again on the same link only after complete silence.
#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn read_variax_on(
    link: &mut dyn Link,
    folder: &mut BackupFolder,
    checks: &CaptureChecks<'_>,
    mut progress: impl FnMut(&str),
) -> Result<line6_devices::family::variax::Library, String> {
    use line6_devices::{family::variax, session::Session};

    let mut session = Session::new(link, &BackupPolicy, folder);
    session.log_packets = false;
    let mut count = 0u16;
    let mut lines = Vec::new();
    let mut read = |session: &mut Session<_>, progress: &mut _| {
        variax::read_library_checked(
            session,
            checks.stopping,
            |identity| checks.check_identity(identity),
            || checks.cleanup_failed.set(true),
            |stored| remember_preset(&mut count, &mut lines, progress, stored),
        )
    };
    let first = read(&mut session, &mut progress);
    let library = if !(checks.stopping)()
        && first
            .as_ref()
            .is_err_and(|error| error.contains("nothing arrived from the guitar"))
    {
        session.note(
            "The guitar sent nothing on the first question. Asking once more on this connection.",
        );
        progress("The guitar did not answer. Asking again.");
        read(&mut session, &mut progress)
    } else {
        first
    };
    for line in lines {
        folder.record(line);
    }
    library
}

#[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
fn backup_podxt(
    rig: &line6_devices::device_lock::DeviceLock,
    root: &Path,
    mut progress: impl FnMut(&str),
    saved: impl FnMut(&Path),
) -> Result<BackupResult, String> {
    use crate::podxt_library::CompletedPodxtBackup;
    use line6_devices::backup;

    let mut folder = begin_capture(Which::Podxt, root)?;
    let checks = CaptureChecks {
        stopping: &|| false,
        identity: &|_| Ok(()),
        cleanup_failed: &std::cell::Cell::new(false),
    };
    progress("Starting the PODxt Live backup. The current tone stays put.");
    let read = crate::podxt_live::with_workbench_link(rig, None, |link, endpoint| {
        let (library, packs_note) = read_podxt_library(link, &mut folder, &checks, &mut progress)?;
        let complete = library.stopped.is_none();
        backup::save_podxt_library(&mut folder, &library)?;
        Ok((
            complete,
            podxt_summary(&library, &packs_note),
            endpoint.to_owned(),
        ))
    });
    let (complete, summary, endpoint) = match read {
        Ok(result) => result,
        Err(error) => {
            folder.line(format!("STOPPED: {error}"));
            return Err(close_folder_path(folder, false, Err(error), saved).unwrap_err());
        }
    };
    let (path, notice) = close_folder_path(folder, complete, Ok(summary), saved)?;
    let backup = CompletedPodxtBackup::verify(path, std::time::SystemTime::now(), endpoint)
        .map_err(|error| format!("{notice} Backup manifest verification failed: {error}"))?;
    Ok(BackupResult::Podxt { backup, notice })
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn read_podxt_library(
    link: &mut dyn Link,
    folder: &mut BackupFolder,
    checks: &CaptureChecks<'_>,
    mut progress: impl FnMut(&str),
) -> Result<(line6_devices::family::podxt::Library, String), String> {
    use line6_devices::backup;
    use line6_devices::family::podxt;
    use line6_devices::session::Session;

    let policy = BackupPolicy;
    let mut lines = Vec::new();
    let packs_note = {
        let mut session = Session::new(&mut *link, &policy, folder);
        let mut refused = false;
        let packs = podxt::read_packs_checked(
            &mut session,
            || checks.check_stop(),
            |identity| {
                let result = checks.check_identity(identity);
                refused = result.is_err();
                result
            },
        );
        match packs {
            Err(error) if refused => return Err(error),
            Ok((_, packs)) => {
                let names = packs.names();
                let note = if names.is_empty() {
                    format!("Installed model packs: none (mask {:#04x}).", packs.0)
                } else {
                    format!(
                        "Installed model packs: {} (mask {:#04x}).",
                        names.join(", "),
                        packs.0
                    )
                };
                progress(&note);
                note
            }
            Err(error) => {
                let note = format!("Installed model packs were not read: {error}");
                progress(&note);
                note
            }
        }
    };
    folder.line(packs_note.clone());
    let library = {
        let mut session = Session::new(&mut *link, &policy, folder);
        session.log_packets = false;
        let total: u16 = podxt::BankKind::ALL.iter().map(|kind| kind.size()).sum();
        let mut count = 0u16;
        podxt::read_library_checked(
            &mut session,
            &podxt::BankKind::ALL,
            checks.stopping,
            |identity| checks.check_identity(identity),
            |stored| {
                count += 1;
                let line = format!(
                    "PODxt Live {count} of {total}. {}",
                    backup::podxt_index_line(stored)
                );
                lines.push(line.clone());
                progress(&line);
            },
        )
    };
    for line in &lines {
        folder.record(line.clone());
    }
    library
        .map(|library| (library, packs_note))
        .map_err(|error| format!("PODxt Live backup stopped: {error}"))
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) fn podxt_summary(
    library: &line6_devices::family::podxt::Library,
    packs_note: &str,
) -> String {
    use line6_devices::family::podxt;
    let total: u16 = podxt::BankKind::ALL.iter().map(|kind| kind.size()).sum();
    let mut text = format!(
        "PODxt Live backup. {packs_note} Current tone before: {}. Stored entries read: {} of {total}.",
        library.before.name(),
        library.entries.len()
    );
    if let Some(why) = &library.stopped {
        text.push_str(&format!(" Stopped early at {why}."));
    }
    text.push(' ');
    text.push_str(&match &library.after {
        Ok(after) => {
            let changes = library.before.differences(after);
            if after.name() == library.before.name() && changes.is_empty() {
                "Current tone after: unchanged.".to_owned()
            } else {
                format!(
                    "Current tone after: {}. {} values differ. Knob readings can drift on their own.",
                    after.name(),
                    changes.len()
                )
            }
        }
        Err(error) => format!("Current tone after: not read ({error})."),
    });
    text.push_str(" Nothing was stored.");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_build_does_not_open_either_device() {
        let root = std::path::PathBuf::from("/tmp/variax-workbench-backup-must-not-be-created");
        for which in [Which::Variax, Which::Podxt] {
            let error = run(which, &root, None, |_| {}, |_| {}).unwrap_err();
            assert!(error.contains("nothing was sent"), "{error}");
            assert!(!root.exists());
        }
    }

    #[test]
    fn the_old_backup_lock_stays_on() {
        assert!(!hardware_gates::is_locked(Gate::FullBackupRead));
        assert!(!hardware_gates::is_locked(Gate::DeviceCheckBackup));
        assert!(!hardware_gates::is_locked(Gate::EditBufferWrite));
        assert!(!hardware_gates::is_locked(Gate::StoreRestore));
    }

    #[test]
    fn only_a_missed_identity_asks_again() {
        assert!(identity_miss(
            "No reply to the identity request: nothing arrived from the guitar."
        ));
        assert!(identity_miss(
            "No complete identity reply after the second request."
        ));
        assert!(!identity_miss(
            "The reply is not a Variax identity. Nothing else was sent."
        ));
        assert!(!identity_miss("No 200-byte metadata reply to Metadata1."));
        assert!(!identity_miss("USB write: timeout"));
    }
}
