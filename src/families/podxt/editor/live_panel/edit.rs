mod diagnostics;
pub(super) use diagnostics::RecallLog;
use diagnostics::{ControlBatch, ControlChange};
use variax_workbench::session_log::{
    Disposition, Endpoint, Operation as SessionOperation, PodxtSyncEvidence as Evidence,
    PodxtSyncReason as Reason,
};

use super::*;
use podxt::{EditorBuffer, LiveTarget, Target, TonePayload, VerifiedToneBackup};
#[cfg(any(test, target_os = "linux", target_os = "macos"))]
use podxt::{EditorEdit, WholeToneSource};
use variax_workbench::podxt_live_drafts::{Drafts, SessionDraft, stage_control};
use variax_workbench::{
    HistoryAction,
    podxt_live_actions::restore::Restore,
    session_patch::{PatchSelection, SelectionSource, SessionCopies, SlotSync},
};

const EDIT_INTERVAL: Duration = Duration::from_millis(150);
const UNDO_PENDING: &str = "Undo pending while the live control change finishes";
#[cfg(any(test, target_os = "linux", target_os = "macos"))]
use variax_workbench::podxt_live_actions::WholeToneWrite;
use variax_workbench::podxt_live_actions::{session_draft_admission, whole_tone_admission};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::editor::podxt_panel) enum PlayingDraftStatus {
    Playing,
    Imported,
    Differs,
    Unverified,
}

pub(super) struct LiveEditor {
    pub(super) reply_pending: Arc<AtomicBool>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) ordered_ingress: Option<Arc<detection::PodxtSaveIngress>>,
    session: Option<ActiveEdit>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    snapshot_provenance: Option<SnapshotProvenance>,
    selected_tone_read: Option<podxt::StoredTone>,
    drafts: Drafts,
    worker: Option<EditWorker>,
    pending: Pending,
    queued_undo: Option<QueuedUndo>,
    whole_tone_backup: Option<Arc<VerifiedToneBackup>>,
    attachment_session: Arc<()>,
    stage_only: bool,
    needs_get: bool,
    last_dispatch: Option<Instant>,
    message: Option<Result<String, String>>,
    #[cfg(test)]
    session_log: Option<variax_workbench::session_log::SessionLog>,
    #[cfg(test)]
    fake_get: bool,
    #[cfg(test)]
    fake_recall: bool,
    #[cfg(test)]
    fake_edit: Option<tests::FakeEdit>,
    #[cfg(test)]
    fake_dispatch: Option<Arc<tests::FakeDispatch>>,
    #[cfg(test)]
    fake_native_admission: bool,
}

impl Default for LiveEditor {
    fn default() -> Self {
        Self {
            reply_pending: Arc::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            ordered_ingress: None,
            session: None,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            snapshot_provenance: None,
            selected_tone_read: None,
            drafts: Drafts::default(),
            worker: None,
            pending: Pending::default(),
            queued_undo: None,
            whole_tone_backup: None,
            attachment_session: Arc::new(()),
            stage_only: true,
            needs_get: false,
            last_dispatch: None,
            message: None,
            #[cfg(test)]
            session_log: None,
            #[cfg(test)]
            fake_get: false,
            #[cfg(test)]
            fake_recall: false,
            #[cfg(test)]
            fake_edit: None,
            #[cfg(test)]
            fake_dispatch: None,
            #[cfg(test)]
            fake_native_admission: false,
        }
    }
}

/// Evidence for the exact snapshot returned by an ordinary editor read.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct SnapshotProvenance {
    device: detection::DeviceKey,
    snapshot: EditorBuffer,
    generation: Option<detection::ordered::ChannelGeneration>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl SnapshotProvenance {
    fn matches(
        &self,
        device: &detection::DeviceKey,
        buffer: &EditorBuffer,
        generation: Option<&detection::ordered::ChannelGeneration>,
    ) -> bool {
        self.device == *device
            && self.snapshot.channel == buffer.channel
            && self.snapshot.tone == buffer.tone
            && self.snapshot.packs == buffer.packs
            && self
                .generation
                .as_ref()
                .is_some_and(|captured| Some(captured) == generation)
    }
}

struct ActiveEdit {
    original: EditorBuffer,
    current: EditorBuffer,
}

struct QueuedUndo {
    device: detection::DeviceKey,
    snapshot: EditorBuffer,
    log: CommandLog,
}

#[derive(Default)]
struct Pending {
    targets: Vec<LiveTarget>,
    log: Option<ControlBatch>,
}

impl Pending {
    fn clear(&mut self, disposition: Disposition) {
        self.targets.clear();
        self.stop_logging(disposition);
    }

    fn stop_logging(&mut self, disposition: Disposition) {
        if let Some(batch) = self.log.take() {
            batch.record(disposition, None);
        }
    }

    fn set(&mut self, target: LiveTarget) {
        stage_control(&mut self.targets, target);
    }

    fn overlay(&self, targets: &[LiveTarget], control: LiveControl, current: u16) -> u16 {
        self.targets
            .iter()
            .chain(targets)
            .find(|target| target.control() == control)
            .map_or(current, |target| match *target {
                LiveTarget::Basic(_, Target::Value(value)) => u16::from(value.get()),
                LiveTarget::Additional(_, value) => value,
                _ => unreachable!("the editor stages absolute values"),
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Get,
    ReplayDraft(Location),
    Controls,
    Send,
    ResendWholeTone,
    Recall(Location),
    Undo,
}

impl Action {
    fn native_approval(self) -> bool {
        match self {
            Self::ReplayDraft(_) => session_draft_admission().is_ok(),
            Self::ResendWholeTone => whole_tone_admission(false).is_ok(),
            _ => true,
        }
    }

    fn is_selection(self) -> bool {
        matches!(self, Self::Recall(_) | Self::ReplayDraft(_))
    }

    fn is_read(self) -> bool {
        matches!(self, Self::Get)
    }

    fn progress_label(self) -> Option<&'static str> {
        (!matches!(self, Self::Controls | Self::Recall(_))).then(|| self.label())
    }

    fn label(self) -> &'static str {
        match self {
            Self::Get => "Read playing tone",
            Self::ReplayDraft(_) => "Restore session draft",
            Self::Recall(_) => "Select channel",
            Self::Controls => "Apply live controls",
            Self::Send => "Send edit buffer",
            Self::ResendWholeTone => "Resend whole current tone",
            Self::Undo => "Undo to snapshot",
        }
    }
}

#[derive(Debug)]
enum EditOutcome {
    Buffer(EditorBuffer),
    #[cfg_attr(
        not(any(test, target_os = "linux", target_os = "macos")),
        allow(dead_code)
    )]
    Selection {
        buffer: EditorBuffer,
        fetched: bool,
    },
}

enum EditLog {
    Recall(RecallLog),
    Command(CommandLog),
}

struct EditWorker {
    action: Action,
    device: Option<detection::DeviceKey>,
    stop: Arc<AtomicBool>,
    targets: Vec<LiveTarget>,
    recall_log: Option<RecallLog>,
    command_log: Option<CommandLog>,
    control_log: Option<Arc<ControlBatch>>,
    replay: Option<Arc<DraftReplay>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    read_generation: Arc<Mutex<Option<detection::ordered::ChannelGeneration>>>,
    thread: Option<std::thread::JoinHandle<Result<EditOutcome, String>>>,
}

impl Drop for EditWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos"))]
struct EditPolicy(Action);

#[cfg(any(test, target_os = "linux", target_os = "macos"))]
impl GatePolicy for EditPolicy {
    fn allows(&self, operation: Operation) -> bool {
        if matches!(self.0, Action::Recall(_)) {
            return hardware_gates::podxt_recall_allows(operation);
        }
        if ReadBufferPolicy.allows(operation) {
            return true;
        }
        if matches!(self.0, Action::ResendWholeTone) {
            WholeToneWrite.allows(operation)
        } else if matches!(self.0, Action::ReplayDraft(_)) {
            matches!(
                operation,
                Operation::PodxtEditBufferWrite | Operation::PodxtKeepEditBufferChanges
            ) && hardware_gates::PodxtEditorWrite.allows(operation)
        } else {
            !self.0.is_read() && hardware_gates::PodxtEditorWrite.allows(operation)
        }
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos"))]
pub(super) use hardware_gates::PodxtEditorRead as ReadBufferPolicy;

struct DraftReplay {
    attachment_session: Arc<()>,
    payload: TonePayload,
    saved: Option<EditBuffer>,
    #[cfg_attr(
        not(any(test, target_os = "linux", target_os = "macos")),
        allow(dead_code)
    )]
    packs: Packs,
}

struct Selection {
    local_tone: Option<EditBuffer>,
    packs: Packs,
}

struct Job {
    recall_log: Option<RecallLog>,
    command_log: Option<CommandLog>,
    control_log: Option<SessionOperation>,
    selection: Option<Selection>,
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    reply_pending: Arc<AtomicBool>,
    action: Action,
    whole_tone_backup: Option<Arc<VerifiedToneBackup>>,
    replay: Option<Arc<DraftReplay>>,
    current: Option<EditorBuffer>,
    original: Option<EditorBuffer>,
    targets: Vec<LiveTarget>,
}

