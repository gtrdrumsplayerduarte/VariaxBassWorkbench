//! Display-only assessment of identities already read by an approved operation.

use crate::identity_stage::{BRIDGE_VERSION, GUITAR_VERSION};
use line6_devices::{
    family::{podxt, variax},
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
}

impl FirmwareNotice {
    pub fn variax(identity: &Identity) -> Option<Self> {
        Self::variax_with(identity, variax::procedures::APPROVED_VARIAX_500_READ_ONLY)
    }

    /// [`Self::variax`] with the Variax 500 read-only profile open or closed.
    pub fn variax_with(identity: &Identity, read_only_profile: bool) -> Option<Self> {
        use variax::firmware_read::FirmwareStatus;

        let status = if variax::procedures::check_identity(identity).is_ok() {
            FirmwareStatus::Verified310
        } else {
            FirmwareStatus::Unverified
        };
        (status == FirmwareStatus::Unverified).then(|| Self {
            read_only_profile: variax::procedures::check_read_identity_with(
                identity,
                read_only_profile,
            )
            .is_ok(),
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
        }
    }

    /// The notice belongs to the Variax 500 read-only test profile.
    pub fn read_only_profile(self) -> bool {
        self.read_only_profile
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
            return format!(
                "Variax 500 firmware {firmware} recognized with the read-only test profile. Identity, current preset read and library backup are available: variax-workbench device status variax, device read-current variax and device backup variax --full. Edits, sends and stores stay unavailable for this guitar."
            );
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
            " Variax Workbench has only been verified with {model} firmware {verified}. You can open, edit and save files on this computer. Device actions are unavailable for this connection. Please run Rig Check and share its report."
        ));
        text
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
