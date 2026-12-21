use super::{
    Location, State,
    workflow::{Backend, Failure},
};
use crate::{rig::ProductProfile, session_log::Operation as Trace};
use line6_devices::{device_lock::DeviceLock, session::Link};
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as adapter;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as adapter;
#[cfg(all(target_os = "macos", not(feature = "test-support")))]
pub(super) use macos::mac_inventory;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as adapter;
#[cfg(all(target_os = "windows", not(feature = "test-support")))]
pub(super) use windows::windows_inventory;

pub(super) struct Native;
pub(super) static STOP: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn request_stop(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

#[cfg(unix)]
pub(super) struct Cancellation(Vec<(libc::c_int, libc::sigaction)>);

/// Windows keeps the console's default Ctrl+C handling: ending the process
/// releases the WinUSB claim. Workflows still check STOP between requests.
#[cfg(windows)]
pub(super) struct Cancellation;

#[cfg(windows)]
impl Cancellation {
    pub(super) fn install() -> Result<Self, Failure> {
        STOP.store(false, Ordering::Relaxed);
        Ok(Self)
    }
}

#[cfg(unix)]
impl Cancellation {
    pub(super) fn install() -> Result<Self, Failure> {
        STOP.store(false, Ordering::Relaxed);
        let mut handlers = Self(Vec::with_capacity(2));
        // Only set a flag in the handler. The thread using the link does cleanup.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = request_stop as *const () as libc::sighandler_t;
            libc::sigemptyset(&mut action.sa_mask);
            for signal in [libc::SIGINT, libc::SIGTERM] {
                let mut previous = std::mem::MaybeUninit::uninit();
                if libc::sigaction(signal, &action, previous.as_mut_ptr()) != 0 {
                    return Err(Failure::refused(format!(
                        "Cannot install cancellation handler: {}",
                        std::io::Error::last_os_error()
                    )));
                }
                handlers.0.push((signal, previous.assume_init()));
            }
        }
        Ok(handlers)
    }
}

#[cfg(unix)]
impl Drop for Cancellation {
    fn drop(&mut self) {
        for (signal, previous) in self.0.drain(..).rev() {
            // Restore the process's handler before an editor session reads
            // further commands or starts another device operation.
            unsafe { libc::sigaction(signal, &previous, std::ptr::null_mut()) };
        }
    }
}

pub(super) struct NativeLease {
    rig: std::sync::Arc<DeviceLock>,
    _cancellation: Option<Cancellation>,
}

impl Backend for Native {
    type Lease = NativeLease;

    fn backup_preferences(&self) -> Option<crate::variax_library::LibraryPreferences> {
        crate::session_log::default_data_root().map(|root| {
            crate::variax_library::LibraryPreferences::new(&root.join("editor-preferences.txt"))
        })
    }

    fn backup_progress(&self, line: &str) {
        use std::io::Write as _;
        // Keep stdout available for either the final text report or the JSON envelope.
        let _ = writeln!(std::io::stderr().lock(), "{line}");
    }

    fn begin(&self) -> Result<NativeLease, Failure> {
        let cancellation = Cancellation::install()?;
        let rig = DeviceLock::acquire().map_err(|error| Failure::refused(error.to_string()))?;
        Ok(NativeLease {
            rig: std::sync::Arc::new(rig),
            _cancellation: Some(cancellation),
        })
    }

    fn begin_download(
        &self,
        kind: super::download::Kind,
        trace: &Trace,
    ) -> Result<Self::Lease, Failure> {
        use super::download::Kind;
        let stopped = || self.stopping();
        let acquire = || match kind {
            Kind::StartupTone => line6_devices::device_lock::wait_for_edit_lock(
                stopped,
                DeviceLock::acquire,
                |delay| {
                    trace.podxt_action(
                        crate::session_log::PodxtAction::RetryEditorLock,
                        crate::session_log::Disposition::Queued,
                    );
                    std::thread::sleep(delay);
                },
            ),
            Kind::VariaxLibrary
            | Kind::VariaxRefresh
            | Kind::VariaxBackupBundle
            | Kind::ToneBank
            | Kind::PodxtLibrary
            | Kind::PodxtRefresh { .. } => {
                DeviceLock::acquire_for_download(stopped, &AtomicBool::new(false))
            }
            _ => DeviceLock::acquire().map_err(|error| error.to_string()),
        };
        let rig = trace.observe_device(acquire).map_err(|error| {
            if stopped() {
                Failure::cancelled()
            } else {
                Failure::refused(error)
            }
        })?;
        Ok(NativeLease {
            rig: std::sync::Arc::new(rig),
            _cancellation: None,
        })
    }