impl Job {
    fn operation(&self) -> Option<&SessionOperation> {
        self.recall_log
            .as_ref()
            .map(RecallLog::operation)
            .or(self.control_log.as_ref())
            .or(self.command_log.as_ref().map(|log| &log.operation))
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos"))]
fn edit_transaction<'a, G>(
    job: &'a Job,
    stop: &'a AtomicBool,
    lock: impl FnOnce() -> Result<G, String>,
    with_link: impl FnOnce(&G, RunOnLink<'a, EditOutcome>) -> Result<EditOutcome, String>,
) -> Result<EditOutcome, String> {
    edit_on_session(job, stop, |run| {
        with_session(
            || stop.load(Ordering::Acquire),
            &job.reply_pending,
            lock,
            with_link,
            EditPolicy(job.action),
            job.operation().cloned(),
            run,
        )
    })
}

#[cfg(any(test, target_os = "linux", target_os = "macos"))]
type RunEdit<'a> =
    Box<dyn FnOnce(&mut MidiSession<'_, &mut dyn Link>) -> Result<EditOutcome, String> + 'a>;

#[cfg(any(test, target_os = "linux", target_os = "macos"))]
fn edit_on_session<'a>(
    job: &'a Job,
    stop: &'a AtomicBool,
    with_session: impl FnOnce(RunEdit<'a>) -> Result<EditOutcome, String>,
) -> Result<EditOutcome, String> {
    let run = || {
        let stopped = || stop.load(Ordering::Acquire);
        with_session(Box::new(move |session| {
            let edit = match job.action {
                Action::Get => {
                    return track_reply(&job.reply_pending, |outstanding| {
                        podxt::get_editor_buffer_tracking_reply(session, stopped, outstanding)
                    })
                    .map(EditOutcome::Buffer);
                }
                Action::Recall(slot) => {
                    podxt::select_channel(session, slot, stopped)?;
                    let selection = job
                        .selection
                        .as_ref()
                        .expect("channel selection has a local snapshot");
                    let fetched = selection.local_tone.is_none();
                    let tone = match &selection.local_tone {
                        Some(tone) => tone.clone(),
                        None => {
                            track_reply(&job.reply_pending, |outstanding| {
                                podxt::read_selected_channel(session, slot, stopped, outstanding)
                            })?
                            .ok_or_else(|| {
                                format!("No local copy or stored reply for {}.", slot.label())
                            })?
                            .tone
                        }
                    };
                    return Ok(EditOutcome::Selection {
                        buffer: EditorBuffer {
                            channel: slot,
                            tone,
                            packs: selection.packs,
                        },
                        fetched,
                    });
                }
                Action::ReplayDraft(slot) => {
                    let replay = job.replay.as_ref().expect("draft selection has a snapshot");
                    if stopped() {
                        return Err("PODxt draft selection cancelled.".into());
                    }
                    podxt::send_editor_patch(session, &replay.payload)?;
                    return Ok(EditOutcome::Buffer(EditorBuffer {
                        channel: slot,
                        tone: replay.payload.edit_dump(),
                        packs: replay.packs,
                    }));
                }
                Action::ResendWholeTone => {
                    return podxt::send_whole_tone(
                        session,
                        job.current.as_ref().expect("whole-tone send has snapshot"),
                        WholeToneSource::Current,
                        job.whole_tone_backup
                            .as_deref()
                            .ok_or("Verify a backup for the playing channel first.")?,
                        stopped,
                    )
                    .map(EditOutcome::Buffer);
                }
                Action::Controls => EditorEdit::Controls(&job.targets),
                Action::Send => EditorEdit::Send(&job.targets),
                Action::Undo => EditorEdit::Undo(job.original.as_ref().expect("undo has snapshot")),
            };
            podxt::edit_editor_buffer(
                session,
                job.current.as_ref().expect("editing has snapshot"),
                edit,
                stopped,
            )
            .map(EditOutcome::Buffer)
        }))
    };
    match job.action {
        Action::Get => run(),
        Action::Recall(_) => hardware_gates::run_podxt_recall(run),
        Action::ResendWholeTone => WholeToneWrite::run(run),
        _ => hardware_gates::PodxtEditorWrite::run(run),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn ordered_edit(
    device: &detection::DeviceKey,
    ingress: &Arc<detection::PodxtSaveIngress>,
    job: &Arc<Job>,
    stop: &Arc<AtomicBool>,
    read_generation: &Arc<Mutex<Option<detection::ordered::ChannelGeneration>>>,
) -> Option<Result<EditOutcome, String>> {
    // Channel selection uses the held editor route. Only a sent PC has an echo.
    if !LiveEditor::admitted_on(true, job.action.native_approval(), job.action)
        || !matches!(
            job.action,
            Action::Get | Action::Recall(_) | Action::ReplayDraft(_)
        )
        || device.family_id != "podxt"
    {
        return None;
    }
    let recall = matches!(job.action, Action::Recall(_));
    let source = job.current.as_ref().map(|current| current.channel);
    let recall_log = job.recall_log.clone();
    let policy = EditPolicy(job.action);
    let log = job.operation().cloned();
    let retain = matches!(job.action, Action::ReplayDraft(_))
        || device.attachment.usb_registry_id().is_some() && job.action.is_read();
    let capture_read_generation = job.action == Action::Get;
    let job = Arc::clone(job);
    let stop = Arc::clone(stop);
    let run = move |session: &mut MidiSession<'_, &mut dyn Link>| {
        edit_on_session(&job, &stop, |run| {
            hardware_gates::run_if_unlocked(Gate::OsDiscovery, || {
                hardware_gates::run_if_unlocked(Gate::CurrentSettingsRead, || {
                    check_session_admission(|| stop.load(Ordering::Acquire), &job.reply_pending)?;
                    run(session)
                })
            })
        })
    };
    use detection::ordered::AfterExchange;
    if recall {
        let result = ingress.ordered.submit_cached_recall(
            &device.attachment,
            policy,
            log,
            move |session, _| {
                run(session).map(|result| match &result {
                    EditOutcome::Selection { buffer, .. } => {
                        let channel = buffer.channel.index() as u8;
                        AfterExchange::RecallSent(result, channel)
                    }
                    EditOutcome::Buffer(_) => unreachable!("channel selection result"),
                })
            },
        );
        if let (Some(log), Some(Ok(_))) = (recall_log, &result) {
            log.sync(source, Reason::Sent, Evidence::RetainedRoute);
        }
        result
    } else if retain {
        let capture = capture_read_generation;
        let recorded = Arc::clone(read_generation);
        let attachment = device.attachment.clone();
        let ingress_for_read = Arc::clone(ingress);
        ingress.ordered.submit_retained(
            &device.attachment,
            policy,
            log,
            Duration::ZERO,
            || false,
            move |session, _| {
                let generation = capture.then(|| {
                    ingress_for_read
                        .ordered
                        .capture_owner_generation(&attachment)
                });
                let outcome = run(session)?;
                if let Some(generation) = generation {
                    *recorded.lock().expect("PODxt read generation") = Some(generation);
                }
                Ok(AfterExchange::Retain(outcome))
            },
        )
    } else {
        ingress.ordered.submit(&device.attachment, policy, log, run)
    }
}

#[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
fn platform_edit(
    device: &detection::DeviceKey,
    job: &Job,
    stop: &AtomicBool,
) -> Result<EditOutcome, String> {
    if !job.action.native_approval() {
        return Err(format!("{} awaits owner approval.", job.action.label()));
    }
    let run = || {
        edit_transaction(
            job,
            stop,
            || {
                line6_devices::device_lock::wait_for_edit_lock(
                    || stop.load(Ordering::Acquire),
                    line6_devices::device_lock::DeviceLock::acquire,
                    |wait| {
                        if let Some(log) = job.operation() {
                            log.podxt_action(PodxtAction::RetryEditorLock, Disposition::Queued);
                        }
                        std::thread::sleep(wait);
                    },
                )
            },
            |rig, run| {
                if matches!(
                    job.action,
                    Action::Recall(_) | Action::ReplayDraft(_) | Action::Controls | Action::Undo
                ) {
                    with_checked_edit_link(
                        device,
                        rig,
                        stop,
                        &job.reply_pending,
                        job.operation(),
                        run,
                    )
                } else {
                    with_platform_link(device, rig, &job.reply_pending, job.operation(), run)
                }
            },
        )
    };
    if let Some(log) = job.operation() {
        log.observe_device(run)
    } else {
        run()
    }
}

#[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
pub(super) fn with_checked_edit_link<T>(
    device: &detection::DeviceKey,
    rig: &line6_devices::device_lock::DeviceLock,
    stop: &AtomicBool,
    reply_pending: &AtomicBool,
    log: Option<&SessionOperation>,
    run: RunOnLink<'_, T>,
) -> Result<T, String> {
    #[cfg(target_os = "linux")]
    {
        let _ = reply_pending;
        use line6_devices::transport::rawmidi::{RawMidiAttachment, ScopedRawMidiLink};

        let (path, address) = device
            .attachment
            .usb_location()
            .ok_or("The verified PODxt Live USB attachment is no longer available.")?;
        let selected = RawMidiAttachment::select_podxt_live(rig, path, address)?;
        let mut link = ScopedRawMidiLink::open_attachment_borrowed(&selected, rig, || {
            stop.load(Ordering::Acquire)
        })
        .map_err(|error| error.to_string())?;
        let result = run(&mut link);
        match checked_release(log, || link.finish()) {
            Ok(()) => result,
            Err(close) => Err(match result {
                Ok(_) => close.to_string(),
                Err(error) => format!("{error} Cleanup also failed. {close}"),
            }),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = stop;
        with_verified_platform_link(device, rig, reply_pending, log, run)
    }
}

#[cfg(any(test, not(any(target_os = "linux", target_os = "macos"))))]
fn platform_edit(
    _device: &detection::DeviceKey,
    job: &Job,
    _stop: &AtomicBool,
) -> Result<EditOutcome, String> {
    let _ = (
        job.action,
        &job.whole_tone_backup,
        &job.replay,
        &job.current,
        &job.original,
        &job.targets,
        job.selection
            .as_ref()
            .map(|selection| (&selection.local_tone, selection.packs)),
        job.operation(),
    );
    let _ = EditOutcome::Buffer;

    Err("PODxt Live editing is unavailable in this build.".into())
}

impl LiveEditor {
    fn log_operation(&self) -> SessionOperation {
        #[cfg(test)]
        if let Some(log) = &self.session_log {
            return SessionOperation::with_log(log, Endpoint::Podxt);
        }
        SessionOperation::begin(Endpoint::Podxt)
    }

    #[cfg(test)]
    pub(super) fn use_session_log(&mut self, log: variax_workbench::session_log::SessionLog) {
        self.session_log = Some(log);
    }

    #[cfg(test)]
    pub(super) fn set_test_last_dispatch(&mut self, when: Option<Instant>) {
        self.last_dispatch = when;
    }

    pub(super) fn busy(&self) -> bool {
        self.menu_busy() || self.background_send()
    }

    pub(super) fn menu_busy(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.action != Action::Controls)
    }

    pub(super) fn background_send(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.action == Action::Controls)
            || !self.stage_only && self.has_pending()
    }

    pub(super) fn cancel(&mut self) {
        if !self.stage_only {
            self.pending.clear(Disposition::Cancelled);
        }
        if let Some(worker) = &self.worker {
            worker.stop.store(true, Ordering::Release);
        }
    }

    pub(super) fn detach(&mut self) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.snapshot_provenance = None;
        }
        self.cancel();
        if let Some(worker) = &mut self.worker {
            worker.device = None;
        }
        self.session = None;
        self.selected_tone_read = None;
        self.drafts.end_attachment();
        self.attachment_session = Arc::new(());
        self.whole_tone_backup = None;
        self.pending.clear(Disposition::Cancelled);
        self.needs_get = false;
        self.last_dispatch = None;
        self.message = None;
        self.cancel_queued_undo("The PODxt Live attachment changed.");
    }

    #[cfg(test)]
    pub(super) fn stage_test_target(&mut self, target: LiveTarget) {
        self.pending.set(target);
    }

    #[cfg(test)]
    pub(super) fn use_fake_recall(&mut self) {
        self.fake_recall = true;
    }

    #[cfg(test)]
    pub(super) fn use_scripted_actions(
        &mut self,
        steps: Arc<Mutex<std::collections::VecDeque<tests::ScriptedAction>>>,
    ) {
        self.fake_native_admission = true;
        self.fake_dispatch = Some(Arc::new(move |job, stop| {
            let step = steps
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected editor action");
            step.run(job, stop)
        }));
    }

    #[cfg(test)]
    pub(super) fn publish_test_edit(
        &mut self,
        _device: &detection::DeviceKey,
        before: EditorBuffer,
        after: EditorBuffer,
    ) {
        self.accept_follow(before);
        self.complete_job(
            Action::Controls,
            false,
            Ok(EditOutcome::Buffer(after)),
            None,
        );
    }

    #[cfg(test)]
    pub(super) fn use_fake_get(&mut self) {
        self.fake_get = true;
    }

    pub(super) fn detach_attachment(&mut self) {
        let staged = if self.stage_only {
            let mut staged = std::mem::take(&mut self.pending);
            if let Some(worker) = &self.worker
                && worker.action == Action::Send
            {
                for &target in &worker.targets {
                    staged.set(target);
                }
            }
            staged
        } else {
            Pending::default()
        };
        self.detach();
        self.pending = staged;
    }

    pub(super) fn draft(&self, slot: Location) -> Option<&TonePayload> {
        self.drafts
            .attached
            .modified_copy(slot)
            .map(|draft| &draft.payload)
    }

    #[cfg(test)]
    pub(super) fn draft_is_imported(&self, slot: Location) -> bool {
        self.drafts
            .attached
            .get(&slot.address())
            .is_some_and(|draft| draft.imported)
    }

    pub(super) fn discard_drafts(&mut self) {
        self.drafts.discard();
    }

    pub(super) fn draft_counts(&self) -> (usize, usize) {
        self.drafts.counts()
    }

    pub(super) fn draft_items(&self, previous: bool) -> Vec<(Location, String)> {
        let attachments = if previous {
            self.drafts.previous_attachments.as_slice()
        } else {
            std::slice::from_ref(&self.drafts.attached)
        };
        attachments
            .iter()
            .flat_map(|drafts| {
                drafts
                    .modified_items(Location::all(&[BankKind::Tones]))
                    .map(|(slot, draft)| (slot, draft.payload.name()))
            })
            .collect()
    }

    pub(super) fn apply_patch_models(&mut self, payload: TonePayload) {
        if let Some(active) = &mut self.session {
            self.drafts
                .mark_unsynchronized(active.current.channel, payload.clone());
            active.current.tone = payload.edit_dump();
        }
        // Patch transfer is a separate whole-buffer operation.
        if let Some(active) = &self.session {
            self.drafts.reset_history(active.current.channel);
        }
        self.whole_tone_backup = None;
    }

    pub(super) fn invalidate_patch_read(&mut self) {
        self.needs_get = true;
        self.whole_tone_backup = None;
    }

    pub(super) fn reconcile_stored(&mut self, stored: &podxt::StoredTone) {
        if let Ok(saved) = TonePayload::from_dump(&stored.tone)
            && self.draft(stored.location) == Some(&saved)
        {
            self.drafts.attached.remove(&stored.location.address());
        }
    }

    pub(super) fn accept_stored(&mut self, stored: &podxt::StoredTone) {
        self.drafts.reset_history(stored.location);
        self.drafts.attached.remove(&stored.location.address());
        if let Some(active) = &mut self.session
            && active.current.channel == stored.location
        {
            active.original.tone = stored.tone.clone();
        }
    }

    pub(super) fn playing_draft_status(&self, slot: Location) -> Option<PlayingDraftStatus> {
        let draft = self.drafts.attached.get(&slot.address())?;
        let confirmed = self.session.as_ref().filter(|active| {
            active.current.channel == slot
                && !self.needs_get
                && !self.reply_pending.load(Ordering::Acquire)
        });
        Some(match confirmed {
            Some(active)
                if TonePayload::from_dump(&active.current.tone).as_ref() == Ok(&draft.payload) =>
            {
                if draft.imported {
                    PlayingDraftStatus::Imported
                } else {
                    PlayingDraftStatus::Playing
                }
            }
            Some(_) => PlayingDraftStatus::Differs,
            None => PlayingDraftStatus::Unverified,
        })
    }

    pub(super) fn discard_staged(&mut self) {
        self.pending.clear(Disposition::Cancelled);
    }

    pub(super) fn observe_program(&mut self) {
        if let Some(worker) = &self.worker
            && matches!(worker.action, Action::ReplayDraft(_))
        {
            worker.stop.store(true, Ordering::Release);
        }
    }

    pub(super) fn invalidate_follow_selection(&mut self) {
        self.session = None;
        self.selected_tone_read = None;
        self.whole_tone_backup = None;
        self.needs_get = true;
    }

    pub(super) fn discard_attached_drafts(&mut self) {
        self.drafts.clear_history();
        self.drafts.attached.clear();
    }

    pub(super) fn accept_library_refresh(
        &mut self,
        saved: EditorBuffer,
        edited: Option<EditBuffer>,
    ) -> EditorBuffer {
        self.drafts.clear_history();
        let imported = edited
            .as_ref()
            .and_then(|tone| TonePayload::from_dump(tone).ok());
        let current = self.accept_library_selection(saved, edited);
        if let Some(payload) = imported {
            self.drafts.attached.insert(
                current.channel.address(),
                SessionDraft {
                    payload,
                    imported: true,
                },
            );
        }
        current
    }

    /// Apply the playing image while keeping existing draft provenance. A
    /// Locker draft remains owned by the Locker after post-Sync audition.
    pub(super) fn accept_library_selection(
        &mut self,
        saved: EditorBuffer,
        edited: Option<EditBuffer>,
    ) -> EditorBuffer {
        self.accept_follow(saved.clone());
        let active = self.session.as_mut().expect("accepted editor session");
        active.original = saved;
        if let Some(tone) = edited {
            active.current.tone = tone;
        }
        active.current.clone()
    }

    pub(super) fn accept_follow_edit(&mut self, buffer: EditorBuffer, affects_sync: bool) {
        if affects_sync
            && let Some(active) = &self.session
            && let Some(payload) = buffer.changed_draft_from(&active.current)
        {
            self.drafts.mark_unsynchronized(buffer.channel, payload);
        }
        self.accept_follow(buffer);
    }

    pub(super) fn select_physical_draft(
        &mut self,
        target: Location,
        device: &detection::DeviceKey,
        ctx: &egui::Context,
        saved: Option<EditBuffer>,
        packs: Packs,
        follow_log: Option<&CommandLog>,
    ) -> bool {
        let log = CommandLog {
            operation: follow_log.map_or_else(|| self.log_operation(), |log| log.operation.clone()),
            action: PodxtAction::ReplaySessionDraft,
            input: None,
        };
        if self.slot_sync(target).selection(SelectionSource::Hardware) != PatchSelection::EditBuffer
        {
            return false;
        }
        self.select_draft(
            target,
            device,
            ctx,
            saved,
            packs,
            Some(EditLog::Command(log)),
        )
    }

    pub(super) fn accept_follow(&mut self, buffer: EditorBuffer) {
        self.drafts.observe_playing_snapshot();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.snapshot_provenance = None;
        }
        if let Some(worker) = &self.worker
            && matches!(worker.action, Action::ReplayDraft(_))
        {
            worker.stop.store(true, Ordering::Release);
        }
        if let Some(active) = &self.session
            && active.current.channel != buffer.channel
        {
            self.drafts.end_gesture(&active.current);
        }
        self.whole_tone_backup = None;
        let changed_during_undo = self.queued_undo.is_some()
            && self.session.as_ref().is_none_or(|active| {
                active.current.channel != buffer.channel || active.current.tone != buffer.tone
            });
        self.completed(Action::Get, Ok(buffer));
        self.message = None;
        if changed_during_undo {
            self.cancel_queued_undo("The playing tone changed.");
            // The in-flight result predates the newly observed tone.
            if let Some(worker) = &mut self.worker {
                worker.device = None;
                worker.stop.store(true, Ordering::Release);
            }
        }
    }

