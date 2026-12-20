//! Variax library operations shared by the desktop editor and CLI.

use crate::preset::PresetFile;
use line6_devices::family::variax::Preset;

// Switch path: Variax Write to Device
// #450 opens the ACK-only preset stores. #470 makes library backups optional.
const WRITE_TO_DEVICE_LOCKED: bool = false;
// Switch path: Variax Sync to Device
// #450 opens the ACK-only preset stores. #470 makes library backups optional.
const SYNC_TO_DEVICE_LOCKED: bool = false;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    WriteSelected,
    Sync,
    ReadUnmodified,
}

impl Action {
    pub fn command(self) -> super::diagnostics::Command {
        use super::diagnostics::Command;
        match self {
            Self::WriteSelected => Command::WriteToDevice,
            Self::Sync => Command::Sync,
            Self::ReadUnmodified => Command::ReadUnmodified,
        }
    }

    pub fn refusal(self) -> Option<&'static str> {
        (!self.permitted()).then_some("This Variax store path is disabled in this build.")
    }

    pub fn permitted(self) -> bool {
        match self {
            Self::WriteSelected => !WRITE_TO_DEVICE_LOCKED,
            Self::Sync => !SYNC_TO_DEVICE_LOCKED,
            Self::ReadUnmodified => true,
        }
    }

    pub fn writes(self) -> bool {
        self != Self::ReadUnmodified
    }
}

pub use line6_devices::family::variax::bank_name_store_refusal;

#[derive(Clone)]
pub struct BankTarget {
    pub bank: u8,
    pub name: String,
}

pub struct Batch<'a> {
    pub models: &'a [Target],
    pub banks: &'a [BankTarget],
    pub stores: Option<&'a [line6_devices::family::variax::procedures::Image]>,
}

type ModelUpdate = (usize, usize, PresetFile);

#[derive(Clone)]
pub struct Target {
    pub position: Preset,
    pub model: PresetFile,
}

#[derive(Default)]
pub struct Report {
    #[cfg(feature = "test-support")]
    pub electric_read: Option<line6_devices::family::variax::electric_read::ReadResult>,
    pub verified: Vec<ModelUpdate>,
    pub metadata: Vec<(Preset, line6_devices::family::variax::PresetMetadata)>,
    pub bank_names: Vec<(usize, String)>,
    pub sent_banks: Vec<u8>,
    pub bank_store_unknown: bool,
    pub error: Option<String>,
    pub store_unknown: bool,
}

pub fn model_from_metadata(
    metadata: line6_devices::family::variax::PresetMetadata,
) -> Result<PresetFile, String> {
    let metadata = crate::PresetMetadata::from_bytes(metadata.raw)?;
    PresetFile::from_metadata(&metadata, 0x0007_0004, 0x0310_0000)
}

#[cfg(any(
    test,
    all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )
))]
mod procedure;

#[cfg(any(
    test,
    all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )
))]
pub use procedure::{
    TaskPlayback, decode_model, prepare_candidates, prepare_editor_stores, prepare_stores,
    read_restore_images, sync_connected, sync_on, sync_with_playback,
};

/// Execute the synthetic 500/700 read through the same typed read action.
/// Test-support builds cannot open native device transports.
#[cfg(feature = "test-support")]
pub fn read_electric_fake<L: line6_devices::session::Link>(
    action: Action,
    session: line6_devices::session::Session<'_, L>,
    identity: &line6_devices::identity::Identity,
    preset: Preset,
    source: line6_devices::family::variax::electric_read::Source,
    release: impl FnOnce(L) -> Result<(), String>,
) -> Result<line6_devices::family::variax::electric_read::ReadResult, String> {
    if action != Action::ReadUnmodified {
        let closed = release(session.link);
        return match closed {
            Ok(()) => Err("This action does not read an electric Variax.".into()),
            Err(error) => Err(format!("Action refused; checked release failed: {error}")),
        };
    }
    line6_devices::family::variax::electric_read::read(session, identity, preset, source, release)
}

#[cfg(all(test, feature = "test-support"))]
mod electric_read_tests {
    use super::*;
    use line6_devices::{
        family::variax::electric_read::Source,
        gate::AllClosed,
        identity::Identity,
        session::{Link, Path, Quiet, Session},
    };
    use std::{cell::Cell, time::Duration};

    struct NoTraffic;

    impl Link for NoTraffic {
        fn path(&self) -> Path {
            Path::VariaxViaPodxt
        }

