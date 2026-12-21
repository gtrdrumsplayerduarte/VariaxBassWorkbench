//! Inactive operating-system contract adapters.
//!
//! These modules translate already supplied native negotiation/period data
//! into the common capture session. They do not enumerate endpoints, open or
//! initialize streams, load drivers, or provide an application start route.

#[cfg(target_os = "linux")]
pub mod linux_alsa;

/// Rust-owned software model of an ASIO-style callback boundary. This is not
/// a Windows adapter and does not load or call ASIO, Windows, or device APIs.
pub mod offline_asio;

/// Fake-backed direct-USB isochronous capture contract. This is not a native
/// macOS transport and cannot open or enumerate a device.
pub mod macos_usb;

/// Sealed software sources with explicit plan and prepare stages; no live backend.
pub mod software;

/// Fake-backed Windows mix-format and buffer contract, without Windows calls.
pub mod windows_wasapi;

/// Native Windows capture remains unimplemented; the fake-only WASAPI model
/// validates supported runtime formats but establishes no actual endpoint.
/// See `docs/reference/audio-capture-session.md` for the blocker.
#[cfg(target_os = "windows")]
pub const WINDOWS_ADAPTER_BLOCKER: &str = "Only a sealed fake-tested WASAPI mix-format and buffer contract is implemented. No Windows API or native stream path exists; actual endpoint presence, mix format, source-qualified channel/rate contract, and interface admission remain unknown. offline_asio is a separate software callback model.";

/// macOS capture remains inactive: the fake-only direct-USB contract has no
/// native transport, and no physical capture confirms the declared tuple.
/// See `docs/reference/audio-capture-session.md` for the exact blocker.
#[cfg(target_os = "macos")]
pub const MACOS_ADAPTER_BLOCKER: &str = "The fake-only direct-USB contract models interface 0 alternate 1 endpoint 0x82 and the Linux-declared 78125/2 stereo S24_3LE tuple; no native macOS USB transport is implemented, and physical format, channel order, valid bits, packet timing, and disconnect behavior remain unverified.";