    pub(super) fn recall_ready(&self) -> bool {
        self.session.is_some() && !self.playing_unverified()
    }

    pub(super) fn already_playing(&self, slot: Location) -> bool {
        self.recall_ready()
            && !self.reply_pending.load(Ordering::Acquire)
            && self
                .session
                .as_ref()
                .is_some_and(|active| active.current.channel == slot)
            && !matches!(
                self.playing_draft_status(slot),
                Some(PlayingDraftStatus::Differs | PlayingDraftStatus::Unverified)
            )
    }

    pub(super) fn playing_unverified(&self) -> bool {
        self.needs_get
    }

    pub(super) fn needs_refresh(&self) -> bool {
        !self.recall_ready()
    }

    pub(super) fn take_selected_tone_read(&mut self) -> Option<podxt::StoredTone> {
        self.selected_tone_read.take()
    }

    fn admitted(action: Action) -> bool {
        Self::admitted_on(platform_available(), action.native_approval(), action)
    }

    fn admitted_on(available: bool, approved: bool, action: Action) -> bool {
        available
            && approved
            && (action != Action::ResendWholeTone
                || !hardware_gates::is_locked(Gate::FullBackupRead))
            && !hardware_gates::is_locked(Gate::OsDiscovery)
            && !hardware_gates::is_locked(Gate::CurrentSettingsRead)
            && match action {
                Action::Get => true,
                Action::Recall(_) => {
                    !hardware_gates::is_locked(Gate::DeviceCheckChannel)
                        && !hardware_gates::is_locked(Gate::FullBackupRead)
                }
                _ => hardware_gates::PodxtEditorWrite::admitted(),
            }
    }

