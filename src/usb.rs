//! Native Variax control through PODxt Live or the standalone USB Interface.
//! For the PODxt Live relay, only interface 1 is claimed and its driver returns
//! after every bounded operation.
pub use crate::read_session::CurrentPreset;
use crate::{
    hardware_gates::{self, Gate},
    identity_stage::{self, IdentityFailure, IdentityTransport},
    midi::SysexDecoder,
    midi_enable,
    read_session::{self, ControlTransport},
};
use line6_devices::device_lock::DeviceLock;
use line6_devices::family::variax::transport::VARIAX_VIA_PODXT_LIVE as USB;
use line6_devices::session::{Boundary, IdentityInput, Stage, observe_boundary};
use line6_devices::transport::usb::{UsbInterfaceLink, claim_interface, legacy};
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

struct Session {
    handle: rusb::DeviceHandle<rusb::GlobalContext>,
    detached: bool,
    claimed: bool,
    enabled: bool,
    response_gate: Gate,
    decoder: SysexDecoder,
    queue: VecDeque<Vec<u8>>,
    orphan_end: bool,
    /// Set when the one identity request is sent. Later polls use this same
    /// deadline, so a second reply still counts inside the original 3 seconds.
    reply_deadline: Option<Instant>,
    release_was_attempted: bool,
    reattach_was_attempted: bool,
    release_did_fail: bool,
    reattach_did_fail: bool,
}

impl Session {
    fn open() -> Result<Self, String> {
        hardware_gates::run_if_unlocked(Gate::OsDiscovery, Self::open_unlocked)
    }

    fn open_handle(expected: Option<(&DeviceLock, &str, u8)>) -> Result<Self, String> {
        let handle = legacy::open_variax_handle(expected)?;
        Ok(Self {
            handle,
            detached: false,
            claimed: false,
            enabled: false,
            response_gate: Gate::IdentityRequest,
            decoder: SysexDecoder::default(),
            queue: VecDeque::new(),
            orphan_end: false,
            reply_deadline: None,
            release_was_attempted: false,
            reattach_was_attempted: false,
            release_did_fail: false,
            reattach_did_fail: false,
        })
    }

    /// Detach, then claim, then the alternate setting. A failure after detach
    /// still runs cleanup, and a cleanup error is kept beside the original error.
    fn open_unlocked() -> Result<Self, String> {
        let mut session = Self::open_handle(None)?;
        if let Err(error) = session.prepare_interface() {
            return Err(session.finish_open_error(error));
        }
        Ok(session)
    }

    fn prepare_interface(&mut self) -> Result<(), String> {
        if self
            .handle
            .kernel_driver_active(USB.interface)
            .map_err(|e| e.to_string())?
        {
            self.handle
                .detach_kernel_driver(USB.interface)
                .map_err(|e| e.to_string())?;
            self.detached = true;
        }
        if let Err(error) = claim_interface(&self.handle, USB.interface) {
            return Err(error.to_string());
        }
        self.claimed = true;
        if let Err(error) = self
            .handle
            .set_alternate_setting(USB.interface, USB.altsetting)
        {
            return Err(error.to_string());
        }
        Ok(())
    }

    fn finish_open_error(mut self, error: String) -> String {
        match self.cleanup() {
            Ok(()) => error,
            Err(cleanup) => format!("{error}; {cleanup}"),
        }
    }
    fn send_read_command(&mut self, bytes: &[u8]) -> Result<(), String> {
        if !read_session::is_read_session_message(bytes) {
            return Err("Command is not in the read-session allowlist".into());
        }
        let gate = if bytes == read_session::IDENTITY_REQUEST {
            Gate::IdentityRequest
        } else {
            Gate::CurrentSettingsRead
        };
        hardware_gates::run_if_unlocked(gate, || self.send_read_command_unlocked(bytes))
    }

    fn send_read_command_unlocked(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.response_gate = if bytes == read_session::IDENTITY_REQUEST {
            Gate::IdentityRequest
        } else {
            Gate::CurrentSettingsRead
        };
        if bytes == midi_enable() {
            self.enabled = true;
        }
        for chunk in bytes.chunks(identity_stage::WRITE_CHUNK) {
            let sent = self
                .handle
                .write_interrupt(USB.endpoint_out, chunk, identity_stage::WRITE_TIMEOUT)
                .map_err(|e| e.to_string())?;
            if sent != chunk.len() {
                return Err("short USB control write".into());
            }
            std::thread::sleep(identity_stage::CHUNK_GAP);
        }
        if bytes == read_session::MIDI_DISABLE {
            self.enabled = false;
        }
        Ok(())
    }
    fn next_reply(
        &mut self,
        cancel: &AtomicBool,
        timeout: Duration,
    ) -> Result<Option<Vec<u8>>, String> {
        hardware_gates::run_if_unlocked(self.response_gate, || {
            self.next_reply_unlocked(cancel, timeout)
        })
    }

