//! Recovered Workbench 1.75 protocol. Hardware behavior is not yet validated.
//!
//! Sources: L6VariaxDevice, L6VariaxPatchManager, L6VariaxMIDITranscoder.
//! Physical access is source-locked. Persistent-operation byte descriptions are
//! private to memory-only simulation; no physical install/send path is enabled.

// Compile CLI and desktop unit tests with the library so their test-only sinks and
// library producers share the same types and session state.
#[cfg(any(test, feature = "gui"))]
extern crate self as variax_workbench;
#[cfg(all(test, feature = "gui"))]
#[path = "gui.rs"]
mod editor;
#[cfg(feature = "gui")]
#[doc(hidden)]
#[path = "shared/picker.rs"]
pub mod file_picker;
#[cfg(all(test, feature = "gui"))]
#[path = "../app/launcher.rs"]
mod launcher;
#[cfg(test)]
#[path = "cli/legacy.rs"]
mod legacy_cli;
#[cfg(test)]
mod legacy_cli_tests;
#[cfg(all(test, feature = "gui"))]
// Keep checking the desktop entry point with the test build's adapters.
const _: fn(std::iter::Empty<String>) -> Result<(), cli_output::CommandError> = launcher::launch;

use std::collections::BTreeMap;

#[cfg(any(test, debug_assertions))]
mod test_path_guard;

pub use families::variax::file::{
    bundle, document, edit, html as variax_html, model_catalog as variax_models,
    pickup_positions as variax_pickups, preset, tuning as variax_tuning,
};
pub use shared::file::{PathFacts, open_candidate, open_regular_file, path_facts};

/// The common release build number shown by Workbench and Rig Check.
pub const BUILD_NUMBER: &str = match option_env!("VARIAX_BUILD_NUMBER") {
    Some(number) => number,
    None => "dev",
};

/// The application version shown in desktop Help and CLI version output.
pub const APP_VERSION: &str = if env!("CARGO_PKG_VERSION_MINOR").len() == 1 {
    concat!(
        env!("CARGO_PKG_VERSION_MAJOR"),
        ".0",
        env!("CARGO_PKG_VERSION_MINOR")
    )
} else {
    concat!(
        env!("CARGO_PKG_VERSION_MAJOR"),
        ".",
        env!("CARGO_PKG_VERSION_MINOR")
    )
};

pub fn app_title() -> String {
    format!("Variax Workbench {APP_VERSION} (build {BUILD_NUMBER})")
}

#[doc(hidden)]
pub mod attachment_key;
pub mod body;
pub mod cli_actions;
#[doc(hidden)]
pub mod cli_device;
pub mod cli_output;
pub mod device_probe;
#[doc(hidden)]
pub mod device_stream;
#[doc(hidden)]
pub mod podxt_notice;
#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
#[doc(hidden)]
pub mod podxt_ordered;
#[cfg(feature = "usb")]
#[doc(hidden)]
pub mod podxt_save_state;

pub mod dsp;
pub mod factory_comparison;
pub mod factory_reference;
mod families;
pub mod string_volume;
#[doc(hidden)]
pub use families::hd500x::document as hd_editor;
#[doc(hidden)]
pub use families::podxt::current_store as podxt_current_store;
#[doc(hidden)]
#[path = "families/podxt/inspection.rs"]
pub mod podxt_inspection;
#[doc(hidden)]
pub use families::podxt::edit_buffer as podxt_edit_buffer;
pub use families::podxt::initial_refresh as podxt_initial_refresh;
#[doc(hidden)]
pub use families::podxt::live_actions as podxt_live_actions;
#[doc(hidden)]
pub use families::podxt::live_drafts as podxt_live_drafts;
pub use families::podxt::patch_transfer as podxt_patch_transfer;
#[doc(hidden)]
pub use families::variax::device_sync as variax_device_sync;
pub mod firmware;
pub mod firmware_notice;
pub mod hardware_gates;
#[cfg(all(target_os = "macos", feature = "gui"))]
pub mod macos_dialog;
#[path = "families/variax/editor_library.rs"]
pub mod variax_editor_library;
#[doc(hidden)]
#[path = "families/variax/live_buffer.rs"]
pub mod variax_live_buffer;

pub const MAC_CONNECTION_UNAVAILABLE: &str =
    "The Mac connection isn't available in this version yet.";
pub const WINDOWS_CONNECTION_UNAVAILABLE: &str =
    "The Windows connection isn't available in this version yet.";