    fn admits(&self, action: Action) -> bool {
        let available = platform_available();
        #[cfg(test)]
        let available = available
            || self.fake_edit.is_some() && matches!(action, Action::Controls | Action::Undo);
        #[cfg(test)]
        if self.fake_dispatch.is_some() {
            return Self::admitted_on(
                true,
                !self.fake_native_admission || action.native_approval(),
                action,
            );
        }
        Self::admitted_on(available, action.native_approval(), action)
    }

    fn start(&mut self, action: Action, device: &detection::DeviceKey, ctx: &egui::Context) {
        self.start_job(action, device, ctx, None, None, None);
    }

    pub(super) fn command_log(&self, action: PodxtAction) -> CommandLog {
        CommandLog {
            operation: self.log_operation(),
            action,
            input: None,
        }
    }

    fn staged_command_log(&self, action: PodxtAction) -> CommandLog {
        self.pending.log.as_ref().map_or_else(
            || self.command_log(action),
            |batch| CommandLog {
                operation: batch.operation.clone(),
                action,
                input: None,
            },
        )
    }

    fn start_job(
        &mut self,
        action: Action,
        device: &detection::DeviceKey,
        ctx: &egui::Context,
        selection: Option<Selection>,
        replay: Option<Arc<DraftReplay>>,
        log: Option<EditLog>,
    ) {
        let (recall_log, command_log) = match log {
            Some(EditLog::Recall(log)) => (Some(log), None),
            Some(EditLog::Command(log)) => (None, Some(log)),
            None => (None, None),
        };
        let admitted = if action == Action::Get {
            self.can_get()
        } else {
            self.admits(action)
        };
        #[cfg(test)]
        let admitted = admitted
            || self.fake_recall
                && matches!(action, Action::Recall(_))
                && Self::admitted_on(true, action.native_approval(), action);
        let select_channel = action.is_selection();
        if self.worker.is_some()
            || self.reply_pending.load(Ordering::Acquire)
            || !admitted
            || action == Action::ResendWholeTone && self.whole_tone_backup.is_none()
            || !action.is_read() && !select_channel && !self.recall_ready()
            || action == Action::Undo && !self.can_undo()
            || select_channel && (self.stage_only || self.has_pending())
        {
            self.recall_blocked(recall_log.as_ref());
            if let Some(log) = &command_log {
                log.record(Disposition::Blocked);
            }
            return;
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.snapshot_provenance = None;
        }
        if let Some(log) = &command_log {
            log.record(Disposition::Accepted);
        }
        let control_log = if matches!(action, Action::Controls | Action::Send) {
            self.pending.log.take()
        } else {
            None
        };
        let targets = match action {
            Action::Send | Action::Controls => std::mem::take(&mut self.pending.targets),
            Action::Recall(_) | Action::ReplayDraft(_) => Vec::new(),
            Action::Get | Action::Undo | Action::ResendWholeTone => {
                self.pending.clear(Disposition::Cancelled);
                Vec::new()
            }
        };
        if action == Action::Get || select_channel {
            self.whole_tone_backup = None;
        }
        let job = Arc::new(Job {
            recall_log: recall_log.clone(),
            command_log: command_log.clone(),
            control_log: control_log.as_ref().map(|batch| batch.operation.clone()),
            selection,
            reply_pending: Arc::clone(&self.reply_pending),
            action,
            whole_tone_backup: if action == Action::ResendWholeTone {
                self.whole_tone_backup.take()
            } else {
                None
            },
            replay: replay.clone(),
            current: self.session.as_ref().map(|active| active.current.clone()),
            original: self.session.as_ref().map(|active| active.original.clone()),
            targets: targets.clone(),
        });
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let ordered_ingress = self.ordered_ingress.clone();
        let endpoint = device.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let read_generation = Arc::new(Mutex::new(None));
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let worker_read_generation = Arc::clone(&read_generation);
        let repaint = ctx.clone();
        #[cfg(test)]
        let fake_get = action == Action::Get && self.fake_get;
        #[cfg(test)]
        let fake_recall = self.fake_recall && matches!(action, Action::Recall(_));
        #[cfg(test)]
        let fake_edit = self
            .fake_edit
            .clone()
            .filter(|_| matches!(action, Action::Controls | Action::Undo));
        #[cfg(test)]
        let fake_dispatch = self.fake_dispatch.clone();
        let control_log = control_log.map(Arc::new);
        let dispatch_log = control_log.clone();
        let thread = std::thread::Builder::new()
            .name("podxt-edit-buffer".into())
            .spawn(move || {
                let run = || platform_edit(&endpoint, &job, &worker_stop);
                #[cfg(test)]
                let run = || {
                    if let Some(dispatch) = fake_dispatch {
                        dispatch(&job, &worker_stop)
                    } else if fake_get {
                        tests::fake_get(&job, &worker_stop)
                    } else if fake_recall {
                        tests::fake_recall(&job, &worker_stop)
                    } else if let Some(fake_edit) = fake_edit {
                        fake_edit.run(&job, &worker_stop)
                    } else {
                        run()
                    }
                };
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                let run = || {
                    if let Some(ingress) = &ordered_ingress
                        && let Some(result) = ordered_edit(
                            &endpoint,
                            ingress,
                            &job,
                            &worker_stop,
                            &worker_read_generation,
                        )
                    {
                        return result;
                    }
                    #[cfg(not(test))]
                    if job.action.is_selection() {
                        return Err(super::RECONNECTING.into());
                    }
                    run()
                };
                if let Some(batch) = dispatch_log {
                    batch.record(Disposition::Accepted, None);
                }
                let result = run();
                repaint.request_repaint();
                result
            });
        match thread {
            Ok(thread) => {
                self.last_dispatch = Some(Instant::now());
                self.message = None;
                self.worker = Some(EditWorker {
                    action,
                    device: Some(device.clone()),
                    stop,
                    targets,
                    recall_log,
                    command_log,
                    control_log,
                    replay,
                    #[cfg(any(target_os = "linux", target_os = "macos"))]
                    read_generation,
                    thread: Some(thread),
                });
            }
            Err(error) => {
                if let Some(log) = command_log {
                    log.finish(Disposition::Failed);
                }
                self.pending.targets = targets;
                self.pending.log = control_log.and_then(Arc::into_inner);
                if let Some(log) = recall_log {
                    log.sync(None, Reason::Failed, Evidence::None);
                    log.operation().finished(false);
                }
                self.message = Some(Err(format!(
                    "Could not start PODxt Live operation: {error}"
                )));
            }
        }
    }