    fn next_reply_unlocked(
        &mut self,
        cancel: &AtomicBool,
        timeout: Duration,
    ) -> Result<Option<Vec<u8>>, String> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if cancel.load(Ordering::Relaxed) {
                return Err("guitar read cancelled".into());
            }
            if let Some(message) = self.queue.pop_front() {
                return Ok(Some(message));
            }
            let mut packet = [0; identity_stage::LISTEN_BYTES];
            match self.handle.read_interrupt(
                USB.endpoint_in,
                &mut packet,
                identity_stage::READ_POLL,
            ) {
                Ok(length) => {
                    if self.response_gate == Gate::IdentityRequest
                        && packet[..length] == [0xf7]
                        && self.decoder.is_idle()
                    {
                        self.orphan_end = true;
                    }
                    self.queue.extend(decode_interrupt_packet(
                        &mut self.decoder,
                        &packet[..length],
                    )?);
                    if let Some(message) = self.queue.pop_front() {
                        return Ok(Some(message));
                    }
                }
                Err(rusb::Error::Timeout) => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(None)
    }
    fn cleanup(&mut self) -> Result<(), String> {
        let mut errors = Vec::new();
        if self.enabled {
            if let Err(e) = self.send_read_command(&read_session::MIDI_DISABLE) {
                errors.push(e);
            }
            self.enabled = false;
        }
        if self.claimed && !self.release_was_attempted && self.release_interface().is_err() {
            errors.push("Could not release USB interface 1.".into());
        }
        if self.needs_driver_return()
            && let Err(error) = self.return_driver()
        {
            errors.push(error);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(format!("USB cleanup: {}", errors.join("; ")))
        }
    }
    fn return_driver(&mut self) -> Result<(), String> {
        self.reattach_was_attempted = true;
        let result =
            line6_devices::transport::usb::return_variax_driver(&self.handle, self.detached);
        self.reattach_did_fail = result.is_err();
        if result.is_ok() {
            self.detached = false;
        }
        result
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

impl ControlTransport for Session {
    fn usb_packets(&self, bytes: usize) -> Option<usize> {
        Some(bytes.div_ceil(identity_stage::WRITE_CHUNK))
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.send_read_command(bytes)
    }
    fn next_message(
        &mut self,
        cancel: &AtomicBool,
        timeout: Duration,
    ) -> Result<Option<Vec<u8>>, String> {
        self.next_reply(cancel, timeout)
    }
}

impl IdentityTransport for Session {
    fn identity_usb_packets(&self) -> Option<usize> {
        self.usb_packets(read_session::IDENTITY_REQUEST.len())
    }

    fn route_class(&self) -> line6_devices::session::RouteClass {
        legacy::VARIAX_ROUTE
    }

    fn detach_if_active(&mut self) -> Result<(), IdentityFailure> {
        match self.handle.kernel_driver_active(USB.interface) {
            Ok(false) => Ok(()),
            Ok(true) => observe_boundary(
                self.route_class(),
                Stage::Boundary(Boundary::UsbDriverDetach),
                || self.handle.detach_kernel_driver(USB.interface),
            )
            .map_err(|_| IdentityFailure::DetachFailed)
            .inspect(|_| self.detached = true),
            Err(_) => Err(IdentityFailure::DetachFailed),
        }
    }

    fn claim_interface(&mut self) -> Result<(), IdentityFailure> {
        observe_boundary(
            self.route_class(),
            Stage::Boundary(Boundary::UsbClaim),
            || claim_interface(&self.handle, USB.interface),
        )
        .map_err(|_| IdentityFailure::ClaimFailed)
        .inspect(|_| self.claimed = true)
    }

    fn set_alternate(&mut self) -> Result<(), IdentityFailure> {
        self.handle
            .set_alternate_setting(USB.interface, USB.altsetting)
            .map_err(|_| IdentityFailure::AlternateFailed)
    }

    fn detach_succeeded(&self) -> bool {
        self.detached
    }

    fn claim_succeeded(&self) -> bool {
        self.claimed
    }

    fn drain_identity_input(
        &mut self,
        cancel: &AtomicBool,
        counts: &mut IdentityInput,
    ) -> Result<(), IdentityFailure> {
        self.queue.clear();
        self.decoder = SysexDecoder::default();
        self.orphan_end = false;
        drain_identity_input(cancel, counts, |wait| {
            let mut packet = [0; identity_stage::LISTEN_BYTES];
            match self
                .handle
                .read_interrupt(USB.endpoint_in, &mut packet, wait)
            {
                Ok(length) => Ok(Some(packet[..length].to_vec())),
                Err(rusb::Error::Timeout) => Ok(None),
                Err(_) => Err(IdentityFailure::ReadFailed),
            }
        })
    }

    fn send_identity_request(&mut self) -> Result<(), IdentityFailure> {
        // The three-second reply window starts after the write.
        self.send_read_command(&read_session::IDENTITY_REQUEST)
            .map_err(|_| IdentityFailure::SendFailed)?;
        self.reply_deadline = Some(Instant::now() + identity_stage::REPLY_TIMEOUT);
        Ok(())
    }

    fn poll_reply(&mut self, cancel: &AtomicBool) -> Result<Option<Vec<u8>>, IdentityFailure> {
        let Some(deadline) = self.reply_deadline else {
            return Err(IdentityFailure::SendFailed);
        };
        if Instant::now() >= deadline {
            return Ok(None);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        match self.next_reply_unlocked(cancel, remaining) {
            Ok(message) => Ok(message),
            Err(error) if error.contains("cancelled") => Err(IdentityFailure::Cancelled),
            Err(_) => Err(IdentityFailure::ReadFailed),
        }
    }

    fn take_orphan_end(&mut self) -> bool {
        std::mem::take(&mut self.orphan_end)
    }

    fn take_scripted_cancel(&mut self) -> bool {
        false
    }

    fn release_interface(&mut self) -> Result<(), IdentityFailure> {
        self.release_was_attempted = true;
        if !self.claimed {
            return Ok(());
        }
        match observe_boundary(
            self.route_class(),
            Stage::Boundary(Boundary::UsbInterfaceRelease),
            || self.handle.release_interface(USB.interface),
        ) {
            Ok(()) => {
                self.claimed = false;
                Ok(())
            }
            Err(_) => {
                self.release_did_fail = true;
                Err(IdentityFailure::CleanupFailed)
            }
        }
    }

    fn needs_driver_return(&self) -> bool {
        !self.reattach_was_attempted && (self.detached || self.release_was_attempted)
    }

    fn reattach_driver(&mut self) -> Result<(), IdentityFailure> {
        self.return_driver()
            .map_err(|_| IdentityFailure::CleanupFailed)
    }

    fn release_attempted(&self) -> bool {
        self.release_was_attempted
    }

    fn reattach_attempted(&self) -> bool {
        self.reattach_was_attempted
    }

    fn release_failed(&self) -> bool {
        self.release_did_fail
    }

    fn reattach_failed(&self) -> bool {
        self.reattach_did_fail
    }
}

/// Retire the queued input on this route before sending the inquiry. Use a
/// separate decoder so a pre-request fragment cannot join a new reply.
fn drain_identity_input(
    cancel: &AtomicBool,
    counts: &mut IdentityInput,
    mut read: impl FnMut(Duration) -> Result<Option<Vec<u8>>, IdentityFailure>,
) -> Result<(), IdentityFailure> {
    const QUIET: Duration = Duration::from_millis(20);
    const LIMIT: Duration = Duration::from_millis(100);
    let deadline = Instant::now() + LIMIT;
    let mut decoder = SysexDecoder::default();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(IdentityFailure::Cancelled);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        // A zero libusb timeout would make the read unbounded.
        if remaining < Duration::from_millis(1) {
            return Err(IdentityFailure::ReadFailed);
        }
        let Some(packet) = read(remaining.min(QUIET))? else {
            if !decoder.unfinished().is_empty() {
                counts.record_sysex(decoder.unfinished());
            }
            return Ok(());
        };
        for frame in decode_interrupt_packet(&mut decoder, &packet)
            .map_err(|_| IdentityFailure::ReadFailed)?
        {
            counts.record_sysex(&frame);
        }
    }
}

/// Classify an `open_handle` error without opening a device.
///
/// Access denied means Linux refused the open. The driver is still attached
/// and the identity question was not sent. Any other open error is the same
/// outcome with a different cause. A later write or read failure is not an
/// open failure.
pub(crate) fn open_failure_kind(error: &str) -> IdentityFailure {
    if error.contains("Access denied") {
        IdentityFailure::AccessDenied
    } else {
        IdentityFailure::OpenFailed
    }
}

/// The kernel receive path rewrites three status bytes whose low nibble is 2
/// before MIDI decoding. The saved identity capture starts with `0xF0`. This
/// stays on the USB receive path so other MIDI parsers are unchanged.
pub(crate) fn normalize_podxt_status(packet: &mut [u8]) {
    for byte in packet.iter_mut() {
        *byte = match *byte {
            0xf2 => 0xf0,
            0xb2 => 0xb0,
            0xc2 => 0xc0,
            other => other,
        };
    }
}

pub(crate) fn decode_interrupt_packet(
    decoder: &mut SysexDecoder,
    packet: &[u8],
) -> Result<Vec<Vec<u8>>, String> {
    let mut normalized = packet.to_vec();
    normalize_podxt_status(&mut normalized);
    decoder.feed(&normalized)
}

pub(crate) fn open_stopped(failure: IdentityFailure) -> identity_stage::IdentifyError {
    identity_stage::IdentifyError::Failed(identity_stage::IdentifyStop {
        failure,
        cleanup: None,
        cleanup_ran: false,
        release_failed: false,
        reattach_failed: false,
        bridge: None,
        guitar: None,
        firmware_notice: None,
    })
}

/// An open refusal stops before detach or send, with no second open.
fn identity_on<T: IdentityTransport>(
    open: impl FnOnce() -> Result<T, String>,
    cancel: &AtomicBool,
    exchange: impl FnOnce(&mut T, &AtomicBool) -> identity_stage::IdentityExchange,
) -> Result<identity_stage::IdentityExchange, identity_stage::IdentifyError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(open_stopped(IdentityFailure::Cancelled));
    }
    let mut session = open().map_err(|error| open_stopped(open_failure_kind(&error)))?;
    Ok(exchange(&mut session, cancel))
}

