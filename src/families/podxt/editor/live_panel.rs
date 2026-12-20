use super::*;
use diagnostics::{CommandLog, PodxtCommandInput, PodxtGesture};
#[cfg(test)]
use line6_devices::family::podxt::Control;
use tabs::{SyncAdmission, SyncUpdate};
use variax_workbench::device_stream::PODXT_PENDING_REPLY as PENDING_REPLY;
#[cfg(all(not(target_os = "linux"), not(test), feature = "usb"))]
use variax_workbench::hardware_gates::Gate;
use variax_workbench::podxt_inspection::{
    diagnostic_read_title as title, diagnostic_reads, global_line, tone_control_lines, tone_summary,
};
use variax_workbench::session_log::Disposition;
use variax_workbench::session_log::Operation as TraceOperation;
use variax_workbench::{
    HistoryAction,
    podxt_live_actions::direct::{Intent, Transaction},
};

#[cfg(any(test, target_os = "linux", target_os = "macos"))]
mod connection;
#[cfg(any(test, target_os = "linux", target_os = "macos"))]
use connection::{Operation, *};

mod edit;
pub(super) use edit::PlayingDraftStatus;
mod follow;
mod locker;
mod patch;
pub(super) use patch::PatchExchange;
use patch::PatchJob;
mod recall_cache;
mod store;
mod tuner;
use line6_devices::family::podxt::{
    self, BankKind, EditBuffer, GlobalValues, LiveControl, Location, Packs, ReadCommand,
    ReadUpdate, Setting, TunerReading,
};
use std::collections::VecDeque;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

const RECONNECTING: &str = "Reconnecting…";

const PULSE: Duration = Duration::from_millis(850);
const CLIP_PULSE: Duration = Duration::from_millis(100);
const REPAINT_WHILE_READING: Duration = Duration::from_millis(80);

#[derive(Default)]
pub(super) struct LivePanel {
    device: Option<detection::DeviceKey>,
    attachment_generation: u64,
    device_tab: bool,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    receiver_close: Option<Arc<detection::ordered::ReceiverClose>>,
    worker: Option<Worker>,
    close_worker_release: Option<Result<(), String>>,
    local_cleanup_failed: bool,
    patch_job: Option<PatchJob>,
    patch_models: Option<(Location, pod_preset::PodTone)>,
    pub(super) patch_prompt: bool,
    tuner: tuner::Tuner,
    editor: edit::LiveEditor,
    recall_queue: VecDeque<(Location, Option<edit::RecallLog>)>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    direct_queue: VecDeque<QueuedDirect>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    direct_active: Option<ActiveDirect>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    direct_binding: Option<DirectBinding>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    direct_context: Option<egui::Context>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    direct_gesture_ended: bool,
    follow: follow::Follow,
    save_ingress: Arc<detection::PodxtSaveIngress>,
    #[cfg(test)]
    recall_observer: Option<recall_cache::Observer>,
    #[cfg(all(test, target_os = "linux"))]
    test_ordered_bank: bool,
    #[cfg(test)]
    test_patch_capture: Option<Arc<Mutex<Vec<podxt::TonePayload>>>>,
    resume_live: bool,
    reconnect_source: Option<detection::DeviceKey>,
    reconnect_read_pending: bool,
    reconnect_identity_in_progress: bool,
    reveal_playing: bool,
    live_since: Option<Instant>,
    linux_program_seen: Option<Instant>,
    linux_follow_due: Option<(Instant, Location, CommandLog)>,
    follow_notices: VecDeque<(Instant, podxt::FollowNotice)>,
    #[cfg(any(test, target_os = "linux", target_os = "macos"))]
    follow_read: Option<follow::NotificationRead>,
    store: store::StorePanel,
    locker: locker::Locker,
    snapshot: Snapshot,
    historical_library: std::collections::BTreeMap<u16, EditBuffer>,
    historical_bank: Option<(detection::DeviceKey, usize)>,
    historical_addresses: bool,
    historical_playing: Option<podxt::EditorBuffer>,
    show_values: bool,
    initial_refresh: bool,
    shared_sync_pending: bool,
    initial_program_ready: Option<Option<Location>>,
    confirm_refresh: Option<CommandLog>,
    sync_result: Option<SyncUpdate>,
    sync_active: bool,
    pub(super) live_editing: bool,
    advanced_edits: bool,
    panel: Option<StagePanel>,
    waiting_for_live_send: bool,
    message: Option<String>,
    // Count intent before admission so the test transport cannot mask it.
    #[cfg(test)]
    device_requests: usize,
    #[cfg(test)]
    test_tuner: Option<tests::TunerScript>,
    #[cfg(test)]
    test_direct_transport: Option<tests::DirectTransport>,
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    test_direct_generation: Option<detection::ordered::ChannelGeneration>,
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    test_async_direct: Option<Box<TestAsyncDirect>>,
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
type TestAsyncDirect =
    dyn Fn(
        Transaction,
        bool,
    ) -> Result<detection::ordered::RetainedCompletion<podxt::EditorBuffer>, String>;

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Clone)]
struct DirectBinding {
    device: detection::DeviceKey,
    buffer: podxt::EditorBuffer,
    generation: detection::ordered::ChannelGeneration,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
enum QueuedDirect {
    Edit {
        intent: Intent,
        amp_defaults: bool,
        grouped: bool,
        log: CommandLog,
    },
    FinishGesture,
    Undo(Box<PendingDirectUndo>),
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
struct ActiveDirect {
    binding: DirectBinding,
    completion: detection::ordered::RetainedCompletion<podxt::EditorBuffer>,
    kind: DirectCompletion,
    stale: bool,
    log: CommandLog,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
enum DirectCompletion {
    Edit { grouped: bool, affects_sync: bool },
    Undo,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
type PendingDirectUndo =
    variax_workbench::podxt_live_drafts::PendingDirectUndo<DirectBinding, CommandLog>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum StagePanel {
    Store,
}

struct Worker {
    command: ReadCommand,
    log: Option<CommandLog>,
    device: detection::DeviceKey,
    stop: Arc<AtomicBool>,
    snapshot: Arc<Mutex<Snapshot>>,
    acquired: Option<Arc<AtomicBool>>,
    thread: Option<std::thread::JoinHandle<Result<(), String>>>,
}

impl Worker {
    fn request_stop(&self) {
        let _ = self
            .stop
            .compare_exchange(false, true, Ordering::Release, Ordering::Relaxed);
    }

    fn cancel_action(&self, action: PodxtAction, input: Option<PodxtCommandInput>) {
        if let Some(log) = &self.log {
            if let Some(input) = input {
                log.operation
                    .podxt_command(action, input, Disposition::Cancelled);
            } else {
                log.operation.podxt_action(action, Disposition::Cancelled);
            }
        }
        self.request_stop();
    }

    fn library_progress(&self) -> Option<usize> {
        self.snapshot.lock().expect("snapshot mutex").library_count
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.request_stop();
            crate::editor::worker_release::defer(thread);
        }
    }
}

#[derive(Clone, Default)]
struct Snapshot {
    cleanup_failed: bool,
    tone: Option<EditBuffer>,
    library: std::collections::BTreeMap<u16, EditBuffer>,
    library_count: Option<usize>,
    library_save_baseline: u64,
    refresh_program: Option<Option<Location>>,
    refresh_selection: Option<(Location, Option<EditBuffer>)>,
    recall_bank: Option<Arc<recall_cache::Bank>>,
    packs: Option<Packs>,
    globals: Option<GlobalValues>,
    tuner: Option<tuner::Sample>,
    tuner_mode: bool,
    channel: Option<Location>,
    clip: Option<Instant>,
    tap: Option<Instant>,
    warning: Option<String>,
}

impl Snapshot {
    fn complete_tone_bank(&self) -> Option<usize> {
        self.library_count.filter(|_| {
            Location::all(&[BankKind::Tones]).all(|slot| self.library.contains_key(&slot.address()))
        })
    }

    fn apply(&mut self, update: ReadUpdate, now: Instant) {
        match update {
            ReadUpdate::Current(tone) => self.tone = Some(tone),
            ReadUpdate::LibraryStarted => {
                self.library.clear();
                self.library_count = Some(0);
                self.recall_bank = None;
            }
            ReadUpdate::Stored(stored) => {
                self.library.insert(stored.location.address(), stored.tone);
                if let Some(count) = &mut self.library_count {
                    *count = self.library.len();
                }
            }
            ReadUpdate::RefreshSelection { channel, edited } => {
                self.refresh_selection = Some((channel, edited));
            }
            ReadUpdate::RefreshProgram(program) => self.refresh_program = Some(program),
            ReadUpdate::Packs(packs) => self.packs = Some(packs),
            ReadUpdate::Globals(values) => self.globals = Some(values),
            ReadUpdate::Tuner(pair) => {
                self.tuner = Some(tuner::Sample {
                    pair,
                    received_at: now,
                });
            }
            ReadUpdate::TunerMode(active) => self.tuner_mode = active,
            ReadUpdate::Controller { number, value } => {
                if let Some(tone) = &mut self.tone {
                    variax_workbench::podxt_live_actions::apply_follow_controller(
                        tone, number, value,
                    );
                }
            }
            ReadUpdate::Clip => self.clip = Some(now + CLIP_PULSE),
            ReadUpdate::Tap => self.tap = Some(now + PULSE),
            ReadUpdate::Channel(location) => self.channel = Some(location),
            ReadUpdate::SaveNotice(_) => (),
            ReadUpdate::FollowWarning(message) => self.warning = Some(message),
        }
    }
}

fn requires_library(command: ReadCommand) -> bool {
    matches!(
        command,
        ReadCommand::Library
            | ReadCommand::ToneBank
            | ReadCommand::Refresh { .. }
            | ReadCommand::RefreshProgram
    )
}

fn platform_available() -> bool {
    !cfg!(test) && variax_workbench::podxt_live::workbench_link_available()
}

#[cfg(any(test, not(any(target_os = "linux", target_os = "macos"))))]
fn platform_read(
    _device: &detection::DeviceKey,
    _command: ReadCommand,
    _stop: &AtomicBool,
    _reply_pending: &AtomicBool,
    _acquired: Option<&AtomicBool>,
    (_operation, _cleanup_failed): (&variax_workbench::session_log::Operation, &mut bool),
    _publish: impl FnMut(ReadUpdate),
) -> Result<(), String> {
    Err("PODxt Live reads are unavailable in this build.".into())
}

// PODxt direct editing has no Windows route; the Windows USB route only
// serves the standalone Variax USB Interface.
#[cfg(all(not(test), not(any(target_os = "linux", target_os = "macos"))))]
impl LivePanel {
    fn direct_transaction(
        &self,
        _transaction: Transaction,
        _amp_defaults: bool,
        _: &CommandLog,
    ) -> Result<podxt::EditorBuffer, String> {
        Err("Direct editing is unavailable on this route.".to_owned())
    }
}

fn library_total(command: ReadCommand) -> usize {
    match command {
        ReadCommand::ToneBank => usize::from(BankKind::Tones.size()),
        ReadCommand::Library | ReadCommand::Refresh { .. } | ReadCommand::RefreshProgram => {
            BankKind::ALL
                .into_iter()
                .map(|bank| usize::from(bank.size()))
                .sum()
        }
        _ => 0,
    }
}

impl LivePanel {
    pub(super) fn known_installed_packs(&self) -> Option<u8> {
        self.device.as_ref()?;
        self.snapshot.packs.map(|packs| packs.0)
    }

    /// The old device's already-observed packs, only when the attachment changes.
    pub(super) fn packs_before_device_change(
        &self,
        device: Option<&tabs::DeviceTab>,
    ) -> Option<u8> {
        let key = device
            .filter(|tab| {
                tab.connection == tabs::Connection::Present
                    && tab.device.key.family_id == "podxt"
                    && tab.device.support == detection::DeviceSupport::Verified("3.01")
            })
            .map(|tab| &tab.device.key);
        if self.device.is_some() && self.device.as_ref() != key {
            self.snapshot.packs.map(|packs| packs.0)
        } else {
            None
        }
    }

