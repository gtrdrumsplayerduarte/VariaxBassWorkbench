//! Native CLI routes for Windows: only the standalone Variax USB Interface
//! through libusb and WinUSB. Windows has no PODxt Live route.

use super::{DeviceLock, Failure, Link, Location, ProductProfile, Trace};

const NO_PODXT_ROUTE: &str = "Windows has no PODxt Live route.";

pub(super) fn attachment_present(_location: &Location) -> Result<bool, String> {
    // Standalone Variax USB Interfaces are matched before the adapter.
    Ok(false)
}

pub(super) fn open_link<T>(
    _rig: &DeviceLock,
    _location: &Location,
    _profile: ProductProfile,
    _trace: &Trace,
    _stopping: impl Fn() -> bool,
    _read: impl FnOnce(&mut dyn Link) -> Result<T, Failure>,
) -> Result<T, Failure> {
    Err(Failure::refused(NO_PODXT_ROUTE))
}

pub(super) fn with_podxt_live<T>(
    _rig: &std::sync::Arc<DeviceLock>,
    _location: &Location,
    _trace: &Trace,
    _session: impl FnOnce(&super::super::workflow::podxt_live::LiveHandle) -> Result<T, Failure>,
) -> Result<T, Failure> {
    Err(Failure::refused(NO_PODXT_ROUTE))
}

/// Standalone Variax USB Interfaces that libusb can address through WinUSB,
/// while the Windows route switch is open.
#[cfg(not(feature = "test-support"))]
pub(in crate::cli_device) fn windows_inventory() -> Result<Vec<super::super::Bridge>, String> {
    use crate::hardware_gates::{Gate, run_if_unlocked, run_windows_variax_interface};
    let attachments = run_windows_variax_interface(|| {
        run_if_unlocked(
            Gate::OsDiscovery,
            line6_devices::transport::usb::variax_interface::attachments,
        )
    })?;
    Ok(attachments
        .into_iter()
        .map(|attachment| super::super::Bridge {
            standalone_variax: true,
            id: attachment.path.clone(),
            location: Some(Location {
                standalone_variax: true,
                path: attachment.path,
                address: attachment.address,
            }),
            detail: None,
        })
        .collect())
}