#[cfg(all(target_os = "macos", not(test)))]
pub(crate) fn read_macos_identity(
    rig: &DeviceLock,
    observed: &line6_devices::transport::usb::macos_inventory::ObservedPodxt,
    open_error: &mut Option<String>,
    cancel: &AtomicBool,
) -> Result<identity_stage::IdentityPair, identity_stage::IdentifyError> {
    use line6_devices::transport::usb::{macos, macos_inventory};
    let check_cancel = || {
        if cancel.load(Ordering::Relaxed) {
            return Err(line6_devices::family::variax::IDENTITY_CANCELLED.into());
        }
        Ok(())
    };

    hardware_gates::run_if_unlocked(Gate::OsDiscovery, || {
        hardware_gates::run_if_unlocked(Gate::IdentityRequest, || {
            Ok(identity_on(
                || {
                    macos_inventory::with_observed_attachment(rig, observed, |attachment| {
                        macos::activate_for_identity(
                            rig,
                            observed.registry_id,
                            &attachment,
                            check_cancel,
                        )?;
                        macos::open_ready_attachment(
                            rig,
                            USB,
                            observed.registry_id,
                            &attachment,
                            check_cancel,
                        )
                    })
                    .map(|link| MacIdentity::new(link, UsbInterfaceLink::finish))
                    .inspect_err(|error| {
                        let path = observed.route().unwrap_or("unknown");
                        *open_error = Some(format!(
                            "Selected route: Variax via PODxt Live USB {path}, interface 1. {error}"
                        ));
                    })
                },
                cancel,
                identity_stage::run_identity_exchange,
            )
            .and_then(identity_stage::exchange_result))
        })
    })
    .unwrap_or(Err(identity_stage::IdentifyError::Locked))
}