    fn attachment_present(&self, location: &Location) -> Result<bool, String> {
        if location.standalone_variax {
            let candidates = line6_devices::transport::usb::variax_interface::attachments()?;
            return Ok(candidates.iter().any(|found| {
                found.path == location.path
                    && found.address == location.address
                    && found.registry_id == location.registry_id()
            }));
        }

        adapter::attachment_present(location)
    }

    #[cfg(target_os = "linux")]
    fn recover_guitar(&self, lease: &Self::Lease, location: &Location) -> Result<(), Failure> {
        adapter::recover_guitar(lease, location)
    }

    fn stopping(&self) -> bool {
        STOP.load(Ordering::Relaxed)
    }

    fn before_variax_reopen(&self) {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }

    #[cfg(target_os = "linux")]
    fn verify_guitar(
        &self,
        lease: &NativeLease,
        location: &Location,
        trace: &Trace,
    ) -> Result<super::workflow::Evidence, Failure> {
        if location.standalone_variax {
            return self.with_link(lease, location, ProductProfile::Variax600, trace, |link| {
                super::workflow::verify_on(link, ProductProfile::Variax600, &|| self.stopping())
                    .map(|identity| {
                        super::workflow::Evidence::from_identity(
                            &identity,
                            line6_devices::family::Family::Variax,
                        )
                    })
            });
        }
        adapter::verify_guitar(lease, location, trace)
    }

    fn with_podxt_live<T>(
        &self,
        lease: &NativeLease,
        location: &Location,
        trace: &Trace,
        session: impl FnOnce(&super::workflow::podxt_live::LiveHandle) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        adapter::with_podxt_live(&lease.rig, location, trace, session)
    }

    fn with_link<T>(
        &self,
        lease: &NativeLease,
        location: &Location,
        profile: ProductProfile,
        trace: &Trace,
        read: impl FnOnce(&mut dyn Link) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        self.open_link(
            &lease.rig,
            location,
            profile,
            trace,
            || self.stopping(),
            read,
        )
    }

    fn with_return_link<T>(
        &self,
        lease: &NativeLease,
        location: &Location,
        profile: ProductProfile,
        trace: &Trace,
        verify_and_return: impl FnOnce(&mut dyn Link) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        // Complete the single verified return on the original attachment
        // even if a stop requested it. All route checks and cleanup still run.
        self.open_link(
            &lease.rig,
            location,
            profile,
            trace,
            || false,
            verify_and_return,
        )
    }
}

impl Native {
    fn open_link<T>(
        &self,
        rig: &DeviceLock,
        location: &Location,
        profile: ProductProfile,
        trace: &Trace,
        stopping: impl Fn() -> bool,
        read: impl FnOnce(&mut dyn Link) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        if stopping() {
            return Err(Failure::cancelled());
        }
        if location.standalone_variax {
            if profile != ProductProfile::Variax600 {
                return Err(Failure::refused("This action requires a PODxt Live."));
            }
            let link = crate::usb::check_variax_interface(
                rig,
                (&location.path, location.address),
                location.registry_id(),
                &stopping,
            )
            .map_err(|error| open_failure(error, stopping()))?;
            return super::workflow::checked_link(link, trace, read, |mut link| link.finish());
        }

        adapter::open_link(rig, location, profile, trace, stopping, read)
    }
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn check_stop(stopping: &impl Fn() -> bool) -> Result<(), String> {
    if stopping() {
        Err("Device command cancelled.".into())
    } else {
        Ok(())
    }
}

fn open_failure(error: String, cancelled: bool) -> Failure {
    // The shared exact USB opener appends checked cleanup errors to a
    // preparation failure. Keep that evidence even when cancellation raced it.
    if error.contains(" Cleanup: ") {
        Failure {
            state: State::CleanupFailed,
            detail: error,
        }
    } else if cancelled {
        Failure::cancelled()
    } else {
        Failure::refused(error)
    }
}