    fn completed(
        &mut self,
        action: Action,
        result: Result<EditorBuffer, String>,
    ) -> Option<&EditorBuffer> {
        match result {
            Ok(buffer) => {
                self.selected_tone_read = None;
                let active = self.session.get_or_insert_with(|| ActiveEdit {
                    original: buffer.clone(),
                    current: buffer.clone(),
                });
                if active.original.channel != buffer.channel || matches!(action, Action::Recall(_))
                {
                    active.original = buffer.clone();
                }
                active.current = buffer;
                self.needs_get = false;
                let message = match action {
                    Action::Controls | Action::Recall(_) => None,
                    Action::Get => Some(format!(
                        "Playing tone re-read from {}.",
                        active.current.channel.label()
                    )),
                    Action::Undo => Some("Original snapshot verified byte for byte.".into()),
                    Action::Send => Some("Edit buffer sent and read back.".into()),
                    Action::ResendWholeTone => Some("Whole tone sent and read back.".into()),
                    Action::ReplayDraft(_) => Some("Session draft sent.".into()),
                }
                .map(Ok);
                // Keep any queued Undo cancellation visible after Controls completes.
                if action != Action::Controls {
                    self.message = message;
                }
                Some(&active.current)
            }
            Err(error) => {
                if !action.is_selection() {
                    self.pending.clear(Disposition::Cancelled);
                }
                self.needs_get = true;
                self.message = Some(Err(error));
                None
            }
        }
    }

    fn complete_job(
        &mut self,
        action: Action,
        stopped: bool,
        result: Result<EditOutcome, String>,
        recall_log: Option<RecallLog>,
    ) -> Option<&EditorBuffer> {
        match result {
            Ok(EditOutcome::Buffer(buffer)) => {
                if !stopped && action == Action::Get {
                    self.drafts.set_history_baseline(&buffer);
                }

                if matches!(action, Action::Controls | Action::Send | Action::Undo)
                    && !stopped
                    && !self.reply_pending.load(Ordering::Acquire)
                    && let Some(active) = &self.session
                {
                    self.drafts
                        .record_edit(&active.original, &active.current, &buffer);
                    self.drafts.reset_history(buffer.channel);
                }
                self.completed(action, Ok(buffer))
            }
            Ok(EditOutcome::Selection { buffer, fetched }) if !stopped => {
                if let Some(log) = &recall_log {
                    log.sync(
                        self.session.as_ref().map(|active| active.current.channel),
                        Reason::Sent,
                        if fetched {
                            Evidence::AddressedSlot
                        } else {
                            Evidence::CachedSlot
                        },
                    );
                    log.button(Disposition::Applied);
                }
                let selected = buffer.channel;
                let stored = fetched.then(|| podxt::StoredTone {
                    location: buffer.channel,
                    tone: buffer.tone.clone(),
                });
                if fetched {
                    self.drafts.set_history_baseline(&buffer);
                }
                self.completed(action, Ok(buffer));
                if let Some(log) = recall_log {
                    if let Ok(index) = u8::try_from(selected.index())
                        && let Some(channel) =
                            variax_workbench::session_log::PodxtChannel::new(index)
                    {
                        log.operation().podxt_recall_baseline(channel, fetched);
                    }
                    log.operation().finished(true);
                }
                self.selected_tone_read = stored;
                self.session.as_ref().map(|active| &active.current)
            }
            Ok(EditOutcome::Selection { .. }) => {
                if let Some(log) = recall_log {
                    log.sync(None, Reason::Cancelled, Evidence::None);
                    log.operation().finished(false);
                }
                self.needs_get = true;
                None
            }
            Err(error) => {
                if let Some(log) = recall_log {
                    log.sync(
                        None,
                        if stopped {
                            Reason::Cancelled
                        } else {
                            Reason::Failed
                        },
                        Evidence::None,
                    );
                    log.operation().finished(false);
                }
                self.completed(action, Err(error))
            }
        }
    }

    fn slot_sync(&self, slot: Location) -> SlotSync {
        self.drafts.attached.slot_sync(slot)
    }

    fn select_draft(
        &mut self,
        target: Location,
        device: &detection::DeviceKey,
        ctx: &egui::Context,
        saved: Option<EditBuffer>,
        packs: Packs,
        log: Option<EditLog>,
    ) -> bool {
        let Some(payload) = self.draft(target).cloned() else {
            return false;
        };
        let action = Action::ReplayDraft(target);
        if !self.admits(action) {
            match log {
                Some(EditLog::Recall(log)) => self.recall_blocked(Some(&log)),
                Some(EditLog::Command(log)) => log.record(Disposition::Blocked),
                None => {}
            }
            self.message = Some(Err(session_draft_admission()
                .err()
                .unwrap_or("PODxt session draft send is unavailable.")
                .into()));
            return false;
        }
        let replay = Arc::new(DraftReplay {
            attachment_session: Arc::clone(&self.attachment_session),
            payload,
            saved,
            packs,
        });
        self.start_job(action, device, ctx, None, Some(replay), log);
        self.worker.is_some()
    }

    fn dispatch_wait(&self, now: Instant) -> Duration {
        self.last_dispatch.map_or(Duration::ZERO, |last| {
            EDIT_INTERVAL.saturating_sub(now.saturating_duration_since(last))
        })
    }

    pub(super) fn poll(
        &mut self,
        device: Option<&detection::DeviceKey>,
        read_idle: bool,
        ctx: &egui::Context,
    ) -> Option<&EditorBuffer> {
        if let Some(worker) = &self.worker {
            if !worker.thread.as_ref().expect("edit worker").is_finished() {
                ctx.request_repaint_after(REPAINT_WHILE_READING);
                return None;
            }
            let mut worker = self.worker.take().expect("finished edit worker");
            let result = worker
                .thread
                .take()
                .expect("edit worker")
                .join()
                .unwrap_or_else(|_| Err("PODxt Live editor worker stopped unexpectedly.".into()));
            if let Some(device) = device.filter(|device| worker.device.as_ref() == Some(*device)) {
                if !self.stage_only && !self.pending.targets.is_empty() {
                    ctx.request_repaint();
                }
                let stopped = worker.stop.load(Ordering::Acquire);
                if let Some(log) = &worker.command_log
                    && worker.replay.is_none()
                {
                    log.finish(if stopped {
                        Disposition::Cancelled
                    } else if result.is_ok() {
                        Disposition::Applied
                    } else {
                        Disposition::Failed
                    });
                }
                if worker.action == Action::Send && self.stage_only && result.is_err() {
                    if let Some(batch) = worker.control_log.take() {
                        batch.record(
                            if stopped {
                                Disposition::Cancelled
                            } else {
                                Disposition::Failed
                            },
                            None,
                        );
                        self.pending.log = Arc::into_inner(batch);
                    }
                    self.needs_get = true;
                    self.pending.targets = worker.targets.clone();
                    self.message = Some(result.map(|_| String::new()));
                    return None;
                }
                if let Some(replay) = &worker.replay {
                    let Action::ReplayDraft(target) = worker.action else {
                        unreachable!("draft selection action");
                    };
                    let result = match result {
                        Ok(EditOutcome::Buffer(buffer))
                            if !stopped
                                && Arc::ptr_eq(
                                    &self.attachment_session,
                                    &replay.attachment_session,
                                )
                                && buffer.channel == target
                                && self.draft(target) == Some(&replay.payload) =>
                        {
                            Ok(buffer)
                        }
                        Ok(_) => Err("PODxt draft selection was superseded.".into()),
                        Err(error) => Err(error),
                    };
                    let applied = result.is_ok();
                    let source = self.session.as_ref().map(|active| active.current.channel);
                    if let Some(log) = &worker.command_log {
                        if stopped {
                            log.finish(Disposition::Cancelled);
                        } else {
                            log.result(applied);
                        }
                    }
                    if let Some(log) = &worker.recall_log {
                        log.draft_finished(source, applied, stopped);
                    }
                    self.completed(worker.action, result)?;
                    let active = self.session.as_mut().expect("completed draft selection");
                    if let Some(saved) = &replay.saved {
                        active.original = EditorBuffer {
                            tone: saved.clone(),
                            ..active.current.clone()
                        };
                    }
                    return Some(&active.current);
                }
                if let Some(batch) = &worker.control_log {
                    match &result {
                        Ok(EditOutcome::Buffer(buffer)) if !stopped => {
                            batch.record(Disposition::Applied, Some(buffer));
                            if worker.command_log.is_none() {
                                batch.operation.finished(true);
                            }
                        }
                        _ => {
                            batch.record(
                                if stopped {
                                    Disposition::Cancelled
                                } else {
                                    Disposition::Failed
                                },
                                None,
                            );
                            if worker.command_log.is_none() {
                                batch.operation.finished(false);
                            }
                        }
                    }
                }
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                let read_provenance = if worker.action == Action::Get && !stopped {
                    match &result {
                        Ok(EditOutcome::Buffer(snapshot)) => Some(SnapshotProvenance {
                            device: device.clone(),
                            snapshot: snapshot.clone(),
                            generation: worker
                                .read_generation
                                .lock()
                                .expect("PODxt read generation")
                                .clone(),
                        }),
                        _ => None,
                    }
                } else {
                    None
                };
                let verified = self
                    .complete_job(worker.action, stopped, result, worker.recall_log.take())
                    .is_some();
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                if worker.action == Action::Get {
                    self.snapshot_provenance = if verified { read_provenance } else { None };
                }
                self.finish_queued_undo(device, read_idle, ctx, stopped, verified);
                return if verified {
                    self.session.as_ref().map(|active| &active.current)
                } else {
                    None
                };
            }
            if let Some(log) = &worker.recall_log {
                log.sync(None, Reason::Superseded, Evidence::None);
            }
            if let Some(batch) = &worker.control_log {
                batch.record(Disposition::Cancelled, None);
            }
            if let Some(log) = &worker.command_log {
                log.finish(Disposition::Cancelled);
            }
            self.cancel_queued_undo("The PODxt Live attachment changed.");
        }
        if let Some(device) =
            device.filter(|_| read_idle && !self.stage_only && !self.pending.targets.is_empty())
        {
            let wait = self.dispatch_wait(Instant::now());
            if wait.is_zero() {
                self.start(Action::Controls, device, ctx);
            } else {
                ctx.request_repaint_after(wait);
            }
        }
        None
    }