#[cfg(any(test, target_os = "macos"))]
struct MacIdentity<L> {
    link: L,
    finish: fn(&mut L) -> Result<(), String>,
    decoder: SysexDecoder,
    queued: VecDeque<Vec<u8>>,
    deadline: Duration,
    release_attempted: bool,
    release_failed: bool,
}

#[cfg(any(test, target_os = "macos"))]
impl<L> MacIdentity<L> {
    fn new(link: L, finish: fn(&mut L) -> Result<(), String>) -> Self {
        Self {
            link,
            finish,
            decoder: SysexDecoder::default(),
            queued: VecDeque::new(),
            deadline: Duration::ZERO,
            release_attempted: false,
            release_failed: false,
        }
    }
}

#[cfg(any(test, target_os = "macos"))]
impl<L: line6_devices::session::Link> IdentityTransport for MacIdentity<L> {
    fn identity_usb_packets(&self) -> Option<usize> {
        self.link
            .usb_packet_size()
            .map(|size| read_session::IDENTITY_REQUEST.len().div_ceil(size))
    }

    fn route_class(&self) -> line6_devices::session::RouteClass {
        self.link.route_class()
    }

    // The matched opener already checked both drivers, claimed interface 1
    // and selected its alternate setting.
    fn detach_if_active(&mut self) -> Result<(), IdentityFailure> {
        Ok(())
    }
    fn claim_interface(&mut self) -> Result<(), IdentityFailure> {
        Ok(())
    }
    fn set_alternate(&mut self) -> Result<(), IdentityFailure> {
        Ok(())
    }
    fn detach_succeeded(&self) -> bool {
        false
    }
    fn claim_succeeded(&self) -> bool {
        true
    }

