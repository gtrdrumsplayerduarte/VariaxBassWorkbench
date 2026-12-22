//! Standalone Line 6 Variax USB Interface (VUI), USB product 0x534d.

use super::{InterfaceSpec, UsbInterfaceLink, attachment_path};
use crate::device_lock::DeviceLock;
use crate::session::{Path, RouteClass};
use rusb::{Device, GlobalContext};
use std::time::{Duration, Instant};

pub const USB_ID: (u16, u16) = (0x0e41, 0x534d);

pub(super) const SPEC: InterfaceSpec = InterfaceSpec {
    vendor: USB_ID.0,
    product: USB_ID.1,
    interface: 0,
    altsetting: 1,
    endpoint_out: 0x01,
    endpoint_in: 0x82,
    // OUR TESTS ONLY: 64-byte packets, as the Variax 500 Lab (pyusb) that
    // sends 0x43 without freezing the guitar. Upstream uses 32.
    packet: 64,
    chunk_gap: Duration::ZERO,
    // This is the existing Variax request vocabulary. RouteClass identifies
    // the physical connection and determines whether it needs a PODxt relay.
    path: Path::VariaxViaPodxt,
};

const STATUS_TIMEOUT: Duration = Duration::from_secs(1);
const REQUEST: u8 = 0x67;

pub(super) const fn route() -> RouteClass {
    if cfg!(target_os = "macos") {
        RouteClass::MacVariaxUsbInterface
    } else if cfg!(target_os = "windows") {
        RouteClass::WindowsVariaxUsbInterface
    } else {
        RouteClass::LinuxVariaxUsbInterface
    }
}

#[derive(Debug)]
pub struct Attachment {
    pub path: String,
    pub address: u8,
    pub registry_id: Option<u64>,
}

fn attachment(device: &Device<GlobalContext>) -> Option<Attachment> {
    let desc = device.device_descriptor().ok()?;
    if (desc.vendor_id(), desc.product_id()) != USB_ID {
        return None;
    }
    let ports = device.port_numbers().ok()?;
    if ports.is_empty() {
        return None;
    }
    #[cfg(target_os = "macos")]
    let registry_id = Some(device.darwin_registry_entry_id().ok()?);
    #[cfg(not(target_os = "macos"))]
    let registry_id = None;
    Some(Attachment {
        path: attachment_path(device.bus_number(), &ports),
        address: device.address(),
        registry_id,
    })
}

pub fn attachments() -> Result<Vec<Attachment>, String> {
    check_platform()?;
    let devices = super::enumerate_devices(|error| format!("USB inventory: {error}"))?;
    Ok(devices
        .iter()
        .filter_map(|device| attachment(&device))
        .collect())
}

fn check_platform() -> Result<(), String> {
    if cfg!(test) {
        return Err("Test builds do not enumerate or open USB devices.".into());
    }
    if !cfg!(any(target_os = "linux", target_os = "macos", target_os = "windows")) {
        return Err("The Variax USB Interface route requires Linux, macOS or Windows.".into());
    }
    Ok(())
}

pub fn open<'rig>(
    rig: &'rig DeviceLock,
    path: &str,
    address: u8,
    registry_id: Option<u64>,
    before_claim: impl FnOnce() -> Result<(), String>,
) -> Result<UsbInterfaceLink<&'rig DeviceLock>, String> {
    check_platform()?;
    let route = route();
    crate::session::observe_boundary(route, crate::session::Stage::Open, || {
        let devices = super::enumerate_devices(|error| format!("USB inventory: {error}"))?;
        let mut matches = devices.iter().filter(|device| {
            attachment(device).is_some_and(|found| {
                found.path == path && found.address == address && found.registry_id == registry_id
            })
        });
        let device = matches
            .next()
            .ok_or("The Variax USB Interface attachment changed.")?;
        if matches.next().is_some() {
            return Err("The Variax USB Interface attachment is ambiguous.".into());
        }
        let spec = descriptor_profile(&device)?;
        let link = UsbInterfaceLink::open_handle(spec, &device, rig)?;
        before_claim()?;
        link.prepare_checked(|link| {
            #[cfg(target_os = "macos")]
            {
                match link.handle.active_configuration() {
                    Ok(1) => {}
                    Ok(0) => link
                        .handle
                        .set_active_configuration(1)
                        .map_err(|error| format!("Activate Variax USB Interface: {error}"))?,
                    Ok(other) => {
                        return Err(format!("Unexpected Variax USB configuration {other}."));
                    }
                    Err(error) => return Err(format!("Read Variax USB configuration: {error}")),
                }
            }
            link.prepare()?;
            #[cfg(target_os = "macos")]
            link.prepare_variax_input(rig)?;
            Ok(())
        })
    })
}

