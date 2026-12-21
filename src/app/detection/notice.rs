//! Passive PODxt Live input shared by Variax presence and channel Follow.
#[cfg(feature = "usb")]
use eframe::egui;
#[cfg(any(test, all(feature = "usb", target_os = "linux")))]
use line6_devices::midi::Assembler;
#[cfg(all(test, not(feature = "usb")))]
use line6_devices::midi::{Event, ReceiveObserver};
#[cfg(feature = "usb")]
#[cfg_attr(target_os = "windows", allow(unused_imports))]
use line6_devices::{
    family::podxt::{FollowNotice, Location, StoredTone},
    midi::{Event, ReceiveObserver},
};
#[cfg(feature = "usb")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(test, feature = "usb"))]
use std::time::Instant;
#[cfg(feature = "usb")]
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
#[cfg(any(test, all(feature = "usb", target_os = "linux")))]
use variax_workbench::midi::SysexDecoder;
#[cfg(feature = "usb")]
use variax_workbench::podxt_save_state::SaveState;

pub(in crate::editor) use variax_workbench::podxt_notice::{Notice, PodxtProgram};

/// Save evidence is shared by the listener and the editor for one USB
/// attachment. A replacement attachment always gets a new instance.
#[cfg(feature = "usb")]
pub(crate) struct PodxtSaveIngress {
    state: Mutex<SaveState>,
    initial_refresh_decision: AtomicBool,
    trace: variax_workbench::session_log::Operation,
    receiver_gap: Mutex<ReceiverGap>,
    #[cfg(test)]
    trace_override: Mutex<Option<variax_workbench::session_log::Operation>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub ordered: super::ordered::Dispatch,
}

#[cfg(feature = "usb")]
#[derive(Default)]
struct ReceiverGap {
    cause: Option<variax_workbench::session_log::PodxtSaveGapCause>,
    invalidated: bool,
    generation: u64,
}

#[cfg(feature = "usb")]
impl Default for PodxtSaveIngress {
    fn default() -> Self {
        Self {
            state: Mutex::default(),
            initial_refresh_decision: AtomicBool::new(false),
            trace: variax_workbench::session_log::Operation::begin(
                variax_workbench::session_log::Endpoint::Podxt,
            ),
            receiver_gap: Mutex::default(),
            #[cfg(test)]
            trace_override: Mutex::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            ordered: super::ordered::Dispatch::default(),
        }
    }
}

#[cfg(feature = "usb")]
impl std::fmt::Debug for PodxtSaveIngress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PodxtSaveIngress").finish_non_exhaustive()
    }
}

#[cfg(feature = "usb")]
use variax_workbench::podxt_save_state::SaveOwner;
#[cfg(feature = "usb")]
pub(in crate::editor) type SavedSlotRefresh =
    variax_workbench::podxt_save_state::SavedSlotRefresh<PodxtSaveIngress>;
#[cfg(feature = "usb")]
pub(in crate::editor) type FreshSavedSlot =
    variax_workbench::podxt_save_state::FreshSavedSlot<PodxtSaveIngress>;
#[cfg(feature = "usb")]
pub(in crate::editor) type SaveListener =
    variax_workbench::podxt_save_state::SaveListener<PodxtSaveIngress>;

#[cfg(feature = "usb")]
impl SaveOwner for PodxtSaveIngress {
    fn save_state(&self) -> &Mutex<SaveState> {
        &self.state
    }
    fn save_trace(&self) -> variax_workbench::session_log::Operation {
        self.trace()
    }
}

#[cfg(feature = "usb")]
#[cfg_attr(target_os = "windows", allow(dead_code))]
impl PodxtSaveIngress {
    pub fn receiver_gap_start(&self, cause: variax_workbench::session_log::PodxtSaveGapCause) {
        use variax_workbench::session_log::PodxtSaveGapPhase;
        let mut gap = self.receiver_gap.lock().expect("PODxt receiver gap");
        if !gap.invalidated && gap.cause.is_none() {
            gap.cause = Some(cause);
            self.trace()
                .podxt_save_gap(PodxtSaveGapPhase::Started, cause);
        }
    }