    fn drain_identity_input(
        &mut self,
        cancel: &AtomicBool,
        counts: &mut IdentityInput,
    ) -> Result<(), IdentityFailure> {
        self.queued.clear();
        self.decoder = SysexDecoder::default();
        drain_identity_input(cancel, counts, |wait| {
            self.link
                .read(wait)
                .map_err(|_| IdentityFailure::ReadFailed)
        })
    }

    fn send_identity_request(&mut self) -> Result<(), IdentityFailure> {
        self.link
            .write(&read_session::IDENTITY_REQUEST)
            .map_err(|_| IdentityFailure::SendFailed)?;
        self.deadline = self.link.elapsed() + identity_stage::REPLY_TIMEOUT;
        Ok(())
    }

    fn poll_reply(&mut self, cancel: &AtomicBool) -> Result<Option<Vec<u8>>, IdentityFailure> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(IdentityFailure::Cancelled);
            }
            if let Some(frame) = self.queued.pop_front() {
                return Ok(Some(frame));
            }
            let remaining = self.deadline.saturating_sub(self.link.elapsed());
            if remaining.is_zero() {
                return Ok(None);
            }
            if let Some(packet) = self
                .link
                .read(remaining.min(identity_stage::READ_POLL))
                .map_err(|_| IdentityFailure::ReadFailed)?
            {
                self.queued.extend(
                    decode_interrupt_packet(&mut self.decoder, &packet)
                        .map_err(|_| IdentityFailure::ReadFailed)?,
                );
            }
        }
    }

    fn take_orphan_end(&mut self) -> bool {
        false
    }
    fn take_scripted_cancel(&mut self) -> bool {
        false
    }
    fn release_interface(&mut self) -> Result<(), IdentityFailure> {
        self.release_attempted = true;
        (self.finish)(&mut self.link).map_err(|_| {
            self.release_failed = true;
            IdentityFailure::CleanupFailed
        })
    }
    fn needs_driver_return(&self) -> bool {
        false
    }
    fn reattach_driver(&mut self) -> Result<(), IdentityFailure> {
        Ok(())
    }
    fn release_attempted(&self) -> bool {
        self.release_attempted
    }
    fn reattach_attempted(&self) -> bool {
        false
    }
    fn release_failed(&self) -> bool {
        self.release_failed
    }
    fn reattach_failed(&self) -> bool {
        false
    }
}

/// One Variax identity request. Gate G2 only: this does not require the
/// settings-read gate. The lock is checked before any USB enumeration.
pub fn read_identity(
    cancel: &AtomicBool,
) -> Result<identity_stage::IdentityPair, identity_stage::IdentifyError> {
    read_identity_for(cancel, None)
}

#[cfg(all(not(test), target_os = "linux"))]
pub(crate) fn read_identity_at(
    cancel: &AtomicBool,
    path: &str,
    address: u8,
) -> Result<identity_stage::IdentityPair, identity_stage::IdentifyError> {
    read_identity_for(cancel, Some((path, address)))
}

fn read_identity_for(
    cancel: &AtomicBool,
    attachment: Option<(&str, u8)>,
) -> Result<identity_stage::IdentityPair, identity_stage::IdentifyError> {
    // Gate G2 is the first check. Nothing below runs while it is locked.
    if hardware_gates::is_locked(Gate::IdentityRequest)
        || hardware_gates::is_locked(Gate::OsDiscovery)
    {
        return Err(identity_stage::IdentifyError::Locked);
    }
    // A test build stops here, before enumeration, even though G2 is open.
    // The normal app may open USB only when the user runs step 2.
    #[cfg(test)]
    {
        let _ = (cancel, attachment);
        Err(identity_stage::IdentifyError::Locked)
    }
    #[cfg(not(test))]
    {
        if cancel.load(Ordering::Relaxed) {
            return Err(open_stopped(IdentityFailure::Cancelled));
        }
        let rig = line6_devices::device_lock::DeviceLock::acquire().map_err(|error| {
            open_stopped(match error {
                line6_devices::device_lock::LockError::Busy
                | line6_devices::device_lock::LockError::BusyHere => IdentityFailure::RigBusy,
                line6_devices::device_lock::LockError::Unavailable(_) => {
                    IdentityFailure::LockUnavailable
                }
            })
        })?;
        identity_on(
            || {
                observe_boundary(legacy::VARIAX_ROUTE, Stage::Open, || {
                    Session::open_handle(attachment.map(|(path, address)| (&rig, path, address)))
                })
            },
            cancel,
            identity_stage::run_identity_exchange,
        )
        .and_then(identity_stage::exchange_result)
    }
}