fn descriptor_profile(device: &Device<GlobalContext>) -> Result<InterfaceSpec, String> {
    #[cfg(target_os = "macos")]
    let config = device.config_descriptor(0);
    #[cfg(not(target_os = "macos"))]
    let config = device.active_config_descriptor();
    let config = config.map_err(|error| format!("Variax USB configuration descriptor: {error}"))?;
    if config.number() != 1 {
        return Err("Unexpected Variax USB Interface configuration.".into());
    }
    let mut settings = config
        .interfaces()
        .flat_map(|interface| interface.descriptors());
    let setting = settings
        .find(|alt| {
            alt.interface_number() == SPEC.interface && alt.setting_number() == SPEC.altsetting
        })
        .ok_or("Variax USB Interface 0 alternate 1 is unavailable.")?;
    for address in [SPEC.endpoint_in, SPEC.endpoint_out] {
        if !setting.endpoint_descriptors().any(|ep| {
            ep.address() == address
                && ep.transfer_type() == rusb::TransferType::Interrupt
                && usize::from(ep.max_packet_size()) == SPEC.packet
        }) {
            return Err(format!(
                "Unexpected Variax USB interrupt endpoint 0x{address:02x}."
            ));
        }
    }
    Ok(SPEC)
}

#[cfg(target_os = "linux")]
pub(super) fn verify_linux_binding(
    handle: &rusb::DeviceHandle<GlobalContext>,
    active: bool,
) -> Result<(), String> {
    use crate::family::variax::driver::linux::{Binding, check_interface};

    let device = handle.device();
    let ports = device
        .port_numbers()
        .map_err(|error| format!("USB port path: {error}"))?;
    let path = attachment_path(device.bus_number(), &ports);
    match check_interface(
        std::path::Path::new("/"),
        &path,
        device.address(),
        SPEC.interface,
    )? {
        Binding::Expected if active => Ok(()),
        Binding::Unbound if !active => Ok(()),
        Binding::Other(driver) => Err(format!("Unexpected Variax USB Interface driver {driver}.")),
        _ => Err("The Variax USB Interface driver binding changed.".into()),
    }
}

impl<Rig> UsbInterfaceLink<Rig> {
    /// Read the bridge's hardware sense bit. A USB match alone cannot establish
    /// the presence or identity of the guitar on the VDI cable.
    pub fn variax_interface_guitar_present(&self) -> Result<bool, String> {
        if !self.route.is_variax_usb_interface() || !self.claimed || self.finished {
            return Err("A claimed standalone Variax USB Interface is required.".into());
        }
        let start = Instant::now();
        guitar_present(
            |kind, value, index, data| {
                let left = STATUS_TIMEOUT.saturating_sub(start.elapsed());
                if left < Duration::from_millis(1) {
                    return Err("Variax USB Interface presence check timed out.".into());
                }
                let result = if kind == 0x40 {
                    self.handle
                        .write_control(kind, REQUEST, value, index, data, left)
                } else {
                    self.handle
                        .read_control(kind, REQUEST, value, index, data, left)
                };
                result.map_err(|error| format!("Variax USB Interface presence check: {error}"))
            },
            || start.elapsed() < STATUS_TIMEOUT,
        )
    }
}