    pub fn receiver_gap_generation(&self) -> u64 {
        self.receiver_gap
            .lock()
            .expect("PODxt receiver gap")
            .generation
    }

    pub fn receiver_gap_end(&self, generation: u64) {
        use variax_workbench::session_log::PodxtSaveGapPhase;
        let mut gap = self.receiver_gap.lock().expect("PODxt receiver gap");
        if gap.generation != generation {
            return;
        }
        gap.invalidated = false;
        if let Some(cause) = gap.cause.take() {
            self.trace().podxt_save_gap(PodxtSaveGapPhase::Ended, cause);
        }
    }

    pub fn set_initial_refresh_decision(&self, pending: bool) {
        self.initial_refresh_decision
            .store(pending, Ordering::Release);
    }

    pub fn initial_refresh_decision(&self) -> bool {
        self.initial_refresh_decision.load(Ordering::Acquire)
    }
    fn trace(&self) -> variax_workbench::session_log::Operation {
        #[cfg(test)]
        if let Some(trace) = self
            .trace_override
            .lock()
            .expect("PODxt save trace")
            .as_ref()
        {
            return trace.clone();
        }
        self.trace.clone()
    }

    #[cfg(test)]
    pub fn use_session_log(&self, log: &variax_workbench::session_log::SessionLog) {
        *self.trace_override.lock().expect("PODxt save trace") =
            Some(variax_workbench::session_log::Operation::with_log(
                log,
                variax_workbench::session_log::Endpoint::Podxt,
            ));
    }

    pub fn trace_selection(
        &self,
        selection: &variax_workbench::session_log::Operation,
        slot: Location,
    ) {
        if slot.kind() == line6_devices::family::podxt::BankKind::Tones
            && let Ok(index) = u8::try_from(slot.index())
            && let Some(channel) = variax_workbench::session_log::PodxtChannel::new(index)
        {
            use variax_workbench::session_log::PodxtSaveCoverage;
            let coverage = match self.state.try_lock() {
                Ok(state) if state.listener.is_some_and(|window| state.observes(window)) => {
                    PodxtSaveCoverage::Active
                }
                Ok(_) => PodxtSaveCoverage::Unavailable,
                Err(_) => PodxtSaveCoverage::Busy,
            };
            selection.podxt_save_selection(channel, &self.trace(), coverage);
        }
    }
    pub fn begin(self: &Arc<Self>) -> SaveListener {
        SaveListener::begin(Arc::clone(self))
    }

    pub fn interrupt(&self) {
        {
            use variax_workbench::session_log::PodxtSaveGapPhase;
            let mut gap = self.receiver_gap.lock().expect("PODxt receiver gap");
            gap.invalidated = true;
            gap.generation = gap.generation.wrapping_add(1);
            if let Some(cause) = gap.cause.take() {
                self.trace()
                    .podxt_save_gap(PodxtSaveGapPhase::AttachmentInvalidated, cause);
            }
        }
        {
            let mut state = self.state.lock().expect("PODxt save ingress");
            state.follow.clear();
            if let Some(window) = state.listener.take() {
                state.gap(window);
            }
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.ordered.clear();
    }

    pub fn set_follow_repaint(&self, ctx: Option<&egui::Context>) {
        let mut state = self.state.lock().expect("PODxt save ingress");
        let wake = ctx
            .cloned()
            .map(|ctx| Arc::new(move || ctx.request_repaint()) as Arc<dyn Fn() + Send + Sync>);
        state.follow_wake = wake;
        if ctx.is_none() {
            state.follow.clear();
        }
    }

    pub fn take_follow(&self) -> VecDeque<(Instant, FollowNotice)> {
        std::mem::take(&mut self.state.lock().expect("PODxt save ingress").follow)
    }

    pub fn revision(&self) -> u64 {
        self.state.lock().expect("PODxt save ingress").revision
    }

    #[cfg(test)]
    pub fn saved_since(&self, revision: u64) -> bool {
        !self.saved_slots_since(revision).is_empty()
    }

    /// A physical save can supersede the bytes downloaded for its own slot.
    pub fn saved_slots_since(&self, revision: u64) -> Vec<u16> {
        self.state
            .lock()
            .expect("PODxt save ingress")
            .slots
            .iter()
            .filter_map(|(&address, &saved)| (saved > revision).then_some(address))
            .collect()
    }

    /// Accept the result of the exact checked stored-slot request started
    /// after capturing `refresh`. The reader must use the same verified link
    /// and forward save notices through the reply and settle interval before
    /// passing the result here. A failed, missing or ambiguous reply supplies
    /// no result.
    #[allow(dead_code)]
    pub fn reconcile_saved_slot(
        &self,
        refresh: SavedSlotRefresh,
        stored: StoredTone,
    ) -> Option<FreshSavedSlot> {
        FreshSavedSlot::reconcile(self, refresh, stored)
    }

    /// Revalidate at consumption time. Keep the proof with these exact bytes.
    /// This check does not reserve the link or exclude subsequent saves.
    #[cfg(test)]
    pub fn fresh_saved_slot<'a>(
        &self,
        slot: Location,
        fresh: &'a FreshSavedSlot,
    ) -> Option<&'a StoredTone> {
        fresh.matches(self, slot).then_some(fresh.stored())
    }
}