    /// True when a new verified attachment should take over the stage.
    pub(super) fn set_device(&mut self, device: Option<&tabs::DeviceTab>) -> bool {
        self.device_tab = device.is_some();
        self.reconnect_identity_in_progress =
            device.is_some_and(|tab| tab.device.podxt_identity_in_progress);
        let verified = device.filter(|tab| {
            tab.connection == tabs::Connection::Present
                && tab.device.key.family_id == "podxt"
                && tab.device.support == detection::DeviceSupport::Verified("3.01")
        });
        let key = verified.map(|tab| &tab.device.key);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let ordered = verified.filter(|tab| {
            tab.device.key.attachment.usb_registry_id().is_none()
                || tab.device.variax_companion.is_some()
        });
        if self.device.as_ref() == key {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            {
                self.editor.ordered_ingress = ordered.map(|_| Arc::clone(&self.save_ingress));
            }
            if let Some(program) = verified.and_then(|tab| tab.device.podxt_program)
                && let Some(target) = Location::new(BankKind::Tones, u16::from(program.channel))
                && self
                    .live_since
                    .is_some_and(|since| program.observed_at >= since)
                && self
                    .linux_program_seen
                    .is_none_or(|seen| program.observed_at > seen)
            {
                self.linux_program_seen = Some(program.observed_at);
                self.cancel_pending_follow();
                let log = self.editor.command_log(PodxtAction::FollowPlayingTone);
                log.record(Disposition::Queued);
                self.linux_follow_due = Some((program.observed_at, target, log));
                self.editor.observe_program();
            }
            return false;
        }
        self.tuner.detach();
        self.attachment_generation = self.attachment_generation.wrapping_add(1);
        self.save_ingress.set_initial_refresh_decision(false);
        self.cancel();
        self.editor.detach_attachment();
        self.patch_models = None;
        self.follow.reset();
        self.store.detach();
        self.locker.detach(&mut self.store);
        #[cfg(test)]
        {
            self.recall_observer = None;
        }
        self.save_ingress =
            verified.map_or_else(Arc::default, |tab| Arc::clone(&tab.device.podxt_saves));
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.editor.ordered_ingress = ordered.map(|_| Arc::clone(&self.save_ingress));
        }
        if let Some(tab) = verified {
            self.editor.reply_pending = Arc::clone(&tab.device.podxt_reply_pending);
        }
        let previous_device = std::mem::replace(&mut self.device, key.cloned());
        if self.device.is_none() {
            if previous_device.is_some() {
                self.reconnect_source = previous_device.clone();
            }
            self.reconnect_read_pending = false;
        } else if let Some(source) = previous_device.as_ref().or(self.reconnect_source.as_ref()) {
            self.reconnect_read_pending =
                key.is_some_and(|key| source != key && source.same_session_route(key));
            self.reconnect_source = None;
        }
        let interrupted_wait =
            self.sync_active && self.worker.is_none() && self.patch_job.is_none();
        self.initial_refresh = self.device.is_some();
        self.initial_program_ready = None;
        self.sync_result = interrupted_wait
            .then(|| SyncUpdate::Finished(Err("Device verification was lost.".into())));
        self.live_editing = false;
        self.live_since = None;
        self.linux_program_seen = None;
        self.resume_live = self.device_ready() && !self.editor.has_pending();
        if self.panel == Some(StagePanel::Store) {
            self.panel = None;
        }
        self.editor.set_live(false);
        let mut previous = std::mem::take(&mut self.snapshot);
        if let Some((device, count)) = previous_device.zip(previous.complete_tone_bank()) {
            self.historical_playing =
                previous
                    .channel
                    .zip(previous.tone.clone())
                    .map(|(channel, tone)| podxt::EditorBuffer {
                        channel,
                        tone,
                        packs: previous.packs.unwrap_or(Packs(0)),
                    });
            self.historical_library = std::mem::take(&mut previous.library);
            self.historical_bank = Some((device, count));
        } else if self.historical_bank.is_none() {
            self.historical_library.append(&mut previous.library);
        }
        if let Some((source, count)) = self.historical_bank.as_ref()
            && key == Some(source)
        {
            self.snapshot.library = std::mem::take(&mut self.historical_library);
            self.snapshot.library_count = Some(*count);
            self.historical_bank = None;
        }
        // A known return keeps its prior display. Cached tone proof belongs
        // to the earlier receiver and never crosses a generation.
        self.historical_addresses = self.historical_bank.is_some()
            && verified.is_some_and(|tab| tab.reuses_session_library());
        if self.snapshot.complete_tone_bank().is_some() || self.historical_addresses {
            self.initial_refresh = false;
            if let Some(buffer) = self.historical_playing.as_ref().cloned() {
                self.update_playing(buffer);
                // The earlier receiver's playing record is useful for display only.
                self.editor.invalidate_follow_selection();
                self.live_editing = std::mem::take(&mut self.resume_live);
                if self.live_editing {
                    self.live_since = Some(Instant::now());
                    self.editor.set_live(true);
                }
            }
        }
        if self.editor.has_pending() {
            self.snapshot.tone = previous.tone;
            self.snapshot.channel = previous.channel;
            self.snapshot.packs = previous.packs;
        }
        self.message = None;
        self.device.is_some()
    }

    pub(super) fn playing_unverified(&self) -> bool {
        self.editor.playing_unverified()
    }

    pub(super) fn library_needs_verification(&self) -> bool {
        self.snapshot
            .recall_bank
            .as_ref()
            .is_none_or(|bank| bank.needs_verification())
    }

    pub(super) fn playing_channel(&self) -> Option<Location> {
        self.snapshot.channel
    }

    pub(super) fn visible(&self) -> bool {
        self.device_tab
    }

    pub(super) fn busy(&self) -> bool {
        self.menu_busy() || self.editor.background_send()
    }

    pub(super) fn menu_busy(&self) -> bool {
        #[cfg(any(test, target_os = "linux", target_os = "macos"))]
        if self.follow_read.is_some() {
            return true;
        }
        self.foreground_menu_busy()
    }

    pub(super) fn file_edit_during_sync(&self) -> bool {
        self.shared_sync_pending
            && self
                .worker
                .as_ref()
                .is_some_and(|worker| worker.acquired.is_some() && requires_library(worker.command))
            && !self.direct_busy()
            && !self.editor.menu_busy()
            && !self.editor.background_send()
            && !self.store.busy()
            && self.patch_job.is_none()
            && !self.patch_prompt
            && !self.locker.busy()
            && {
                #[cfg(any(test, target_os = "linux", target_os = "macos"))]
                {
                    self.follow_read.is_none()
                }
                #[cfg(not(any(test, target_os = "linux", target_os = "macos")))]
                {
                    true
                }
            }
    }

    pub(super) fn busy_for_close(&self) -> bool {
        self.foreground_menu_busy() || self.editor.background_send()
    }

    fn foreground_menu_busy(&self) -> bool {
        self.direct_busy() || self.other_foreground_busy()
    }

    fn other_foreground_busy(&self) -> bool {
        self.worker.is_some()
            || self.editor.menu_busy()
            || self.store.busy()
            || self.patch_job.is_some()
            || self.patch_prompt
            || self.locker.busy()
    }

    fn direct_busy(&self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.direct_active.is_some() || !self.direct_queue.is_empty()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            false
        }
    }

    pub(super) fn wait_for_live_send(&mut self) -> bool {
        if self.editor.background_send() || self.direct_busy() {
            self.waiting_for_live_send = true;
            true
        } else {
            false
        }
    }

    pub(super) fn waiting_status(&self) -> Option<&'static str> {
        (self.waiting_for_live_send && (self.editor.background_send() || self.direct_busy()))
            .then_some("Waiting for the PODxt Live…")
    }

