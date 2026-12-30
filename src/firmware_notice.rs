//! Display-only assessment of identities already read by an approved operation.

use crate::{
    cli_device::bass,
    identity_stage::{BRIDGE_VERSION, GUITAR_VERSION},
    variax_device_sync::Variax500Paths,
};
use line6_devices::{
    family::{
        podxt,
        variax::{
            self,
            bass::{BassSlot, MEMBER_BASS_705, Read},
        },
    },
    identity::Identity,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Device {
    Podxt,
    Variax,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FirmwareNotice {
    device: Device,
    reported: Option<(u8, u8)>,
    wrong_model: bool,
    family: u16,
    member: u16,
    /// Admitted to identity, current preset read and library backup only.
    read_only_profile: bool,
    /// A Line 6 Variax Bass 700 or 705 whose model blocks can be read.
    bass: bool,
}

impl FirmwareNotice {
    pub fn variax(identity: &Identity) -> Option<Self> {
        Self::variax_with(identity, variax::procedures::APPROVED_VARIAX_500_READ_ONLY)
    }

    /// [`Self::variax`] with the Variax 500 read-only profile open or closed.
    pub fn variax_with(identity: &Identity, read_only_profile: bool) -> Option<Self> {
        variax::procedures::check_identity(identity)
            .is_err()
            .then(|| Self {
                read_only_profile: variax::procedures::check_read_identity_with(
                    identity,
                    read_only_profile,
                )
                .is_ok(),
                bass: identity.is_line6()
                    && identity.family == variax::IDENTITY_FAMILY
                    && variax::bass::block_words(identity.member).is_some(),
                ..Self::new(
                    Device::Variax,
                    identity,
                    identity.is_line6()
                        && identity.family == variax::IDENTITY_FAMILY
                        && identity.member == 4,
                )
            })
    }

    /// The notice for the shared read-only actions (identity, current preset
    /// read and library backup). Only the Variax 500 read-only profile differs
    /// from [`Self::variax`]; edits, sends and stores keep that notice.
    pub fn variax_read(identity: &Identity) -> Option<Self> {
        Self::variax_read_with(identity, variax::procedures::APPROVED_VARIAX_500_READ_ONLY)
    }

    pub fn variax_read_with(identity: &Identity, read_only_profile: bool) -> Option<Self> {
        Self::variax_with(identity, read_only_profile).filter(|notice| !notice.read_only_profile)
    }

    pub fn podxt(identity: &Identity) -> Option<Self> {
        let model_matches = identity.is_line6()
            && identity.family == podxt::IDENTITY_FAMILY
            && identity.member == podxt::PODXT_LIVE_MEMBER;
        (!model_matches || identity.version != [0, 3, 0, 1])
            .then(|| Self::new(Device::Podxt, identity, model_matches))
    }

    fn new(device: Device, identity: &Identity, model_matches: bool) -> Self {
        let revision = identity.version;
        let digits = if revision.iter().all(u8::is_ascii_digit) {
            Some(revision.map(|digit| digit - b'0'))
        } else if revision.iter().all(|&digit| digit <= 9) {
            Some(revision)
        } else {
            None
        };
        Self {
            device,
            reported: digits.map(|[a, b, c, d]| (a * 10 + b, c * 10 + d)),
            wrong_model: !model_matches,
            family: identity.family,
            member: identity.member,
            read_only_profile: false,
            bass: false,
        }
    }

    /// The model name of a recognized Variax Bass 700 or 705.
    pub fn bass_model(self) -> Option<&'static str> {
        self.bass.then(|| variax::member_name(self.member))
    }

    /// A recognized Variax Bass with at least one read path open in this
    /// build. This never admits an editor connection or a library action.
    pub fn bass_reads_available(self) -> bool {
        self.bass && bass::any_available()
    }

    /// The Bass 705 firmware confirmed for the writes, with at least one of
    /// their paths open in this build.
    pub fn bass_writes_available(self) -> bool {
        self.confirmed_bass() && bass::any_write_available()
    }

    fn confirmed_bass(self) -> bool {
        self.bass && self.member == MEMBER_BASS_705 && self.reported == Some((2, 1))
    }

    /// The connection is recognized and limited to its approved reads.
    pub fn recognized_read_only(self) -> bool {
        self.read_only_profile || self.bass_reads_available()
    }

    /// The notice belongs to the Variax 500 read-only test profile.
    pub fn read_only_profile(self) -> bool {
        self.read_only_profile
    }

    /// The exact 500/700 identity admitted by the read profile may use the
    /// shared editor controls when its separate live-edit path is enabled.
    pub fn variax_500_live_edit_allowed(self) -> bool {
        self.read_only_profile && !crate::hardware_gates::VARIAX_500_LIVE_EDIT_LOCKED
    }

    pub fn variax_500_string_volume_allowed(self) -> bool {
        self.read_only_profile && !crate::hardware_gates::VARIAX_500_STRING_VOLUME_LOCKED
    }

    pub fn variax_500_editor_library_allowed(self) -> bool {
        use crate::variax_device_sync::Action;
        self.read_only_profile
            && (Action::WriteSelected.permits_500()
                || Action::Sync.permits_500()
                || Action::ReadUnmodified.permits_500_bank_names())
    }

    /// The editor is connected to this exact 500/700, not limited to files.
    pub fn variax_500_editor_connected(self) -> bool {
        self.variax_500_live_edit_allowed()
            || self.variax_500_editor_library_allowed()
            || self.variax_500_string_volume_allowed()
    }

    /// The editor paths open for this exact 500/700, in display order.
    pub fn variax_500_editor_access(self) -> Option<String> {
        if !self.variax_500_editor_connected() {
            return None;
        }
        let paths = Variax500Paths::current();
        Some(
            [
                (
                    self.variax_500_live_edit_allowed(),
                    "working-buffer live editing",
                ),
                (paths.write, "Write to device"),
                (paths.sync, "Sync"),
                (paths.bank_names, "bank names"),
                (
                    self.variax_500_string_volume_allowed(),
                    "String Volume Setup",
                ),
            ]
            .into_iter()
            .filter_map(|(open, name)| open.then_some(name))
            .collect::<Vec<_>>()
            .join(", "),
        )
    }

    pub fn device(self) -> Device {
        self.device
    }

    pub fn podxt_below_floor(self) -> bool {
        self.device == Device::Podxt
            && !self.wrong_model
            && self.reported.is_some_and(|(major, _)| major < 3)
    }

    pub fn identity_details(self) -> (u16, u16, Option<(u8, u8)>) {
        (self.family, self.member, self.reported)
    }

    pub(crate) fn reported_version(self) -> Option<String> {
        self.reported
            .map(|(major, minor)| format!("{major}.{minor:02}"))
    }

    pub fn message(self) -> String {
        if self.read_only_profile {
            let firmware = self.reported_version().unwrap_or_default();
            if self.variax_500_editor_library_allowed() {
                return format!(
                    "Variax 500/700 firmware {firmware} connected: {}.",
                    self.variax_500_editor_access().unwrap_or_default()
                );
            }
            if self.variax_500_string_volume_allowed() {
                let working_buffer = if self.variax_500_live_edit_allowed() {
                    ", working-buffer live editing"
                } else {
                    ""
                };
                return format!(
                    "Variax 500/700 firmware {firmware} recognized for identity, current preset read, library backup, String Volume Setup{working_buffer}."
                );
            }
            if self.variax_500_live_edit_allowed() {
                return format!(
                    "Variax 500/700 firmware {firmware} recognized for working-buffer live editing, identity, current preset read and library backup. Stored writes are unavailable for this guitar."
                );
            }
            return format!(
                "Variax 500 firmware {firmware} recognized with the read-only profile. Use Device Check for identity, current preset read and library backup. CLI commands: variax-workbench device status variax, device read-current variax and device backup variax --full. Edits, sends and stores stay unavailable for this guitar."
            );
        }
        if self.bass_reads_available() {
            return self.bass_message();
        }
        let (model, verified) = match self.device {
            Device::Podxt => ("PODxt Live", BRIDGE_VERSION),
            Device::Variax => ("Variax 300/600", GUITAR_VERSION),
        };
        let name = if self.wrong_model {
            "The connected device"
        } else {
            model
        };
        let mut text = match self.reported_version() {
            Some(version) => format!("{name} reports firmware {version}."),
            None => format!("{name} did not report a readable firmware version."),
        };
        if self.wrong_model {
            text.push_str(" Its model could not be verified.");
        }
        text.push_str(&format!(
            " Variax Workbench has only been verified with {model} firmware {verified}. You can open, edit and save files on this computer. Device actions are unavailable for this connection. In Workbench, open Help → Help → Diagnostics… → Export session log… and share the exported file."
        ));
        text
    }

    fn bass_message(self) -> String {
        let model = variax::member_name(self.member);
        let firmware = self
            .reported_version()
            .map_or_else(String::new, |version| format!(" firmware {version}"));
        let commands: Vec<_> = [
            (Read::Current, "device bass-read-current"),
            (
                Read::Slot(BassSlot::all_stored().next().expect("stored bass slot")),
                "device bass-read-slot",
            ),
            (Read::AllSlots, "device bass-read-all"),
        ]
        .into_iter()
        .filter_map(|(read, command)| bass::available(read).then_some(command))
        .collect();
        if self.bass_writes_available() {
            return format!(
                "{model}{firmware} connected. Use the buttons in Device connections or on Home. CLI commands: variax-workbench {}, device bass-store, device bass-live-edit. Read all slots to a file before the first store.",
                commands.join(", ")
            );
        }
        let tested = if self.confirmed_bass() {
            ""
        } else {
            " These reads have only been tested on a Variax Bass 705 with firmware 2.01."
        };
        format!(
            "{model}{firmware} recognized with read-only access. Use the read buttons in Device connections or on Home.{tested} CLI commands: variax-workbench {}. Edits, sends and stores stay unavailable for this bass.",
            commands.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(member: u16, version: &[u8; 4]) -> Identity {
        Identity {
            manufacturer: [0x00, 0x01, 0x0c],
            family: variax::IDENTITY_FAMILY,
            member,
            version: *version,
        }
    }

    #[test]
    fn the_variax_500_read_only_profile_matches_only_the_observed_identity() {
        let variax_500 = identity(0, b"0310");
        let notice = FirmwareNotice::variax_with(&variax_500, true).unwrap();
        assert!(notice.read_only_profile());
        assert!(FirmwareNotice::variax_read_with(&variax_500, true).is_none());
        assert!(
            notice
                .message()
                .starts_with("Variax 500 firmware 3.10 recognized")
        );
        assert!(
            notice
                .message()
                .contains("Edits, sends and stores stay unavailable")
        );
        for other in [
            identity(0, b"0311"),
            identity(0, b"0300"),
            identity(1, b"0310"),
            identity(6, b"0201"),
            identity(4, b"0300"),
        ] {
            let notice = FirmwareNotice::variax_with(&other, true).unwrap();
            assert!(!notice.read_only_profile(), "{other:?}");
            assert_eq!(FirmwareNotice::variax_read_with(&other, true), Some(notice));
        }
        let mut wrong_maker = variax_500.clone();
        wrong_maker.manufacturer = [0x00, 0x00, 0x00];
        assert!(FirmwareNotice::variax_read_with(&wrong_maker, true).is_some());
    }

    #[test]
    fn a_closed_profile_keeps_the_variax_500_unverified() {
        let variax_500 = identity(0, b"0310");
        let notice = FirmwareNotice::variax_read_with(&variax_500, false).unwrap();
        assert!(!notice.read_only_profile());
        assert!(notice.message().contains("Device actions are unavailable"));
        assert!(
            notice
                .message()
                .contains("Help → Help → Diagnostics… → Export session log…")
        );
    }

    #[test]
    fn a_recognized_bass_names_its_reads_and_stays_out_of_the_guitar_profile() {
        for (member, version, model) in [
            (6, b"0201", "Variax Bass 705 firmware 2.01"),
            (6, b"0200", "Variax Bass 705 firmware 2.00"),
            (2, b"0201", "Variax Bass firmware 2.01"),
        ] {
            let bass = identity(member, version);
            let notice = FirmwareNotice::variax(&bass).unwrap();
            assert!(notice.bass_reads_available());
            assert!(notice.recognized_read_only());
            assert!(!notice.read_only_profile());
            assert!(!notice.variax_500_live_edit_allowed());
            assert!(!notice.variax_500_editor_library_allowed());
            assert!(!notice.variax_500_string_volume_allowed());
            // The guitar read, backup and store admission still refuses it.
            assert_eq!(FirmwareNotice::variax_read(&bass), Some(notice));
            let message = notice.message();
            assert!(message.starts_with(&format!("{model} recognized with read-only access.")));
            for command in ["bass-read-current", "bass-read-slot", "bass-read-all"] {
                assert!(message.contains(command), "{message}");
            }
            assert!(message.contains("Edits, sends and stores stay unavailable"));
            assert!(!message.contains("Device actions are unavailable"));
            assert_eq!(
                message.contains("only been tested on"),
                (member, version) != (6, b"0201")
            );
        }
        let mut wrong_maker = identity(6, b"0201");
        wrong_maker.manufacturer = [0, 0, 0];
        for other in [wrong_maker, identity(1, b"0201"), identity(5, b"0201")] {
            let notice = FirmwareNotice::variax(&other).unwrap();
            assert_eq!(notice.bass_model(), None, "{other:?}");
            assert!(!notice.recognized_read_only(), "{other:?}");
            assert!(notice.message().contains("Device actions are unavailable"));
        }
    }

    #[test]
    fn variax_300_600_firmware_3_10_stays_verified_either_way() {
        let variax_600 = identity(4, b"0310");
        for open in [false, true] {
            assert!(FirmwareNotice::variax_with(&variax_600, open).is_none());
            assert!(FirmwareNotice::variax_read_with(&variax_600, open).is_none());
        }
    }
}