/// Use the Device check exchange against the expected attachment while the
/// caller holds the rig lock. Only an observed orphan tail permits one resend.
#[cfg(all(not(test), target_os = "linux"))]
pub fn read_discovery_identity(
    rig: &DeviceLock,
    (path, address): (&str, u8),
    cancel: &AtomicBool,
) -> Result<identity_stage::DiscoveryIdentity, identity_stage::IdentifyError> {
    use identity_stage::IdentifyError;
    hardware_gates::run_if_unlocked(Gate::OsDiscovery, || {
        hardware_gates::run_if_unlocked(Gate::IdentityRequest, || {
            Ok(identity_on(
                || Session::open_handle(Some((rig, path, address))),
                cancel,
                identity_stage::run_discovery_exchange,
            )
            .and_then(identity_stage::discovery_result))
        })
    })
    .unwrap_or(Err(IdentifyError::Locked))
}

/// Open interface 1 for the attachment supplied by a verified editor tab.
/// The caller checks its operation's gate before acquiring the rig lock.
/// Dropping the returned link releases the interface and then the lock.
pub fn open_variax_bridge(
    rig: DeviceLock,
    (path, address): (&str, u8),
) -> Result<UsbInterfaceLink, String> {
    with_variax_bridge_gates(legacy::VARIAX_OPEN_AVAILABLE, || {
        UsbInterfaceLink::open_attachment(USB, path, address, rig)
    })
}

/// Open interface 1 for a verified editor attachment using the worker's lock.
/// Check the operation's gate before acquiring the lock, then pass the same
/// lock to Follow or Refresh. Finish or drop the link before releasing the lock.
pub fn open_variax_bridge_borrowed<'rig>(
    rig: &'rig DeviceLock,
    (path, address): (&str, u8),
) -> Result<UsbInterfaceLink<&'rig DeviceLock>, String> {
    with_variax_bridge_gates(legacy::VARIAX_OPEN_AVAILABLE, || {
        UsbInterfaceLink::open_attachment_borrowed(USB, path, address, rig)
    })
}

/// Open the Mac Variax library transport for the editor's verified attachment.
/// The caller checks the library operation's gates and holds the rig lock
/// through the shared reader and the link's checked `finish`.
#[cfg(target_os = "macos")]
pub fn open_macos_variax_bridge_borrowed<'rig>(
    rig: &'rig DeviceLock,
    registry_id: u64,
    (path, address): (&str, u8),
) -> Result<UsbInterfaceLink<&'rig DeviceLock>, String> {
    use line6_devices::transport::usb::macos::{Attachment, open_ready_attachment};

    if cfg!(test) {
        return Err("test builds do not open a USB device".into());
    }
    hardware_gates::run_if_unlocked(Gate::OsDiscovery, || {
        hardware_gates::run_if_unlocked(Gate::IdentityRequest, || {
            let expected = Attachment {
                path: path.into(),
                address,
            };
            open_ready_attachment(rig, USB, registry_id, &expected, || Ok(()))
        })
    })
}

fn with_variax_bridge_gates<T>(
    legacy_available: bool,
    open: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    if !legacy_available {
        return Err(crate::MAC_CONNECTION_UNAVAILABLE.into());
    }
    if cfg!(test) {
        return Err("test builds do not open a USB device".into());
    }
    hardware_gates::run_if_unlocked(Gate::OsDiscovery, || {
        hardware_gates::run_if_unlocked(Gate::IdentityRequest, open)
    })
}

pub fn read_current(cancel: &AtomicBool) -> Result<CurrentPreset, String> {
    // A test build stops before enumeration, even with every gate open.
    if cfg!(test) {
        return Err("test builds do not open a USB device".into());
    }
    hardware_gates::run_if_unlocked(Gate::IdentityRequest, || {
        hardware_gates::run_if_unlocked(Gate::CurrentSettingsRead, || {
            let _rig = line6_devices::device_lock::DeviceLock::acquire()
                .map_err(|error| error.to_string())?;
            let mut session = Session::open()?;
            let operation = read_session::read_current_on(&mut session, cancel);
            let cleanup = session.cleanup();
            match (operation, cleanup) {
                (Ok(value), Ok(())) => Ok(value),
                (Err(error), Ok(())) => Err(error),
                (Ok(_), Err(error)) => Err(error),
                (Err(error), Err(cleanup)) => Err(format!("{error}; {cleanup}")),
            }
        })
    })
}

