//! Bind a verified editor attachment to its native Variax library route.

#[cfg(all(
    not(test),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
use super::super::live_attachment::OpenFailure;
use super::{Attachment, DownloadRoute, RouteCapability};
use line6_devices::session::{LibraryRefreshMode, RouteClass};
#[cfg(all(
    not(test),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
use line6_devices::{device_lock::DeviceLock, transport::usb::UsbInterfaceLink};

#[cfg(not(test))]
use line6_devices::transport::usb::variax_editor::{EDITOR_ROUTE, STANDALONE_ROUTE};
#[cfg(test)]
const EDITOR_ROUTE: RouteClass = RouteClass::LinuxVariaxViaPodxtUsb;
#[cfg(test)]
const STANDALONE_ROUTE: RouteClass = RouteClass::LinuxVariaxUsbInterface;

pub(super) fn route(attachment: &Attachment) -> RouteClass {
    if attachment.key.attachment.standalone_variax {
        STANDALONE_ROUTE
    } else {
        EDITOR_ROUTE
    }
}

pub(super) fn capability(attachment: &Attachment, route: RouteClass) -> RouteCapability {
    let mode = route.capabilities().variax_library_refresh.ok_or(
        "Guitar download requires a native USB adapter. Open a saved library for offline editing.",
    )?;
    if mode == LibraryRefreshMode::VerifiedRegistryGeneration {
        attachment.key.attachment.usb_registry_id().ok_or(
            "Download needs a verified macOS USB attachment. Reconnect the PODxt Live and check the guitar again.",
        )?;
    }
    Ok(DownloadRoute {
        #[cfg(test)]
        download_on_connect: mode == LibraryRefreshMode::VerifiedAttachment,
    })
}

#[cfg(all(
    not(test),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) fn open<'rig>(
    rig: &'rig DeviceLock,
    attachment: &Attachment,
    cancelled: &dyn Fn() -> bool,
    direct: bool,
) -> Result<UsbInterfaceLink<&'rig DeviceLock>, OpenFailure> {
    if direct {
        attachment.open_direct_checked(rig, cancelled)
    } else {
        attachment.open_checked(rig, cancelled)
    }
}