/// The ordinary USB profile on macOS. Test builds use injected transports.
pub const fn macos_usb_available() -> bool {
    cfg!(all(target_os = "macos", feature = "usb", not(test)))
}

/// The superseded identity-only Rig Check path stays disabled while its
/// consumer switches to the ordinary USB profile.
pub const fn macos_owner_test_enabled() -> bool {
    false
}

/// The standalone Variax USB Interface route on Windows (libusb with WinUSB).
/// Test builds use injected transports.
pub const fn windows_usb_available() -> bool {
    cfg!(all(target_os = "windows", feature = "usb", not(test)))
        && !hardware_gates::WINDOWS_VARIAX_USB_INTERFACE_LOCKED
}

pub const fn offline_device_notice() -> Option<&'static str> {
    if cfg!(target_os = "windows") && !windows_usb_available() {
        Some(WINDOWS_CONNECTION_UNAVAILABLE)
    } else if cfg!(target_os = "macos") && !macos_usb_available() {
        Some(MAC_CONNECTION_UNAVAILABLE)
    } else {
        None
    }
}

#[doc(hidden)]
pub mod editor_download;
pub mod host;
pub mod identity_stage;
#[cfg(feature = "usb")]
pub mod library_backup;
#[path = "app/library_preferences.rs"]
mod library_preferences;
pub use library_preferences::{
    remember_startup_backup, remember_startup_backup_offer, startup_backup_decided,
    startup_backup_decided_in,
};
pub mod linux_transport;
#[cfg(test)]
pub mod linux_variax_prefix;
#[cfg(feature = "usb")]
mod live_families;
pub mod manual_check;
pub mod math;
pub mod midi;
pub mod models;
pub mod output_paths;
pub mod pickup;
pub mod pod_assets;
pub mod pod_audio;
pub mod pod_farm_state;
pub mod pod_hd500x;
pub mod pod_hd_independent;
pub mod pod_preset;
pub mod pod_usb_firmware;
#[path = "app/podxt_library.rs"]
pub mod podxt_library;
#[cfg(feature = "usb")]
pub mod podxt_live;
pub mod probe_report;
pub mod provenance;
pub mod read_session;
pub mod recording;
pub mod rig;
pub mod rig_check;
pub mod session_log;
mod shared;
pub use shared::history::{History, HistoryAction};
pub use shared::session_patch;
pub mod shell_inspection;
#[path = "families/variax/inspection.rs"]
pub mod variax_inspection;
#[path = "families/variax/preferences.rs"]
pub mod variax_preferences;
#[cfg(feature = "gui")]
pub use shared::ui;
pub mod simulation;
#[cfg(feature = "usb")]
pub mod usb;
#[path = "app/variax_library.rs"]
pub mod variax_library;
pub mod workbench_asset;
pub use families::workbench_hd::bank_bundle as workbench_hd_bank_bundle;
pub use families::workbench_hd::device_info as workbench_hd_device_info;
pub use families::workbench_hd::dialogs as workbench_hd_dialogs;
pub use families::workbench_hd::download as workbench_hd_download;
pub use families::workbench_hd::factory as workbench_hd_factory;
pub use families::workbench_hd::file_document as workbench_hd_file;
pub use families::workbench_hd::model as workbench_hd_model;
pub use families::workbench_hd::offline_editor as workbench_hd_editor;
pub use families::workbench_hd::pitch_fx as workbench_hd_pitch_fx;
pub use families::workbench_hd::preset as workbench_hd_preset;
pub use families::workbench_hd::preview as workbench_hd_preview;
pub use families::workbench_hd::program as workbench_hd_program;
pub use families::workbench_hd::quit as workbench_hd_quit;
pub use families::workbench_hd::tuning as workbench_hd_tuning;
pub use families::workbench_hd::upload as workbench_hd_upload;

pub const HEADER: [u8; 6] = [0xf0, 0, 1, 0x0c, 7, 0];
pub const PODXT_ROUTING_ENABLE: [u8; 8] = [0xf0, 0, 1, 0x0c, 3, 0x23, 1, 0xf7];

/// Six low-to-high nibbles, as verified against the original Java encoder.
pub fn encode_word(value: u32) -> Result<[u8; 6], String> {
    if value > 0xffffff {
        return Err("word exceeds 24 bits".into());
    }
    Ok(std::array::from_fn(|i| ((value >> (4 * i)) & 15) as u8))
}

pub fn decode_word(data: &[u8]) -> Result<u32, String> {
    if data.len() != 6 || data.iter().any(|&n| n > 15) {
        return Err("word must contain exactly six nibbles".into());
    }
    Ok(data
        .iter()
        .enumerate()
        .fold(0, |v, (i, &n)| v | ((n as u32) << (4 * i))))
}