/// Open the standalone bridge at the observed attachment under the existing
/// discovery and identity gates. A bridge on USB can have an empty VDI port.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub fn open_variax_interface<'rig>(
    rig: &'rig DeviceLock,
    (path, address): (&str, u8),
    registry_id: Option<u64>,
    stopping: impl Fn() -> bool,
) -> Result<UsbInterfaceLink<&'rig DeviceLock>, String> {
    if cfg!(test) {
        return Err("test builds do not open a USB device".into());
    }
    if cfg!(target_os = "windows") {
        hardware_gates::run_windows_variax_interface(|| Ok(()))?;
    }
    hardware_gates::run_if_unlocked(Gate::OsDiscovery, || {
        hardware_gates::run_if_unlocked(Gate::IdentityRequest, || {
            line6_devices::transport::usb::variax_interface::open(
                rig,
                path,
                address,
                registry_id,
                || {
                    if stopping() {
                        Err("Variax USB connection cancelled.".into())
                    } else {
                        Ok(())
                    }
                },
            )
        })
    })
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub fn check_variax_interface<'rig>(
    rig: &'rig DeviceLock,
    location: (&str, u8),
    registry_id: Option<u64>,
    stopping: impl Fn() -> bool,
) -> Result<UsbInterfaceLink<&'rig DeviceLock>, String> {
    let mut link = open_variax_interface(rig, location, registry_id, &stopping)?;
    let ready = link.variax_interface_guitar_present().and_then(|present| {
        if stopping() {
            Err("Variax USB connection cancelled.".into())
        } else if !present {
            Err("No guitar is attached to the Variax USB Interface.".into())
        } else {
            Ok(())
        }
    });
    if let Err(error) = ready {
        return Err(match link.finish() {
            Ok(()) => error,
            Err(cleanup) => format!("{error} Cleanup: {cleanup}"),
        });
    }
    Ok(link)
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub fn identify_variax_interface_on(
    link: &mut impl line6_devices::session::Link,
    stopping: &dyn Fn() -> bool,
) -> Result<Option<line6_devices::family::variax::Identified>, String> {
    use line6_devices::gate::{GatePolicy, Operation};
    use line6_devices::session::{Quiet, Session};

    struct IdentityOnly;
    impl GatePolicy for IdentityOnly {
        fn allows(&self, operation: Operation) -> bool {
            operation == Operation::VariaxIdentity
                && !hardware_gates::is_locked(Gate::IdentityRequest)
        }
    }
    let mut log = Quiet;
    let mut session = Session::new(link, &IdentityOnly, &mut log);
    line6_devices::family::variax::identify_if_present_cancellable(&mut session, None, stopping)
}

#[cfg(test)]
mod tests {
    #[derive(Default)]
    struct MacFake {
        packets: std::collections::VecDeque<Vec<u8>>,
        stale: std::collections::VecDeque<Vec<u8>>,
        written: Vec<Vec<u8>>,
        elapsed: super::Duration,
        released: usize,
        fail_release: bool,
    }