#[cfg(any(
    test,
    all(feature = "usb", any(target_os = "linux", target_os = "macos"))
))]
const LINE6_HEADER: [u8; 4] = [0xf0, 0x00, 0x01, 0x0c];

#[cfg(any(test, all(feature = "usb", target_os = "linux")))]
fn known_prefix(bytes: &[u8]) -> bool {
    bytes.starts_with(&LINE6_HEADER) && matches!(bytes.get(4..6), Some([0x03, 0x11] | [0x7f, 0x03]))
}

#[cfg(any(
    test,
    all(feature = "usb", any(target_os = "linux", target_os = "macos"))
))]
pub(super) use variax_workbench::podxt_notice::decode;

#[cfg(any(test, all(feature = "usb", target_os = "linux")))]
#[derive(Default)]
struct NoticeStream {
    sysex: SysexDecoder,
    midi: Assembler,
}

#[cfg(any(test, all(feature = "usb", target_os = "linux")))]
impl NoticeStream {
    fn receive(
        &mut self,
        packet: &[u8],
        notices: &mut Vec<Notice>,
        observer: Option<&dyn ReceiveObserver>,
        mut log: impl FnMut(&str),
    ) {
        // Forward save observations before selecting which events to publish.
        if let Ok(events) = self.midi.feed_observed(packet, observer) {
            let observed_at = Instant::now();
            notices.extend(events.into_iter().filter_map(|event| {
                let Event::Short(message) = event else {
                    return None;
                };
                match message.as_slice() {
                    [status, channel] if status & 0xf0 == 0xc0 => {
                        Some(Notice::PodxtProgram(PodxtProgram {
                            channel: *channel,
                            observed_at,
                        }))
                    }
                    _ => None,
                }
            }));
        }
        // Keep the Variax decoder's existing malformed-packet handling.
        match self.sysex.feed_with_discard(packet, |bytes| {
            if known_prefix(bytes) {
                log("interrupted notice");
            }
        }) {
            Ok(frames) => {
                for frame in frames {
                    match decode(&frame) {
                        Some(Ok(notice)) => {
                            let last_presence = notices.iter().rev().find(|notice| {
                                matches!(notice, Notice::Connected | Notice::Disconnected)
                            });
                            if last_presence != Some(&notice) {
                                notices.push(notice);
                            }
                        }
                        Some(Err(error)) => log(error),
                        None => {}
                    }
                }
            }
            Err(error) => log(&error),
        }
    }

    fn finish(self, mut log: impl FnMut(&str)) {
        if known_prefix(self.sysex.unfinished()) {
            log("unfinished notice");
        }
    }
}