    fn finish_queued_undo(
        &mut self,
        device: &detection::DeviceKey,
        read_idle: bool,
        ctx: &egui::Context,
        stopped: bool,
        verified: bool,
    ) {
        let Some(undo) = self.queued_undo.take() else {
            return;
        };
        let failure = if stopped {
            Some("The control operation was cancelled.")
        } else if self.reply_pending.load(Ordering::Acquire) {
            Some(PENDING_REPLY)
        } else if !verified {
            self.status_text()
                .or(Some("The control operation could not be verified."))
        } else if undo.device != *device {
            Some("The PODxt Live attachment changed.")
        } else if !self.session.as_ref().is_some_and(|active| {
            active.current.channel == undo.snapshot.channel
                && active.original.channel == undo.snapshot.channel
                && active.original.tone == undo.snapshot.tone
        }) {
            Some("The playing channel or Undo snapshot changed.")
        } else if !read_idle || self.stage_only || !self.admits(Action::Undo) {
            Some("The Live editor is no longer ready.")
        } else {
            None
        };
        if let Some(reason) = failure {
            undo.log.finish(Disposition::Cancelled);
            self.message = Some(Err(format!("Undo cancelled. {reason}")));
        } else if self.can_undo() {
            self.start_job(
                Action::Undo,
                device,
                ctx,
                None,
                None,
                Some(EditLog::Command(undo.log)),
            );
        } else if self
            .session
            .as_ref()
            .is_some_and(|active| active.current.tone == undo.snapshot.tone)
        {
            undo.log.finish(Disposition::Applied);
            self.message = Some(Ok("No live edits to restore.".into()));
        } else {
            undo.log.finish(Disposition::Cancelled);
            self.message = Some(Err(
                "Undo cancelled. The playing tone has differences Undo cannot restore.".into(),
            ));
        }
    }

    fn cancel_queued_undo(&mut self, reason: &str) {
        if let Some(undo) = self.queued_undo.take() {
            undo.log.finish(Disposition::Cancelled);
            self.message = Some(Err(format!("Undo cancelled. {reason}")));
        }
    }

    fn can_request_undo(&self, device: &detection::DeviceKey) -> bool {
        self.recall_ready()
            && !self.reply_pending.load(Ordering::Acquire)
            && self.admits(Action::Undo)
            && self.queued_undo.is_none()
            && match self.worker.as_ref() {
                Some(worker) => {
                    !self.stage_only
                        && worker.action == Action::Controls
                        && worker.device.as_ref() == Some(device)
                        && !worker.stop.load(Ordering::Acquire)
                }
                None => self.can_undo() || !self.stage_only && self.has_pending(),
            }
    }

    fn request_undo(&mut self, device: &detection::DeviceKey, ctx: &egui::Context) {
        let log = self.command_log(PodxtAction::UndoLiveEdits);
        if !self.can_request_undo(device) {
            log.record(Disposition::Blocked);
            return;
        }
        self.pending.clear(Disposition::Cancelled);
        if self.worker.is_some() {
            let active = self.session.as_ref().expect("Undo request has a snapshot");
            log.record(Disposition::Queued);
            self.queued_undo = Some(QueuedUndo {
                device: device.clone(),
                snapshot: active.original.clone(),
                log,
            });
            ctx.request_repaint();
        } else if self.can_undo() {
            self.start_job(
                Action::Undo,
                device,
                ctx,
                None,
                None,
                Some(EditLog::Command(log)),
            );
        } else {
            log.finish(Disposition::Applied);
            self.message = Some(Ok("Pending live edits discarded.".into()));
        }
    }

    fn can_undo(&self) -> bool {
        !self.has_pending()
            && self
                .session
                .as_ref()
                .is_some_and(|active| active.current.has_restorable_changes(&active.original))
    }

    pub(super) fn can_get(&self) -> bool {
        let available = platform_available();
        #[cfg(test)]
        let available = available || self.fake_get || self.fake_dispatch.is_some();
        self.worker.is_none()
            && !self.reply_pending.load(Ordering::Acquire)
            && !self.has_pending()
            && Self::admitted_on(available, true, Action::Get)
    }

    pub(super) fn get(
        &mut self,
        device: &detection::DeviceKey,
        ctx: &egui::Context,
        command: Option<CommandLog>,
    ) {
        let log =
            Some(EditLog::Command(command.unwrap_or_else(|| {
                self.command_log(PodxtAction::ReadStartupTone)
            })));
        if self.can_get() {
            self.start_job(Action::Get, device, ctx, None, None, log);
        }
    }

    pub(super) fn recall_requested(&self, slot: Location) -> Option<RecallLog> {
        RecallLog::requested(self.log_operation(), slot)
    }

    pub(super) fn recall_blocked(&self, log: Option<&RecallLog>) {
        if let Some(log) = log {
            log.button(Disposition::Blocked);
            if self.has_pending() {
                log.sync(None, Reason::PendingEdits, Evidence::EditorQueue);
            }
        }
    }

    pub(super) fn select_channel(
        &mut self,
        slot: Location,
        device: &detection::DeviceKey,
        ctx: &egui::Context,
        log: Option<RecallLog>,
        local_tone: Option<EditBuffer>,
        packs: Packs,
    ) {
        if !self.pending.targets.is_empty() {
            self.recall_blocked(log.as_ref());
            self.message = Some(Err(
                "Send or clear staged edits before selecting another channel.".into(),
            ));
        } else if self.slot_sync(slot).selection(SelectionSource::Editor)
            == PatchSelection::EditBuffer
        {
            self.select_draft(
                slot,
                device,
                ctx,
                local_tone,
                packs,
                log.map(EditLog::Recall),
            );
        } else {
            self.start_job(
                Action::Recall(slot),
                device,
                ctx,
                Some(Selection { local_tone, packs }),
                None,
                log.map(EditLog::Recall),
            );
        }
    }

    pub(super) fn set_live(&mut self, on: bool) {
        if !on {
            if !self.stage_only {
                self.pending.stop_logging(Disposition::Cancelled);
            }
            if let Some(worker) = &self.worker
                && matches!(worker.action, Action::ReplayDraft(_))
            {
                worker.stop.store(true, Ordering::Release);
            }
        }
        self.stage_only = !on;
    }

