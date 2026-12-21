//! Native CLI open and attachment verification for Linux.

use super::super::workflow::checked_link;
use super::{DeviceLock, Failure, Link, Location, ProductProfile, Trace, check_stop, open_failure};
use super::{NativeLease, Ordering, STOP, State};

pub(super) fn attachment_present(location: &Location) -> Result<bool, String> {
    crate::device_probe::LinuxSysfs::new()
        .checked_usb_device_address(&location.path)
        .map(|address| address == Some(location.address))
}

pub(super) fn open_link<T>(
    rig: &DeviceLock,
    location: &Location,
    profile: ProductProfile,
    trace: &Trace,
    stopping: impl Fn() -> bool,
    read: impl FnOnce(&mut dyn Link) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let check_stop = || check_stop(&stopping);
    use line6_devices::transport::usb::{
        UsbInterfaceLink, VariaxDriverBinding, variax_driver_binding,
    };
    let path = &location.path;
    let address = location.address;
    if profile == ProductProfile::PodxtLive {
        let (_attachment, link) = open_podxt_link(rig, location, &stopping)?;
        return checked_link(link, trace, read, |link| {
            link.finish().map_err(|error| error.to_string())
        });
    }

    let preflight = || {
        check_stop()?;
        match variax_driver_binding(path, address)? {
            VariaxDriverBinding::Expected => Ok(()),
            _ => Err("The expected Linux guitar interface driver is unavailable.".into()),
        }
    };
    preflight().map_err(|error| open_failure(error, stopping()))?;
    let link =
        UsbInterfaceLink::open_variax_attachment_borrowed_checked(path, address, rig, preflight)
            .map_err(|error| open_failure(error, stopping()))?;
    checked_link(link, trace, read, |mut link| link.finish())
}

/// Open the exact verified PODxt route under the caller's rig lease.
/// The selection is returned alongside the link so a retained caller can
/// revalidate it before each ordered exchange.
fn open_podxt_link<'rig>(
    rig: &'rig DeviceLock,
    location: &Location,
    stopping: impl Fn() -> bool,
) -> Result<
    (
        line6_devices::transport::rawmidi::RawMidiAttachment,
        line6_devices::transport::rawmidi::ScopedRawMidiLink<'rig>,
    ),
    Failure,
> {
    use line6_devices::transport::rawmidi::{RawMidiAttachment, ScopedRawMidiLink};
    let attachment = RawMidiAttachment::select_podxt_live(rig, &location.path, location.address)
        .map_err(Failure::refused)?;
    let link = ScopedRawMidiLink::open_attachment_borrowed(&attachment, rig, &stopping).map_err(
        |error| {
            if error.cleanup.is_some() {
                Failure {
                    state: State::CleanupFailed,
                    detail: error.to_string(),
                }
            } else if stopping() {
                Failure::cancelled()
            } else {
                Failure::refused(error.to_string())
            }
        },
    )?;
    Ok((attachment, link))
}

/// Keep the selected Linux PODxt link under its lease for the Live callback.
pub(super) fn with_podxt_live<T>(
    rig: &std::sync::Arc<DeviceLock>,
    location: &Location,
    trace: &Trace,
    session: impl FnOnce(&super::super::workflow::podxt_live::LiveHandle) -> Result<T, Failure>,
) -> Result<T, Failure> {
    use crate::{
        attachment_key::AttachmentKey,
        hardware_gates::{Gate, run_if_unlocked},
    };
    use std::sync::atomic::AtomicU64;

    static GENERATION: AtomicU64 = AtomicU64::new(1);
    let stopping = || STOP.load(Ordering::Acquire);
    let (selected, link) = run_if_unlocked(Gate::CurrentSettingsRead, || {
        run_if_unlocked(Gate::OsDiscovery, || {
            Ok(open_podxt_link(rig, location, stopping))
        })
    })
    .map_err(Failure::refused)??;
    let attachment = AttachmentKey {
        path: location.path.clone(),
        address: Some(location.address),
        generation: GENERATION.fetch_add(1, Ordering::Relaxed),
        registry_id: None,
        standalone_variax: false,
    };
    super::super::workflow::podxt_live::with_owned_link(
        attachment,
        link,
        trace,
        stopping,
        || selected.revalidate(rig),
        |link| link.finish().map_err(|error| error.to_string()),
        session,
    )
}

pub(super) fn recover_guitar(lease: &NativeLease, location: &Location) -> Result<(), Failure> {
    line6_devices::transport::usb::reattach_variax_driver(
        &lease.rig,
        &location.path,
        location.address,
        &STOP,
    )
    .map_err(|error| open_failure(error, STOP.load(Ordering::Relaxed)))
}

pub(super) fn verify_guitar(
    lease: &NativeLease,
    location: &Location,
    trace: &Trace,
) -> Result<super::super::workflow::Evidence, Failure> {
    use super::super::workflow::Evidence;
    use crate::identity_stage::{
        DiscoveryIdentity, GUITAR_VERSION, IdentifyError, IdentityFailure,
    };
    use line6_devices::transport::usb::{VariaxDriverBinding, variax_driver_binding};

    let rig = &lease.rig;
    let (path, address) = (location.path.as_str(), location.address);
    if STOP.load(Ordering::Relaxed) {
        return Err(Failure::cancelled());
    }
    if !matches!(
        variax_driver_binding(path, address).map_err(Failure::refused)?,
        VariaxDriverBinding::Expected
    ) {
        return Err(Failure::refused(
            "The expected Linux guitar interface driver is unavailable.",
        ));
    }
    match trace.observe_device_check_stage(|| {
        crate::usb::read_discovery_identity(rig, (path, address), &STOP)
    }) {
        Ok(DiscoveryIdentity::Verified) => Ok(Evidence {
            model: "Variax 300/600",
            firmware: Some(GUITAR_VERSION.into()),
            notice: None,
            read_only: false,
        }),
        Ok(DiscoveryIdentity::Unverified(reply)) => Ok(Evidence {
            model: if reply.is_variax {
                "Variax"
            } else {
                "Unknown model"
            },
            firmware: reply.notice.reported_version(),
            notice: Some(reply.notice),
            read_only: false,
        }),
        Err(IdentifyError::Locked) => Err(Failure::refused("The guitar identity gate is locked.")),
        Err(IdentifyError::Failed(stop)) => {
            let detail = stop.failure.sentence();
            if stop.cleanup.is_some() {
                Err(Failure {
                    state: State::CleanupFailed,
                    detail: format!("{detail} {}", IdentityFailure::CleanupFailed.sentence()),
                })
            } else if STOP.load(Ordering::Relaxed) || stop.failure == IdentityFailure::Cancelled {
                Err(Failure::cancelled())
            } else if matches!(
                stop.failure,
                IdentityFailure::AccessDenied
                    | IdentityFailure::OpenFailed
                    | IdentityFailure::DetachFailed
                    | IdentityFailure::ClaimFailed
                    | IdentityFailure::AlternateFailed
            ) {
                Err(Failure::refused(detail))
            } else {
                Err(Failure {
                    state: State::Incomplete,
                    detail: detail.into(),
                })
            }
        }
    }
}
