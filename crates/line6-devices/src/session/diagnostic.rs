//! Payload-free diagnostics shared by protocol sessions and native links.

#[cfg(any(feature = "usb", target_os = "linux"))]
use super::Path;
use crate::gate::Operation;
use crate::midi::Event;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteClass {
    Unspecified,
    LinuxUsbInterrupt,
    LinuxVariaxViaPodxtUsb,
    LinuxPodxtRawMidi,
    LinuxSpiderV30RawMidi,
    LinuxSpiderVRawMidi,
    LinuxVariaxViaPodxtRawMidi,
    MacUsbInterrupt,
    MacVariaxViaPodxtUsb,
    MacPodxtInterrupt,
    MacVariaxViaPodxtInterrupt,
    WindowsWinMm,
    LinuxVariaxUsbInterface,
    MacVariaxUsbInterface,
    /// Standalone Variax USB Interface through libusb and the WinUSB driver.
    WindowsVariaxUsbInterface,
    /// Workbench HD host policy. No native adapter selects this class yet.
    PodHdVdi,
    /// Workbench HD host policy. No native adapter selects this class yet.
    HelixVdi,
}

impl RouteClass {
    pub const fn is_variax_usb_interface(self) -> bool {
        matches!(
            self,
            Self::LinuxVariaxUsbInterface
                | Self::MacVariaxUsbInterface
                | Self::WindowsVariaxUsbInterface
        )
    }

