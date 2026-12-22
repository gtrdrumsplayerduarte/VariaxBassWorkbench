//! A USB interrupt-interface link (libusb via `rusb`).
//!
//! Opening detaches the kernel driver from the one named interface only,
//! claims it and selects the altsetting; [`UsbInterfaceLink::finish`] releases
//! it and gives it back to the kernel driver. Other interfaces are untouched.

use crate::device_lock::DeviceLock;
use crate::session::{Boundary, Link, Path, RouteClass, Stage, observe_boundary};
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

// Compatibility exports for callers of the original USB adapter API (#214).
pub use super::InterfaceSpec;
pub use crate::family::variax::transport::VARIAX_VIA_PODXT_LIVE;

#[cfg(any(target_os = "macos", test))]
pub mod macos;
#[cfg(any(target_os = "macos", test))]
pub mod macos_inventory;
mod podxt;
pub mod variax_interface;
pub use podxt::PODXT_DIRECT_USB_APPROVED;
pub mod legacy;
pub mod variax_editor;

/// The single libusb enumeration entry point for the native adapters.
#[cfg(not(any(test, feature = "test-support")))]
pub fn enumerate_devices(
    describe: impl FnOnce(rusb::Error) -> String,
) -> Result<rusb::DeviceList<rusb::GlobalContext>, String> {
    rusb::devices().map_err(describe)
}

#[cfg(any(test, feature = "test-support"))]
pub fn enumerate_devices(
    _: impl FnOnce(rusb::Error) -> String,
) -> Result<rusb::DeviceList<rusb::GlobalContext>, String> {
    Err(super::TEST_DEVICE_REFUSAL.into())
}

/// Opens a device obtained from the gated USB inventory.
#[cfg(not(any(test, feature = "test-support")))]
pub fn open_device_handle(
    device: &rusb::Device<rusb::GlobalContext>,
    describe: impl FnOnce(rusb::Error) -> String,
) -> Result<rusb::DeviceHandle<rusb::GlobalContext>, String> {
    device.open().map_err(describe)
}

#[cfg(any(test, feature = "test-support"))]
pub fn open_device_handle(
    _: &rusb::Device<rusb::GlobalContext>,
    _: impl FnOnce(rusb::Error) -> String,
) -> Result<rusb::DeviceHandle<rusb::GlobalContext>, String> {
    Err(super::TEST_DEVICE_REFUSAL.into())
}

#[cfg(not(any(test, feature = "test-support")))]
pub fn claim_interface(
    handle: &rusb::DeviceHandle<rusb::GlobalContext>,
    interface: u8,
) -> rusb::Result<()> {
    handle.claim_interface(interface)
}

#[cfg(any(test, feature = "test-support"))]
pub fn claim_interface(_: &rusb::DeviceHandle<rusb::GlobalContext>, _: u8) -> rusb::Result<()> {
    Err(rusb::Error::NotSupported)
}

const WRITE_TIMEOUT: Duration = Duration::from_secs(1);

pub struct UsbInterfaceLink<Rig = Option<DeviceLock>> {
    spec: InterfaceSpec,
    route: RouteClass,
    #[cfg(not(target_os = "macos"))]
    handle: rusb::DeviceHandle<rusb::GlobalContext>,
    #[cfg(target_os = "macos")]
    handle: std::sync::Arc<rusb::DeviceHandle<rusb::GlobalContext>>,
    #[cfg(target_os = "macos")]
    variax_input: Option<macos::interrupt::VariaxInput>,
    opened: Instant,
    detached: bool,
    claimed: bool,
    finished: bool,
    _rig: Rig,
}

impl UsbInterfaceLink {
    pub fn open(spec: InterfaceSpec) -> Result<Self, String> {
        if (spec.vendor, spec.product) == variax_interface::USB_ID {
            return Err(
                "Use the selected attachment opener for the standalone Variax USB Interface."
                    .into(),
            );
        }

        #[cfg(target_os = "macos")]
        macos::check_open(spec, false)?;
        podxt::check_open(spec, false)?;
        let devices = enumerate_devices(|e| format!("USB list: {e}"))?;
        let found: Vec<_> = devices
            .iter()
            .filter(|d| {
                d.device_descriptor()
                    .is_ok_and(|d| d.vendor_id() == spec.vendor && d.product_id() == spec.product)
            })
            .collect();
        if found.len() != 1 {
            return Err(format!(
                "Expected one USB device {:04x}:{:04x}, found {}.",
                spec.vendor,
                spec.product,
                found.len()
            ));
        }
        Self::open_device(spec, &found[0], None)
    }

    /// Open direct MIDI on PODxt Live interface 0 of the named attachment.
    /// The lock is retained through release and verification of driver return.
    pub fn open_podxt_midi(path: &str, address: u8, rig: DeviceLock) -> Result<Self, String> {
        Self::open_attachment(podxt::SPEC, path, address, rig)
    }

    /// Select the verified attachment before opening or detaching anything.
    /// The link owns the rig lock until it is dropped, including during cleanup.
    pub fn open_attachment(
        spec: InterfaceSpec,
        path: &str,
        address: u8,
        rig: DeviceLock,
    ) -> Result<Self, String> {
        let device = with_matching_attachment(&rig, spec, path, address, Ok)?;
        Self::open_device(spec, &device, Some(rig))
    }