/// Read the next batch until a usable notice arrives or active work takes over.
#[cfg(any(test, all(feature = "usb", target_os = "linux")))]
pub(super) fn read_notices(
    mut read_input: impl FnMut(std::time::Duration) -> Result<Option<Vec<u8>>, String>,
    mut stopping: impl FnMut() -> bool,
    mut log: impl FnMut(&str),
    observer: Option<&dyn ReceiveObserver>,
) -> Vec<Notice> {
    let mut stream = NoticeStream::default();
    let mut notices = Vec::new();
    while notices.is_empty() && !stopping() {
        match read_input(std::time::Duration::from_millis(20)) {
            Ok(Some(packet)) => stream.receive(&packet, &mut notices, observer, &mut log),
            Ok(None) => {}
            Err(error) => {
                if let Some(observer) = observer {
                    observer.gap();
                }
                log(&error);
                break;
            }
        }
    }
    stream.finish(log);
    notices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "usb")]
    #[test]
    fn receiver_gap_trace_preserves_cause_until_verified_reopen() {
        use variax_workbench::session_log::{PodxtSaveGapCause, SessionLog, Severity};
        let root = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(root.path().into()), Severity::Trace);
        let ingress = Arc::new(PodxtSaveIngress::default());
        ingress.use_session_log(&log);
        ingress.receiver_gap_start(PodxtSaveGapCause::ForegroundYield);
        ingress.receiver_gap_start(PodxtSaveGapCause::ListenerStopped);
        let generation = ingress.receiver_gap_generation();
        ingress.receiver_gap_end(generation);
        ingress.receiver_gap_end(generation);
        drop(guard);
        let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        let events: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .filter(|row: &serde_json::Value| row["category"] == "podxt_save_gap")
            .collect();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["phase"], "started");
        assert_eq!(events[1]["phase"], "ended");
        assert!(events.iter().all(|row| row["cause"] == "foreground_yield"));
    }

    #[cfg(feature = "usb")]
    #[test]
    fn replaced_receiver_terminates_open_gap_without_claiming_reopen() {
        use variax_workbench::session_log::{PodxtSaveGapCause, SessionLog, Severity};
        let root = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(root.path().into()), Severity::Trace);
        let old = Arc::new(PodxtSaveIngress::default());
        old.use_session_log(&log);
        let old_generation = old.receiver_gap_generation();
        old.receiver_gap_start(PodxtSaveGapCause::ForegroundYield);
        old.interrupt();
        // An old worker can finish after invalidation; it must not reopen the gap.
        old.receiver_gap_end(old_generation);
        old.receiver_gap_start(PodxtSaveGapCause::ListenerStopped);
        let replacement = Arc::new(PodxtSaveIngress::default());
        replacement.use_session_log(&log);
        replacement.receiver_gap_end(replacement.receiver_gap_generation());
        drop(guard);
        let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        let events: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .filter(|row: &serde_json::Value| row["category"] == "podxt_save_gap")
            .collect();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["phase"], "started");
        assert_eq!(events[1]["phase"], "attachment_invalidated");
        assert!(events.iter().all(|row| row["cause"] == "foreground_yield"));
    }

    #[cfg(feature = "usb")]
    #[test]
    fn selection_trace_samples_observer_coverage_without_waiting() {
        use variax_workbench::session_log::{Endpoint, Operation, SessionLog, Severity};
        let root = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(root.path().into()), Severity::Trace);
        let ingress = Arc::new(PodxtSaveIngress::default());
        ingress.use_session_log(&log);
        let selection = Operation::with_log(&log, Endpoint::Podxt);
        let slot = Location::tone_from_label("2B").unwrap();
        ingress.trace_selection(&selection, slot);
        let _listener = ingress.begin();
        ingress.trace_selection(&selection, slot);
        {
            let _held = ingress.state.lock().unwrap();
            ingress.trace_selection(&selection, slot);
        }
        drop(guard);
        let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        let values: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let coverage: Vec<_> = values
            .iter()
            .filter(|row| row["category"] == "podxt_save_selection")
            .map(|row| row["coverage"].as_str().unwrap())
            .collect();
        assert_eq!(coverage, ["unavailable", "active", "busy"]);
    }

    #[cfg(feature = "usb")]
    fn simulated_stored(slot: Location) -> StoredTone {
        use line6_devices::family::podxt::EditBuffer;

        // The dump itself is untagged. The checked reader supplies the
        // requested location after matching the reply to that exchange.
        let mut bytes = vec![0; 168];
        bytes[..6].copy_from_slice(&[0xf0, 0, 1, 12, 3, 0x74]);
        bytes[7..15].copy_from_slice(b"New tone");
        bytes[167] = 0xf7;
        StoredTone {
            location: slot,
            tone: EditBuffer::parse(bytes).unwrap(),
        }
    }

    #[cfg(feature = "usb")]
    #[test]
    fn addressed_refresh_after_a_gap_restores_only_its_exact_slot() {
        use line6_devices::family::podxt::BankKind;

        let ingress = Arc::new(PodxtSaveIngress::default());
        let slot = Location::new(BankKind::Tones, 5).unwrap();
        let setup = Location::new(BankKind::AmpSetups, 5).unwrap();
        let original = ingress.begin();
        let stale_read = original.begin_saved_slot_refresh(slot).unwrap();
        original.gap();
        assert!(original.begin_saved_slot_refresh(slot).is_none());

        let restored = ingress.begin();
        assert!(
            ingress
                .reconcile_saved_slot(stale_read, simulated_stored(slot))
                .is_none()
        );
        let refresh = restored.begin_saved_slot_refresh(slot).unwrap();
        assert!(
            ingress
                .reconcile_saved_slot(refresh, simulated_stored(setup))
                .is_none()
        );

        restored.observe(slot);
        let refresh = restored.begin_saved_slot_refresh(slot).unwrap();
        let fresh = ingress
            .reconcile_saved_slot(refresh, simulated_stored(slot))
            .unwrap();
        assert_eq!(
            ingress.fresh_saved_slot(slot, &fresh).unwrap().tone.name(),
            "New tone"
        );
        assert!(ingress.fresh_saved_slot(setup, &fresh).is_none());

        drop(restored);
        assert!(ingress.fresh_saved_slot(slot, &fresh).is_none());
        let _reopened = ingress.begin();
        assert!(ingress.fresh_saved_slot(slot, &fresh).is_none());
    }

    #[cfg(feature = "usb")]
    #[test]
    fn interleaved_save_packets_reject_same_slot_and_keep_other_bank_refresh() {
        use line6_devices::family::podxt::BankKind;

        let ingress = Arc::new(PodxtSaveIngress::default());
        let listener = ingress.begin();
        let slot = Location::new(BankKind::Tones, 5).unwrap();
        let setup = Location::new(BankKind::AmpSetups, 5).unwrap();
        let mut stream = NoticeStream::default();
        let mut receive =
            |packet| stream.receive(packet, &mut Vec::new(), Some(&listener), |e| panic!("{e}"));

        let slot_read = listener.begin_saved_slot_refresh(slot).unwrap();
        let setup_read = listener.begin_saved_slot_refresh(setup).unwrap();
        receive(&[0xf0, 0, 1, 12, 3, 0x24, 1]);
        receive(&[5, 0xf7]);
        assert!(
            ingress
                .reconcile_saved_slot(slot_read, simulated_stored(slot))
                .is_none()
        );
        let setup_fresh = ingress
            .reconcile_saved_slot(setup_read, simulated_stored(setup))
            .unwrap();

        let retry = listener.begin_saved_slot_refresh(slot).unwrap();
        let fresh = ingress
            .reconcile_saved_slot(retry, simulated_stored(slot))
            .unwrap();
        receive(&[0xf0, 0, 1, 12, 3, 0x24, 1, 5, 0xf7]);
        assert!(ingress.fresh_saved_slot(slot, &fresh).is_none());
        assert!(ingress.fresh_saved_slot(setup, &setup_fresh).is_some());
    }

    #[cfg(feature = "usb")]
    #[test]
    fn equal_epochs_on_different_attachments_never_match() {
        let original = Arc::new(PodxtSaveIngress::default());
        let replacement = Arc::new(PodxtSaveIngress::default());
        let listener = original.begin();
        let _replacement_listener = replacement.begin();
        assert_eq!(original.revision(), replacement.revision());
        let slot = Location::tone_from_label("32D").unwrap();
        let refresh = listener.begin_saved_slot_refresh(slot).unwrap();
        assert!(
            replacement
                .reconcile_saved_slot(refresh, simulated_stored(slot))
                .is_none()
        );

        let refresh = listener.begin_saved_slot_refresh(slot).unwrap();
        let fresh = original
            .reconcile_saved_slot(refresh, simulated_stored(slot))
            .unwrap();
        assert!(replacement.fresh_saved_slot(slot, &fresh).is_none());
        original.interrupt();
        assert!(original.fresh_saved_slot(slot, &fresh).is_none());
    }

    #[test]
    fn passive_input_reads_only_until_a_notice_or_yield() {
        let mut packets = std::collections::VecDeque::from([
            vec![0xf0, 0, 1, 12, 3, 0x12, 0, 0, 0, 1, 0xf7],
            vec![0xf0, 0, 1, 12, 3, 0x11],
            vec![0, 0, 0, 1, 0xf7],
        ]);
        let mut logged = Vec::new();
        let mut read = |wait: std::time::Duration| {
            assert_eq!(wait.as_millis(), 20);
            packets
                .pop_front()
                .map(Some)
                .ok_or_else(|| "end of fake input".into())
        };
        assert!(
            read_notices(&mut read, || true, |_| panic!("yield before reading"), None).is_empty()
        );
        assert_eq!(
            read_notices(read, || false, |line| logged.push(line.to_owned()), None,),
            [Notice::Connected]
        );
        assert_eq!(logged, ["unknown 03 notice opcode"]);
    }

    #[test]
    fn shared_input_assembles_program_changes_and_preserves_variax_notices() {
        let mut packets = std::collections::VecDeque::from([
            vec![0xb0, 0, 4, 0xc0],
            vec![3, 127, 0xf0, 0, 1, 12, 3, 0x11, 0, 0, 0, 7, 0xf7],
        ]);
        let result = read_notices(
            |_| Ok(packets.pop_front()),
            || false,
            |error| panic!("{error}"),
            None,
        );
        let [
            Notice::PodxtProgram(first),
            Notice::PodxtProgram(last),
            Notice::Connected,
        ] = result.as_slice()
        else {
            panic!("unexpected notices {result:?}");
        };
        assert_eq!([first.channel, last.channel], [3, 127]);
        assert_eq!(first.observed_at, last.observed_at);
        assert!(packets.is_empty());
    }

    #[test]
    fn linux_save_ingress_keeps_all_addresses_and_occurrences_in_order() {
        use line6_devices::family::podxt::BankKind;

        let save = |bank, slot| vec![0xf0, 0, 1, 12, 3, 0x24, bank, slot, 0xf7];
        let tone = save(1, 127);
        let mut next = tone[7..].to_vec();
        next.extend(save(2, 106));
        next.extend(save(3, 63));
        next.extend(save(2, 107)); // outside the amp bank
        next.extend(save(0, 0)); // invalid bank
        next.extend(save(3, 64)); // outside the FX bank
        next.extend(save(1, 127)); // a second save to the same address
        next.extend([0xc0, 127]);
        let mut packets = std::collections::VecDeque::from([tone[..7].to_vec(), next]);
        #[derive(Default)]
        struct RecordedSaves(std::cell::RefCell<Vec<(BankKind, u16)>>);
        impl ReceiveObserver for RecordedSaves {
            fn event(&self, event: &Event) {
                if let Event::Sysex(frame) = event
                    && let Some(slot) = line6_devices::family::podxt::save_notification(frame)
                {
                    self.0.borrow_mut().push((slot.kind(), slot.index()));
                }
            }

            fn gap(&self) {
                panic!("no framing loss in this fixture");
            }
        }

        let saved = RecordedSaves::default();
        let result = read_notices(
            |_| Ok(packets.pop_front()),
            || false,
            |error| panic!("{error}"),
            Some(&saved),
        );
        assert!(matches!(result.as_slice(), [Notice::PodxtProgram(_)]));
        assert_eq!(
            saved.0.into_inner(),
            [
                (BankKind::Tones, 127),
                (BankKind::AmpSetups, 106),
                (BankKind::FxSetups, 63),
                (BankKind::Tones, 127),
            ]
        );
    }

    #[cfg(feature = "usb")]
    #[test]
    fn ending_a_listener_records_a_gap_and_rejects_late_notices() {
        use line6_devices::family::podxt::BankKind;

        let ingress = Arc::new(PodxtSaveIngress::default());
        let slot = Location::new(BankKind::Tones, 5).unwrap();
        let old = ingress.begin();
        let before_gap = ingress.revision();
        old.gap();
        let after_gap = ingress.revision();
        assert!(after_gap > before_gap);
        assert!(!ingress.saved_since(before_gap));
        old.observe(slot);
        assert_eq!(ingress.revision(), after_gap);

        let new = ingress.begin();
        let baseline = ingress.revision();
        assert!(!old.is_current());
        drop(old);
        assert_eq!(ingress.revision(), baseline);
        new.observe(slot);
        assert!(ingress.saved_since(baseline));

        ingress.interrupt();
        assert!(!new.is_current());
        assert!(!ingress.saved_since(ingress.revision()));
    }

    #[test]
    fn fragmented_notices_keep_the_latest_state_and_ignore_malformed_or_unknown_frames() {
        let connected = [0xf0, 0, 1, 12, 3, 0x11, 0, 0, 0, 7, 0xf7];
        let mut input = NoticeStream::default();
        let mut notices = Vec::new();
        let mut messages = Vec::new();
        input.receive(&connected[..6], &mut notices, None, |error| {
            messages.push(error.to_owned())
        });
        assert!(notices.is_empty());
        input.receive(&connected[6..], &mut notices, None, |error| {
            messages.push(error.to_owned())
        });
        assert_eq!(notices.last(), Some(&Notice::Connected));

        let mut wrong = connected;
        wrong[5] = 0x12;
        input.receive(&wrong, &mut notices, None, |error| {
            messages.push(error.to_owned())
        });
        input.receive(
            &[0xf0, 0, 1, 12, 3, 0x11, 0xf7],
            &mut notices,
            None,
            |error| messages.push(error.to_owned()),
        );
        assert_eq!(notices.last(), Some(&Notice::Connected));
        assert_eq!(
            messages,
            ["unknown 03 notice opcode", "malformed notice length"]
        );

        let mut disconnected = connected;
        disconnected[9] = 0;
        input.receive(&disconnected, &mut notices, None, |_| {
            panic!("valid notice")
        });
        assert_eq!(notices.last(), Some(&Notice::Disconnected));
        let disconnect = [0xf0, 0, 1, 12, 0x7f, 3, 0, 0, 0, 0, 0, 0xf7];
        input.receive(&connected, &mut notices, None, |_| panic!("valid notice"));
        input.receive(&disconnect, &mut notices, None, |_| panic!("valid notice"));
        assert_eq!(notices.last(), Some(&Notice::Disconnected));
        input.receive(
            &[0xf0, 0, 1, 12, 3, 0x11, 0x90],
            &mut notices,
            None,
            |error| assert_eq!(error, "interrupted notice"),
        );
        assert_eq!(notices.last(), Some(&Notice::Disconnected));
        input.receive(&connected[..10], &mut notices, None, |_| {
            panic!("split fragment")
        });
        input.finish(|error| assert_eq!(error, "unfinished notice"));
    }
}

#[cfg(all(test, feature = "usb", target_os = "linux"))]
mod ordered_tests;