    pub(super) fn can_change(&self, control: LiveControl, block: &str) -> bool {
        let Some(active) = &self.session else {
            return false;
        };
        if !self.stage_editable() {
            return false;
        }
        let targets = self
            .worker
            .as_ref()
            .map_or(&[][..], |worker| worker.targets.as_slice());
        let value = |control: LiveControl| {
            self.pending
                .overlay(targets, control, control.read(&active.current.tone))
        };
        let note = match control {
            LiveControl::Additional(Setting::ModSpeed) => Some(Setting::ModNote),
            LiveControl::Additional(Setting::DelayTime) => Some(Setting::DelayNote),
            _ => None,
        };
        if note.is_some_and(|note| value(LiveControl::Additional(note)) != 0) {
            return false;
        }
        if let LiveControl::Additional(setting) = control
            && setting.model_list().is_some()
        {
            return setting
                .model_list()
                .and_then(|models| models.get(usize::from(control.read(&active.current.tone))))
                .is_some_and(|&id| {
                    podxt::models::required_pack(id)
                        .is_none_or(|mask| active.current.packs.0 & mask != 0)
                });
        }
        let model = match block {
            "amp" => Some(Setting::AmpModel),
            "stomp" => Some(Setting::StompModel),
            "mod" => Some(Setting::ModModel),
            "delay" => Some(Setting::DelayModel),
            "reverb" => Some(Setting::ReverbModel),
            "wah" => Some(Setting::WahModel),
            _ => None,
        };
        model
            .map(LiveControl::Additional)
            .is_none_or(|model| value(model) == model.read(&active.current.tone))
    }

    pub(super) fn stage_editable(&self) -> bool {
        self.session.is_some()
            && !self.needs_get
            && self.queued_undo.is_none()
            && !self.reply_pending.load(Ordering::Acquire)
            && self.admits(Action::Controls)
            && self
                .worker
                .as_ref()
                .is_none_or(|worker| worker.action == Action::Controls)
    }

    /// Queue a local or Live stage value together with its acting widget.
    pub(super) fn queue_stage_target(
        &mut self,
        target: LiveTarget,
        shown: Option<&EditBuffer>,
        ctx: &egui::Context,
        gesture: PodxtGesture,
    ) {
        if !self.stage_editable() {
            return;
        }
        let tap = matches!(gesture, PodxtGesture::Tap(_));
        if !self.pending.targets.contains(&target)
            && let Some(mut change) = self.stage_control_change(target, shown)
            && (!self.stage_only || change.old != change.new)
        {
            change.gesture = self.stage_only.then_some(gesture);
            if self.pending.log.is_none() {
                self.pending.log = Some(ControlBatch::new(self.log_operation()));
            }
            let batch = self.pending.log.as_mut().expect("control log batch");
            if tap {
                batch
                    .operation
                    .podxt_action(PodxtAction::TapTempo, Disposition::Accepted);
            }
            batch.queue(change);
        } else if tap {
            self.command_log(PodxtAction::TapTempo)
                .record(Disposition::Accepted);
        }
        self.pending.set(target);
        ctx.request_repaint();
    }

    fn stage_control_change(
        &self,
        target: LiveTarget,
        shown: Option<&EditBuffer>,
    ) -> Option<ControlChange> {
        let active = self.session.as_ref().expect("stage has a playing buffer");
        let control = target.control();
        let in_flight = self
            .worker
            .as_ref()
            .map_or(&[][..], |worker| worker.targets.as_slice());
        let old = self.pending.overlay(
            in_flight,
            control,
            control.read(shown.unwrap_or(&active.current.tone)),
        );
        let new = match target {
            LiveTarget::Basic(_, Target::Value(value)) => u16::from(value.get()),
            LiveTarget::Additional(_, value) => value,
            _ => return None,
        };
        Some(ControlChange {
            control,
            old,
            new,
            gesture: None,
        })
    }

    /// Retain unsent staged controls as a previous-connection draft before
    /// the automatic reconnect read. If the source cannot be reconstructed,
    /// leave the pending controls untouched and keep the read blocked.
    pub(super) fn preserve_reconnect_staged(&mut self, source: &EditorBuffer) -> bool {
        if !self.has_pending() {
            return true;
        }
        let Some(bytes) = self.stage_payload(&source.tone) else {
            return false;
        };
        let Ok(payload) = TonePayload::from_bytes(bytes) else {
            return false;
        };
        self.drafts.mark_unsynchronized(source.channel, payload);
        self.drafts.end_attachment();
        self.pending.clear(Disposition::Cancelled);
        true
    }

    pub(super) fn stage_payload(&self, dump: &EditBuffer) -> Option<[u8; 160]> {
        let mut payload = *podxt::TonePayload::from_dump(dump).ok()?.as_bytes();
        let in_flight = self
            .worker
            .as_ref()
            .map_or(&[][..], |worker| worker.targets.as_slice());
        for &target in in_flight.iter().chain(&self.pending.targets) {
            let control = target.control();
            let value = match target {
                LiveTarget::Basic(_, Target::Value(value)) => u16::from(value.get()),
                LiveTarget::Additional(_, value) => value,
                _ => continue,
            };
            if let Some(low) = control.low_cc() {
                payload[32 + usize::from(control.cc())] = (value >> 7) as u8;
                payload[32 + usize::from(low)] = (value & 127) as u8;
            } else {
                payload[32 + usize::from(control.cc())] = value as u8;
            }
        }
        Some(payload)
    }

    pub(super) fn has_pending(&self) -> bool {
        !self.pending.targets.is_empty()
    }

    pub(super) fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        device: Option<&detection::DeviceKey>,
        idle: bool,
    ) {
        let ready = idle
            && device.is_some()
            && self.worker.is_none()
            && self.session.is_some()
            && !self.needs_get;
        let help = "Apply staged edits to the playing edit buffer. PODxt Live diagnostics offers storage of the playing tone.";
        if ui
            .add_enabled(
                ready && self.has_pending() && Self::admitted(Action::Send),
                egui::Button::new("Apply to playing tone"),
            )
            .on_hover_text(help)
            .on_disabled_hover_text(help)
            .clicked()
            && let Some(device) = device
        {
            let log = self.staged_command_log(PodxtAction::ApplyStagedEdits);
            self.start_job(
                Action::Send,
                device,
                ui.ctx(),
                None,
                None,
                Some(EditLog::Command(log)),
            );
        }
        if ui
            .add_enabled(
                idle && device.is_some_and(|device| self.can_request_undo(device)),
                egui::Button::new("Restore playing snapshot"),
            )
            .clicked()
            && let Some(device) = device
        {
            self.request_undo(device, ui.ctx());
        }
        if let Some(undo) = &self.queued_undo
            && ui.button("Cancel pending Undo").clicked()
        {
            undo.log
                .operation
                .podxt_action(PodxtAction::CancelLiveUndo, Disposition::Cancelled);
            self.cancel_queued_undo("The pending restore was cancelled.");
        }
        if self.stage_only && self.has_pending() && ui.button("Discard staged edits").clicked() {
            self.staged_command_log(PodxtAction::DiscardStagedEdits)
                .record(Disposition::Cancelled);
            self.discard_staged();
        }
    }

    pub(super) fn shows_read_progress(&self) -> bool {
        self.progress_label().is_some()
    }

    pub(super) fn recalling(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.action.is_selection())
    }

    pub(super) fn progress_label(&self) -> Option<&'static str> {
        self.worker
            .as_ref()
            .and_then(|worker| worker.action.progress_label())
    }

    pub(super) fn status_text(&self) -> Option<&str> {
        if self.queued_undo.is_some() {
            return Some(UNDO_PENDING);
        }
        self.progress_label().or_else(|| {
            self.message.as_ref().map(|result| match result {
                Ok(message) | Err(message) => message.as_str(),
            })
        })
    }

    pub(super) fn status(&self, ui: &mut egui::Ui) {
        if self.queued_undo.is_some() {
            ui.weak(format!("{UNDO_PENDING}…"));
        } else if let Some(label) = self.progress_label() {
            ui.weak(format!("{label}…"));
        } else if let Some(message) = &self.message {
            match message {
                Ok(text) => {
                    ui.weak(text);
                }
                Err(error) => {
                    ui.colored_label(Color32::LIGHT_RED, error);
                }
            }
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
        device: Option<&detection::DeviceKey>,
        read_idle: bool,
    ) {
        ui.separator();
        ui.heading("PODxt Live edit buffer");
        let snapshot = self.session.is_some();
        let idle = device.is_some() && read_idle && self.worker.is_none();
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    idle && self.can_get(),
                    egui::Button::new("Recover edit session"),
                )
                .on_hover_text("Read the playing edit buffer to restore the editor session.")
                .on_disabled_hover_text("Recovery requires an idle connection and no staged edits.")
                .clicked()
            {
                action = Some(Action::Get);
            }
            if snapshot
                && ui
                    .add_enabled(idle, egui::Button::new("End edit session"))
                    .podxt_clicked(PodxtAction::EndEditSession)
            {
                self.detach();
            }
        });
        ui.horizontal_wrapped(|ui| {
            let channel = self.session.as_ref().map(|active| active.current.channel);
            if ui
                .add_enabled(
                    idle && !self.needs_get && channel.is_some(),
                    egui::Button::new("Verify backup for whole-tone resend…"),
                )
                .clicked()
                && let Some(channel) = channel
            {
                let attachment_session = Arc::clone(&self.attachment_session);
                super::super::diagnostics::pick_logged(
                    services,
                    ui.ctx(),
                    PodxtAction::VerifyWholeToneBackup,
                    PickRequest::Folder,
                    move |editor, folder, _, log| {
                        let editor = &mut editor.live.editor;
                        if !Arc::ptr_eq(&editor.attachment_session, &attachment_session)
                            || editor.busy()
                            || editor.needs_get
                            || !editor
                                .session
                                .as_ref()
                                .is_some_and(|active| active.current.channel == channel)
                        {
                            log.record(Disposition::Blocked);
                            return;
                        }
                        editor.whole_tone_backup = None;
                        match podxt::verify_tone_backup(&folder, channel) {
                            Ok(backup) => {
                                log.result(true);
                                editor.message = None;
                                editor.whole_tone_backup = Some(Arc::new(backup));
                            }
                            Err(error) => {
                                log.result(false);
                                editor.message = Some(Err(error));
                            }
                        }
                    },
                );
            }
            let backup = self
                .whole_tone_backup
                .as_ref()
                .filter(|backup| Some(backup.slot()) == channel);
            if let Some(backup) = backup {
                ui.label(format!(
                    "Verified backup · {} · {}",
                    backup.slot().slot_name(),
                    backup.tone_name()
                ));
            }
            let resend = ui
                .add_enabled(
                    idle && backup.is_some()
                        && !self.needs_get
                        && self.pending.targets.is_empty()
                        && Self::admitted(Action::ResendWholeTone),
                    egui::Button::new(Action::ResendWholeTone.label()),
                )
                .on_disabled_hover_text(whole_tone_admission(false).err().unwrap_or(
                    "Get the edit buffer and verify the playing channel's backup first.",
                ));
            if resend.clicked() {
                action = Some(Action::ResendWholeTone);
            }
        });
        if let (Some(action), Some(device)) = (action, device) {
            let log = self.command_log(match action {
                Action::Get => PodxtAction::RecoverEditSession,
                Action::ResendWholeTone => PodxtAction::ResendWholeTone,
                _ => unreachable!("diagnostic editor actions"),
            });
            self.start_job(
                action,
                device,
                ui.ctx(),
                None,
                None,
                Some(EditLog::Command(log)),
            );
        }
        if !snapshot {
            ui.weak("Reading the edit buffer establishes the undo snapshot.");
        }
        if let Some(label) = self.progress_label() {
            ui.label(format!("{label} in progress…"));
        }
        if let Some(message) = &self.message {
            match message {
                Ok(text) => {
                    ui.label(text);
                }
                Err(error) => {
                    ui.colored_label(Color32::LIGHT_RED, error);
                }
            }
        }
        let Some(active) = &self.session else {
            return;
        };
        ui.label(format!(
            "Undo snapshot · {} · {}",
            active.original.channel.label(),
            active.original.tone.name()
        ));
    }
}