fn message(payload: &[u8]) -> Vec<u8> {
    let mut result = HEADER.to_vec();
    result.extend_from_slice(payload);
    result.push(0xf7);
    result
}

pub fn midi_enable() -> Vec<u8> {
    message(&[0x2a, 1])
}

/// Read current-preset metadata only, not a full DSP patch backup.
pub fn metadata_requests() -> [Vec<u8>; 2] {
    [851, 883].map(|address| read_words_request(address, 32).expect("constant range"))
}

/// Read within the 1,092-word current DSP edit buffer. This request never
/// addresses firmware or persistent preset memory.
pub fn read_words_request(address: u32, count: u32) -> Result<Vec<u8>, String> {
    if count == 0 || count > 32 || address.checked_add(count).is_none_or(|end| end > 1092) {
        return Err("read must fit within the current DSP buffer, in blocks of 1–32 words".into());
    }
    let mut payload = vec![0x3c];
    payload.extend_from_slice(&encode_word(count)?);
    payload.extend_from_slice(&encode_word(address)?);
    Ok(message(&payload))
}

pub fn decode_words_reply(packet: &[u8], count: usize) -> Result<Vec<u8>, String> {
    if !(1..=32).contains(&count) || packet.len() != count * 6 + 8 {
        return Err("unexpected DSP data reply length".into());
    }
    if packet[..5] != HEADER[..5]
        || !matches!(packet[5], 0 | 4)
        || packet[6] != 0x3c
        || packet[packet.len() - 1] != 0xf7
    {
        return Err("unexpected DSP data reply framing or opcode".into());
    }
    let mut output = Vec::with_capacity(count * 3);
    for nibbles in packet[7..packet.len() - 1].as_chunks::<6>().0 {
        output.extend_from_slice(&decode_word(nibbles)?.to_be_bytes()[1..]);
    }
    Ok(output)
}