    /// Open the verified attachment while the worker keeps its rig lock.
    /// The returned link borrows that lock through interface and driver cleanup.
    ///
    /// ```compile_fail
    /// use line6_devices::device_lock::DeviceLock;
    /// use line6_devices::transport::usb::{UsbInterfaceLink, VARIAX_VIA_PODXT_LIVE};
    ///
    /// let rig = DeviceLock::acquire().unwrap();
    /// let mut link =
    ///     UsbInterfaceLink::open_attachment_borrowed(VARIAX_VIA_PODXT_LIVE, "8-2.1", 11, &rig)
    ///         .unwrap();
    /// drop(rig);
    /// link.finish().unwrap();
    /// ```
    pub fn open_attachment_borrowed<'rig>(
        spec: InterfaceSpec,
        path: &str,
        address: u8,
        rig: &'rig DeviceLock,
    ) -> Result<UsbInterfaceLink<&'rig DeviceLock>, String> {
        with_matching_attachment(rig, spec, path, address, |device| {
            UsbInterfaceLink::open_device(spec, &device, rig)
        })
    }

    /// Borrow only PODxt Live's Variax interface and verify its descriptors.
    /// Revalidate the paired attachment after obtaining the USB handle and
    /// before any detach, claim, or alternate-setting change.
    #[cfg(target_os = "linux")]
    pub fn open_variax_attachment_borrowed_checked<'rig>(
        path: &str,
        address: u8,
        rig: &'rig DeviceLock,
        before_claim: impl FnOnce() -> Result<(), String>,
    ) -> Result<UsbInterfaceLink<&'rig DeviceLock>, String> {
        let spec = VARIAX_VIA_PODXT_LIVE;
        observe_boundary(RouteClass::usb(spec.path), Stage::Open, || {
            with_matching_attachment(rig, spec, path, address, |device| {
                podxt::verify_descriptor(&device, spec)?;
                let link = UsbInterfaceLink::open_handle(spec, &device, rig)?;
                before_claim()?;
                link.prepare_checked(UsbInterfaceLink::prepare)
            })
        })
    }
}