    #[cfg(feature = "usb")]
    pub(crate) fn usb(path: Path) -> Self {
        match (cfg!(target_os = "macos"), path == Path::VariaxViaPodxt) {
            (true, true) => Self::MacVariaxViaPodxtUsb,
            (true, false) => Self::MacUsbInterrupt,
            (false, true) => Self::LinuxVariaxViaPodxtUsb,
            (false, false) => Self::LinuxUsbInterrupt,
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn raw_midi(path: Path) -> Self {
        if path == Path::VariaxViaPodxt {
            Self::LinuxVariaxViaPodxtRawMidi
        } else {
            Self::LinuxPodxtRawMidi
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Send,
    WaitForReply,
    Poll,
    Reply,
    Retry,
    Continuity,
    Cleanup,
    Open,
    Release,
    Boundary(Boundary),
    /// Start or finish a bounded library read.
    BulkRead,
    IdentityInput {
        before_request: bool,
        counts: IdentityInput,
    },
    Podxt(crate::family::podxt::diagnostic::Observation),
    Variax(crate::family::variax::diagnostic::Observation),
}

/// Counts only. Identity bytes, manufacturer numbers and revisions stay on the route.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IdentityInput {
    pub variax: usize,
    pub podxt: usize,
    pub other_identity: usize,
    pub malformed_identity: usize,
    pub other_messages: usize,
    pub duplicates: usize,
}

impl IdentityInput {
    pub fn record_sysex(&mut self, frame: &[u8]) {
        use crate::identity::{LINE6, is_complete_reply};

        if is_complete_reply(frame) {
            let family = u16::from_le_bytes([frame[8], frame[9]]);
            match (frame[5..8] == LINE6, family) {
                (true, crate::family::podxt::IDENTITY_FAMILY) => self.podxt += 1,
                (true, crate::family::variax::IDENTITY_FAMILY) => self.variax += 1,
                _ => self.other_identity += 1,
            }
        } else if matches!(frame, [0xf0, 0x7e, _, 6, 2, ..]) {
            self.malformed_identity += 1;
        } else {
            self.other_messages += 1;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    ForegroundAdmission,
    PassiveAdmission,
    FollowAdmission,
    InheritedAdmission,
    ActiveIntentWait,
    RigWait,
    DownloadWait,
    FollowHandoff,
    RecoveryOpen,
    UsbDriverCheck,
    UsbDriverDetach,
    UsbClaim,
    UsbAlternate,
    UsbSettle,
    UsbInterfaceRelease,
    UsbDriverAttach,
    UsbDriverRetry,
    UsbGetConfiguration,
    UsbConfigurationActivation,
    UsbInterfacePublication,
    RawInputRead,
    InterruptSubmit,
    InterruptRearm,
    InterruptCancel,
    InterruptDrain,
    InterruptQuarantine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Started,
    Sent,
    Reply,
    Packet,
    NoPacket,
    Timeout,
    Incomplete,
    OrphanQuiet,
    Rejected,
    Blocked,
    Failed,
    Succeeded,
    Cancelled,
    Busy,
    Yielded,
    Quarantined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestKind {
    Identity,
    VariaxSessionOn,
    VariaxSessionOff,
    WorkbenchHdSessionOn,
    WorkbenchHdModelQuery,
    VariaxMetadataFirst,
    VariaxMetadataSecond,
    VariaxBridgeEnable,
    VariaxBridgeDisable,
    ProgramChange,
    Controller,
    VariaxBankName,
    VariaxPresetSpan,
    VariaxSlotRead,
    VariaxDifference,
    VariaxFullProgram,
    PodxtTone,
    PodxtStoredTone,
    PodxtGlobal,
    PodxtPacks,
    PodxtStoreTone,
    PodxtStoreCommit,
    FamilyCommand,
}

impl RequestKind {
    pub(super) fn classify(operation: Operation, bytes: &[u8]) -> Self {
        match (operation, bytes) {
            (Operation::WorkbenchHdIdentity, [0xf0, 0, 1, 0x0c, 7, 5, 0x2a, 1, 0xf7]) => {
                Self::WorkbenchHdSessionOn
            }
            (Operation::WorkbenchHdIdentity, [0xf0, 0, 1, 0x0c, 7, 5, 0x18, 0, 0, 0xf7]) => {
                Self::WorkbenchHdModelQuery
            }
            (Operation::WorkbenchHdIdentity, _) => Self::Identity,
            (
                Operation::VariaxIdentity
                | Operation::PodxtIdentity
                | Operation::SpiderV30Identity
                | Operation::SpiderVIdentity,
                _,
            ) => Self::Identity,
            (Operation::VariaxBankNameRead, _) => Self::VariaxBankName,
            (Operation::VariaxSlotRead, [0xf0, 0, 1, 0x0c, 7, 0, 0x44, ..]) => Self::VariaxSlotRead,
            (Operation::PodxtRead, _) => Self::PodxtTone,
            (Operation::PodxtLibraryRead, _) => Self::PodxtStoredTone,
            (Operation::PodxtGlobalRead, _) => Self::PodxtGlobal,
            (Operation::PodxtPackQuery, _) => Self::PodxtPacks,
            (Operation::PodxtStoreRestore, [0xf0, 0, 1, 0x0c, 3, 0x71, ..]) => Self::PodxtStoreTone,
            (Operation::PodxtStoreRestore, [0xf0, 0, 1, 0x0c, 3, 0x72, 0xf7]) => {
                Self::PodxtStoreCommit
            }
            (_, [0xf0, 0, 1, 0x0c, 7, 0, 0x2a, 1, 0xf7]) => Self::VariaxSessionOn,
            (_, [0xf0, 0, 1, 0x0c, 7, 0, 0x2a, 0, 0xf7]) => Self::VariaxSessionOff,
            (_, [0xf0, 0, 1, 0x0c, 7, 0, 0x3c, _, _, _, _, _, _, 3, 5, 3, ..]) => {
                Self::VariaxMetadataFirst
            }
            (_, [0xf0, 0, 1, 0x0c, 7, 0, 0x3c, _, _, _, _, _, _, 3, 7, 3, ..]) => {
                Self::VariaxMetadataSecond
            }
            (_, [0xf0, 0, 1, 0x0c, 7, 0, 0x3b, ..]) => Self::VariaxDifference,
            (_, [0xf0, 0, 1, 0x0c, 7, 0, 0x43, ..]) => Self::VariaxFullProgram,
            (_, [0xf0, 0, 1, 0x0c, 7, 0, 0x3c, ..]) => Self::VariaxPresetSpan,
            (_, [0xf0, 0, 1, 0x0c, 3, 0x23, 1, 0xf7]) => Self::VariaxBridgeEnable,
            (_, [0xf0, 0, 1, 0x0c, 3, 0x23, 0, 0xf7]) => Self::VariaxBridgeDisable,
            (_, [status, _]) if status & 0xf0 == 0xc0 => Self::ProgramChange,
            (_, [status, _, _]) if status & 0xf0 == 0xb0 => Self::Controller,
            _ => Self::FamilyCommand,
        }
    }
}

/// Sizes of an encoded request. The USB count describes the complete
/// submission plan, including boundaries between transport writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SendSize {
    pub payload_bytes: usize,
    pub usb_packets: Option<usize>,
    pub changed_words: Option<usize>,
}

impl SendSize {
    pub fn new(message: &[u8], usb_packets: Option<usize>, changed_words: Option<usize>) -> Self {
        let payload_bytes = match message {
            [0xf0, 0, 1, 0x0c, .., 0xf7] => message.len() - 5,
            [0xf0, .., 0xf7] => message.len() - 2,
            _ => message.len(),
        };
        Self {
            payload_bytes,
            usb_packets,
            changed_words,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyKind {
    Identity,
    VariaxSysEx,
    PodxtSysEx,
    PodxtTone,
    PodxtGlobal,
    PodxtStoreAck,
    PodxtStoredReadEnd,
    OtherSysEx,
    ProgramChange,
    Controller,
    OtherMidi,
    Multiple,
}

impl ReplyKind {
    pub(crate) fn sysex(bytes: &[u8]) -> Self {
        match bytes {
            [0xf0, 0x7e, _, 6, 2, ..] => Self::Identity,
            [0xf0, 0, 1, 0x0c, 7, ..] => Self::VariaxSysEx,
            [0xf0, 0, 1, 0x0c, 3, 0x74, ..] => Self::PodxtTone,
            [0xf0, 0, 1, 0x0c, 3, 0x56, ..] => Self::PodxtGlobal,
            [0xf0, 0, 1, 0x0c, 3, 0x50 | 0x51, 0xf7] => Self::PodxtStoreAck,
            [0xf0, 0, 1, 0x0c, 3, 0x72, 0xf7] => Self::PodxtStoredReadEnd,
            [0xf0, 0, 1, 0x0c, 3, ..] => Self::PodxtSysEx,
            _ => Self::OtherSysEx,
        }
    }

    pub(crate) fn classify(event: &Event) -> Self {
        match event {
            Event::Sysex(bytes) => Self::sysex(bytes),
            Event::Short(bytes) => match bytes.first().map(|status| status & 0xf0) {
                Some(0xc0) => Self::ProgramChange,
                Some(0xb0) => Self::Controller,
                _ => Self::OtherMidi,
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Observation {
    pub stage: Stage,
    pub request: Option<Operation>,
    pub outcome: Outcome,
    pub duration: Option<Duration>,
    pub route: RouteClass,
    pub request_kind: Option<RequestKind>,
    pub send_size: Option<SendSize>,
    /// Byte count of a received packet, without its contents.
    pub received_bytes: Option<usize>,
    pub reply_kind: Option<ReplyKind>,
    pub sequence: Option<u64>,
}

type Observer = Rc<dyn Fn(Observation)>;

thread_local! {
    static OBSERVER: RefCell<Option<Observer>> = const { RefCell::new(None) };
}

/// Install an observer for existing calls on this thread. Worker dispatchers
/// install it inside execution. Nesting and unwinding restore the previous scope.
pub fn with_observer<T>(observer: Observer, run: impl FnOnce() -> T) -> T {
    struct Scope(Option<Observer>);
    impl Drop for Scope {
        fn drop(&mut self) {
            OBSERVER.with(|slot| slot.replace(self.0.take()));
        }
    }
    let _scope = Scope(OBSERVER.with(|slot| slot.replace(Some(observer))));
    run()
}

pub(super) fn observing() -> bool {
    OBSERVER.with(|slot| slot.borrow().is_some())
}

pub(crate) fn emit(event: Observation) {
    let observer = OBSERVER.with(|slot| slot.borrow().clone());
    if let Some(observer) = observer {
        observer(event);
    }
}

/// Record an existing open or checked finish without inspecting its error
/// text, repeating it or altering its result.
pub fn observe_boundary<T, E>(
    route: RouteClass,
    stage: Stage,
    run: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    observe_boundary_result(route, stage, run, |result| {
        if result.is_ok() {
            Outcome::Succeeded
        } else {
            Outcome::Failed
        }
    })
}

pub(crate) fn observe_boundary_result<T>(
    route: RouteClass,
    stage: Stage,
    run: impl FnOnce() -> T,
    classify: impl FnOnce(&T) -> Outcome,
) -> T {
    if !observing() {
        return run();
    }
    record_boundary(route, stage, Outcome::Started, None);
    let start = Instant::now();
    let result = run();
    record_boundary(route, stage, classify(&result), Some(start.elapsed()));
    result
}

pub(crate) fn record_boundary(
    route: RouteClass,
    stage: Stage,
    outcome: Outcome,
    duration: Option<Duration>,
) {
    emit(Observation {
        stage,
        request: None,
        outcome,
        duration,
        route,
        request_kind: None,
        send_size: None,
        received_bytes: None,
        reply_kind: None,
        sequence: None,
    });
}