/// Parse one complete channel-zero metadata reply. MIDI fragmentation must be
/// reassembled before calling this function. Other messages must be dispatched
/// separately; invalid packets are never accepted as metadata.
pub fn decode_metadata_reply(packet: &[u8]) -> Result<[u8; 96], String> {
    // Replies identify the guitar model: 0 = original 500/700, 4 = 300/600.
    // Outgoing requests use 0 even when a Variax 600 responds with 4.
    Ok(decode_words_reply(packet, 32)?
        .try_into()
        .expect("32 words = 96 bytes"))
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParameterValue {
    Integer(i32),
    Boolean(bool),
    Float(f32),
}

/// Names use Workbench's internal string numbering, which runs opposite to the
/// labels displayed in the original UI. Raw metadata is retained losslessly.
#[derive(Debug, Clone, PartialEq)]
pub struct PresetMetadata {
    pub name: String,
    pub parameters: BTreeMap<&'static str, ParameterValue>,
    pub raw: [u8; 192],
}

impl PresetMetadata {
    /// Replies must be supplied in request order; the recovered reply format
    /// does not carry an address with which to detect swapped blocks.
    pub fn from_replies(first: &[u8], second: &[u8]) -> Result<Self, String> {
        let mut raw = [0; 192];
        raw[..96].copy_from_slice(&decode_metadata_reply(first)?);
        raw[96..].copy_from_slice(&decode_metadata_reply(second)?);
        Self::from_bytes(raw)
    }

    pub fn from_bytes(raw: [u8; 192]) -> Result<Self, String> {
        if !raw[..18].is_ascii() {
            return Err("preset name contains non-ASCII bytes".into());
        }
        let name = String::from_utf8(raw[..18].to_vec())
            .expect("validated ASCII")
            .trim_end_matches(['\0', ' '])
            .to_owned();
        let mut parameters = BTreeMap::new();
        let mut cursor = 18;
        // Field order and types come from DecodePatch, not native DSP layout.
        let mut read = |key, width: usize, kind| {
            let bytes = &raw[cursor..cursor + width];
            cursor += width;
            let value = match kind {
                'i' => ParameterValue::Integer(i32::from_be_bytes(bytes.try_into().unwrap())),
                'b' => ParameterValue::Boolean(bytes[0] != 0),
                'u' => ParameterValue::Integer(bytes[0] as i32),
                's' => ParameterValue::Integer(bytes[0] as i8 as i32),
                'f' => ParameterValue::Float(f32::from_bits(u32::from_be_bytes([
                    bytes[0], bytes[1], bytes[2], 0,
                ]))),
                _ => unreachable!(),
            };
            parameters.insert(key, value);
        };
        read("body_model", 4, 'i');
        for (enabled, model, position, angle, level) in [
            (
                "pickup1_enabled",
                "pickup1_model",
                "pickup1_position",
                "pickup1_angle",
                "pickup1_level",
            ),
            (
                "pickup2_enabled",
                "pickup2_model",
                "pickup2_position",
                "pickup2_angle",
                "pickup2_level",
            ),
        ] {
            read(enabled, 1, 'b');
            read(model, 4, 'i');
            read(position, 3, 'f');
            read(angle, 3, 'f');
            read(level, 3, 'f');
        }
        read("pickup2_phase_reverse", 1, 'b');
        for key in ["tone_capacitance", "tone_resistance", "volume_resistance"] {
            read(key, 3, 'f');
        }
        read("volume_taper", 1, 'u');
        read("tone_position", 3, 'f');
        read("save_tone_position", 1, 'b');
        read("trim", 3, 'f');
        read("alternate_tuning_enabled", 1, 'b');
        for key in [
            "string1_tuning",
            "string2_tuning",
            "string3_tuning",
            "string4_tuning",
            "string5_tuning",
            "string6_tuning",
        ] {
            read(key, 1, 's');
        }
        for key in [
            "string1_detune",
            "string2_detune",
            "string3_detune",
            "string4_detune",
            "string5_detune",
            "string6_detune",
            "string1_mix",
            "string2_mix",
            "string3_mix",
            "string4_mix",
            "string5_mix",
            "string6_mix",
            "string_spread",
        ] {
            read(key, 3, 'f');
        }
        read("pickups_in_series", 1, 'b');
        Ok(Self {
            name,
            parameters,
            raw,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_original_java_encoder() {
        for line in include_str!("../tests/fixtures/original-java-word-encoding.txt").lines() {
            let (value, hex) = line.split_once(' ').unwrap();
            let expected: Vec<u8> = (0..12)
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            assert_eq!(
                encode_word(value.parse().unwrap()).unwrap().as_slice(),
                expected
            );
        }
        assert!(encode_word(0x1000000).is_err());
    }

    #[test]
    fn rejects_malformed_replies() {
        let mut reply = message(&[0; 193]);
        reply[6] = 0x3c;
        assert!(decode_metadata_reply(&reply).is_ok());
        reply[7] = 16;
        assert!(decode_metadata_reply(&reply).is_err());
        reply[7] = 0;
        reply[6] = 0x61; // A write-related opcode must never parse as metadata.
        assert!(decode_metadata_reply(&reply).is_err());
        reply[6] = 0x3c;
        reply[199] = 0;
        assert!(decode_metadata_reply(&reply).is_err());
        assert!(decode_metadata_reply(&reply[..199]).is_err());
        assert!(decode_word(&[0, 0]).is_err());
    }

    #[test]
    fn decodes_nibble_order_without_byte_reversal() {
        let mut reply = message(&[0; 193]);
        reply[6] = 0x3c;
        reply[7..13].copy_from_slice(&[6, 5, 4, 3, 2, 1]);
        assert_eq!(
            &decode_metadata_reply(&reply).unwrap()[..3],
            &[0x12, 0x34, 0x56]
        );
    }

    #[test]
    fn decodes_metadata_types_and_preserves_padding() {
        let mut raw = [0; 192];
        raw[..4].copy_from_slice(b"Test");
        raw[18..22].copy_from_slice(&0x03100003_i32.to_be_bytes());
        raw[22] = 1;
        raw[27..30].copy_from_slice(&[0x40, 0x20, 0]); // 2.5, truncated IEEE-754
        raw[69] = 0xf4; // First internal string tuning: -12 semitones.
        raw[191] = 0xa5;
        let preset = PresetMetadata::from_bytes(raw).unwrap();
        assert_eq!(preset.name, "Test");
        assert_eq!(
            preset.parameters["body_model"],
            ParameterValue::Integer(0x03100003)
        );
        assert_eq!(
            preset.parameters["pickup1_enabled"],
            ParameterValue::Boolean(true)
        );
        assert_eq!(
            preset.parameters["pickup1_position"],
            ParameterValue::Float(2.5)
        );
        assert_eq!(
            preset.parameters["string1_tuning"],
            ParameterValue::Integer(-12)
        );
        assert_eq!(preset.raw[191], 0xa5);
    }
}

pub mod variax_bridge_record;

#[path = "app/editor_help.rs"]
pub mod editor_help;