fn guitar_present(
    mut transfer: impl FnMut(u8, u16, u16, &mut [u8]) -> Result<usize, String>,
    mut before_deadline: impl FnMut() -> bool,
) -> Result<bool, String> {
    // L6SeaMonkeyHW::GetOperatingStatus reads one byte at 0xff02.
    // L6SM turns the read into a vendor setup, length poll and data fetch.
    if transfer(0x40, 0x0121, 0xff02, &mut [])? != 0 {
        return Err("Invalid Variax USB Interface presence setup length.".into());
    }
    let mut data = [0];
    while before_deadline() {
        if transfer(0xc0, 0x0012, 0, &mut data)? != 1 {
            return Err("Short Variax USB Interface presence length reply.".into());
        }
        match data[0] {
            0xff => continue,
            1 => {
                if transfer(0xc0, 0x0013, 0, &mut data)? != 1 {
                    return Err("Short Variax USB Interface presence reply.".into());
                }
                return Ok(data[0] & 1 != 0);
            }
            _ => return Err("Invalid Variax USB Interface presence length reply.".into()),
        }
    }
    Err("Variax USB Interface presence check timed out.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_reads_status_bit_after_the_register_is_ready() {
        for (status, present) in [(0x80, false), (0x81, true)] {
            let mut script = [
                (0x40, 0x0121, 0xff02, None),
                (0xc0, 0x0012, 0, Some(0xff)),
                (0xc0, 0x0012, 0, Some(1)),
                (0xc0, 0x0013, 0, Some(status)),
            ]
            .into_iter();
            let observed = guitar_present(
                |kind, value, index, data| {
                    let (expected_kind, expected_value, expected_index, reply) =
                        script.next().unwrap();
                    assert_eq!(
                        (kind, value, index),
                        (expected_kind, expected_value, expected_index)
                    );
                    assert_eq!(data.len(), usize::from(reply.is_some()));
                    if let Some(reply) = reply {
                        data[0] = reply;
                    }
                    Ok(data.len())
                },
                || true,
            );
            assert_eq!(observed, Ok(present));
            assert!(script.next().is_none());
        }
    }

    #[test]
    fn presence_errors_without_a_complete_status_byte() {
        for length in [0, 2, 0xaa, 0xff] {
            let mut polls = 0;
            let result = guitar_present(
                |kind, value, _, data| {
                    if kind == 0x40 {
                        return Ok(0);
                    }
                    assert_eq!(value, 0x0012);
                    data[0] = length;
                    Ok(1)
                },
                || {
                    polls += 1;
                    polls <= 2
                },
            );
            assert!(result.is_err());
        }
    }
    #[test]
    fn standalone_transport_uses_raw_interrupt_chunks_and_does_not_normalize_midi() {
        let bytes: Vec<_> = (0..70).collect();
        let mut sent = Vec::new();
        super::super::write_packets(
            SPEC,
            &bytes,
            |endpoint, bytes, _| {
                assert_eq!(endpoint, 0x01);
                sent.push(bytes.to_vec());
                Ok(bytes.len())
            },
            |_| panic!("native USB transfer provides pacing"),
        )
        .unwrap();
        assert_eq!(sent.iter().map(Vec::len).collect::<Vec<_>>(), [32, 32, 6]);
        assert_eq!(sent.concat(), bytes);

        let incoming = [0xf0, 0x7e, 0x7f];
        let packet =
            super::super::read_packet(SPEC, Duration::ZERO, |endpoint, buffer, timeout| {
                assert_eq!(endpoint, 0x82);
                assert_eq!(buffer.len(), 32);
                assert!(!timeout.is_zero());
                buffer[..incoming.len()].copy_from_slice(&incoming);
                Ok(incoming.len())
            })
            .unwrap();
        assert_eq!(packet.as_deref(), Some(incoming.as_slice()));
    }
}