        fn write(&mut self, _: &[u8]) -> Result<(), String> {
            panic!("refused action must not send")
        }

        fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
            panic!("refused action must not receive")
        }

        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }

        fn pause(&mut self, _: Duration) {}
    }

    #[test]
    fn typed_read_seam_refuses_write_and_reports_release_failure() {
        let identity = Identity {
            manufacturer: [0, 1, 12],
            family: 7,
            member: 0,
            version: [0; 4],
        };
        let released = Cell::new(false);
        let mut log = Quiet;
        let session = Session::new(NoTraffic, &AllClosed, &mut log);
        let result = read_electric_fake(
            Action::Sync,
            session,
            &identity,
            Preset::new(1, 0).unwrap(),
            Source::Editable,
            |_| {
                released.set(true);
                Err("simulated close failure".into())
            },
        );
        assert!(result.unwrap_err().contains("checked release failed"));
        assert!(released.get());
    }
}

#[cfg(all(test, feature = "test-support"))]
pub(crate) mod electric_fixture {
    use line6_devices::{
        family::variax::procedures::{self, PROGRAM_BYTES},
        identity::Identity,
        session::{Link, Path, Request},
    };
    use std::{cell::Cell, collections::VecDeque, rc::Rc, time::Duration};

    pub struct Fake {
        words: [u32; 1092],
        replies: VecDeque<Vec<u8>>,
        clock: Duration,
        closed: Rc<Cell<bool>>,
        fail_release: bool,
        expected_program: u8,
        next_page: usize,
        stage: u8,
    }

    impl Fake {
        pub fn new(factory: bool, fail_release: bool) -> (Self, Rc<Cell<bool>>) {
            let mut words = [0; 1092];
            words[0] = 0x123456;
            if factory {
                words[873] = 0x654321;
            } else {
                let mut packed: [u8; PROGRAM_BYTES] = procedures::pack(&words);
                procedures::set_firmware_checksum(&mut packed);
                words[1091] = u32::from_be_bytes([0, packed[3273], packed[3274], packed[3275]]);
            }
            let closed = Rc::new(Cell::new(false));
            (
                Self {
                    words,
                    replies: VecDeque::new(),
                    clock: Duration::ZERO,
                    closed: Rc::clone(&closed),
                    fail_release,
                    expected_program: if factory { 9 } else { 64 },
                    next_page: 0,
                    stage: 0,
                },
                closed,
            )
        }

        pub fn finish(self) -> Result<(), String> {
            assert_eq!(self.stage, 3, "session was not closed");
            assert_eq!(self.next_page, 35, "the complete buffer was not read");
            self.closed.set(true);
            if self.fail_release {
                Err("synthetic checked release failed".into())
            } else {
                Ok(())
            }
        }
    }

    pub fn identity() -> Identity {
        Identity {
            manufacturer: [0, 1, 12],
            family: 7,
            member: 0,
            version: [0; 4],
        }
    }

    impl Link for Fake {
        fn path(&self) -> Path {
            Path::VariaxViaPodxt
        }

        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            use line6_devices::family::variax::{VariaxRequest, span_read::PresetSpan};
            match self.stage {
                0 => {
                    assert_eq!(bytes, VariaxRequest::SessionOn.bytes());
                    self.stage = 1;
                }
                1 => {
                    assert_eq!(bytes, [0xc0, self.expected_program]);
                    self.stage = 2;
                }
                2 if self.next_page < 35 => {
                    let start = self.next_page * 32;
                    let count = (1092 - start).min(32);
                    let span = PresetSpan::new(start as u16, count as u16).unwrap();
                    assert_eq!(bytes, span.bytes());
                    let mut reply = vec![0xf0, 0, 1, 12, 7, 0, 0x3c];
                    for &value in &self.words[start..start + count] {
                        reply.extend((0..6).map(|i| ((value >> (4 * i)) & 15) as u8));
                    }
                    reply.push(0xf7);
                    self.replies.push_back(reply);
                    self.next_page += 1;
                }
                2 => {
                    assert_eq!(bytes, VariaxRequest::SessionOff.bytes());
                    self.stage = 3;
                }
                _ => panic!("unexpected write after session close"),
            }
            Ok(())
        }

        fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
            self.clock += wait;
            Ok(self.replies.pop_front())
        }

        fn elapsed(&self) -> Duration {
            self.clock
        }

        fn pause(&mut self, duration: Duration) {
            self.clock += duration;
        }
    }
}
