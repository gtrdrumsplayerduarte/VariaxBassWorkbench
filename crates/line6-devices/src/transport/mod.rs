//! Thin, replaceable links. Each implements [`crate::session::Link`] for one
//! [`crate::session::Path`]. Tests use in-memory links or local fixture descriptors.

pub mod physical_usb;
#[cfg(target_os = "linux")]
pub mod rawmidi;
#[cfg(feature = "usb")]
pub mod usb;
#[cfg(any(
    test,
    all(
        target_os = "windows",
        feature = "winmm-candidate",
        not(feature = "test-support")
    )
))]
pub mod winmm;

#[cfg(any(test, target_os = "windows"))]
pub mod windows_inventory;

/// Also visible to probe executables linked by a Cargo integration harness.
pub const TEST_DEVICE_ACCESS_DISABLED: bool = cfg!(any(test, feature = "test-support"));

/// Native device entry points return this in offline test builds.
pub const TEST_DEVICE_REFUSAL: &str = "Test builds disable native device access.";

use crate::session::{Path, RouteClass};
use std::time::Duration;

/// Native PODxt editor and probe connection offered by this build.
#[cfg(target_os = "linux")]
pub const HOST_PODXT_MIDI_ROUTE: RouteClass = RouteClass::LinuxPodxtRawMidi;
#[cfg(all(target_os = "macos", feature = "usb"))]
pub const HOST_PODXT_MIDI_ROUTE: RouteClass = RouteClass::MacUsbInterrupt;
#[cfg(not(any(target_os = "linux", all(target_os = "macos", feature = "usb"))))]
pub const HOST_PODXT_MIDI_ROUTE: RouteClass = RouteClass::Unspecified;

/// Where one control interface lives and how it frames writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterfaceSpec {
    pub vendor: u16,
    pub product: u16,
    pub interface: u8,
    pub altsetting: u8,
    pub endpoint_out: u8,
    pub endpoint_in: u8,
    pub packet: usize,
    pub chunk_gap: Duration,
    pub path: Path,
}

/// How a device's kernel driver exposes its Linux ALSA MIDI port.
#[derive(Clone, Copy, Debug)]
pub struct RawMidiSpec {
    pub card_id: &'static str,
    pub device: u32,
    pub path: Path,
}

impl RawMidiSpec {
    /// `card` is the index of the matching card in the OS metadata.
    pub fn device_node(self, card: u32) -> std::path::PathBuf {
        format!("/dev/snd/midiC{card}D{}", self.device).into()
    }
}