#[cfg(test)]
pub(super) mod tests;

impl LiveEditor {
    /// A queued edit may only reuse evidence from the actual read and the
    /// still-offered owner. Missing or stale proof keeps the synchronous path.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn queued_snapshot_generation(
        &self,
        device: &detection::DeviceKey,
    ) -> Option<detection::ordered::ChannelGeneration> {
        let provenance = self.snapshot_provenance.as_ref()?;
        let current = self.direct_current()?;
        let generation = self
            .ordered_ingress
            .as_ref()?
            .ordered
            .channel_generation(&device.attachment)?;
        provenance
            .matches(device, current, Some(&generation))
            .then_some(generation)
    }

    pub(super) fn direct_current(&self) -> Option<&EditorBuffer> {
        self.session
            .as_ref()
            .filter(|_| self.recall_ready())
            .map(|active| &active.current)
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn accept_retained_direct_edit(
        &mut self,
        device: &detection::DeviceKey,
        buffer: EditorBuffer,
        affects_sync: bool,
        generation: detection::ordered::ChannelGeneration,
    ) {
        self.accept_follow_edit(buffer.clone(), affects_sync);
        self.snapshot_provenance = Some(SnapshotProvenance {
            device: device.clone(),
            snapshot: buffer,
            generation: Some(generation),
        });
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn accept_retained_history(
        &mut self,
        device: &detection::DeviceKey,
        buffer: EditorBuffer,
        action: HistoryAction,
        generation: detection::ordered::ChannelGeneration,
    ) {
        self.accept_history(buffer.clone(), action);
        self.snapshot_provenance = Some(SnapshotProvenance {
            device: device.clone(),
            snapshot: buffer,
            generation: Some(generation),
        });
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn history_revision(&self) -> u64 {
        self.drafts.history_revision()
    }

    pub(super) fn record_direct_history(&mut self, after: &EditorBuffer, grouped: bool) {
        if let Some(active) = &self.session {
            self.drafts
                .record_direct(&active.original, &active.current, after, grouped);
        }
    }

    pub(super) fn finish_history_gesture(&mut self) {
        if let Some(active) = &self.session {
            self.drafts.end_gesture(&active.current);
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn direct_undo_targets(
        &self,
        grouped: bool,
    ) -> Option<(EditorBuffer, Option<EditorBuffer>)> {
        let current = self.direct_current()?;
        let gesture = grouped
            .then(|| self.drafts.gesture_start(current))
            .flatten();
        let target = gesture.unwrap_or(current).clone();
        let previous = if gesture.is_some() {
            self.drafts.previous_undo(current)
        } else {
            self.drafts.history_target(current, HistoryAction::Undo)
        }
        .cloned();
        Some((target, previous))
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) fn undo_target_matches(&self, target: &EditorBuffer) -> bool {
        self.direct_current()
            .and_then(|current| self.drafts.history_target(current, HistoryAction::Undo))
            .is_some_and(|actual| {
                actual.packs == target.packs
                    && variax_workbench::podxt_live_actions::restore::same_tone(actual, target)
            })
    }

    pub(super) fn history_available(&self, action: HistoryAction) -> bool {
        self.direct_current()
            .is_some_and(|current| self.drafts.history_target(current, action).is_some())
    }

    pub(super) fn prepare_history(&self, action: HistoryAction) -> Result<Option<Restore>, String> {
        let Some(current) = self.direct_current() else {
            return Ok(None);
        };
        self.drafts
            .history_target(current, action)
            .map(|target| Restore::prepare(current, target))
            .transpose()
    }

    pub(super) fn accept_history(&mut self, buffer: EditorBuffer, action: HistoryAction) {
        if let Some(active) = &self.session {
            self.drafts
                .accept_history(&active.original, &active.current, &buffer, action);
        }
        self.accept_follow(buffer);
    }

    pub(super) fn direct_failed(&mut self, error: String) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.snapshot_provenance = None;
        }
        self.needs_get = true;
        self.message = Some(Err(error));
    }

    #[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
    pub(super) fn submit_direct_edit(
        &self,
        guard: detection::ordered::ChannelGeneration,
        edit: variax_workbench::podxt_live_actions::direct::Transaction,
        amp_defaults: bool,
        operation: &SessionOperation,
    ) -> Result<detection::ordered::RetainedCompletion<EditorBuffer>, String> {
        use detection::ordered::AfterExchange;
        use variax_workbench::hardware_gates::PodxtEditorWrite;
        let pending = Arc::clone(&self.reply_pending);
        PodxtEditorWrite::run(|| {
            self.ordered_ingress
                .as_ref()
                .and_then(|ingress| {
                    ingress.ordered.submit_guarded_retained(
                        guard,
                        PodxtEditorWrite,
                        Some(operation.clone()),
                        move |session, _| {
                            hardware_gates::run_if_unlocked(Gate::OsDiscovery, || {
                                hardware_gates::run_if_unlocked(Gate::CurrentSettingsRead, || {
                                    check_session_admission(|| false, &pending)?;
                                    track_reply(&pending, |outstanding| {
                                        edit.send(session, amp_defaults, outstanding)
                                    })
                                    .map(AfterExchange::Retain)
                                })
                            })
                        },
                    )
                })
                .ok_or_else(|| super::RECONNECTING.into())
        })
    }

    #[cfg(all(not(test), any(target_os = "linux", target_os = "macos")))]
    pub(super) fn send_direct_edit(
        &self,
        device: &detection::DeviceKey,
        edit: variax_workbench::podxt_live_actions::direct::Transaction,
        amp_defaults: bool,
        operation: &SessionOperation,
    ) -> Result<EditorBuffer, String> {
        use detection::ordered::AfterExchange;
        use variax_workbench::hardware_gates::PodxtEditorWrite;

        let pending = Arc::clone(&self.reply_pending);
        PodxtEditorWrite::run(|| {
            self.ordered_ingress
                .as_ref()
                .and_then(|ingress| {
                    ingress.ordered.submit_retained(
                        &device.attachment,
                        PodxtEditorWrite,
                        Some(operation.clone()),
                        Duration::ZERO,
                        || false,
                        move |session, _| {
                            hardware_gates::run_if_unlocked(Gate::OsDiscovery, || {
                                hardware_gates::run_if_unlocked(Gate::CurrentSettingsRead, || {
                                    check_session_admission(|| false, &pending)?;
                                    track_reply(&pending, |outstanding| {
                                        edit.send(session, amp_defaults, outstanding)
                                    })
                                    .map(AfterExchange::Retain)
                                })
                            })
                        },
                    )
                })
                .unwrap_or_else(|| Err(super::RECONNECTING.into()))
        })
    }
}
