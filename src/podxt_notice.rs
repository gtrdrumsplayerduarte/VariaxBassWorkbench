//! Shared passive PODxt and Variax presence notices.
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PodxtProgram {
    pub channel: u8,
    pub observed_at: Instant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    )),
    allow(dead_code)
)]
pub enum Notice {
    Connected,
    Disconnected,
    PodxtProgram(PodxtProgram),
}

#[cfg(any(
    test,
    all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )
))]
const LINE6_HEADER: [u8; 4] = [0xf0, 0x00, 0x01, 0x0c];

#[cfg(any(
    test,
    all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )
))]
pub fn decode(frame: &[u8]) -> Option<Result<Notice, &'static str>> {
    if !frame.starts_with(&LINE6_HEADER) {
        return None;
    }
    match frame.get(4..6) {
        Some([0x03, 0x11]) if frame.len() == 11 => Some(Ok(if frame[9] == 0 {
            Notice::Disconnected
        } else {
            Notice::Connected
        })),
        Some([0x7f, 0x03]) if frame.len() == 12 => Some(Ok(Notice::Disconnected)),
        Some([0x03, 0x11] | [0x7f, 0x03]) => Some(Err("malformed notice length")),
        Some([0x03, 0x24]) => None,
        Some([0x03, _]) if frame.len() == 11 => Some(Err("unknown 03 notice opcode")),
        Some([0x7f, _]) if frame.len() == 12 => Some(Err("unknown 7F notice opcode")),
        _ => None,
    }
}