    impl line6_devices::session::Link for MacFake {
        fn path(&self) -> line6_devices::session::Path {
            line6_devices::session::Path::VariaxViaPodxt
        }
        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.written.push(bytes.to_vec());
            Ok(())
        }
        fn read(&mut self, wait: super::Duration) -> Result<Option<Vec<u8>>, String> {
            let packet = if self.written.is_empty() {
                self.stale.pop_front()
            } else {
                self.packets.pop_front()
            };
            if packet.is_none() {
                self.elapsed += wait;
            }
            Ok(packet)
        }
        fn elapsed(&self) -> super::Duration {
            self.elapsed
        }
        fn pause(&mut self, duration: super::Duration) {
            self.elapsed += duration;
        }
    }

    #[test]
    fn mac_device_check_keeps_one_request_ambiguity_and_cleanup_rules() {
        use super::*;

        let reply = identity_stage::guitar_reply();
        for (packets, fail_release, failure) in [
            (
                vec![reply[..16].to_vec(), reply[16..].to_vec()],
                false,
                None,
            ),
            (vec![vec![0xf7]], false, Some(IdentityFailure::TimedOut)),
            (vec![reply.clone(), reply.clone()], false, None),
            (
                vec![reply.clone(), identity_stage::bridge_reply()],
                false,
                Some(IdentityFailure::Ambiguous),
            ),
            (
                vec![reply.clone()],
                true,
                Some(IdentityFailure::CleanupFailed),
            ),
        ] {
            let fake = MacFake {
                packets: packets.into(),
                stale: [identity_stage::bridge_reply(), reply[..16].to_vec()].into(),
                fail_release,
                ..Default::default()
            };
            let mut adapter = MacIdentity::new(fake, |wire| {
                wire.released += 1;
                if wire.fail_release {
                    Err("fake release failure".into())
                } else {
                    Ok(())
                }
            });
            let result =
                identity_stage::run_identity_exchange(&mut adapter, &AtomicBool::new(false));
            assert_eq!(result.failure, failure);
            assert_eq!(
                adapter.link.written,
                [read_session::IDENTITY_REQUEST.to_vec()]
            );
            assert_eq!(adapter.link.released, 1);
            assert!(!result.reattach_attempted);
        }
    }

    use super::*;
    #[test]
    fn legacy_bridge_refuses_macos_before_the_test_guard_without_opening() {
        for (legacy_available, expected) in [
            (false, crate::MAC_CONNECTION_UNAVAILABLE),
            (true, "test builds do not open a USB device"),
        ] {
            assert_eq!(
                with_variax_bridge_gates::<()>(legacy_available, || panic!("refused route")),
                Err(expected.into())
            );
        }
    }

    #[test]
    fn a_test_build_stops_before_usb_enumeration_or_open() {
        // Every gate is released (2026-11-23); the test-build guard still
        // returns before any USB enumeration.
        let error = read_current(&AtomicBool::new(false))
            .err()
            .expect("a test build must not read a device");
        assert!(error.contains("test builds do not open"), "{error}");
    }

    #[test]
    fn automatic_identity_refused_open_never_runs_the_exchange() {
        let error = identity_on::<identity_stage::ScriptedIdentity>(
            || Err("Access denied".into()),
            &AtomicBool::new(false),
            |_, _| panic!("refused open must not detach or send"),
        )
        .unwrap_err();
        assert!(matches!(
            error,
            identity_stage::IdentifyError::Failed(identity_stage::IdentifyStop {
                failure: IdentityFailure::AccessDenied,
                cleanup_ran: false,
                ..
            })
        ));
    }

    #[test]
    fn access_denied_is_named_apart_from_a_failed_open_or_send() {
        let denied = open_failure_kind(
            "Cannot open PODxt Live USB control: Access denied (insufficient permissions). USB device access permission may be required.",
        );
        assert_eq!(denied, IdentityFailure::AccessDenied);
        let sentence = denied.sentence();
        assert!(sentence.contains("not sent"), "{sentence}");
        assert!(sentence.contains("not detached"), "{sentence}");
        assert_ne!(sentence, IdentityFailure::OpenFailed.sentence());
        assert_ne!(sentence, IdentityFailure::SendFailed.sentence());
        assert_ne!(sentence, IdentityFailure::ReadFailed.sentence());
        assert_eq!(
            open_failure_kind("expected one PODxt Live, found 0"),
            IdentityFailure::OpenFailed
        );
        assert!(IdentityFailure::OpenFailed.sentence().contains("not sent"));
        assert!(
            IdentityFailure::SendFailed
                .sentence()
                .contains("not accepted")
        );
        assert!(
            IdentityFailure::ReadFailed
                .sentence()
                .contains("could not be read")
        );
    }

    #[test]
    fn captured_split_reply_and_a_leading_status_nibble_both_reassemble() {
        let whole = identity_stage::guitar_reply();
        assert_eq!(whole.len(), 17);
        let (body, end) = whole.split_at(16);
        let mut decoder = SysexDecoder::default();
        assert!(
            decode_interrupt_packet(&mut decoder, body)
                .unwrap()
                .is_empty()
        );
        let messages = decode_interrupt_packet(&mut decoder, end).unwrap();
        assert_eq!(messages, vec![whole.clone()]);
        let parsed = crate::midi::Identity::parse(&messages[0]).unwrap();
        assert_eq!(parsed.product_id(), identity_stage::GUITAR_PRODUCT);
        assert_eq!(parsed.version_string(), identity_stage::GUITAR_VERSION);

        let mut wide = [0u8; identity_stage::LISTEN_BYTES];
        wide[..body.len()].copy_from_slice(body);
        let mut decoder = SysexDecoder::default();
        assert!(
            decode_interrupt_packet(&mut decoder, &wide[..body.len()])
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            decode_interrupt_packet(&mut decoder, end).unwrap(),
            vec![whole.clone()]
        );

        let mut led = body.to_vec();
        led[0] = 0xf2;
        let mut decoder = SysexDecoder::default();
        assert!(
            decode_interrupt_packet(&mut decoder, &led)
                .unwrap()
                .is_empty()
        );
        let messages = decode_interrupt_packet(&mut decoder, end).unwrap();
        assert_eq!(messages[0][0], 0xf0);
        assert_eq!(messages, vec![whole]);
        assert_eq!(identity_stage::LISTEN_BYTES, 16);
        assert_eq!(identity_stage::LISTEN_BYTES, identity_stage::WRITE_CHUNK);
    }

    #[test]
    fn identity_entry_does_not_open_usb_from_a_test_build() {
        assert!(!hardware_gates::is_locked(Gate::IdentityRequest));
        assert!(!hardware_gates::is_locked(Gate::CurrentSettingsRead));
        // G2 is open, but this is a test build: the call returns before
        // enumeration. It must not be used as a live check.
        let error = read_identity(&AtomicBool::new(false)).expect_err("tests do not open USB");
        assert!(matches!(error, identity_stage::IdentifyError::Locked));
    }
}