    pub(super) fn shows_operation_progress(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.command != ReadCommand::Tuner)
            || self.editor.shows_read_progress()
            || self.store.busy()
            || self.locker.busy()
    }

    pub(super) fn local_sync_phase(
        &self,
    ) -> Option<crate::editor::shell::sync_presentation::Phase> {
        use crate::editor::shell::sync_presentation::Phase;
        let worker = self
            .worker
            .as_ref()
            .filter(|worker| worker.acquired.is_none() && requires_library(worker.command))?;
        Some(if worker.stop.load(Ordering::Acquire) {
            Phase::Cancelling
        } else {
            Phase::Reading {
                done: worker.library_progress().unwrap_or(0),
                total: library_total(worker.command),
            }
        })
    }

    pub(super) fn cancel_local_sync(&mut self) {
        self.local_cleanup_failed = false;
        if let Some(worker) = self
            .worker
            .as_ref()
            .filter(|worker| worker.acquired.is_none() && requires_library(worker.command))
        {
            worker.cancel_action(PodxtAction::CancelLibraryRead, None);
        }
    }

    pub(super) fn local_sync_cleanup_failed(&self) -> bool {
        self.local_cleanup_failed
    }

    pub(super) fn begin_close(&mut self) {
        self.save_ingress.set_initial_refresh_decision(false);
        self.close_worker_release = None;
        self.follow.pause();
        if let Some(worker) = &self.worker {
            worker.stop.store(true, Ordering::Release);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.receiver_close = self.device.as_ref().and_then(|device| {
                self.save_ingress
                    .ordered
                    .request_release(&device.attachment)
            });
        }
        self.stop_patch();
        self.patch_prompt = false;
        self.locker.cancel();
        #[cfg(any(test, target_os = "linux", target_os = "macos"))]
        if let Some(read) = &self.follow_read {
            read.cancel();
        }
    }

    pub(super) fn poll_close(&mut self) -> std::task::Poll<tabs::CloseRelease> {
        if let Some(worker) = &self.worker {
            if worker
                .thread
                .as_ref()
                .is_some_and(|thread| !thread.is_finished())
            {
                return std::task::Poll::Pending;
            }
            let mut worker = self.worker.take().expect("checked worker");
            let joined = worker.thread.take().expect("worker thread").join();
            let cleanup_failed = worker
                .snapshot
                .lock()
                .expect("snapshot mutex")
                .cleanup_failed;
            if let Some(log) = &worker.log {
                let disposition = match &joined {
                    Ok(result)
                        if !cleanup_failed && (result.is_ok() || tuner::read_cancelled(result)) =>
                    {
                        Disposition::Cancelled
                    }
                    _ => Disposition::Failed,
                };
                log.finish(disposition);
            }
            self.close_worker_release = Some(if joined.is_err() {
                Err("The PODxt reader stopped unexpectedly.".into())
            } else if cleanup_failed {
                Err("PODxt download release could not be verified.".into())
            } else {
                Ok(())
            });
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let receiver_release = match &self.receiver_close {
            Some(close) => match close.result() {
                Some(result) => Some(result),
                None => return std::task::Poll::Pending,
            },
            None => None,
        };
        if self.patch_job.is_some() {
            let Some((_, result)) = self.take_patch_result() else {
                return std::task::Poll::Pending;
            };
            if let Err(error) = result {
                return std::task::Poll::Ready(tabs::CloseRelease::Checked(Err(error)));
            }
        }
        self.poll_locker(&egui::Context::default());
        if self.locker.busy() {
            return std::task::Poll::Pending;
        }
        #[cfg(any(test, target_os = "linux", target_os = "macos"))]
        if self
            .follow_read
            .as_ref()
            .is_some_and(|read| !read.is_finished())
        {
            return std::task::Poll::Pending;
        }
        let std::task::Poll::Ready(follow_release) = self.follow.poll_close() else {
            return std::task::Poll::Pending;
        };
        #[cfg(any(test, target_os = "linux", target_os = "macos"))]
        if let Some(mut read) = self.follow_read.take() {
            let result = read.finish_close();
            let result = match follow_release {
                tabs::CloseRelease::Idle => result,
                tabs::CloseRelease::Checked(follow) => result.and(follow),
            };
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let result = result.and(receiver_release.unwrap_or(Ok(())));
            return std::task::Poll::Ready(tabs::CloseRelease::Checked(
                result.and(self.close_worker_release.clone().unwrap_or(Ok(()))),
            ));
        }
        if let tabs::CloseRelease::Checked(result) = follow_release {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let result = result.and(receiver_release.unwrap_or(Ok(())));
            return std::task::Poll::Ready(tabs::CloseRelease::Checked(
                result.and(self.close_worker_release.clone().unwrap_or(Ok(()))),
            ));
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(result) = receiver_release {
            return std::task::Poll::Ready(tabs::CloseRelease::Checked(
                result.and(self.close_worker_release.clone().unwrap_or(Ok(()))),
            ));
        }
        std::task::Poll::Ready(match &self.close_worker_release {
            Some(result) => tabs::CloseRelease::Checked(result.clone()),
            None => tabs::CloseRelease::Idle,
        })
    }

    pub(super) fn cancel(&mut self) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.cancel_direct_undo("The pending Undo was cancelled.");
            self.cancel_direct_queue();
            if let Some(active) = &mut self.direct_active {
                active.stale = true;
            }
            self.direct_binding = None;
        }
        self.stop_patch();
        self.patch_prompt = false;
        self.cancel_queued_recalls();
        if let Some(log) = self.confirm_refresh.take() {
            log.finish(Disposition::Cancelled);
        }
        self.resume_live = false;
        self.cancel_pending_follow();
        self.clear_follow_notices();
        self.follow.pause();
        self.editor.cancel();
        self.store.cancel();
        self.locker.cancel();
        if let Some(worker) = &self.worker {
            worker.request_stop();
        }
    }

    fn start(&mut self, command: ReadCommand, ctx: &egui::Context, input: PodxtCommandInput) {
        let log = CommandLog::begin(ctx, diagnostics::read_action(command)).with_input(input);
        let command = if matches!(command, ReadCommand::Refresh { .. }) {
            if self.editor.draft_counts().0 != 0 || self.locker.dirty() || self.editor.has_pending()
            {
                log.record(Disposition::Queued);
                self.confirm_refresh = Some(log);
                return;
            }
            self.refresh_command()
        } else {
            command
        };
        if let Err(error) = self.queue_read(command, ctx, false, &log) {
            self.message = Some(error);
        }
    }

    #[cfg(test)]
    fn begin_recall_bank(&self, command: ReadCommand) -> Option<recall_cache::BankRead> {
        if !requires_library(command) {
            return None;
        }
        self.recall_observer
            .as_ref()?
            .begin_bank(&self.save_ingress)
    }

    fn queue_read(
        &mut self,
        command: ReadCommand,
        ctx: &egui::Context,
        managed: bool,
        log: &CommandLog,
    ) -> Result<(), String> {
        #[cfg(test)]
        {
            self.device_requests += 1;
        }
        let device = self.device.clone().ok_or_else(|| {
            log.record(Disposition::Blocked);
            "The PODxt Live connection changed."
        })?;
        if self.busy() || !self.device_ready() || !self.admitted(command) {
            log.record(Disposition::Blocked);
            return Err("PODxt Live is unavailable for this read.".into());
        }
        log.record(Disposition::Accepted);
        self.follow.pause();
        let mut previous = self.snapshot.clone();
        previous.warning = None;
        previous.clip = None;
        previous.tap = None;
        previous.tuner = None;
        previous.tuner_mode = false;
        if requires_library(command) {
            previous.cleanup_failed = false;
            previous.library_count = None;
            previous.refresh_program = None;
            previous.refresh_selection = None;
            previous.library_save_baseline = self.save_ingress.revision();
        }
        #[cfg(any(test, target_os = "linux", target_os = "macos"))]
        let ingress = Arc::clone(&self.save_ingress);
        let snapshot = Arc::new(Mutex::new(previous));
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let worker_snapshot = Arc::clone(&snapshot);
        let repaint = ctx.clone();
        let endpoint = device.clone();
        let reply_pending = Arc::clone(&self.editor.reply_pending);
        let acquired = managed.then(|| Arc::new(AtomicBool::new(false)));
        let worker_acquired = acquired.clone();
        let operation = log.operation.clone();
        #[cfg(test)]
        let test_tuner = (command == ReadCommand::Tuner)
            .then(|| self.test_tuner.take())
            .flatten();
        let thread = std::thread::Builder::new()
            .name("podxt-read".into())
            .spawn(move || {
                let publish = || {
                    let stop = Arc::clone(&worker_stop);
                    let state = Arc::clone(&worker_snapshot);
                    let repaint = repaint.clone();
                    move |update| {
                        let received_at = Instant::now();
                        if !stop.load(Ordering::Acquire) {
                            let mut snapshot = state.lock().expect("snapshot mutex");
                            if command == ReadCommand::Follow
                                && let ReadUpdate::Stored(stored) = &update
                                && !snapshot.library.contains_key(&stored.location.address())
                            {
                                return;
                            }
                            snapshot.apply(update, received_at);
                            repaint.request_repaint();
                        }
                    }
                };
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                if matches!(command, ReadCommand::RefreshEdited { .. }) {
                    let stop = Arc::clone(&worker_stop);
                    let pending = Arc::clone(&reply_pending);
                    let acquired = worker_acquired.clone();
                    let cleanup_failed = Arc::new(AtomicBool::new(false));
                    let publish_edited = publish();
                    let result = ingress.ordered.submit_retained_for_download(
                        &endpoint.attachment,
                        variax_workbench::device_stream::PodxtEditorReadPolicy(command),
                        Some(operation.clone()),
                        Duration::from_secs(2),
                        (
                            || worker_stop.load(Ordering::Acquire),
                            Arc::clone(&cleanup_failed),
                        ),
                        move |session, listener| {
                            let cancelled = || stop.load(Ordering::Acquire);
                            hardware_gates::run_if_unlocked(Gate::OsDiscovery, || {
                                hardware_gates::run_if_unlocked(Gate::CurrentSettingsRead, || {
                                    check_session_admission(cancelled, &pending)?;
                                    if let Some(acquired) = acquired {
                                        acquired.store(true, Ordering::Release);
                                    }
                                    track_reply(&pending, |outstanding| {
                                        podxt::read_library_on_verified_session(
                                            session,
                                            command,
                                            cancelled,
                                            outstanding,
                                            publish_edited,
                                            |notice| {
                                                if !matches!(notice, podxt::FollowNotice::Save(_)) {
                                                    listener.observe_follow(notice, Instant::now());
                                                }
                                            },
                                        )
                                    })?;
                                    Ok(detection::ordered::AfterExchange::Release(()))
                                })
                            })
                        },
                    );
                    if let Some(result) = result {
                        worker_snapshot
                            .lock()
                            .expect("snapshot mutex")
                            .cleanup_failed = cleanup_failed.load(Ordering::Acquire);
                        repaint.request_repaint();
                        return result;
                    }
                }
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                if requires_library(command) {
                    let bank_ingress = Arc::clone(&ingress);
                    let stop = Arc::clone(&worker_stop);
                    let pending = Arc::clone(&reply_pending);
                    let captured = Arc::clone(&worker_snapshot);
                    let acquired = worker_acquired.clone();
                    let publish = publish();
                    // The current-tone read may have just checked close.
                    // Give discovery time to offer its next exact receiver.
                    let wait = Duration::from_secs(2);
                    let cleanup_failed = Arc::new(AtomicBool::new(false));
                    let ordered = ingress.ordered.submit_retained_for_download(
                        &endpoint.attachment,
                        variax_workbench::device_stream::PodxtEditorReadPolicy(command),
                        Some(operation.clone()),
                        wait,
                        (
                            || worker_stop.load(Ordering::Acquire),
                            Arc::clone(&cleanup_failed),
                        ),
                        move |session, listener| {
                            let cancelled = || stop.load(Ordering::Acquire);
                            hardware_gates::run_if_unlocked(Gate::OsDiscovery, || {
                                hardware_gates::run_if_unlocked(Gate::CurrentSettingsRead, || {
                                    hardware_gates::run_if_unlocked(Gate::FullBackupRead, || {
                                        check_session_admission(cancelled, &pending)?;
                                        let bank =
                                            recall_cache::BankRead::begin(&bank_ingress, listener);
                                        if let Some(acquired) = acquired {
                                            acquired.store(true, Ordering::Release);
                                        }
                                        track_reply(&pending, |outstanding| {
                                            podxt::read_library_on_verified_session(
                                                session,
                                                command,
                                                cancelled,
                                                outstanding,
                                                publish,
                                                |notice| {
                                                    // The ordered observer queues save notices.
                                                    if !matches!(
                                                        notice,
                                                        podxt::FollowNotice::Save(_)
                                                    ) {
                                                        listener
                                                            .observe_follow(notice, Instant::now());
                                                    }
                                                },
                                            )
                                        })?;
                                        let mut captured = captured.lock().expect("snapshot mutex");
                                        if command == ReadCommand::RefreshProgram {
                                            bank_ingress.set_initial_refresh_decision(true);
                                        }
                                        if command != ReadCommand::RefreshProgram
                                            && !pending.load(Ordering::Acquire)
                                        {
                                            captured.recall_bank =
                                                bank.and_then(|bank| bank.finish(&captured));
                                        }
                                        use detection::ordered::AfterExchange;
                                        Ok(
                                            if command != ReadCommand::RefreshProgram
                                                && captured.recall_bank.is_some()
                                            {
                                                AfterExchange::RetainLibrary(())
                                            } else {
                                                AfterExchange::Release(())
                                            },
                                        )
                                    })
                                })
                            })
                        },
                    );
                    if let Some(result) = ordered {
                        if command == ReadCommand::RefreshProgram
                            && (result.is_err() || cleanup_failed.load(Ordering::Acquire))
                        {
                            ingress.set_initial_refresh_decision(false);
                        }
                        worker_snapshot
                            .lock()
                            .expect("snapshot mutex")
                            .cleanup_failed = cleanup_failed.load(Ordering::Acquire);
                        repaint.request_repaint();
                        return result;
                    }
                }
                #[cfg(any(test, target_os = "linux", target_os = "macos"))]
                if command == ReadCommand::Tuner
                    && let Some(result) = tuner::run_on_receiver(
                        &ingress,
                        &endpoint.attachment,
                        &worker_stop,
                        &reply_pending,
                        &operation,
                        publish(),
                    )
                {
                    repaint.request_repaint();
                    return result;
                }
                #[cfg(test)]
                if let Some(script) = test_tuner {
                    return script.run(&worker_stop, &reply_pending, operation, publish());
                }
                let mut cleanup_failed = false;
                #[cfg(any(test, target_os = "linux", target_os = "macos"))]
                if command == ReadCommand::RefreshProgram {
                    ingress.set_initial_refresh_decision(true);
                }
                let result = platform_read(
                    &endpoint,
                    command,
                    &worker_stop,
                    &reply_pending,
                    worker_acquired.as_deref(),
                    (&operation, &mut cleanup_failed),
                    publish(),
                );
                worker_snapshot
                    .lock()
                    .expect("snapshot mutex")
                    .cleanup_failed = cleanup_failed;
                #[cfg(any(test, target_os = "linux", target_os = "macos"))]
                if command == ReadCommand::RefreshProgram && (result.is_err() || cleanup_failed) {
                    ingress.set_initial_refresh_decision(false);
                }
                result
            });
        let thread = thread.map_err(|error| {
            log.finish(Disposition::Failed);
            format!("Could not start PODxt read: {error}")
        })?;
        self.message = None;
        self.worker = Some(Worker {
            command,
            log: Some(log.clone()),
            device,
            thread: Some(thread),
            snapshot,
            stop,
            acquired,
        });
        Ok(())
    }

    fn admitted(&self, command: ReadCommand) -> bool {
        let available = platform_available();
        #[cfg(all(test, target_os = "linux"))]
        let available = available
            || self.test_ordered_bank
                && (requires_library(command)
                    || matches!(command, ReadCommand::RefreshEdited { .. }));
        #[cfg(test)]
        let available = available || command == ReadCommand::Tuner && self.test_tuner.is_some();
        available
            && !hardware_gates::is_locked(Gate::OsDiscovery)
            && !hardware_gates::is_locked(Gate::CurrentSettingsRead)
            && (!requires_library(command) || !hardware_gates::is_locked(Gate::FullBackupRead))
    }

    fn refresh_command(&self) -> ReadCommand {
        if self.initial_refresh {
            ReadCommand::RefreshProgram
        } else {
            ReadCommand::Refresh { initial: false }
        }
    }

    pub(super) fn take_initial_program(&mut self) -> Option<Option<Location>> {
        self.initial_program_ready.take()
    }

    pub(super) fn attachment_generation(&self) -> u64 {
        self.attachment_generation
    }

    pub(super) fn continue_initial_refresh(&mut self, channel: Location, ctx: &egui::Context) {
        self.save_ingress.set_initial_refresh_decision(false);
        let log = CommandLog::begin(ctx, PodxtAction::RefreshLibrary);
        if let Err(error) = self.queue_read(ReadCommand::RefreshEdited { channel }, ctx, true, &log)
        {
            self.initial_refresh_failed(error);
        }
    }

    pub(super) fn initial_refresh_failed(&mut self, error: String) {
        self.save_ingress.set_initial_refresh_decision(false);
        self.initial_refresh = false;
        self.sync_result = Some(SyncUpdate::Finished(Err(error)));
    }

    pub(super) fn finish_initial_refresh_without_program(&mut self) {
        self.save_ingress.set_initial_refresh_decision(false);
        self.initial_refresh = false;
        self.sync_result = Some(SyncUpdate::Finished(Ok(())));
    }

    pub(super) fn allow_initial_refresh_send(&self) {
        self.save_ingress.set_initial_refresh_decision(false);
    }

    pub(super) fn has_session_library(&self) -> bool {
        self.snapshot.complete_tone_bank().is_some() || self.historical_bank.is_some()
    }

    pub(super) fn connection_sync_admission(&self) -> SyncAdmission {
        if let Some(reason) = self.pending_reply_message() {
            return SyncAdmission::Blocked(reason);
        }
        if self.busy() {
            return SyncAdmission::Busy;
        }
        if self.snapshot.complete_tone_bank().is_some() {
            return SyncAdmission::Complete;
        }
        if !self.admitted(self.refresh_command()) {
            return SyncAdmission::Unavailable(
                "PODxt library download is unavailable in this build.",
            );
        }
        SyncAdmission::Ready(
            library_total(self.refresh_command())
                .try_into()
                .expect("PODxt tones"),
        )
    }

    pub(super) fn start_connection_sync(
        &mut self,
        ctx: &egui::Context,
        trace: &TraceOperation,
    ) -> Result<(), String> {
        self.sync_result = None;
        self.sync_active = true;
        let log = CommandLog {
            operation: trace.clone(),
            action: PodxtAction::RefreshLibrary,
            input: None,
        };
        let result = self.queue_read(self.refresh_command(), ctx, true, &log);
        if result.is_err() {
            self.sync_active = false;
        }
        result
    }

    pub(super) fn connection_sync_update(&mut self) -> Option<SyncUpdate> {
        if let Some(result) = self.sync_result.take() {
            if matches!(
                result,
                SyncUpdate::Finished(_) | SyncUpdate::CleanupFailed(_)
            ) {
                self.sync_active = false;
            }
            return Some(result);
        }
        let worker = self.worker.as_ref()?;
        let acquired = worker.acquired.as_deref()?;
        (self.device.as_ref() == Some(&worker.device)).then(|| {
            if acquired.load(Ordering::Acquire) {
                SyncUpdate::Reading(worker.library_progress().unwrap_or_else(|| {
                    if matches!(worker.command, ReadCommand::RefreshEdited { .. }) {
                        library_total(ReadCommand::RefreshProgram)
                    } else {
                        0
                    }
                }))
            } else {
                SyncUpdate::WaitingForRig
            }
        })
    }

    /// Returns true when there is no in-flight link left to release.
    pub(super) fn cancel_connection_sync(&mut self) -> bool {
        if let Some(worker) = &self.worker
            && worker.acquired.is_some()
        {
            worker.cancel_action(PodxtAction::CancelLibraryRead, None);
            return false;
        }
        if self.patch_job.is_some() {
            self.stop_patch();
            return false;
        }
        self.initial_program_ready = None;
        self.initial_refresh_failed("PODxt Live read cancelled.".into());
        true
    }

    fn update_playing(&mut self, buffer: podxt::EditorBuffer) {
        if self.panel == Some(StagePanel::Store)
            && (self.snapshot.tone.as_ref() != Some(&buffer.tone)
                || self.snapshot.channel != Some(buffer.channel))
        {
            self.store.clear_current_preparation();
        }
        if let Some((slot, current)) = self.patch_models.take()
            && slot == buffer.channel
            && let Ok(payload) = podxt::TonePayload::from_dump(&buffer.tone)
            && let Ok(updated) =
                if variax_workbench::podxt_edit_buffer::encode(&current).as_ref() == Ok(&payload) {
                    Ok(current)
                } else {
                    variax_workbench::podxt_edit_buffer::merge(&current, &payload)
                }
        {
            self.patch_models = Some((slot, updated));
        }
        self.snapshot.tone = Some(buffer.tone);
        self.snapshot.packs = Some(buffer.packs);
        self.snapshot.channel = Some(buffer.channel);
    }

    fn accept_editor_read(&mut self, buffer: podxt::EditorBuffer, ctx: &egui::Context) {
        self.update_playing(buffer);
        if self.resume_live {
            self.resume_live = false;
            self.live_editing = true;
            self.live_since = Some(Instant::now());
            self.save_ingress.set_follow_repaint(Some(ctx));
            self.editor.set_live(true);
            ctx.request_repaint();
        }
    }

    pub(super) fn take_playing_reveal(&mut self) -> bool {
        std::mem::take(&mut self.reveal_playing)
    }

    pub(super) fn activate_refreshed_playing(&mut self, ctx: &egui::Context) {
        self.live_editing = true;
        self.live_since = Some(Instant::now());
        self.save_ingress.set_follow_repaint(Some(ctx));
        self.editor.set_live(true);
        ctx.request_repaint();
    }

    fn cancel_pending_follow(&mut self) {
        if let Some((_, _, log)) = self.linux_follow_due.take() {
            log.finish(Disposition::Cancelled);
        }
    }

    fn clear_follow_notices(&mut self) {
        self.save_ingress.set_follow_repaint(None);
        self.follow_notices.clear();
        self.tuner.device_notice(false);
        #[cfg(any(test, target_os = "linux", target_os = "macos"))]
        if let Some(read) = &self.follow_read {
            read.cancel();
        }
    }

    fn select_physical_channel(&mut self, target: Location, ctx: &egui::Context, log: CommandLog) {
        log.result(true);
        let known = self.snapshot.library.get(&target.address()).cloned();
        if let (Some(packs), Some(device)) = (self.snapshot.packs, &self.device)
            && self.editor.select_physical_draft(
                target,
                device,
                ctx,
                known.clone(),
                packs,
                Some(&log),
            )
        {
            self.reveal_playing = true;
            return;
        }
        if let (Some(tone), Some(packs)) = (known, self.snapshot.packs) {
            let buffer = podxt::EditorBuffer {
                channel: target,
                tone,
                packs,
            };
            // An observed PC selected the stored tone, even when it returned to
            // the same slot. Retain that stored baseline for subsequent edits.
            let buffer = self.editor.accept_library_selection(buffer, None);
            self.update_playing(buffer);
        } else {
            self.editor.invalidate_follow_selection();
            self.store.clear_preparation();
            self.snapshot.channel = Some(target);
            self.snapshot.tone = None;
        }
        self.reveal_playing = true;
    }

    fn apply_follow_update(&mut self, update: ReadUpdate, now: Instant) {
        match update {
            ReadUpdate::Current(mut tone) => {
                if let (Some(playing), Some(channel), Some(packs)) = (
                    &self.snapshot.tone,
                    self.snapshot.channel,
                    self.snapshot.packs,
                ) {
                    // MergeEditBuffer updates the model data of the selected patch.
                    tone.raw[7..23].copy_from_slice(&playing.raw[7..23]);
                    let buffer = podxt::EditorBuffer {
                        channel,
                        tone,
                        packs,
                    };
                    self.editor.accept_follow(buffer.clone());
                    if let Ok(payload) = podxt::TonePayload::from_dump(&buffer.tone) {
                        self.editor.apply_patch_models(payload);
                    }
                    self.update_playing(buffer);
                }
            }
            ReadUpdate::Stored(stored) => {
                if let Some(location) =
                    self.apply_physical_save(stored.location, Some(stored.tone), now)
                {
                    self.reveal_playing |= location.kind() == BankKind::Tones;
                }
            }
            update => {
                let affects_sync = match &update {
                    ReadUpdate::Controller { number, .. } => Some(*number != 7),
                    _ => None,
                };
                self.snapshot.apply(update, now);
                if let (Some(affects_sync), Some(tone), Some(channel), Some(packs)) = (
                    affects_sync,
                    self.snapshot.tone.clone(),
                    self.snapshot.channel,
                    self.snapshot.packs,
                ) {
                    self.store.clear_preparation();
                    self.editor.accept_follow_edit(
                        podxt::EditorBuffer {
                            channel,
                            tone,
                            packs,
                        },
                        affects_sync,
                    );
                }
            }
        }
    }

    fn apply_physical_save(
        &mut self,
        location: Location,
        reply: Option<EditBuffer>,
        now: Instant,
    ) -> Option<Location> {
        // OnMIDISave copies the model data of the selected patch, using
        // the addressed reply for the hardware name. Amp setups keep their name.
        let mut tone = self.snapshot.tone.clone().or_else(|| reply.clone())?;
        if let Some(previous) = self.snapshot.library.get(&location.address()) {
            tone.raw[7..39].copy_from_slice(&previous.raw[7..39]);
        } else if reply.is_none() {
            return None;
        }
        if let Some(reply) = reply {
            tone.raw[7..23].copy_from_slice(&reply.raw[7..23]);
        }
        let stored = podxt::StoredTone { location, tone };
        self.editor.accept_stored(&stored);
        if location.kind() == BankKind::Tones
            && let Some(packs) = self.snapshot.packs
        {
            let buffer = podxt::EditorBuffer {
                channel: location,
                tone: stored.tone.clone(),
                packs,
            };
            let buffer = self.editor.accept_library_selection(buffer, None);
            self.update_playing(buffer);
        }
        self.snapshot.apply(ReadUpdate::Stored(stored), now);
        Some(location)
    }

    fn track_pending_short_messages(&mut self) {
        // Line 6 Edit tracks the short messages already waiting while
        // SetCurrentPatch runs. Its latest queued PC clears earlier CCs.
        // Keep wrapped CC and other SysEx notices in receive order.
        variax_workbench::podxt_live_actions::retain_latest_follow_channel(
            &mut self.follow_notices,
        );
    }

    fn poll_follow(&mut self, ctx: &egui::Context) {
        self.poll_follow_at(ctx, Instant::now());
    }

    fn poll_follow_at(&mut self, ctx: &egui::Context, _now: Instant) {
        let eligible = self.live_editing
            && self.recall_queue.is_empty()
            && !self.editor.has_pending()
            && self.device_ready()
            && self.patch_job.is_none()
            && !self.patch_prompt
            && !self.editor.busy()
            && self.worker.is_none()
            && !self.store.busy()
            && !self.locker.busy()
            && (!self.initial_refresh || hardware_gates::is_locked(Gate::FullBackupRead))
            && !hardware_gates::is_locked(Gate::CurrentSettingsRead);
        if eligible || !self.live_editing {
            let mut incoming = self.save_ingress.take_follow();
            if let Some(since) = self.live_since {
                incoming.retain(|(at, _)| *at >= since);
                self.follow_notices.append(&mut incoming);
            }
        }
        #[cfg(any(test, target_os = "linux", target_os = "macos"))]
        if let Some(read) = &mut self.follow_read {
            let Some((result, mut notices)) = read.poll(ctx) else {
                return;
            };
            let cancelled = read.cancelled();
            self.follow_read = None;
            if eligible && !cancelled {
                match result {
                    Ok(update) => {
                        if let Some(update) = update.into_read(&self.save_ingress) {
                            self.apply_follow_update(update, Instant::now());
                        }
                    }
                    Err(error) => self.message = Some(error),
                }
                self.follow_notices.append(&mut notices);
                self.follow_notices
                    .append(&mut self.save_ingress.take_follow());
                self.follow_notices
                    .make_contiguous()
                    .sort_by_key(|item| item.0);
            }
            return;
        }

        if !eligible {
            self.follow.pause();
        } else {
            while let Some(&(at, notice)) = self.follow_notices.front() {
                #[cfg(any(test, target_os = "linux", target_os = "macos"))]
                if follow::notification_reads_approved()
                    && let Some((delay, request)) = notice.read()
                {
                    let remaining = (at + delay).saturating_duration_since(_now);
                    if !remaining.is_zero() {
                        ctx.request_repaint_after(remaining);
                        return;
                    }
                    if self.try_start_follow_read(request, ctx) {
                        self.follow_notices.pop_front();
                        if let Some(update) = notice.update() {
                            self.apply_follow_update(update, at);
                        }
                    }
                    return;
                }
                self.follow_notices.pop_front();
                match notice {
                    podxt::FollowNotice::Channel(target) => {
                        // Discovery may report the same raw PC on a later frame.
                        self.linux_program_seen =
                            Some(self.linux_program_seen.map_or(at, |seen| seen.max(at)));
                        if self
                            .linux_follow_due
                            .as_ref()
                            .is_some_and(|(seen, _, _)| *seen == at)
                        {
                            self.cancel_pending_follow();
                        }
                        let log = self.editor.command_log(PodxtAction::FollowPlayingTone);
                        self.select_physical_channel(target, ctx, log);
                        self.track_pending_short_messages();
                        if self.editor.busy() {
                            return;
                        }
                    }
                    podxt::FollowNotice::Save(location)
                        if location.kind() == BankKind::AmpSetups =>
                    {
                        self.apply_physical_save(location, None, at);
                    }
                    _ => {
                        if let Some(update) = notice.update() {
                            if let ReadUpdate::TunerMode(active) = update {
                                self.tuner.device_notice(active);
                            }
                            self.apply_follow_update(update, at);
                        }
                    }
                }
            }
            if let Some((_, target, log)) = self.linux_follow_due.take() {
                self.select_physical_channel(target, ctx, log);
            }
        }
        #[cfg(any(test, target_os = "linux", target_os = "macos"))]
        if eligible
            && self.tuner.pending_device_open()
            && self.can_open_tuner()
            && self.follow.pause_for_notification(ctx)
        {
            self.toggle_tuner(ctx, PodxtCommandInput::Native);
            return;
        }
        let passive = self.device.as_ref().filter(|_| eligible);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let passive = passive.filter(|device| {
            device.attachment.usb_registry_id().is_none() || self.editor.ordered_ingress.is_none()
        });
        match self
            .follow
            .poll(passive, &self.save_ingress, &self.editor.reply_pending, ctx)
        {
            Ok(Some(update)) => {
                let draft_started = update.program_target.is_some_and(|target| {
                    self.device.as_ref().is_some_and(|device| {
                        self.editor.select_physical_draft(
                            target,
                            device,
                            ctx,
                            Some(update.buffer.tone.clone()),
                            update.buffer.packs,
                            update.log.as_ref(),
                        )
                    })
                });
                if !draft_started {
                    self.editor.accept_follow(update.buffer.clone());
                    self.update_playing(update.buffer);
                }
            }
            Ok(None) => {}
            Err(error) => self.message = Some(format!("PODxt Follow stopped. {error}")),
        }
    }

    #[cfg(any(test, target_os = "linux", target_os = "macos"))]
    fn try_start_follow_read(&mut self, request: podxt::FollowRead, ctx: &egui::Context) -> bool {
        let Some(device) = self.device.clone() else {
            return false;
        };
        let log = self.editor.command_log(PodxtAction::FollowPlayingTone);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let ordered = self.editor.ordered_ingress.clone();
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let ordered = None;
        if ordered.is_none() && !self.follow.pause_for_notification(ctx) {
            // Poll the stopped passive worker while waiting for checked release.
            let _ = self
                .follow
                .poll(None, &self.save_ingress, &self.editor.reply_pending, ctx);
            return false;
        }
        match follow::NotificationRead::start(
            device,
            ordered,
            Arc::clone(&self.editor.reply_pending),
            request,
            log,
            ctx,
        ) {
            Ok(read) => self.follow_read = Some(read),
            Err(error) => self.message = Some(error),
        }
        true
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        if self.reconnect_read_pending
            && self.editor.has_pending()
            && !self.busy()
            && let (Some(channel), Some(tone), Some(packs)) = (
                self.snapshot.channel,
                self.snapshot.tone.clone(),
                self.snapshot.packs,
            )
        {
            self.editor.preserve_reconnect_staged(&podxt::EditorBuffer {
                channel,
                tone,
                packs,
            });
        }
        if self.reconnect_read_pending
            && !self.reconnect_identity_in_progress
            && self.can_refresh_current()
        {
            self.reconnect_read_pending = false;
            self.resume_live = true;
            let log = self.editor.command_log(PodxtAction::ReadReconnectTone);
            self.refresh_current_logged(ctx, log);
        }
        if !self.editor.background_send() && !self.direct_busy() {
            self.waiting_for_live_send = false;
        }
        self.poll_locker(ctx);
        if self.locker.busy() {
            return;
        }
        if !self.direct_busy() {
            self.poll_follow(ctx);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.direct_context = Some(ctx.clone());
            self.poll_direct(ctx);
        }
        #[cfg(any(test, target_os = "linux", target_os = "macos"))]
        if self.follow_read.is_some() {
            return;
        }
        if self.store.busy() {
            self.snapshot.recall_bank = None;
        }
        if let Some((device, result)) = self.store.poll(ctx) {
            let result = if self.device.as_ref() == Some(&device) {
                result
            } else {
                Err(())
            };
            if let Ok(stored) = result {
                self.editor.accept_stored(&stored);
                self.locker.forget_retained(stored.location);
                self.snapshot
                    .library
                    .insert(stored.location.address(), stored.tone);
            }
        }
        let ready = self.device_ready();
        let direct_idle = !self.direct_busy();
        if let Some(buffer) = self.editor.poll(
            self.device.as_ref(),
            direct_idle
                && self.worker.is_none()
                && !self.store.busy()
                && self.patch_job.is_none()
                && !self.patch_prompt
                && ready,
            ctx,
        ) {
            let buffer = buffer.clone();
            if let Some(stored) = self.editor.take_selected_tone_read() {
                self.editor.reconcile_stored(&stored);
                self.snapshot
                    .library
                    .insert(stored.location.address(), stored.tone);
            }
            self.accept_editor_read(buffer, ctx);
        } else if !self.editor.busy() && !self.initial_refresh {
            self.resume_live = false;
        }
        if !self.busy()
            && let Some((slot, log)) = self.recall_queue.pop_front()
        {
            self.start_recall(slot, ctx, log);
        }
        let Some(worker) = &self.worker else {
            return;
        };
        if self.device.as_ref() == Some(&worker.device)
            && worker.command != ReadCommand::Tuner
            && !matches!(worker.command, ReadCommand::RefreshEdited { .. })
            && !requires_library(worker.command)
        {
            self.snapshot = worker.snapshot.lock().expect("snapshot mutex").clone();
        }
        if !worker.thread.as_ref().expect("worker thread").is_finished() {
            ctx.request_repaint_after(REPAINT_WHILE_READING);
            return;
        }
        let mut worker = self.worker.take().expect("finished worker");
        // Leave the worker's stop guard in place until the thread has closed the link.
        // Taking it via Option makes Drop remain the cancellation path on early close.
        let command = worker.command;
        let same_device = self.device.as_ref() == Some(&worker.device);
        let stopped = worker.stop.load(Ordering::Acquire);
        let joined = worker.thread.take().expect("worker thread").join();
        if worker.acquired.is_none() && requires_library(command) {
            self.local_cleanup_failed = joined.is_err()
                || worker
                    .snapshot
                    .lock()
                    .expect("snapshot mutex")
                    .cleanup_failed;
        }
        let result = joined.unwrap_or_else(|_| Err("PODxt reader stopped unexpectedly.".into()));
        if command == ReadCommand::Tuner {
            if let Some(log) = &worker.log {
                if stopped && tuner::read_cancelled(&result) {
                    log.finish(Disposition::Cancelled);
                } else {
                    log.result(result.is_ok());
                }
            }
            if same_device && !stopped && result.is_ok() {
                self.snapshot.tuner_mode = false;
            }
            self.tuner.finished(ctx, stopped, result);
            ctx.request_repaint();
        } else if !same_device {
            if let Some(log) = &worker.log {
                log.finish(Disposition::Cancelled);
            }
            if worker.acquired.is_some() {
                let cleanup_failed = worker
                    .snapshot
                    .lock()
                    .expect("snapshot mutex")
                    .cleanup_failed;
                self.sync_result = Some(if cleanup_failed {
                    SyncUpdate::CleanupFailed(
                        result
                            .err()
                            .unwrap_or_else(|| "PODxt release failed.".into()),
                    )
                } else {
                    SyncUpdate::Finished(Err("Device verification was lost.".into()))
                });
            }
        } else if requires_library(command) {
            let cancelled = stopped && (result.is_ok() || tuner::read_cancelled(&result));
            let result = if stopped {
                result.and(Err("PODxt Live read cancelled.".into()))
            } else {
                result
            };
            let count = worker.library_progress().unwrap_or(0);
            let mut saved_during_download = false;
            let result = result.and_then(|()| {
                if count != library_total(command) {
                    return Err(format!("PODxt library read ended after {count} entries."));
                }
                let mut captured = worker.snapshot.lock().expect("snapshot mutex");
                // The sweep is complete. Only the slots saved during it may
                // have stale bytes. Follow handles the physical save separately.
                for address in self
                    .save_ingress
                    .saved_slots_since(captured.library_save_baseline)
                {
                    if captured.library.remove(&address).is_some() {
                        self.snapshot.library.remove(&address);
                        saved_during_download = true;
                    }
                }
                if saved_during_download {
                    captured.recall_bank = None;
                }
                if matches!(command, ReadCommand::Library | ReadCommand::Refresh { .. }) {
                    self.snapshot.library.clear();
                }
                for slot in Location::all(&BankKind::ALL) {
                    if captured.library.contains_key(&slot.address()) {
                        self.locker.accept_read(slot);
                    }
                }
                self.snapshot.library.append(&mut captured.library);
                self.snapshot.library_count = Some(count);
                self.snapshot.recall_bank = captured.recall_bank.take();
                if command == ReadCommand::RefreshProgram && !captured.cleanup_failed {
                    self.snapshot.packs = captured.packs;
                    self.initial_program_ready = Some(
                        captured
                            .refresh_program
                            .ok_or_else(|| "PODxt program result was missing.".to_string())?,
                    );
                }
                if let ReadCommand::Refresh { initial } = command {
                    self.accept_refresh(&mut captured, initial, worker.acquired.is_some(), ctx);
                    self.initial_refresh = false;
                }
                Ok(())
            });
            if command == ReadCommand::RefreshProgram && result.is_err() {
                self.save_ingress.set_initial_refresh_decision(false);
            }
            if let Some(log) = &worker.log {
                if cancelled {
                    log.finish(Disposition::Cancelled);
                } else {
                    log.result(result.is_ok());
                }
            }
            if worker.acquired.is_some() {
                let cleanup_failed = worker
                    .snapshot
                    .lock()
                    .expect("snapshot mutex")
                    .cleanup_failed;
                if command != ReadCommand::RefreshProgram || cleanup_failed || result.is_err() {
                    self.sync_result = Some(if cleanup_failed {
                        SyncUpdate::CleanupFailed(
                            result
                                .clone()
                                .err()
                                .unwrap_or_else(|| "PODxt release failed.".into()),
                        )
                    } else {
                        SyncUpdate::Finished(result.clone())
                    });
                }
            }
            self.message = Some(match result {
                Ok(()) if saved_during_download => {
                    format!(
                        "Library read complete. {count} entries read. Slots changed by a device save may need another read."
                    )
                }
                Ok(())
                    if matches!(command, ReadCommand::Refresh { .. })
                        && self.snapshot.warning.is_some() =>
                {
                    self.snapshot.warning.clone().expect("refresh warning")
                }
                Ok(()) => format!("Library read complete. {count} entries."),
                Err(error) => error,
            });
        } else if matches!(command, ReadCommand::RefreshEdited { .. }) {
            let cleanup_failed = worker
                .snapshot
                .lock()
                .expect("snapshot mutex")
                .cleanup_failed;
            let result = if stopped {
                Err("PODxt Live read cancelled.".into())
            } else {
                result
            };
            let result = result.and_then(|()| {
                if cleanup_failed {
                    return Err("PODxt release failed.".into());
                }
                let mut captured = worker.snapshot.lock().expect("snapshot mutex");
                if captured.refresh_selection.is_none() {
                    return Err("PODxt edited-state result was missing.".into());
                }
                self.accept_refresh(&mut captured, true, true, ctx);
                Ok(())
            });
            self.initial_refresh = false;
            if let Some(log) = &worker.log {
                log.result(result.is_ok());
            }
            self.sync_result = Some(if cleanup_failed {
                SyncUpdate::CleanupFailed(
                    result
                        .clone()
                        .err()
                        .unwrap_or_else(|| "PODxt release failed.".into()),
                )
            } else {
                SyncUpdate::Finished(result)
            });
        } else {
            if let Some(log) = &worker.log {
                log.result(result.is_ok());
            }
            self.message = Some(match result {
                Ok(()) => format!("{} complete.", title(command)),
                Err(error) => error,
            });
        }
    }

    fn accept_refresh(
        &mut self,
        captured: &mut Snapshot,
        initial: bool,
        managed: bool,
        ctx: &egui::Context,
    ) {
        self.snapshot.packs = captured.packs;
        self.snapshot.warning = captured.warning.take();
        if !managed {
            self.editor.discard_attached_drafts();
            self.editor.discard_staged();
            if self.locker.dirty() {
                self.locker.discard(&mut self.store);
            }
        }
        let selection = if initial {
            captured.refresh_selection.take()
        } else {
            self.snapshot.channel.map(|channel| (channel, None))
        };
        if let Some((channel, edited)) = selection
            && let Some(saved) = self.snapshot.library.get(&channel.address()).cloned()
        {
            let buffer = podxt::EditorBuffer {
                channel,
                tone: saved,
                packs: captured.packs.unwrap_or(Packs(0)),
            };
            let edited = edited
                .as_ref()
                .map(|edited| buffer.tone.with_refreshed_models(edited));
            if !self.editor.has_pending() {
                let updated = self.editor.accept_library_refresh(buffer, edited);
                self.accept_editor_read(updated, ctx);
            }
            self.reveal_playing |= initial;
        }
        self.resume_live = false;
    }

    pub(super) fn connected(&self) -> bool {
        self.device.is_some()
    }

    #[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
    fn held_ready(&self) -> bool {
        self.device
            .as_ref()
            .zip(self.editor.ordered_ingress.as_ref())
            .is_some_and(|(device, ingress)| ingress.ordered.ready(&device.attachment))
    }

    fn device_ready(&self) -> bool {
        self.connected() && self.pending_reply_message().is_none()
    }

    pub(super) fn menu_device_ready(&self) -> bool {
        self.connected()
            && (self.editor.background_send() || self.pending_reply_message().is_none())
    }

    pub(super) fn pending_reply_message(&self) -> Option<&'static str> {
        (self.connected() && self.editor.reply_pending.load(Ordering::Acquire))
            .then_some(PENDING_REPLY)
    }

    pub(super) fn has_current(&self) -> bool {
        self.snapshot.tone.is_some()
    }

    pub(super) fn stage_tone(&self) -> Result<Option<(pod_preset::PodTone, u8)>, String> {
        let Some(dump) = self.snapshot.tone.as_ref() else {
            return Ok(None);
        };
        let local = self.patch_models.as_ref().map(|(_, tone)| tone);
        let edit_dump = local
            .map(variax_workbench::podxt_edit_buffer::encode)
            .transpose()?
            .map(|payload| payload.edit_dump());
        let payload = self
            .editor
            .stage_payload(edit_dump.as_ref().unwrap_or(dump))
            .ok_or_else(|| format!("{} · The edit buffer could not be decoded.", dump.name()))?;
        let packs = self.snapshot.packs.map_or(0, |packs| packs.0);
        if let Some(local) = local
            && let Some(edit_dump) = &edit_dump
            && podxt::TonePayload::from_dump(edit_dump)?.as_bytes() == &payload
        {
            return Ok(Some((local.clone(), packs)));
        }
        let decoded =
            pod_preset::PodTone::from_podxt_payload(&payload, pod_preset::ContainerKind::L6pa)
                .map_err(|error| format!("{} · {}", dump.name(), error.detail()))?;
        let tone = match local {
            Some(local) => local
                .with_patch_models(&decoded)
                .map_err(|error| error.detail())?,
            None => decoded,
        };
        Ok(Some((tone, packs)))
    }

    pub(super) fn stage_footer(&self) -> &str {
        self.editor
            .status_text()
            .or(self.message.as_deref())
            .unwrap_or("Current POD tone")
    }

    pub(super) fn has_library_bank(&self, bank: BankKind) -> bool {
        Location::all(&[bank]).any(|slot| self.stored_tone(slot).is_some())
    }

    pub(super) fn discard_drafts(&mut self) {
        self.editor.discard_drafts();
    }

    pub(super) fn draft_counts(&self) -> (usize, usize) {
        self.editor.draft_counts()
    }

    pub(super) fn channel_draft(&self, slot: Location) -> Option<&podxt::TonePayload> {
        self.editor.draft(slot)
    }

    #[cfg(test)]
    fn channel_draft_is_imported(&self, slot: Location) -> bool {
        self.editor.draft_is_imported(slot)
    }

    pub(super) fn draft_items(&self, previous: bool) -> Vec<(Location, String)> {
        self.editor.draft_items(previous)
    }

    pub(super) fn playing_draft_status(&self) -> Option<PlayingDraftStatus> {
        self.editor.playing_draft_status(self.playing_channel()?)
    }

    pub(super) fn channel_modified(&self, slot: Location) -> bool {
        self.editor.draft(slot).is_some()
            || self.snapshot.channel == Some(slot)
                && (self.editor.has_pending()
                    || self
                        .cached_channel_comparison(slot)
                        .is_some_and(|comparison| comparison.has_name_or_control_difference()))
    }

    fn cached_channel_comparison(&self, slot: Location) -> Option<podxt::RecallComparison> {
        if self.playing_channel() != Some(slot) {
            return None;
        }
        Some(podxt::RecallComparison::between(
            self.snapshot.tone.as_ref()?,
            self.stored_tone(slot)?,
        ))
    }

    pub(super) fn stored_tone(&self, slot: Location) -> Option<&EditBuffer> {
        self.snapshot.library.get(&slot.address())
    }

    // The setup transfer module planned in #395 consumes these Locker hooks.
    #[allow(dead_code, reason = "#395 adds the setup transfer caller")]
    pub(super) fn locker_cached_patch(
        &self,
        slot: Location,
    ) -> Result<pod_preset::PodTone, String> {
        self.locker.tone(slot, &self.snapshot)
    }

    /// Change-only staging, as in the original BundleStructureValidator.ValidateRename.
    #[cfg(test)]
    pub(super) fn stage_locker_patch(
        &mut self,
        slot: Location,
        candidate: &pod_preset::PodTone,
    ) -> Result<(), String> {
        self.check_locker_staging_available()?;
        self.locker.revise(slot, candidate, &self.snapshot)
    }

    /// Targeted assignment follows L6PatchManager.SetPatchData and the setup
    /// saves that explicitly mark the destination unsynchronized.
    #[allow(dead_code, reason = "#395 adds the setup transfer caller")]
    pub(super) fn stage_locker_patch_marked(
        &mut self,
        slot: Location,
        candidate: &pod_preset::PodTone,
    ) -> Result<(), String> {
        self.check_locker_staging_available()?;
        self.locker.revise_marked(slot, candidate, &self.snapshot)
    }

    fn check_locker_staging_available(&self) -> Result<(), String> {
        if self.busy() || self.locker.syncing() {
            Err("Finish or cancel the active PODxt transaction first.".into())
        } else {
            Ok(())
        }
    }

    /// Apply an acknowledged setup store after checked release. The caller
    /// supplies the original attachment and the acknowledged outgoing bytes.
    pub(super) fn accept_locker_store(
        &mut self,
        attachment: &detection::DeviceKey,
        stored: podxt::StoredTone,
    ) {
        if self.device.as_ref() != Some(attachment) {
            return;
        }
        self.locker.accept_stored(stored.location);
        self.editor.accept_stored(&stored);
        self.snapshot
            .library
            .insert(stored.location.address(), stored.tone);
        self.snapshot.recall_bank = None;
    }

    pub(super) fn has_historical_addresses(&self) -> bool {
        self.historical_addresses && self.snapshot.complete_tone_bank().is_none()
    }

    pub(super) fn historical_tone(&self, slot: Location) -> Option<&EditBuffer> {
        self.historical_library.get(&slot.address())
    }

    fn refresh_button(&mut self, ui: &mut egui::Ui, enabled: bool) {
        if self.shared_sync_pending {
            return;
        }
        let command = self.refresh_command();
        let button = ui
            .add_enabled(
                enabled && self.admitted(command) && !self.locker.syncing(),
                egui::Button::new("Refresh"),
            )
            .on_hover_text(
                "Reload the stored tones, amp setups and FX setups from the PODxt Live.",
            );
        if let Some(input) = diagnostics::click_input(&button) {
            self.start(command, ui.ctx(), input.into());
        }
        if self.confirm_refresh.is_some() {
            let response = egui::Modal::new(egui::Id::new("podxt-refresh-overwrite"))
                .show(ui.ctx(), |ui| {
                    ui.heading("Overwrite");
                    ui.label("This will overwrite all modified tones with the content of the PODxt Live. Are you sure you want to continue?");
                    ui.horizontal(|ui| {
                        if ui.button("Yes").podxt_clicked(PodxtAction::RefreshLibrary)
                            && let Some(log) = self.confirm_refresh.take()
                            && let Err(error) = self.queue_read(self.refresh_command(), ui.ctx(), false, &log)
                        {
                            self.message = Some(error);
                        }
                        if ui.button("No").podxt_cancelled(PodxtAction::RefreshLibrary)
                            && let Some(log) = self.confirm_refresh.take()
                        {
                            log.finish(Disposition::Cancelled);
                        }
                    });
                });
            if response.should_close()
                && let Some(log) = self.confirm_refresh.take()
            {
                log.finish(Disposition::Cancelled);
            }
        }
    }

    pub(super) fn observe_sync_pending(&mut self, pending: bool) {
        if pending
            && !self.shared_sync_pending
            && let Some(log) = self.confirm_refresh.take()
        {
            log.finish(Disposition::Cancelled);
        }
        self.shared_sync_pending = pending;
    }

    fn can_refresh_current(&self) -> bool {
        !self.busy() && self.device_ready() && self.editor.can_get()
    }

    #[cfg(test)]
    fn refresh_current(&mut self, ctx: &egui::Context) {
        let log = self.editor.command_log(PodxtAction::ReadStartupTone);
        self.refresh_current_logged(ctx, log);
    }

    fn refresh_current_logged(&mut self, ctx: &egui::Context, log: CommandLog) {
        #[cfg(test)]
        {
            self.device_requests += 1;
        }
        if self.can_refresh_current()
            && let Some(device) = &self.device
        {
            self.follow.pause();
            self.editor.get(device, ctx, Some(log));
        } else {
            log.record(Disposition::Blocked);
        }
    }

    pub(super) fn queue_stage_target(
        &mut self,
        target: podxt::LiveTarget,
        ctx: &egui::Context,
        gesture: PodxtGesture,
    ) {
        if self.device_ready() && self.worker.is_none() && !self.store.busy() && !self.locker.busy()
        {
            self.editor
                .queue_stage_target(target, self.snapshot.tone.as_ref(), ctx, gesture);
        }
    }

    pub(super) fn can_change_control(&self, control: LiveControl, block: &str) -> bool {
        self.device_ready()
            && self.worker.is_none()
            && !self.store.busy()
            && !self.locker.busy()
            && self.editor.can_change(control, block)
    }

    pub(super) fn advanced_editing(&self) -> bool {
        self.advanced_edits
    }

    pub(super) fn can_edit_directly(&self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if self.pending_direct_undo().is_some() || self.direct_restoring() {
            return false;
        }
        self.direct_editor_ready() && podxt::controls::direct_edit::admission().is_ok()
    }

    pub(super) fn can_edit_linked_variax(&self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if self.pending_direct_undo().is_some() || self.direct_restoring() {
            return false;
        }
        self.direct_editor_ready() && podxt::linked_variax::admission().is_ok()
    }

    fn no_follow_read(&self) -> bool {
        #[cfg(any(test, target_os = "linux", target_os = "macos"))]
        {
            self.follow_read.is_none()
        }
        #[cfg(not(any(test, target_os = "linux", target_os = "macos")))]
        {
            true
        }
    }

    fn direct_editor_ready(&self) -> bool {
        #[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
        if !self.direct_busy() && !self.held_ready() {
            return false;
        }
        #[cfg(not(test))]
        let transport_available = platform_available();
        #[cfg(test)]
        let transport_available = self.test_direct_transport.is_some();
        self.live_editing
            && !self.advanced_editing()
            && transport_available
            && (self.device_ready() || self.direct_busy() && self.connected())
            && !self.other_foreground_busy()
            && !self.editor.background_send()
            && self.no_follow_read()
            && self.editor.direct_current().is_some()
            && hardware_gates::PodxtEditorWrite::admitted()
    }

    pub(super) fn direct_edit(
        &mut self,
        intent: Intent,
        amp_defaults: bool,
        grouped: bool,
        log: &CommandLog,
    ) -> Disposition {
        self.submit_direct_edit(self.can_edit_directly(), intent, amp_defaults, grouped, log)
    }

    pub(super) fn linked_variax_edit(
        &mut self,
        control: podxt::linked_variax::ElectricControl,
        bits: u32,
        grouped: bool,
        log: &CommandLog,
    ) -> Disposition {
        self.submit_direct_edit(
            self.can_edit_linked_variax(),
            Intent::LinkedVariax { control, bits },
            false,
            grouped,
            log,
        )
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn direct_provenance(&self) -> Option<DirectBinding> {
        let device = self.device.clone()?;
        #[cfg(test)]
        let generation = if self.test_async_direct.is_some() {
            self.test_direct_generation.clone()?
        } else {
            self.editor.queued_snapshot_generation(&device)?
        };
        #[cfg(not(test))]
        let generation = self.editor.queued_snapshot_generation(&device)?;
        Some(DirectBinding {
            device,
            buffer: self.editor.direct_current()?.clone(),
            generation,
        })
    }

    fn submit_direct_edit(
        &mut self,
        ready: bool,
        intent: Intent,
        amp_defaults: bool,
        grouped: bool,
        log: &CommandLog,
    ) -> Disposition {
        if !ready {
            log.record(Disposition::Blocked);
            return Disposition::Blocked;
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if self.direct_busy() || self.direct_provenance().is_some() {
            if !self.direct_busy() {
                self.direct_binding = self.direct_provenance();
            }
            if self.direct_binding.is_none() {
                log.record(Disposition::Blocked);
                return Disposition::Blocked;
            }
            if grouped {
                self.direct_gesture_ended = false;
            }
            self.direct_queue.push_back(QueuedDirect::Edit {
                intent,
                amp_defaults,
                grouped,
                log: log.clone(),
            });
            log.record(Disposition::Queued);
            if let Some(ctx) = &self.direct_context {
                ctx.request_repaint();
            }
            return Disposition::Queued;
        }
        {
            let before = self
                .editor
                .direct_current()
                .expect("direct edit has a playing tone");
            let edit = match intent.prepare(before) {
                Ok(edit) => edit,
                Err(error) => {
                    self.message = Some(error);
                    log.result(false);
                    return Disposition::Failed;
                }
            };
            let affects_sync = edit.affects_sync();
            match self.send_direct(Transaction::Gesture(edit), amp_defaults, log) {
                Ok(buffer) => {
                    self.editor.record_direct_history(&buffer, grouped);
                    self.editor.accept_follow_edit(buffer.clone(), affects_sync);
                    self.update_playing(buffer);
                    self.message = None;
                    log.result(true);
                    Disposition::Applied
                }
                Err(disposition) => disposition,
            }
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn current_direct_generation(&self) -> Option<detection::ordered::ChannelGeneration> {
        #[cfg(test)]
        if self.test_async_direct.is_some() {
            return self.test_direct_generation.clone();
        }
        let device = self.device.as_ref()?;
        self.editor
            .ordered_ingress
            .as_ref()?
            .ordered
            .channel_generation(&device.attachment)
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn cancel_direct_queue(&mut self) {
        self.discard_direct_queue();
        self.editor.finish_history_gesture();
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn discard_direct_queue(&mut self) {
        for queued in self.direct_queue.drain(..) {
            match queued {
                QueuedDirect::Edit { log, .. } => log.finish(Disposition::Cancelled),
                QueuedDirect::Undo(pending) => pending.log.finish(Disposition::Cancelled),
                QueuedDirect::FinishGesture => {}
            }
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn pending_direct_undo(&self) -> Option<&PendingDirectUndo> {
        self.direct_queue.iter().find_map(|item| match item {
            QueuedDirect::Undo(pending) => Some(pending.as_ref()),
            _ => None,
        })
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn take_pending_direct_undo(&mut self) -> Option<PendingDirectUndo> {
        let index = self
            .direct_queue
            .iter()
            .position(|item| matches!(item, QueuedDirect::Undo(_)))?;
        match self.direct_queue.remove(index)? {
            QueuedDirect::Undo(pending) => Some(*pending),
            _ => unreachable!("Undo queue position changed"),
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn direct_restoring(&self) -> bool {
        self.direct_active
            .as_ref()
            .is_some_and(|active| matches!(active.kind, DirectCompletion::Undo))
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn cancel_direct_undo(&mut self, reason: &str) {
        if let Some(pending) = self.take_pending_direct_undo() {
            pending.log.finish(Disposition::Cancelled);
            self.message = Some(format!("Undo cancelled. {reason}"));
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn request_direct_undo(&mut self, log: &CommandLog) {
        if self.pending_direct_undo().is_some() || self.direct_restoring() {
            log.record(Disposition::Blocked);
            return;
        }
        let active = self.direct_active.as_ref().map(|active| {
            let grouped = matches!(active.kind, DirectCompletion::Edit { grouped: true, .. });
            (active.binding.clone(), grouped)
        });
        if let Some((binding, grouped)) = active {
            let Some((target, previous_target)) = self.editor.direct_undo_targets(grouped) else {
                log.record(Disposition::Blocked);
                return;
            };
            self.discard_direct_queue();
            self.direct_gesture_ended = true;
            log.record(Disposition::Queued);
            self.direct_queue
                .push_back(QueuedDirect::Undo(Box::new(PendingDirectUndo {
                    binding,
                    target,
                    previous_target,
                    history_revision: self.editor.history_revision(),
                    log: log.clone(),
                })));
            if let Some(ctx) = &self.direct_context {
                ctx.request_repaint();
            }
        } else {
            self.cancel_direct_queue();
            self.direct_binding = None;
            self.message = Some("Pending live edits discarded.".into());
            log.result(true);
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn same_direct_buffer(a: &podxt::EditorBuffer, b: &podxt::EditorBuffer) -> bool {
        a.channel == b.channel && a.packs == b.packs && a.tone == b.tone
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn start_queued_direct(
        &self,
        binding: &DirectBinding,
        transaction: Transaction,
        amp_defaults: bool,
        log: &CommandLog,
    ) -> Result<detection::ordered::RetainedCompletion<podxt::EditorBuffer>, String> {
        #[cfg(test)]
        {
            let _ = (binding, log);
            self.test_async_direct.as_ref().expect("test transport")(transaction, amp_defaults)
        }
        #[cfg(not(test))]
        {
            self.editor.submit_direct_edit(
                binding.generation.clone(),
                transaction,
                amp_defaults,
                &log.operation,
            )
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn poll_direct(&mut self, ctx: &egui::Context) {
        let history_changed = self
            .pending_direct_undo()
            .is_some_and(|undo| undo.history_revision != self.editor.history_revision());
        if history_changed {
            self.cancel_direct_undo("The edit history changed.");
        }
        if self.direct_active.is_some()
            && self.pending_direct_undo().is_some_and(|undo| {
                self.device.as_ref() != Some(&undo.binding.device)
                    || !self.editor.direct_current().is_some_and(|current| {
                        Self::same_direct_buffer(current, &undo.binding.buffer)
                    })
            })
        {
            self.cancel_direct_undo("The playing tone or attachment changed.");
        }
        if let Some(active) = &mut self.direct_active {
            if self.device.as_ref() != Some(&active.binding.device)
                || !self.editor.direct_current().is_some_and(|current| {
                    Self::same_direct_buffer(current, &active.binding.buffer)
                })
            {
                active.stale = true;
            }
            let result = active.completion.try_result();
            match result {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(REPAINT_WHILE_READING);
                    return;
                }
                result => {
                    let active = self.direct_active.take().expect("active direct edit");
                    let valid = !active.stale
                        && self.device.as_ref() == Some(&active.binding.device)
                        && self.current_direct_generation().as_ref()
                            == Some(&active.binding.generation);
                    match result {
                        Ok(Some(Ok(buffer)))
                            if valid && buffer.channel == active.binding.buffer.channel =>
                        {
                            match active.kind {
                                DirectCompletion::Edit {
                                    grouped,
                                    affects_sync,
                                } => {
                                    self.editor.record_direct_history(&buffer, grouped);
                                    self.editor.accept_retained_direct_edit(
                                        &active.binding.device,
                                        buffer.clone(),
                                        affects_sync,
                                        active.binding.generation.clone(),
                                    );
                                }
                                DirectCompletion::Undo => {
                                    self.editor.accept_retained_history(
                                        &active.binding.device,
                                        buffer.clone(),
                                        HistoryAction::Undo,
                                        active.binding.generation.clone(),
                                    );
                                }
                            }
                            self.update_playing(buffer.clone());
                            self.direct_binding = Some(DirectBinding {
                                buffer,
                                ..active.binding
                            });
                            if !history_changed {
                                self.message = None;
                            }
                            active.log.result(true);
                        }
                        result => {
                            let error = match result {
                                Ok(Some(Err(error))) => error,
                                _ => "The PODxt channel or attachment changed before the edit completed.".into(),
                            };
                            if matches!(active.kind, DirectCompletion::Undo) {
                                self.message = Some(format!("Undo cancelled. {error}"));
                            }
                            self.editor.direct_failed(error);
                            self.cancel_direct_undo("The control change did not complete safely.");
                            if valid {
                                active.log.result(false);
                            } else {
                                active.log.finish(Disposition::Cancelled);
                            }
                            self.direct_binding = None;
                            self.cancel_direct_queue();
                            return;
                        }
                    }
                }
            }
        }
        if let Some(pending) = self.take_pending_direct_undo() {
            let Some(binding) = self.direct_binding.clone() else {
                pending.log.finish(Disposition::Cancelled);
                self.message =
                    Some("Undo cancelled. The retained edit is no longer available.".into());
                return;
            };
            let valid = self.device.as_ref() == Some(&pending.binding.device)
                && pending.binding.device == binding.device
                && pending.binding.buffer.channel == binding.buffer.channel
                && pending.binding.generation == binding.generation
                && self.current_direct_generation().as_ref() == Some(&binding.generation)
                && !self.editor.reply_pending.load(Ordering::Acquire)
                && self
                    .editor
                    .direct_current()
                    .is_some_and(|current| Self::same_direct_buffer(current, &binding.buffer));
            if !valid {
                pending.log.finish(Disposition::Cancelled);
                self.editor
                    .direct_failed("The playing tone or receiver could not be verified.".into());
                self.direct_binding = None;
                self.message =
                    Some("Undo cancelled. The playing tone or attachment changed.".into());
                return;
            }
            self.editor.finish_history_gesture();
            let Some(target) = pending.target_after(&binding.buffer) else {
                pending.log.finish(Disposition::NoOp);
                self.message = Some("Nothing to undo after the control change.".into());
                return;
            };
            if !self.editor.undo_target_matches(target) {
                pending.log.finish(Disposition::Cancelled);
                self.message = Some("Undo cancelled. The edit history changed.".into());
                return;
            }
            let restore = match self.editor.prepare_history(HistoryAction::Undo) {
                Ok(Some(restore)) => restore,
                Ok(None) => {
                    pending.log.finish(Disposition::NoOp);
                    self.message = Some("Nothing to undo after the control change.".into());
                    return;
                }
                Err(error) => {
                    pending.log.result(false);
                    self.message = Some(format!("Undo cancelled. {error}"));
                    return;
                }
            };
            match self.start_queued_direct(
                &binding,
                Transaction::Restore(restore),
                false,
                &pending.log,
            ) {
                Ok(completion) => {
                    self.direct_active = Some(ActiveDirect {
                        binding,
                        completion,
                        kind: DirectCompletion::Undo,
                        stale: false,
                        log: pending.log,
                    });
                    ctx.request_repaint_after(REPAINT_WHILE_READING);
                }
                Err(error) => {
                    self.message = Some(format!("Undo cancelled. {error}"));
                    self.editor.direct_failed(error);
                    pending.log.result(false);
                    self.direct_binding = None;
                }
            }
            return;
        }
        while let Some(queued) = self.direct_queue.pop_front() {
            match queued {
                QueuedDirect::FinishGesture => self.editor.finish_history_gesture(),
                QueuedDirect::Undo(pending) => {
                    pending.log.finish(Disposition::Cancelled);
                    self.message = Some("Undo cancelled. Its queue position changed.".into());
                    return;
                }
                QueuedDirect::Edit {
                    intent,
                    amp_defaults,
                    grouped,
                    log,
                } => {
                    let Some(binding) = self.direct_binding.clone() else {
                        log.finish(Disposition::Cancelled);
                        self.cancel_direct_queue();
                        return;
                    };
                    let current = self.editor.direct_current();
                    if self.device.as_ref() != Some(&binding.device)
                        || self.current_direct_generation().as_ref() != Some(&binding.generation)
                        || !current.is_some_and(|current| {
                            Self::same_direct_buffer(current, &binding.buffer)
                        })
                    {
                        log.finish(Disposition::Cancelled);
                        self.cancel_direct_queue();
                        self.direct_binding = None;
                        self.editor.direct_failed(
                            "The PODxt channel or attachment changed before the queued edit."
                                .into(),
                        );
                        return;
                    }
                    let edit = match intent.prepare(current.expect("checked current")) {
                        Ok(edit) => edit,
                        Err(error) => {
                            self.message = Some(error);
                            log.result(false);
                            self.cancel_direct_queue();
                            return;
                        }
                    };
                    let affects_sync = edit.affects_sync();
                    match self.start_queued_direct(
                        &binding,
                        Transaction::Gesture(edit),
                        amp_defaults,
                        &log,
                    ) {
                        Ok(completion) => {
                            self.direct_active = Some(ActiveDirect {
                                binding,
                                completion,
                                kind: DirectCompletion::Edit {
                                    grouped,
                                    affects_sync,
                                },
                                stale: false,
                                log,
                            });
                            ctx.request_repaint_after(REPAINT_WHILE_READING);
                        }
                        Err(error) => {
                            self.editor.direct_failed(error);
                            log.result(false);
                            self.direct_binding = None;
                            self.cancel_direct_queue();
                        }
                    }
                    return;
                }
            }
        }
    }

    fn send_direct(
        &mut self,
        transaction: Transaction,
        amp_defaults: bool,
        log: &CommandLog,
    ) -> Result<podxt::EditorBuffer, Disposition> {
        self.direct_transaction(transaction, amp_defaults, log)
            .map_err(|error| {
                if error == RECONNECTING {
                    log.record(Disposition::Blocked);
                    return Disposition::Blocked;
                }
                self.editor.direct_failed(error);
                log.result(false);
                Disposition::Failed
            })
    }

    pub(super) fn finish_history_gesture(&mut self) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if self.direct_busy() {
            if !self.direct_gesture_ended {
                self.direct_queue.push_back(QueuedDirect::FinishGesture);
                self.direct_gesture_ended = true;
            }
            return;
        }
        self.editor.finish_history_gesture();
    }

    pub(super) fn pending_direct_undo_available(&self, action: HistoryAction) -> bool {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            action == HistoryAction::Undo
                && !self.direct_restoring()
                && (self.direct_active.is_some()
                    || self
                        .direct_queue
                        .iter()
                        .any(|item| matches!(item, QueuedDirect::Edit { .. })))
                && self.pending_direct_undo().is_none()
                && self.live_editing
                && self.device.is_some()
                && !self.other_foreground_busy()
                && !self.editor.background_send()
                && self.no_follow_read()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = action;
            false
        }
    }

    pub(super) fn history_available(&self, action: HistoryAction) -> bool {
        if self.direct_busy() {
            return self.pending_direct_undo_available(action);
        }
        self.can_edit_directly() && self.editor.history_available(action)
    }

    pub(super) fn restore_history(&mut self, action: HistoryAction, log: &CommandLog) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if self.direct_busy() && action == HistoryAction::Undo {
            self.request_direct_undo(log);
            return;
        }
        if self.direct_busy() || !self.can_edit_directly() {
            log.record(Disposition::Blocked);
            return;
        }
        let restore = match self.editor.prepare_history(action) {
            Ok(Some(restore)) => restore,
            Ok(None) => {
                log.record(Disposition::NoOp);
                return;
            }
            Err(error) => {
                self.message = Some(error);
                log.result(false);
                return;
            }
        };
        if let Ok(buffer) = self.send_direct(Transaction::Restore(restore), false, log) {
            self.editor.accept_history(buffer.clone(), action);
            self.update_playing(buffer);
            self.message = None;
            log.result(true);
        }
    }

    pub(super) fn recall(&mut self, slot: Location, ctx: &egui::Context) {
        #[cfg(test)]
        {
            self.device_requests += 1;
        }
        let log = self.editor.recall_requested(slot);
        if let Some(log) = &log {
            self.save_ingress.trace_selection(log.operation(), slot);
        }
        if !self.live_editing || !self.device_ready() {
            self.editor.recall_blocked(log.as_ref());
            return;
        }
        if self.editor.recalling() || !self.recall_queue.is_empty() {
            if let Some(log) = &log {
                log.queued();
            }
            self.recall_queue.push_back((slot, log));
        } else if self.busy() {
            self.editor.recall_blocked(log.as_ref());
            self.message =
                Some("Wait for the current PODxt operation, then select the channel again.".into());
        } else {
            self.start_recall(slot, ctx, log);
        }
    }

    fn start_recall(&mut self, slot: Location, ctx: &egui::Context, log: Option<edit::RecallLog>) {
        if !self.live_editing || !self.device_ready() {
            self.editor.recall_blocked(log.as_ref());
            self.cancel_queued_recalls();
        } else if self.snapshot.channel == Some(slot) && self.editor.already_playing(slot) {
            if let Some(log) = log {
                log.no_op();
            }
        } else if let Some(device) = &self.device {
            self.message = None;
            self.follow.pause();
            let tone = self.snapshot.library.get(&slot.address()).cloned();
            let packs = self.snapshot.packs.unwrap_or(Packs(0));
            self.editor
                .select_channel(slot, device, ctx, log, tone, packs);
        }
    }

    fn cancel_queued_recalls(&mut self) {
        for (_, log) in self.recall_queue.drain(..) {
            if let Some(log) = log {
                log.cancel_queued();
            }
        }
    }

    pub(super) fn locker_dirty(&self) -> bool {
        self.locker.dirty()
    }

    pub(super) fn locker_rename_open(&self) -> bool {
        self.locker.rename_open()
    }

    pub(super) fn locker_modified_items(&self) -> impl Iterator<Item = (Location, String)> + '_ {
        self.locker.modified_items()
    }

    pub(super) fn channel_locker_draft(&self, slot: Location) -> Option<&podxt::TonePayload> {
        self.locker.staged(slot)
    }

    pub(super) fn discard_private_text(&mut self) {
        self.locker.record_rename_discard(PodxtCommandInput::Other);
        self.store.discard_confirmation_text();
    }

    pub(super) fn discard_locker(&mut self) {
        self.locker.discard(&mut self.store);
    }

    pub(super) fn enter_edit(&mut self) {
        self.cancel_queued_recalls();
        self.resume_live = false;
        self.live_editing = false;
        self.live_since = None;
        self.cancel_pending_follow();
        self.clear_follow_notices();
        self.editor.set_live(false);
        self.follow.reset();
    }

    fn enter_live(&mut self, ctx: &egui::Context, input: Option<PodxtCommandInput>) {
        if !self.device_ready() || self.busy() || self.editor.has_pending() {
            return;
        }
        self.resume_live = true;
        self.follow.reset();
        let mut log = self.editor.command_log(PodxtAction::EnterLive);
        log.input = input;
        self.refresh_current_logged(ctx, log);
    }

    pub(super) fn has_staged_edits(&self) -> bool {
        !self.live_editing && self.editor.has_pending()
    }

    pub(super) fn discard_staged(&mut self) {
        self.editor.discard_staged();
    }

    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui, current: &mut bool) {
        let idle = !self.menu_busy();
        let connected = self.menu_device_ready();
        if self.connected() {
            if self.advanced_editing()
                && ui
                    .add_enabled(idle && self.live_editing, egui::Button::new("Edit"))
                    .podxt_clicked(PodxtAction::EnterEdit)
                && !self.wait_for_live_send()
            {
                self.enter_edit();
            }
            let staged = self.has_staged_edits();
            let live = ui
                .add_enabled(
                    connected
                        && idle
                        && !self.live_editing
                        && !self.resume_live
                        && !staged
                        && self.admitted(ReadCommand::Current),
                    egui::Button::new("Live"),
                )
                .on_disabled_hover_text(if staged {
                    "Send or discard the staged edits before returning to Live."
                } else {
                    "Wait for the PODxt Live to be ready."
                });
            if let Some(input) = diagnostics::click_input(&live) {
                self.enter_live(ui.ctx(), Some(input.into()));
                *current = true;
            }
        }
        let needs_refresh = self.editor.needs_refresh();
        if self.visible() && (!self.live_editing || needs_refresh) {
            let read = ui.add_enabled(
                    self.can_refresh_current(),
                    egui::Button::new("Read playing tone"),
                )
                .on_hover_text(if self.editor.needs_refresh() {
                    "Read the PODxt edit buffer and refresh the editor before editing or recalling a channel."
                } else {
                    "Read the PODxt edit buffer into the playing tone editor."
                })
                .on_disabled_hover_text(if self.editor.has_pending() {
                    "Apply or discard staged edits before reading the playing tone."
                } else {
                    "A verified, idle PODxt Live read connection is required."
                });
            if let Some(input) = diagnostics::click_input(&read) {
                self.message = None;
                let log = self
                    .editor
                    .command_log(PodxtAction::ReadPlayingTone)
                    .with_input(input.into());
                self.refresh_current_logged(ui.ctx(), log);
                *current = true;
            }
        }
        if !*current
            && self.advanced_editing()
            && self.has_staged_edits()
            && ui
                .button("Staged PODxt tone")
                .podxt_clicked(PodxtAction::ViewStagedTone)
        {
            *current = true;
        }
        if *current && self.advanced_editing() {
            self.editor.toolbar(
                ui,
                self.device.as_ref(),
                self.device_ready()
                    && self.worker.is_none()
                    && !self.store.busy()
                    && !self.locker.busy(),
            );
        }
    }

    pub(super) fn initialize_tuner(&mut self, preferences: Option<&Path>) {
        self.tuner = tuner::Tuner::with_preferences(preferences);
    }

    fn can_open_tuner(&self) -> bool {
        self.visible()
            && self.menu_device_ready()
            && !self.menu_busy()
            && self.admitted(ReadCommand::Tuner)
    }

    pub(super) fn tuner_shortcut(&mut self, ctx: &egui::Context) {
        if (self.visible() || self.tuner.is_open())
            && ctx.input_mut(|input| input.consume_shortcut(&tuner::SHORTCUT))
        {
            self.toggle_tuner(ctx, PodxtCommandInput::Keyboard);
        }
    }

    pub(super) fn tuner_command(&mut self, ui: &mut egui::Ui) -> Option<egui::Response> {
        if !self.visible() {
            return None;
        }
        let button = egui::Button::new("Tuner")
            .selected(self.tuner.is_open())
            .shortcut_text(ui.ctx().format_shortcut(&tuner::SHORTCUT));
        let response = ui.add_enabled(self.can_open_tuner() || self.tuner.is_open(), button);
        if let Some(input) = diagnostics::click_input(&response) {
            self.toggle_tuner(ui.ctx(), input.into());
        }
        Some(response)
    }

    fn toggle_tuner(&mut self, ctx: &egui::Context, input: PodxtCommandInput) {
        let worker = self
            .worker
            .as_ref()
            .filter(|worker| worker.command == ReadCommand::Tuner);
        if self.tuner.toggle_close(ctx, worker, input) {
            return;
        }
        let log = CommandLog::begin(ctx, PodxtAction::OpenTuner).with_input(input);
        if !self.can_open_tuner() || self.wait_for_live_send() {
            log.record(Disposition::Blocked);
            return;
        }
        let result = self.queue_read(ReadCommand::Tuner, ctx, false, &log);
        if result.is_ok() {
            self.snapshot.tuner_mode = false;
        }
        self.tuner.started(result, Some(log));
        ctx.request_repaint();
    }

    pub(super) fn show_tuner(
        &mut self,
        ctx: &egui::Context,
        button: Option<&egui::Response>,
        fallback: &egui::Response,
    ) {
        // A terminal popup can be dismissed from the toolbar even when
        // starting a fresh session there is no longer available.
        let focus_target = button.filter(|_| self.can_open_tuner()).unwrap_or(fallback);
        self.tuner.show(
            ctx,
            self.worker
                .as_ref()
                .filter(|worker| worker.command == ReadCommand::Tuner),
            focus_target,
        );
    }

    pub(super) fn stage_status(&mut self, ui: &mut egui::Ui) {
        if !self.visible() {
            return;
        }
        if self.snapshot.tuner_mode {
            ui.weak("Tuner active on POD");
        }
        // The shell footer already displays this status unless a higher-priority
        // waiting notice is occupying it.
        if self.waiting_status().is_some() {
            self.editor.status(ui);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if self.pending_direct_undo().is_some() {
            ui.weak("Undo pending while the live control change finishes…");
            if ui
                .button("Cancel pending Undo")
                .podxt_cancelled(PodxtAction::CancelLiveUndo)
            {
                self.cancel_direct_undo("The pending restore was cancelled.");
            }
        }
        if let Some(message) = self.pending_reply_message() {
            ui.weak(message);
        }
        #[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
        if self.device_ready() && !self.busy() && !self.held_ready() {
            ui.weak(RECONNECTING);
        }
        if let Some(message) = &self.message {
            ui.weak(message);
        }
    }

    fn poll_locker(&mut self, ctx: &egui::Context) {
        if self.locker.queued() {
            #[cfg(any(test, target_os = "linux", target_os = "macos"))]
            if !self.follow.pause_for_notification(ctx) {
                let _ = self
                    .follow
                    .poll(None, &self.save_ingress, &self.editor.reply_pending, ctx);
                return;
            }
            if let Some((transaction, log)) = self.locker.take_queued() {
                if let Some(device) = self.device.as_ref().filter(|_| self.device_ready()) {
                    self.locker.start(
                        device.clone(),
                        transaction,
                        Arc::clone(&self.editor.reply_pending),
                        log,
                        ctx,
                    );
                } else {
                    self.locker.blocked(log);
                }
            }
        }
        if let Some(playing) = self.locker.poll(
            self.device.as_ref(),
            &mut self.snapshot,
            &mut self.editor,
            ctx,
        ) {
            self.update_playing(playing);
        }
    }

    fn begin_locker_transaction(
        &mut self,
        mut transaction: locker::Transaction,
        log: CommandLog,
        ctx: &egui::Context,
    ) {
        if self.busy()
            || !self.device_ready()
            || self.editor.has_pending()
            || !self.admitted(ReadCommand::Library)
        {
            self.locker.blocked(log);
            return;
        }
        if let locker::Transaction::Store { current, .. } = &mut transaction
            && let Some(location) = self.playing_channel()
            && let Some(tone) = self.stored_tone(location)
        {
            *current = Some(Box::new(podxt::EditorSyncCurrent {
                saved: podxt::StoredTone {
                    location,
                    tone: tone.clone(),
                },
                draft: self
                    .locker
                    .staged(location)
                    .or_else(|| self.editor.draft(location))
                    .cloned(),
            }));
        }
        self.follow.pause();
        if !matches!(transaction, locker::Transaction::Backup(_)) {
            self.snapshot.recall_bank = None;
        }
        self.locker.queue(transaction, log);
        ctx.request_repaint();
    }

    pub(super) fn finish_bundle_audition(&mut self, result: Result<(), String>) {
        self.locker.finish_bundle_audition(result);
    }

    pub(super) fn show_locker(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
        files: &mut super::locker::FileBrowser,
        editor_tone: Option<&pod_preset::PodTone>,
    ) -> Option<super::locker::Document> {
        let ready = self.device_ready();
        if self.connected() {
            self.refresh_button(ui, ready && !self.busy());
        }
        let idle = !self.busy() && !self.editor.has_pending();
        let attachment = self
            .device
            .as_ref()
            .filter(|_| idle && ready && self.admitted(ReadCommand::Library));
        let actions = self.locker.show(
            ui,
            services,
            locker::View {
                snapshot: &self.snapshot,
                idle: idle && self.panel != Some(StagePanel::Store),
                attachment,
                editor_tone,
                editor: &self.editor,
            },
            files,
        );
        if let Some((transaction, log)) = actions.transaction {
            self.begin_locker_transaction(transaction, log, ui.ctx());
        } else if let Some((slot, raise)) = actions.audition {
            if raise {
                ui.ctx()
                    .send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
            }
            self.recall(slot, ui.ctx());
        }
        if let Some(message) = &self.message {
            ui.weak(message);
        }
        if let Some(message) = self.pending_reply_message() {
            ui.weak(message);
        }
        actions.open
    }

    fn show_current_store(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        let Some(slot) = self.snapshot.channel else {
            return;
        };
        let idle = !self.busy() && !self.editor.has_pending();
        let ready = self.device_ready();
        ui.group(|ui| {
            ui.strong(format!("Store to POD · {}", slot.slot_name()));
            if let Some(log) = ui
                .add_enabled(
                    idle && ready && self.snapshot.tone.is_some(),
                    egui::Button::new("Prepare store…"),
                )
                .podxt_command(PodxtAction::PrepareCurrentStore)
            {
                log.result(
                    self.store
                        .prepare_current(slot, self.snapshot.tone.as_ref()),
                );
            }
            self.store.show(
                ui,
                services,
                self.device.as_ref().filter(|_| ready),
                &self.editor.reply_pending,
                idle,
                store::StoreView::Current,
            );
        });
    }

    pub(super) fn device_check_panel(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
    ) {
        let panel = ui.collapsing("PODxt Live diagnostics", |ui| {
            self.show_advanced(ui, services);
            if self.visible() {
                let help = "Review permanent storage of the playing tone in its PODxt channel.";
                let selected = self.panel == Some(StagePanel::Store);
                let enabled = self.menu_device_ready()
                    && !self.menu_busy()
                    && !self.locker.syncing()
                    && !self.has_staged_edits()
                    && self.snapshot.channel.is_some();
                if ui
                    .add_enabled(
                        enabled || selected,
                        egui::Button::selectable(selected, "Store to POD…"),
                    )
                    .on_hover_text(help)
                    .on_disabled_hover_text(help)
                    .podxt_clicked(if selected {
                        PodxtAction::CloseCurrentStore
                    } else {
                        PodxtAction::ReviewCurrentStore
                    })
                    && (selected || !self.wait_for_live_send())
                {
                    self.store.clear_current_preparation();
                    self.panel = (!selected).then_some(StagePanel::Store);
                }
            }
            if self.panel == Some(StagePanel::Store) {
                self.show_current_store(ui, services);
            }
            if !self.locker.syncing() {
                let ready = self.device_ready();
                self.store.show(
                    ui,
                    services,
                    self.device.as_ref().filter(|_| ready),
                    &self.editor.reply_pending,
                    self.worker.is_none() && !self.editor.busy() && !self.editor.has_pending(),
                    store::StoreView::Original,
                );
            }
        });
        panel
            .header_response
            .podxt_clicked(PodxtAction::ToggleLiveDiagnostics);
    }

    fn advanced_edit_tools(&mut self, ui: &mut egui::Ui) {
        let mut enabled = self.advanced_edits;
        let response = ui.add_enabled(
            !self.busy() && !self.has_staged_edits(),
            egui::Checkbox::new(&mut enabled, "Staged editing tools"),
        );
        if response.changed() {
            self.advanced_edits = enabled;
            let log = self.editor.command_log(PodxtAction::ToggleStagedTools);
            log.record(Disposition::Applied);
            if !enabled && !self.live_editing {
                self.enter_live(
                    ui.ctx(),
                    diagnostics::click_input(&response).map(Into::into),
                );
            }
        }
    }

    fn show_advanced(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        self.advanced_edit_tools(ui);
        ui.heading("PODxt Live reads");
        ui.horizontal_wrapped(|ui| {
            for (command, title) in diagnostic_reads() {
                let enabled = self.device_ready() && !self.busy() && self.admitted(command);
                let response = ui.add_enabled(enabled, egui::Button::new(title));
                let response = if command == ReadCommand::Current {
                    response.on_hover_text("Update the diagnostic snapshot of the current tone.")
                } else {
                    response
                };
                if let Some(input) = diagnostics::click_input(&response) {
                    self.start(command, ui.ctx(), input.into());
                }
            }
            if let Some(worker) = &self.worker
                && worker.acquired.is_none()
            {
                let label = match worker.command {
                    ReadCommand::Tuner => "Stop tuner",
                    _ => "Cancel read",
                };
                let button = ui.add_enabled(
                    !worker.stop.load(Ordering::Acquire),
                    egui::Button::new(label),
                );
                if let Some(input) = diagnostics::click_input(&button) {
                    if worker.command == ReadCommand::Tuner {
                        self.toggle_tuner(ui.ctx(), input.into());
                    } else {
                        let action = if requires_library(worker.command) {
                            PodxtAction::CancelLibraryRead
                        } else {
                            PodxtAction::CancelDiagnosticRead
                        };
                        worker.cancel_action(action, Some(input.into()));
                        self.cancel();
                    }
                }
            }
        });
        if let Some(message) = self.pending_reply_message() {
            ui.weak(message);
        } else if self.device.is_none() {
            ui.weak("Live reads require automatic PODxt Live 3.01 identity.");
        } else if !platform_available() {
            ui.weak("Live reads are unavailable in this build.");
        }
        if let Some(worker) = &self.worker {
            if worker.stop.load(Ordering::Acquire) {
                ui.weak("Finishing the current device operation…");
            } else {
                ui.weak(match worker.command {
                    ReadCommand::Tuner => "Tuning · rig lock held",
                    _ => "Reading from the PODxt Live…",
                });
            }
        }
        if let Some(message) = &self.message {
            ui.label(message);
        }
        if let Some(warning) = &self.snapshot.warning {
            ui.label(warning);
        }
        if let Some(worker) = &self.worker
            && worker.command == ReadCommand::Library
            && let Some(count) = worker.library_progress()
        {
            let total: u16 = BankKind::ALL.into_iter().map(BankKind::size).sum();
            ui.add(
                egui::ProgressBar::new(count as f32 / f32::from(total))
                    .text(format!("{} of {total}", count)),
            );
        }
        let now = Instant::now();
        ui.horizontal_wrapped(|ui| {
            if let Some(until) = self.snapshot.clip.filter(|&until| until > now) {
                ui.colored_label(Color32::LIGHT_RED, "Clip");
                ui.ctx()
                    .request_repaint_after(until.saturating_duration_since(now));
            }
            if let Some(until) = self.snapshot.tap.filter(|&until| until > now) {
                ui.label("Tap");
                ui.ctx()
                    .request_repaint_after(until.saturating_duration_since(now));
            }
            if let Some(channel) = self.snapshot.channel {
                ui.label(format!("Playing {}", channel.label()));
            }
        });
        if let Some(packs) = self.snapshot.packs {
            let names = packs.names();
            if names.is_empty() {
                ui.label("No recognized model packs installed");
            } else {
                ui.label(names.join(", "));
            }
        }
        if let Some(values) = &self.snapshot.globals {
            let panel = ui.collapsing("Global settings", |ui| {
                for (field, value) in values {
                    ui.label(global_line(*field, *value));
                }
            });
            panel
                .header_response
                .podxt_clicked(PodxtAction::ToggleGlobalSettings);
        }
        if let Some(tone) = &self.snapshot.tone {
            tone_panel(ui, "Current tone", tone, &mut self.show_values);
        }
        let ready = self.device_ready();
        self.editor.show(
            ui,
            services,
            self.device.as_ref(),
            ready && self.worker.is_none() && !self.store.busy() && !self.locker.busy(),
        );
    }
}

fn tone_panel(ui: &mut egui::Ui, heading: &str, tone: &EditBuffer, show_values: &mut bool) {
    ui.label(format!("{heading} · {}", tone.name()));
    ui.label(tone_summary(tone));
    let toggle = ui.checkbox(show_values, "Show control values");
    if toggle.changed() {
        let input = diagnostics::click_input(&toggle).unwrap_or(diagnostics::PodxtInput::Other);
        diagnostics::CommandLog::begin(ui.ctx(), PodxtAction::ToggleToneControlValues)
            .with_input(input.into())
            .record(Disposition::Applied);
    }
    if *show_values {
        ui.push_id(heading, |ui| {
            for line in tone_control_lines(tone) {
                ui.label(line);
            }
        });
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "usb", target_os = "linux"))]
pub(in crate::editor) fn fixture_saved_tone_bytes() -> Vec<u8> {
    tests::valid_dump("Saved by PODxt").raw
}

#[cfg(all(test, feature = "usb", target_os = "linux"))]
pub(in crate::editor) fn fixture_assert_delayed_save_read(
    ctx: &egui::Context,
    ingress: Arc<detection::PodxtSaveIngress>,
    parent: &detection::AttachmentKey,
    notice: (Instant, podxt::FollowNotice),
) {
    let (app, _) = tests::connected_fixture(ctx);
    let mut panel = LivePanel::default();
    assert!(panel.set_device(app.tabs.entries[0].device.as_ref()));
    panel.device.as_mut().unwrap().attachment = parent.clone();
    let slot = match notice.1 {
        podxt::FollowNotice::Save(slot) => slot,
        _ => panic!("expected save notice"),
    };
    let original = podxt::EditorBuffer {
        channel: slot,
        tone: tests::valid_dump("Playing"),
        packs: podxt::Packs(4),
    };
    panel.editor.accept_follow(original.clone());
    panel.accept_editor_read(original, ctx);
    panel.initial_refresh = false;
    panel.save_ingress = Arc::clone(&ingress);
    assert!(
        ingress.ordered.ready(parent),
        "receiver not offered before delayed read"
    );
    panel.editor.ordered_ingress = Some(ingress);
    panel.follow_notices.push_back(notice);
    let due = notice.0 + Duration::from_millis(2500);
    panel.poll_follow_at(ctx, due - Duration::from_millis(1));
    assert!(panel.follow_read.is_none());
    panel.poll_follow_at(ctx, due);
    assert!(panel.follow_read.is_some());
    let deadline = Instant::now() + Duration::from_secs(5);
    while panel.follow_read.is_some() {
        panel.poll_follow_at(ctx, due);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert_eq!(
        panel
            .snapshot
            .library
            .get(&slot.address())
            .map(|tone| tone.name()),
        Some("Saved by PODxt".to_owned()),
        "PODxt read message: {:?}",
        panel.message
    );
}