impl<Rig> UsbInterfaceLink<Rig> {
    /// Start the existing interface-1 input without sending a request.
    pub fn arm_passive_variax_input(&mut self) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        self.arm_variax_input()?;
        Ok(())
    }

    fn open_device(
        spec: InterfaceSpec,
        device: &rusb::Device<rusb::GlobalContext>,
        rig: Rig,
    ) -> Result<Self, String> {
        let route = RouteClass::usb(spec.path);
        observe_boundary(route, Stage::Open, || {
            Self::open_prepared(spec, device, rig, route)
        })
    }

    fn open_prepared(
        spec: InterfaceSpec,
        device: &rusb::Device<rusb::GlobalContext>,
        rig: Rig,
        route: RouteClass,
    ) -> Result<Self, String> {
        if cfg!(target_os = "macos") || podxt::targets_interface(spec) {
            podxt::verify_descriptor(device, spec)?;
        }
        let mut link = Self::open_handle(spec, device, rig)?;
        link.route = route;
        link.prepare_checked(Self::prepare)
    }

    fn open_handle(
        spec: InterfaceSpec,
        device: &rusb::Device<rusb::GlobalContext>,
        rig: Rig,
    ) -> Result<Self, String> {
        let handle = open_device_handle(device, |error| {
            #[cfg(target_os = "macos")]
            return if spec == variax_interface::SPEC {
                format!("Open Variax USB Interface: {}", macos::open_error(error))
            } else {
                format!("Open PODxt Live USB: {}", macos::open_error(error))
            };
            #[cfg(not(target_os = "macos"))]
            format!("Cannot open the USB device: {error}")
        })?;
        Ok(Self {
            spec,
            route: if spec == variax_interface::SPEC {
                variax_interface::route()
            } else {
                RouteClass::usb(spec.path)
            },
            #[cfg(not(target_os = "macos"))]
            handle,
            #[cfg(target_os = "macos")]
            handle: std::sync::Arc::new(handle),
            #[cfg(target_os = "macos")]
            variax_input: None,
            opened: Instant::now(),
            detached: false,
            claimed: false,
            finished: false,
            _rig: rig,
        })
    }

    #[cfg(target_os = "macos")]
    fn prepare_variax_input(&mut self, rig: &DeviceLock) -> Result<(), String> {
        if self.spec == VARIAX_VIA_PODXT_LIVE || self.route.is_variax_usb_interface() {
            self.variax_input = Some(macos::interrupt::VariaxInput::new(
                &self.handle,
                rig,
                self.spec,
                self.route,
            )?);
        }
        Ok(())
    }

    fn prepare_checked(
        self,
        prepare: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<Self, String> {
        checked_prepare(self, prepare, Self::finish)
    }

    fn prepare(&mut self) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        observe_usb(self.route, Boundary::UsbDriverCheck, || {
            if self.route.is_variax_usb_interface() {
                macos::check_variax_interface_driver(&self.handle)
            } else {
                macos::check_interfaces(|number| self.handle.kernel_driver_active(number))
            }
        })?;
        // WinUSB has no kernel driver to detach: libusb can only open the
        // device when WinUSB is its function driver. Only the standalone
        // Variax USB Interface is offered on this route.
        #[cfg(target_os = "windows")]
        observe_usb(self.route, Boundary::UsbDriverCheck, || {
            if self.route.is_variax_usb_interface() {
                Ok(())
            } else {
                Err(String::from(
                    "Only the Variax USB Interface is supported through WinUSB on Windows.",
                ))
            }
        })?;
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let interface = self.spec.interface;
            let driver_active = observe_usb(self.route, Boundary::UsbDriverCheck, || {
                let active = self
                    .handle
                    .kernel_driver_active(interface)
                    .map_err(|e| format!("Kernel driver check: {e}"))?;
                #[cfg(target_os = "linux")]
                if podxt::targets_interface(self.spec) {
                    if !active {
                        return Err("PODxt Live interface 0 has no active kernel driver.".into());
                    }
                    podxt::require_driver(&self.handle)?;
                }
                #[cfg(target_os = "linux")]
                if self.route.is_variax_usb_interface() {
                    variax_interface::verify_linux_binding(&self.handle, active)?;
                }
                Ok::<_, String>(active)
            })?;
            if driver_active {
                observe_usb(self.route, Boundary::UsbDriverDetach, || {
                    self.handle.detach_kernel_driver(interface)
                })
                .map_err(|e| format!("Detach interface {interface}: {e}"))?;
                self.detached = true;
            }
        }
        self.claim_and_select()
    }

    fn claim_and_select(&mut self) -> Result<(), String> {
        let interface = self.spec.interface;
        prepare_interface(
            self.route,
            &mut self.claimed,
            || {
                claim_interface(&self.handle, interface).map_err(|error| {
                    #[cfg(target_os = "macos")]
                    return if self.route.is_variax_usb_interface() {
                        format!(
                            "Claim Variax USB Interface {interface}: {}",
                            macos::open_error(error)
                        )
                    } else {
                        format!(
                            "Claim PODxt Live interface {interface}: {}",
                            macos::open_error(error)
                        )
                    };
                    #[cfg(not(target_os = "macos"))]
                    format!("Claim interface {interface}: {error}")
                })
            },
            || {
                self.handle
                    .set_alternate_setting(interface, self.spec.altsetting)
                    .map_err(|e| {
                        format!(
                            "Altsetting {} on interface {interface}: {e}",
                            self.spec.altsetting
                        )
                    })
            },
        )?;
        settle_macos_claim(self.route, std::thread::sleep);
        #[cfg(target_os = "windows")]
        self.reset_winusb_pipes();
        Ok(())
    }

    /// WinUSB keeps each pipe's data toggle across a release and a later
    /// claim, while the interface returns to its first state: the second
    /// session then reads nothing until the cable is replugged (#262 Windows
    /// run, 2026-12-22). Resetting both pipes clears the toggle and any stale
    /// transfer. A failure is reported by the next exchange, so it is ignored.
    #[cfg(target_os = "windows")]
    fn reset_winusb_pipes(&self) {
        for endpoint in [self.spec.endpoint_in, self.spec.endpoint_out] {
            let _ = self.handle.clear_halt(endpoint);
        }
    }

    /// Bus and port path of the USB handle used for this capture.
    pub fn usb_port_path(&self) -> Result<String, String> {
        let device = self.handle.device();
        let ports = device
            .port_numbers()
            .map_err(|error| format!("USB port path: {error}"))?;
        Ok(attachment_path(device.bus_number(), &ports))
    }

    /// (kernel driver was detached, interface is claimed)
    pub fn state(&self) -> (bool, bool) {
        (self.detached, self.claimed)
    }

    fn return_detached_driver(&self) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if podxt::targets_interface(self.spec) {
            return podxt::return_driver(&self.handle);
        }
        observe_usb(self.route, Boundary::UsbDriverAttach, || {
            self.handle.attach_kernel_driver(self.spec.interface)
        })
        .map_err(|error| error.to_string())?;
        #[cfg(target_os = "linux")]
        if self.route.is_variax_usb_interface() {
            variax_interface::verify_linux_binding(&self.handle, true)?;
        }
        Ok(())
    }

    /// Release the interface and give it back to the kernel driver.
    pub fn finish(&mut self) -> Result<(), String> {
        if self.finished {
            return Ok(());
        }
        observe_boundary(self.route_class(), Stage::Release, || self.finish_checked())
    }

    fn finish_checked(&mut self) -> Result<(), String> {
        self.finished = true;
        #[cfg(target_os = "macos")]
        if let Some(input) = self.variax_input.take() {
            // If cancellation fails to retire the transfer, the adapter retains
            // the handle and rig lock. Releasing the interface is unsafe then.
            input.finish()?;
        }
        let interface = self.spec.interface;
        let mut errors = Vec::new();
        let verify_driver = self.claimed || self.detached;
        if self.claimed {
            match observe_usb(self.route, Boundary::UsbInterfaceRelease, || {
                self.handle.release_interface(interface)
            }) {
                Ok(()) => self.claimed = false,
                Err(e) => errors.push(format!("release interface {interface}: {e}")),
            }
        }
        if verify_driver {
            let result = if self.spec.path == Path::VariaxViaPodxt
                && !self.route.is_variax_usb_interface()
            {
                return_variax_driver(&self.handle, self.detached)
            } else if self.detached {
                self.return_detached_driver()
            } else {
                Ok(())
            };
            match result {
                Ok(()) => self.detached = false,
                Err(error) => errors.push(format!("reattach kernel driver: {error}")),
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

fn checked_prepare<T>(
    mut link: T,
    prepare: impl FnOnce(&mut T) -> Result<(), String>,
    finish: impl FnOnce(&mut T) -> Result<(), String>,
) -> Result<T, String> {
    if let Err(error) = prepare(&mut link) {
        return Err(match finish(&mut link) {
            Ok(()) => error,
            Err(cleanup) => format!("{error} Cleanup: {cleanup}"),
        });
    }
    Ok(link)
}

fn prepare_interface(
    route: RouteClass,
    claimed: &mut bool,
    claim: impl FnOnce() -> Result<(), String>,
    select: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    observe_usb(route, Boundary::UsbClaim, claim)?;
    *claimed = true;
    observe_usb(route, Boundary::UsbAlternate, select)
}

fn settle_macos_claim(route: RouteClass, wait: impl FnOnce(Duration)) {
    if !matches!(
        route,
        RouteClass::MacVariaxViaPodxtUsb
            | RouteClass::MacUsbInterrupt
            | RouteClass::MacVariaxUsbInterface
    ) {
        return;
    }
    let delay = Duration::from_millis(300);
    crate::session::record_boundary(
        route,
        Stage::Boundary(Boundary::UsbSettle),
        crate::session::Outcome::Started,
        Some(delay),
    );
    wait(delay);
    crate::session::record_boundary(
        route,
        Stage::Boundary(Boundary::UsbSettle),
        crate::session::Outcome::Succeeded,
        Some(delay),
    );
}

fn observe_usb<T, E>(
    route: RouteClass,
    boundary: Boundary,
    run: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    observe_boundary(route, Stage::Boundary(boundary), run)
}

#[cfg(target_os = "linux")]
fn driver_retry_delay(route: RouteClass, delay: Duration, wait: impl FnOnce(Duration)) {
    use crate::session::{Outcome, record_boundary};
    record_boundary(
        route,
        Stage::Boundary(Boundary::UsbDriverRetry),
        Outcome::Started,
        Some(delay),
    );
    wait(delay);
}

/// Verify the Variax driver after release, including a bounded retry if needed.
pub fn return_variax_driver(
    handle: &rusb::DeviceHandle<rusb::GlobalContext>,
    detached: bool,
) -> Result<(), String> {
    if super::TEST_DEVICE_ACCESS_DISABLED {
        return Err(super::TEST_DEVICE_REFUSAL.into());
    }
    #[cfg(target_os = "linux")]
    {
        let device = handle.device();
        let ports = device
            .port_numbers()
            .map_err(|error| format!("USB port path: {error}"))?;
        let path = attachment_path(device.bus_number(), &ports);
        crate::family::variax::driver::linux::restore(
            || variax_driver_binding(&path, device.address()),
            || {
                observe_usb(
                    RouteClass::LinuxVariaxViaPodxtUsb,
                    Boundary::UsbDriverAttach,
                    || handle.attach_kernel_driver(VARIAX_VIA_PODXT_LIVE.interface),
                )
                .map_err(|error| error.to_string())
            },
            detached,
            |delay| {
                driver_retry_delay(
                    RouteClass::LinuxVariaxViaPodxtUsb,
                    delay,
                    std::thread::sleep,
                )
            },
            |line| eprintln!("{line}"),
        )
        .inspect_err(|error| eprintln!("PODxt Live interface 1 cleanup: {error}"))
    }
    #[cfg(not(target_os = "linux"))]
    if detached {
        handle
            .attach_kernel_driver(VARIAX_VIA_PODXT_LIVE.interface)
            .map_err(|error| error.to_string())
    } else {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub use crate::family::variax::driver::linux::Binding as VariaxDriverBinding;

#[cfg(target_os = "linux")]
#[cfg(not(any(test, feature = "test-support")))]
pub fn variax_driver_binding(path: &str, address: u8) -> Result<VariaxDriverBinding, String> {
    crate::family::variax::driver::linux::check(std::path::Path::new("/"), path, address)
}

#[cfg(all(target_os = "linux", any(test, feature = "test-support")))]
pub fn variax_driver_binding(_: &str, _: u8) -> Result<VariaxDriverBinding, String> {
    Err(super::TEST_DEVICE_REFUSAL.into())
}

/// Claim and release a still-unbound Variax interface when recovery is authorized.
/// Recovery never detaches a driver or sends device messages. The caller
/// retains the rig lock through checked release and driver return.
#[cfg(target_os = "linux")]
pub fn reattach_variax_driver(
    rig: &DeviceLock,
    path: &str,
    address: u8,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if cfg!(any(test, feature = "test-support")) {
        return Err(super::TEST_DEVICE_REFUSAL.into());
    }
    let spec = VARIAX_VIA_PODXT_LIVE;
    recover_unbound_variax(
        || variax_driver_binding(path, address),
        || cancel.load(Ordering::Relaxed),
        || {
            with_attachment(rig, spec, path, address, |device| {
                podxt::verify_descriptor(&device, spec)?;
                UsbInterfaceLink::open_handle(spec, &device, rig)
            })
        },
        |link| {
            link.handle
                .kernel_driver_active(spec.interface)
                .map_err(|error| format!("Kernel driver check: {error}"))
        },
        |link| {
            // A fresh libusb handle has auto-detach off. If another driver
            // binds after the activity check, a busy claim fails safely.
            link.prepare_checked(UsbInterfaceLink::claim_and_select)?
                .finish()
        },
    )
}

#[cfg(target_os = "linux")]
fn recover_unbound_variax<L>(
    mut binding: impl FnMut() -> Result<VariaxDriverBinding, String>,
    cancelled: impl Fn() -> bool,
    open: impl FnOnce() -> Result<L, String>,
    driver_active: impl FnOnce(&L) -> Result<bool, String>,
    claim_and_finish: impl FnOnce(L) -> Result<(), String>,
) -> Result<(), String> {
    let check_cancel = || {
        if cancelled() {
            Err("Guitar interface recovery cancelled.".to_string())
        } else {
            Ok(())
        }
    };
    let mut still_unbound = || match binding()? {
        VariaxDriverBinding::Unbound => Ok(true),
        VariaxDriverBinding::Expected => Ok(false),
        VariaxDriverBinding::Other(driver) => {
            Err(format!("Unexpected guitar interface driver {driver}."))
        }
    };
    check_cancel()?;
    if !still_unbound()? {
        return Ok(());
    }
    let link = observe_usb(
        RouteClass::LinuxVariaxViaPodxtUsb,
        Boundary::RecoveryOpen,
        open,
    )?;
    check_cancel()?;
    if !still_unbound()? {
        return Ok(());
    }
    if observe_usb(
        RouteClass::LinuxVariaxViaPodxtUsb,
        Boundary::UsbDriverCheck,
        || driver_active(&link),
    )? {
        return if still_unbound()? {
            Err("A kernel driver became active on the guitar interface before the claim.".into())
        } else {
            check_cancel()
        };
    }
    check_cancel()?;
    claim_and_finish(link)?;
    check_cancel()
}

/// Apply an operation to the single USB device at the verified physical
/// port and enumeration address. Other devices of the same model are ignored.
#[cfg(not(target_os = "macos"))]
pub fn with_attachment<T>(
    rig: &DeviceLock,
    spec: InterfaceSpec,
    path: &str,
    address: u8,
    open: impl FnOnce(rusb::Device<rusb::GlobalContext>) -> Result<T, String>,
) -> Result<T, String> {
    with_matching_attachment(rig, spec, path, address, open)
}

fn with_matching_attachment<T>(
    _rig: &DeviceLock,
    spec: InterfaceSpec,
    path: &str,
    address: u8,
    open: impl FnOnce(rusb::Device<rusb::GlobalContext>) -> Result<T, String>,
) -> Result<T, String> {
    if (spec.vendor, spec.product) == variax_interface::USB_ID {
        return Err(
            "Use the selected attachment opener for the standalone Variax USB Interface.".into(),
        );
    }

    #[cfg(target_os = "macos")]
    macos::check_open(spec, true)?;
    podxt::check_open(spec, true)?;
    let devices = enumerate_devices(|e| format!("USB list: {e}"))?;
    with_matching_device(
        devices.iter(),
        |device| {
            device.device_descriptor().is_ok_and(|descriptor| {
                descriptor.vendor_id() == spec.vendor && descriptor.product_id() == spec.product
            }) && device.port_numbers().is_ok_and(|ports| {
                (!cfg!(target_os = "macos") || !ports.is_empty())
                    && matches_attachment(
                        (path, address),
                        device.bus_number(),
                        &ports,
                        device.address(),
                    )
            })
        },
        open,
    )
}

fn matches_attachment(expected: (&str, u8), bus: u8, ports: &[u8], address: u8) -> bool {
    address == expected.1 && attachment_path(bus, ports) == expected.0
}

fn attachment_path(bus: u8, ports: &[u8]) -> String {
    let ports = ports
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(".");
    format!("{bus}-{ports}")
}

fn with_matching_device<D, T>(
    devices: impl IntoIterator<Item = D>,
    matches: impl Fn(&D) -> bool,
    open: impl FnOnce(D) -> Result<T, String>,
) -> Result<T, String> {
    let mut matches = devices.into_iter().filter(matches);
    match (matches.next(), matches.next()) {
        (Some(device), None) => open(device),
        _ => Err("The PODxt Live USB attachment changed. Wait for automatic identity.".into()),
    }
}

impl<Rig> Drop for UsbInterfaceLink<Rig> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.finish();
        }
    }
}

impl<Rig> Link for UsbInterfaceLink<Rig> {
    fn physical_variax_presence(&self) -> Result<Option<bool>, String> {
        if self.route.is_variax_usb_interface() {
            self.variax_interface_guitar_present().map(Some)
        } else {
            Ok(None)
        }
    }

    fn route_class(&self) -> crate::session::RouteClass {
        self.route
    }

    fn path(&self) -> Path {
        self.spec.path
    }

    fn usb_packet_size(&self) -> Option<usize> {
        Some(self.spec.packet)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.write_usb_packets(bytes)
    }

    fn write_live_program(&mut self, bytes: &[u8]) -> Result<(), String> {
        // Synchronous interrupt writes wait for USB completion. Workbench
        // adds no host-side sleep between chunks of a live program.
        #[cfg(target_os = "macos")]
        self.arm_variax_input()?;
        self.write_usb_packets_using(native_paced(self.spec), bytes)
    }

    fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
        #[cfg(target_os = "macos")]
        if let Some(input) = &mut self.variax_input {
            return input.read(wait);
        }
        read_packet(self.spec, wait, |endpoint, packet, timeout| {
            self.handle.read_interrupt(endpoint, packet, timeout)
        })
    }

    fn elapsed(&self) -> Duration {
        self.opened.elapsed()
    }

    fn pause(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

impl<Rig> UsbInterfaceLink<Rig> {
    fn write_usb_packets(&mut self, bytes: &[u8]) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        self.arm_variax_input()?;
        self.write_usb_packets_using(self.spec, bytes)
    }

    #[cfg(target_os = "macos")]
    fn arm_variax_input(&mut self) -> Result<(), String> {
        if let Some(input) = &mut self.variax_input {
            input.arm()?;
        }
        Ok(())
    }

    fn write_usb_packets_using(&self, spec: InterfaceSpec, bytes: &[u8]) -> Result<(), String> {
        refuse_guarded_variax_sysex(bytes)?;
        dump_full_program(bytes);
        write_packets(
            spec,
            bytes,
            |endpoint, chunk, timeout| self.handle.write_interrupt(endpoint, chunk, timeout),
            std::thread::sleep,
        )
    }
}

/// OUR TESTS ONLY (windows-our-tests, never submitted): never send a Variax
/// store, bank-name write or a firmware/flash opcode, whatever the caller.
const GUARDED_VARIAX_OPCODES: [u8; 6] = [0x60, 0x61, 0x62, 0x63, 0x67, 0x6c];

fn refuse_guarded_variax_sysex(bytes: &[u8]) -> Result<(), String> {
    const HEADER: [u8; 6] = [0xf0, 0x00, 0x01, 0x0c, 0x07, 0x00];
    for (index, _) in bytes.iter().enumerate().filter(|(_, byte)| **byte == 0xf0) {
        let rest = &bytes[index..];
        if rest.len() > HEADER.len()
            && rest[..HEADER.len()] == HEADER
            && GUARDED_VARIAX_OPCODES.contains(&rest[HEADER.len()])
        {
            return Err(format!(
                "Test build guard: Variax opcode 0x{:02X} (store or flash) is never sent.",
                rest[HEADER.len()]
            ));
        }
    }
    Ok(())
}

/// OUR TESTS ONLY: keep a copy of every full program (0x43) sent, in
/// Documents/Rig Check/log/our-tests-sent, for offline comparison.
fn dump_full_program(bytes: &[u8]) {
    const HEADER: [u8; 7] = [0xf0, 0x00, 0x01, 0x0c, 0x07, 0x00, 0x43];
    if cfg!(test) || !bytes.starts_with(&HEADER) {
        return;
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let Some(home) = home else { return };
    let folder = std::path::Path::new(&home).join("Documents/Rig Check/log/our-tests-sent");
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis());
    let _ = std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(folder.join(format!("{millis}-0x43.syx")), bytes));
}

#[cfg(test)]
#[test]
fn test_build_guard_refuses_stores_and_flash_only() {
    let header = [0xf0, 0x00, 0x01, 0x0c, 0x07, 0x00];
    for opcode in GUARDED_VARIAX_OPCODES {
        let message = [&header[..], &[opcode, 0x00, 0xf7]].concat();
        assert!(refuse_guarded_variax_sysex(&message).is_err());
        let after = [&[0xc0, 0x05][..], &message].concat();
        assert!(refuse_guarded_variax_sysex(&after).is_err());
    }
    for opcode in [0x2a, 0x3b, 0x3c, 0x43, 0x4c, 0x44, 0x45] {
        let message = [&header[..], &[opcode, 0x00, 0xf7]].concat();
        assert!(refuse_guarded_variax_sysex(&message).is_ok());
    }
    assert!(refuse_guarded_variax_sysex(&[0xc0, 0x61]).is_ok());
}

fn native_paced(spec: InterfaceSpec) -> InterfaceSpec {
    InterfaceSpec {
        chunk_gap: Duration::ZERO,
        ..spec
    }
}

fn write_packets(
    spec: InterfaceSpec,
    bytes: &[u8],
    mut write: impl FnMut(u8, &[u8], Duration) -> rusb::Result<usize>,
    mut pause: impl FnMut(Duration),
) -> Result<(), String> {
    for chunk in bytes.chunks(spec.packet) {
        let sent = write(spec.endpoint_out, chunk, WRITE_TIMEOUT)
            .map_err(|error| format!("USB write: {error}"))?;
        if sent != chunk.len() {
            return Err("Short USB write.".into());
        }
        if !spec.chunk_gap.is_zero() {
            pause(spec.chunk_gap);
        }
    }
    Ok(())
}

fn read_packet(
    spec: InterfaceSpec,
    wait: Duration,
    read: impl FnOnce(u8, &mut [u8], Duration) -> rusb::Result<usize>,
) -> Result<Option<Vec<u8>>, String> {
    let mut packet = vec![0; spec.packet];
    // A zero timeout would mean "wait forever" in libusb.
    match read(
        spec.endpoint_in,
        &mut packet,
        wait.max(Duration::from_millis(1)),
    ) {
        Ok(length) => {
            packet.truncate(length);
            if podxt::targets_interface(spec) {
                podxt::normalize_received(&mut packet);
            }
            Ok(Some(packet))
        }
        Err(rusb::Error::Timeout) => Ok(None),
        Err(error) => Err(format!("USB read: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variax_live_upload_uses_the_same_packets_without_adding_host_sleep() {
        use std::cell::Cell;

        let spec = VARIAX_VIA_PODXT_LIVE;
        let mut frame = vec![0; 6566];
        frame[..7].copy_from_slice(&[0xf0, 0, 1, 0x0c, 7, 0, 0x43]);
        *frame.last_mut().unwrap() = 0xf7;
        let send = |spec| {
            let mut packets = Vec::new();
            let elapsed = Cell::new(Duration::ZERO);
            write_packets(
                spec,
                &frame,
                |endpoint, packet, _| {
                    assert_eq!(endpoint, 0x05);
                    let next_poll_ms = (elapsed.get().as_millis() as u64 / 4 + 1) * 4;
                    elapsed.set(Duration::from_millis(next_poll_ms));
                    packets.push(packet.to_vec());
                    Ok(packet.len())
                },
                |gap| elapsed.set(elapsed.get() + gap),
            )
            .unwrap();
            assert_eq!(packets.len(), 411);
            assert_eq!(packets.last().unwrap().len(), 6);
            assert_eq!(packets.concat(), frame);
            elapsed.get()
        };
        assert_eq!(send(spec), Duration::from_millis(3289));
        assert_eq!(send(native_paced(spec)), Duration::from_millis(1644));
    }

    #[cfg(target_os = "linux")]
    mod recovery {
        use super::*;
        use VariaxDriverBinding::{Expected, Other, Unbound};
        use std::cell::{Cell, RefCell};

        #[test]
        fn still_unbound_runs_one_checked_lifecycle() {
            let events = RefCell::new(Vec::new());
            recover_unbound_variax(
                || {
                    events.borrow_mut().push("binding");
                    Ok(Unbound)
                },
                || false,
                || {
                    events.borrow_mut().push("open exact attachment");
                    Ok(())
                },
                |&()| {
                    events.borrow_mut().push("kernel ownership");
                    Ok(false)
                },
                |()| {
                    events
                        .borrow_mut()
                        .push("claim, altsetting, checked finish");
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(
                events.into_inner(),
                [
                    "binding",
                    "open exact attachment",
                    "binding",
                    "kernel ownership",
                    "claim, altsetting, checked finish"
                ]
            );
        }

        #[test]
        fn driver_restored_before_recovery_skips_open() {
            recover_unbound_variax::<()>(
                || Ok(Expected),
                || false,
                || panic!("already restored"),
                |_| panic!("no handle"),
                |_| panic!("no claim"),
            )
            .unwrap();
        }

        #[test]
        fn driver_restored_while_opening_skips_claim() {
            let mut bindings = [Ok(Unbound), Ok(Expected)].into_iter();
            recover_unbound_variax(
                || bindings.next().unwrap(),
                || false,
                || Ok(()),
                |&()| panic!("binding already verified at the handle boundary"),
                |()| panic!("no claim"),
            )
            .unwrap();
        }

        #[test]
        fn driver_appearing_at_handle_boundary_never_detaches_or_claims() {
            for (fresh, succeeds) in [
                (Ok(Expected), true),
                (Ok(Other("foreign".into())), false),
                (Ok(Unbound), false),
                (Err("attachment changed".into()), false),
            ] {
                let mut bindings = [Ok(Unbound), Ok(Unbound), fresh].into_iter();
                let result = recover_unbound_variax(
                    || bindings.next().unwrap(),
                    || false,
                    || Ok(()),
                    |&()| Ok(true),
                    |()| panic!("active driver must see zero detach, claim, or release"),
                );
                assert_eq!(result.is_ok(), succeeds);
                assert!(
                    bindings.next().is_none(),
                    "check binding afresh after activity"
                );
            }
        }

        #[test]
        fn foreign_driver_or_replacement_after_open_stops_before_claim() {
            for changed in [
                Ok(Other("foreign".into())),
                Err("attachment changed".into()),
            ] {
                let mut bindings = [Ok(Unbound), changed].into_iter();
                let result = recover_unbound_variax(
                    || bindings.next().unwrap(),
                    || false,
                    || Ok(()),
                    |&()| panic!("attachment is no longer eligible"),
                    |()| panic!("no claim"),
                );
                assert!(result.is_err());
            }
        }

        #[test]
        fn cancellation_before_claim_or_during_cleanup_never_admits_identity() {
            for cancel_at_claim_boundary in [true, false] {
                let cancel = Cell::new(false);
                let finished = Cell::new(false);
                let error = recover_unbound_variax(
                    || Ok(Unbound),
                    || cancel.get(),
                    || Ok(()),
                    |&()| {
                        cancel.set(cancel_at_claim_boundary);
                        Ok(false)
                    },
                    |()| {
                        finished.set(true);
                        cancel.set(true);
                        Ok(())
                    },
                )
                .unwrap_err();
                assert_eq!(finished.get(), !cancel_at_claim_boundary);
                assert!(error.contains("cancelled"));
            }
        }

        #[test]
        fn busy_claim_or_failed_cleanup_propagates() {
            for failure in [
                "Claim interface 1: Busy",
                "release interface 1: failed",
                "driver return failed",
            ] {
                let result = recover_unbound_variax(
                    || Ok(Unbound),
                    || false,
                    || Ok(()),
                    |&()| Ok(false),
                    |()| Err(failure.into()),
                );
                assert_eq!(result, Err(failure.into()));
            }
        }
    }

    #[test]
    fn selects_verified_port_and_address_even_with_another_podxt_present() {
        let opened = with_matching_device(
            [(8, &[3][..], 10), (8, &[2, 1][..], 11)],
            |&(bus, ports, address)| matches_attachment(("8-2.1", 11), bus, ports, address),
            |(_, _, address)| Ok(address),
        );
        assert_eq!(opened, Ok(11));
    }

    #[test]
    fn changed_port_or_same_port_replug_leaves_the_driver_and_transport_untouched() {
        let result = with_matching_device(
            [(8, &[3][..], 11), (8, &[2, 1][..], 12)],
            |&(bus, ports, address)| matches_attachment(("8-2.1", 11), bus, ports, address),
            |_| -> Result<(), String> { panic!("mismatch must not open, detach, or send") },
        );
        assert!(result.unwrap_err().contains("USB attachment changed"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn borrowed_open_and_driver_return_leave_the_rig_locked_by_the_worker() {
        use std::cell::Cell;
        use std::fs::{self, File, TryLockError};

        struct FakeBridge<'rig> {
            _rig: &'rig DeviceLock,
            address: u8,
            lock_file: &'rig std::path::Path,
            finished: bool,
            driver_returns: &'rig Cell<usize>,
        }

        impl FakeBridge<'_> {
            fn finish(&mut self) {
                assert!(matches!(
                    File::open(self.lock_file).unwrap().try_lock(),
                    Err(TryLockError::WouldBlock)
                ));
                self.driver_returns.set(self.driver_returns.get() + 1);
                self.finished = true;
            }
        }

        impl Drop for FakeBridge<'_> {
            fn drop(&mut self) {
                if !self.finished {
                    self.finish();
                }
            }
        }

        let folder = std::env::temp_dir().join(format!(
            "variax-usb-borrowed-lock-test-{}",
            std::process::id()
        ));
        fs::create_dir(&folder).unwrap();
        let path = folder.join("lock");
        let rig = DeviceLock::acquire_test_lock(&path).unwrap();
        let candidates = [(8, &[2, 1][..], 11), (8, &[3][..], 12)];
        let driver_returns = Cell::new(0);
        let open = |(_, _, address)| {
            assert!(matches!(
                File::open(&path).unwrap().try_lock(),
                Err(TryLockError::WouldBlock)
            ));
            Ok(FakeBridge {
                _rig: &rig,
                address,
                lock_file: &path,
                finished: false,
                driver_returns: &driver_returns,
            })
        };

        for explicit_cleanup in [true, false] {
            let mut bridge = with_matching_device(
                candidates,
                |&(bus, ports, address)| matches_attachment(("8-2.1", 11), bus, ports, address),
                open,
            )
            .unwrap();
            assert_eq!(bridge.address, 11);
            if explicit_cleanup {
                bridge.finish();
            }
            drop(bridge);
            assert!(matches!(
                File::open(&path).unwrap().try_lock(),
                Err(TryLockError::WouldBlock)
            ));
        }
        let mismatch: Result<(), String> = with_matching_device(
            candidates,
            |&(bus, ports, address)| matches_attachment(("8-2.1", 12), bus, ports, address),
            |device| {
                let _bridge = open(device)?;
                panic!("mismatch must not detach or send")
            },
        );
        assert!(mismatch.is_err());
        assert_eq!(driver_returns.get(), 2);
        drop(rig);
        assert!(File::open(&path).unwrap().try_lock().is_ok());
        fs::remove_dir_all(&folder).unwrap();
    }
}

#[cfg(test)]
mod preparation_observation_tests {
    use super::*;
    use crate::session::{Outcome, with_observer};
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn mac_interface_preparation_settles_before_first_request() {
        let calls = RefCell::new(Vec::new());
        let mut claimed = false;
        prepare_interface(
            RouteClass::MacPodxtInterrupt,
            &mut claimed,
            || {
                calls.borrow_mut().push("claim");
                Ok(())
            },
            || {
                calls.borrow_mut().push("alternate");
                Ok(())
            },
        )
        .unwrap();
        settle_macos_claim(RouteClass::MacVariaxViaPodxtUsb, |delay| {
            assert_eq!(delay, Duration::from_millis(300));
            calls.borrow_mut().push("settle");
        });
        calls.borrow_mut().push("first request");
        assert!(claimed);
        assert_eq!(
            *calls.borrow(),
            ["claim", "alternate", "settle", "first request"]
        );
    }

    #[test]
    fn claim_settle_is_mac_only_and_records_the_wait() {
        let records = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&records);
        with_observer(Rc::new(move |event| sink.borrow_mut().push(event)), || {
            settle_macos_claim(RouteClass::LinuxVariaxViaPodxtUsb, |_| {
                panic!("Linux must not wait")
            });
            settle_macos_claim(RouteClass::MacVariaxViaPodxtUsb, |delay| {
                assert_eq!(delay, Duration::from_millis(300))
            });
        });
        let records = records.borrow();
        assert_eq!(records.len(), 2);
        assert!(
            records
                .iter()
                .all(|event| event.stage == Stage::Boundary(Boundary::UsbSettle))
        );
        assert_eq!(records[0].outcome, Outcome::Started);
        assert_eq!(records[1].outcome, Outcome::Succeeded);
    }

    #[test]
    fn injected_preparation_failures_preserve_claim_state_and_attempt_order() {
        for claim_fails in [true, false] {
            let records = Rc::new(RefCell::new(Vec::new()));
            let sink = Rc::clone(&records);
            let mut claimed = false;
            with_observer(Rc::new(move |event| sink.borrow_mut().push(event)), || {
                assert!(
                    prepare_interface(
                        RouteClass::MacPodxtInterrupt,
                        &mut claimed,
                        || if claim_fails {
                            Err("private claim".into())
                        } else {
                            Ok(())
                        },
                        || {
                            assert!(!claim_fails);
                            Err("private alternate".into())
                        },
                    )
                    .is_err(),
                );
            });
            assert_eq!(claimed, !claim_fails);
            let records = records.borrow();
            assert!(
                records
                    .iter()
                    .all(|event| event.route == RouteClass::MacPodxtInterrupt)
            );
            assert_eq!(records.len(), if claim_fails { 2 } else { 4 });
            let terminal = records.last().unwrap();
            assert_eq!(
                terminal.stage,
                Stage::Boundary(if claim_fails {
                    Boundary::UsbClaim
                } else {
                    Boundary::UsbAlternate
                })
            );
            assert_eq!(terminal.outcome, Outcome::Failed);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn injected_recovery_open_failure_is_observed_without_claim_or_retry() {
        let records = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&records);
        let result = with_observer(Rc::new(move |event| sink.borrow_mut().push(event)), || {
            recover_unbound_variax::<()>(
                || Ok(VariaxDriverBinding::Unbound),
                || false,
                || Err("private device location".into()),
                |_| panic!("no handle"),
                |_| panic!("no claim"),
            )
        });
        assert_eq!(
            result.as_ref().err().map(String::as_str),
            Some("private device location")
        );
        let records = records.borrow();
        assert_eq!(records.len(), 2);
        assert!(records.iter().all(|event| {
            event.route == RouteClass::LinuxVariaxViaPodxtUsb
                && event.stage == Stage::Boundary(Boundary::RecoveryOpen)
        }));
        assert_eq!(records[1].outcome, Outcome::Failed);
    }
}
