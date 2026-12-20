//! Serialize editor sends across attachment-scoped USB sessions.
use super::diagnostics::{
    self, Command, Decision, Dialog, Disposition, EditorAction, LiveStage, Operation, WidgetInput,
};
use super::{
    EditorDocument, FamilyTab, PresetFile, TUNING, VariaxEditor, egui, live_attachment::Attachment,
};
use crate::editor::{
    detection::DeviceKey,
    tabs::{Connection as TabConnection, DeviceTab},
};
use line6_devices::family::variax::{Preset, procedures::Image};
#[cfg(test)]
use std::time::Instant;
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};
use variax_workbench::session_log::LiveSubmitEvent;
use variax_workbench::{
    HistoryAction,
    hardware_gates::{Gate, VARIAX_PRESET_SELECT_LOCKED, run_if_unlocked},
    session_patch::{PatchSelection, SelectionSource, SessionCopies},
    variax_live_buffer::{
        FOLLOW_DRAFT_REPLAY_LOCK_REASON, FOLLOW_DRAFT_REPLAY_LOCKED,
        MANUAL_EDIT_BUFFER_SEND_LOCKED, MANUAL_SEND_LOCK_REASON, Previous,
        librarian_audition_admission, live_edit_admission, tone_only_change,
    },
};

/// Editor commands borrow the current guitar connection. Working-buffer
/// sends return the transmitted image for subsequent differences. A preset
/// selection publishes after the Program Change completes.
pub(super) trait EditBufferDevice: Send + Sync {
    fn send(
        &self,
        attachment: &Attachment,
        model: &PresetFile,
        baseline: Option<&EditBaseline>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Image, String>;

    fn tone(
        &self,
        attachment: &Attachment,
        position: f32,
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String>;

    fn program(
        &self,
        attachment: &Attachment,
        preset: Preset,
        cancel: &Arc<AtomicBool>,
    ) -> Result<ProgramSend, String>;

    fn supports_get(&self, _: &Attachment) -> bool {
        true
    }

    fn get(&self, attachment: &Attachment, cancel: &Arc<AtomicBool>) -> Result<PresetFile, String>;
}

pub(super) struct ProgramSend {
    pub(super) send: Result<(), String>,
    pub(super) release: Result<(), String>,
}

pub(super) enum EditBaseline {
    Sent(Previous),
    Recalled(PresetFile),
}

enum Request {
    Send {
        model: PresetFile,
        baseline: Option<EditBaseline>,
    },
    Tone(f32),
    Program(Preset),
    Get,
}

enum Reply {
    Sent(Box<Image>),
    ToneSent,
    Program(ProgramSend),
    Current(PresetFile),
}

#[derive(Clone)]
struct Model {
    generation: u64,
    position: Option<(usize, usize)>,
    preset: PresetFile,
}

impl Model {
    fn same_location(&self, other: &Self) -> bool {
        self.generation == other.generation && self.position == other.position
    }

    fn same(&self, other: &Self) -> bool {
        self.same_location(other) && self.preset.as_bytes() == other.preset.as_bytes()
    }
}

#[derive(Clone, Copy)]
enum Action {
    Automatic,
    History {
        restore: HistoryAction,
        tone: Option<f32>,
    },
    Tone(f32),
    Select,
    FollowReplay,
    Program(Preset),
    Send,
    Get,
    GetPlayback,
    OpenAudition,
    LibrarianAudition {
        restore: bool,
    },
}

impl Action {
    fn is_control_change(self) -> bool {
        matches!(self, Self::Automatic | Self::Tone(_))
    }

    fn command(self) -> Command {
        match self {
            Self::Automatic | Self::Tone(_) => Command::LiveEditUpdate,
            Self::History { restore, .. } => restore.into(),
            Self::Select | Self::FollowReplay => Command::LoadSlot,
            Self::Program(_) => Command::SelectDevicePreset,
            Self::Send => Command::SendEditBuffer,
            Self::OpenAudition | Self::LibrarianAudition { .. } => Command::AuditionLibraryModel,
            Self::Get | Self::GetPlayback => Command::GetEditBuffer,
        }
    }
}

fn record(trace: &Operation, action: Action, outcome: Disposition) {
    if let Action::LibrarianAudition { restore } = action {
        trace.variax_editor(EditorAction::LibrarianAudition { restore }, outcome);
    }
    if matches!(action, Action::History { .. }) {
        trace.variax_editor(
            EditorAction::CommandResult {
                command: action.command(),
            },
            outcome,
        );
        return;
    }
    trace.variax_editor(
        EditorAction::Command {
            command: action.command(),
            input: WidgetInput::Other,
        },
        outcome,
    );
}

fn dispatch(trace: &Operation, action: Action, stage: LiveStage, outcome: Disposition) {
    trace.variax_editor(
        EditorAction::LiveDispatch {
            command: action.command(),
            stage,
        },
        outcome,
    );
}

pub(super) fn submit_event(trace: &Operation, event: LiveSubmitEvent, disposition: Disposition) {
    trace.variax_editor(EditorAction::LiveSubmit { event }, disposition);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GestureControl {
    Parameter { slot: u32, parameter: u32 },
    TuningShift(usize),
}

impl GestureControl {
    fn from_edit(edit: EditorAction) -> Option<Self> {
        match edit {
            EditorAction::ParameterNumber {
                slot,
                parameter,
                gesture: diagnostics::NumericGesture::Slider | diagnostics::NumericGesture::Dial,
                ..
            } => Some(Self::Parameter { slot, parameter }),
            EditorAction::TuningShift { string, .. } => Some(Self::TuningShift(string)),
            _ => None,
        }
    }
}

struct QueuedEdit {
    gesture: Option<GestureControl>,
    model: Model,
    action: Action,
    trace: Operation,
}

struct Selection {
    position: (usize, usize),
    input: WidgetInput,
    trace: Operation,
    physical: bool,
    reconnect: bool,
}

struct Work {
    trace: Operation,
    action: Action,
    model: Option<Model>,
    selection: Option<Selection>,
    generation: u64,
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<Result<Reply, String>>,
}

#[derive(Default)]
pub(super) struct LiveEdit {
    device: Option<Arc<dyn EditBufferDevice>>,
    attachment: Option<Attachment>,
    generation: u64,
    seen: Option<Model>,
    sent: Option<(Model, Box<Image>)>,
    recalled: Option<(DeviceKey, Model)>,
    selections: VecDeque<Selection>,
    queued: VecDeque<QueuedEdit>,
    worker: Option<Work>,
    pub(super) waiting: bool,
    fetched: Option<(PresetFile, Operation)>,
}

impl LiveEdit {
    pub(super) fn new(_preferences: Option<&std::path::Path>) -> Self {
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            not(test)
        ))]
        {
            let mut state = Self::default();
            state.device = Some(Arc::new(super::procedure_device::EditorDevice::new(
                _preferences,
            )));
            state
        }
        #[cfg(any(
            not(any(target_os = "linux", target_os = "macos", target_os = "windows")),
            test
        ))]
        Self::default()
    }

    #[cfg(test)]
    pub(super) fn has_recalled_baseline(&self) -> bool {
        self.recalled.is_some()
    }

    pub(super) fn busy(&self) -> bool {
        self.worker.is_some()
    }

    pub(super) fn restoring_history(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|work| matches!(work.action, Action::History { .. }))
    }

    pub(super) fn background_send(&self) -> bool {
        self.busy() && !self.shows_operation_progress()
    }

    pub(super) fn shows_operation_progress(&self) -> bool {
        self.worker.as_ref().is_some_and(|work| {
            matches!(
                work.action,
                Action::Send
                    | Action::Get
                    | Action::GetPlayback
                    | Action::OpenAudition
                    | Action::LibrarianAudition { .. }
                    | Action::History { .. }
            )
        })
    }

    pub(super) fn selecting(&self) -> bool {
        !self.selections.is_empty()
            || self.worker.as_ref().is_some_and(|work| {
                work.selection.is_some()
                    || matches!(
                        work.action,
                        Action::OpenAudition | Action::LibrarianAudition { .. }
                    )
            })
    }

    pub(super) fn observe(&mut self, device: Option<&DeviceTab>, attachment: Option<Attachment>) {
        if self.recalled.as_ref().is_some_and(|(key, _)| {
            device.is_none_or(|tab| {
                tab.connection != TabConnection::Present || &tab.device.key != key
            })
        }) {
            self.recalled = None;
        }
        if self.attachment != attachment {
            // Startup Follow can briefly lose verification after the recall.
            // The same still-present attachment retains its recalled preset
            // if no edit or selection was in flight.
            let recalled = self
                .worker
                .is_none()
                .then(|| self.recalled.take())
                .flatten();
            self.stop();
            self.recalled = recalled;
            if let Some((_, trace)) = self.fetched.take() {
                record(&trace, Action::Get, Disposition::Cancelled);
            }
            self.attachment = attachment;
        }
    }

    fn remember_recall(&mut self, model: Option<Model>) {
        self.recalled = self
            .attachment
            .as_ref()
            .zip(model)
            .map(|(attachment, model)| (attachment.key.clone(), model));
    }

    pub(super) fn new_document(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.discard_selections();
        if let Some(work) = &self.worker {
            work.cancel.store(true, Ordering::Relaxed);
        }
        self.seen = None;
        self.discard_queue();
        self.sent = None;
        self.recalled = None;
    }

    fn discard_selections(&mut self) {
        for selection in self.selections.drain(..) {
            selection.trace.variax_editor(
                EditorAction::Selection {
                    old: None,
                    new: selection.position.into(),
                    input: selection.input,
                },
                Disposition::Cancelled,
            );
        }
    }

    pub(super) fn stop(&mut self) {
        self.discard_selections();
        self.seen = None;
        self.discard_queue();
        self.sent = None;
        self.recalled = None;
        if let Some(work) = &self.worker {
            work.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn permits(&self, action: Action) -> bool {
        match action {
            Action::Automatic | Action::History { .. } | Action::Tone(_) | Action::Select => {
                live_edit_admission().is_ok()
            }
            Action::FollowReplay => !FOLLOW_DRAFT_REPLAY_LOCKED,
            Action::Program(_) => !VARIAX_PRESET_SELECT_LOCKED,
            Action::Send => !MANUAL_EDIT_BUFFER_SEND_LOCKED,
            Action::OpenAudition | Action::LibrarianAudition { .. } => {
                librarian_audition_admission().is_ok()
            }
            Action::Get => true,
            Action::GetPlayback => {
                !variax_workbench::variax_live_buffer::GET_EDIT_BUFFER_PLAYBACK_LOCKED
            }
        }
    }

    fn ready(&self, action: Action) -> bool {
        self.permits(action)
            && self
                .device
                .as_ref()
                .zip(self.attachment.as_ref())
                .is_some_and(|(device, attachment)| {
                    !matches!(action, Action::Get) || device.supports_get(attachment)
                })
    }

    fn stage(
        &mut self,
        model: Model,
        action: Action,
        trace: Operation,
        gesture: Option<GestureControl>,
    ) {
        self.seen = Some(model.clone());
        dispatch(&trace, action, LiveStage::Queue, Disposition::Queued);
        // Only replace pending samples of one continuous control. Discrete
        // edits and the pickup enable/disable pair keep their order.
        if gesture.is_some()
            && self.queued.back().is_some_and(|pending| {
                pending.gesture == gesture && pending.model.same_location(&model)
            })
        {
            let pending = self.queued.pop_back().expect("matching gesture");
            dispatch(
                &pending.trace,
                pending.action,
                LiveStage::Coalesce,
                Disposition::Coalesced,
            );
        }
        self.queued.push_back(QueuedEdit {
            gesture,
            model,
            action,
            trace,
        });
    }

    fn discard_queue(&mut self) {
        for queued in self.queued.drain(..) {
            dispatch(
                &queued.trace,
                queued.action,
                LiveStage::Supersede,
                Disposition::Cancelled,
            );
        }
    }

    fn start(
        &mut self,
        action: Action,
        model: Option<Model>,
        selection: Option<Selection>,
        trace: Operation,
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
        follow: &super::follow::Follow,
    ) -> Result<(), String> {
        if self.busy() || !self.ready(action) {
            return Err("The Variax edit buffer is unavailable.".into());
        }
        let device = Arc::clone(self.device.as_ref().expect("verified adapter"));
        let attachment = self.attachment.clone().expect("verified attachment");
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
        let attachment = Attachment {
            held: follow.held(&attachment),
            command_trace: Some(trace.clone()),
            ..attachment
        };
        let request = match action {
            Action::Get => Request::Get,
            Action::Tone(position)
            | Action::History {
                tone: Some(position),
                ..
            } => Request::Tone(position),
            Action::Program(preset) => Request::Program(preset),
            _ => {
                let target = model.as_ref().ok_or("Select a Variax model first.")?;
                let baseline = if matches!(action, Action::Automatic | Action::History { .. }) {
                    self.sent
                        .as_ref()
                        .filter(|(before, _)| before.same_location(target))
                        .map(|(before, image)| {
                            EditBaseline::Sent(Previous::new(
                                image.clone(),
                                &before.preset,
                                &target.preset,
                            ))
                        })
                        .or_else(|| {
                            self.recalled
                                .as_ref()
                                .filter(|(key, before)| {
                                    key == &attachment.key && before.same_location(target)
                                })
                                .map(|(_, before)| EditBaseline::Recalled(before.preset.clone()))
                        })
                } else {
                    None
                };
                Request::Send {
                    model: target.preset.clone(),
                    baseline,
                }
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let gate = match action {
            Action::Get => Gate::CurrentSettingsRead,
            _ => Gate::EditBufferWrite,
        };
        dispatch(&trace, action, LiveStage::Dispatch, Disposition::Accepted);
        let worker_trace = trace.clone();
        let thread = std::thread::Builder::new()
            .name("variax-edit-buffer".into())
            .spawn(move || {
                worker_trace.observe_device(|| {
                    run_if_unlocked(gate, || {
                        if worker_cancel.load(Ordering::Relaxed) {
                            return Err("Edit-buffer operation cancelled.".into());
                        }
                        match request {
                            Request::Send { model, baseline } => device
                                .send(&attachment, &model, baseline.as_ref(), &worker_cancel)
                                .map(|image| Reply::Sent(Box::new(image))),
                            Request::Tone(position) => device
                                .tone(&attachment, position, &worker_cancel)
                                .map(|()| Reply::ToneSent),
                            Request::Program(preset) => device
                                .program(&attachment, preset, &worker_cancel)
                                .map(Reply::Program),
                            Request::Get => {
                                device.get(&attachment, &worker_cancel).map(Reply::Current)
                            }
                        }
                    })
                })
            })
            .map_err(|error| format!("Could not start the Variax edit-buffer worker: {error}"))?;
        self.worker = Some(Work {
            trace,
            action,
            model,
            selection,
            generation: self.generation,
            cancel,
            thread,
        });
        Ok(())
    }
}

impl Drop for LiveEdit {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            crate::editor::worker_release::defer(worker.thread);
        }
    }
}

impl VariaxEditor {
    fn live_model(&self) -> Option<Model> {
        let document = self.document.as_ref()?;
        let preset = document
            .selected_preset()?
            .is_legacy_electric()
            .then(|| document.preset().clone())?;
        Some(Model {
            generation: self.live_edit.generation,
            position: document.selection(),
            preset,
        })
    }

    pub(super) fn live_selection_followed(&mut self) {
        self.live_edit.seen = self.live_model();
        self.live_edit.discard_queue();
        self.live_edit.sent = None;
        self.live_edit.recalled = None;
    }

    pub(super) fn live_refresh_recalled(&mut self, key: &DeviceKey) {
        if self
            .live_edit
            .attachment
            .as_ref()
            .is_some_and(|attachment| &attachment.key == key)
        {
            self.live_edit.remember_recall(self.live_model());
        }
    }

    /// Start a sound-first restore if the selected model changes.
    pub(super) fn restore_live_history(
        &mut self,
        restore: HistoryAction,
        trace: &Operation,
    ) -> bool {
        if self.live_edit.attachment.is_none()
            || self.live_edit.device.is_none()
            || self.has_historical_guitar_library()
        {
            return false;
        }
        let document = self.document.as_ref().expect("checked history document");
        let Some(before) = self.live_model() else {
            return false;
        };
        let Some((position, after)) = document.restore_target(restore, true) else {
            return false;
        };
        if !after.is_legacy_electric() || before.preset.as_bytes() == after.as_bytes() {
            return false;
        }
        let action = Action::History {
            restore,
            tone: tone_only_change(&before.preset, after),
        };
        if position == before.position && before.preset.same_except_disabled_tuning_values(after) {
            dispatch(trace, action, LiveStage::Admission, Disposition::NoOp);
            return false;
        }
        if !self.live_edit.ready(action)
            || !self.edit_buffer_available()
            || self.live_edit.selecting()
            || !self.live_edit.queued.is_empty()
            || self.follow_selection_pending()
            || self.opening_file
        {
            record(trace, action, Disposition::Blocked);
            self.status = "The guitar working buffer is unavailable. History was kept.".into();
            return true;
        }
        let model = Model {
            position,
            preset: after.clone(),
            ..before
        };
        self.start_edit_buffer_with(action, Some(model), trace.clone());
        true
    }

    pub(super) fn live_control_changed(&mut self, edit: EditorAction, trace: &Operation) {
        let tuning_values = matches!(
            edit,
            EditorAction::TuningShift { .. }
                | EditorAction::TuningShifts { .. }
                | EditorAction::ResetDetune { .. }
                | EditorAction::ParameterNumber { slot: TUNING, .. }
                | EditorAction::Decision {
                    dialog: Dialog::TuningPresets,
                    decision: Decision::Load,
                    ..
                }
        );
        // #459: the Enable control gates automatic tuning-value sends.
        if tuning_values
            && self
                .document
                .as_ref()
                .and_then(|document| document.selected_preset())
                .and_then(PresetFile::disabled_alternate_tuning)
                .is_some()
        {
            dispatch(
                trace,
                Action::Automatic,
                LiveStage::Admission,
                Disposition::NoOp,
            );
            return;
        }
        let action = match edit {
            _ if tuning_values => Action::Automatic,
            EditorAction::ParameterNumber {
                slot: super::WIRING,
                parameter: 0x200004,
                new,
                ..
            } => Action::Tone(new),
            EditorAction::Model { .. }
            | EditorAction::ModelEnabled { .. }
            | EditorAction::ParameterSwitch { .. }
            | EditorAction::ParameterInteger { .. }
            | EditorAction::ParameterNumber { .. }
            | EditorAction::Decision {
                dialog: Dialog::PickupPositions,
                decision: Decision::Confirm,
                ..
            }
            | EditorAction::AutoSelectControls { .. } => Action::Automatic,
            _ => return,
        };
        let refusal = if self.live_edit.attachment.is_none() {
            Some((
                LiveSubmitEvent::NoVerifiedAttachment,
                "No verified guitar is connected.",
            ))
        } else if self.live_edit.device.is_none() {
            Some((
                LiveSubmitEvent::AdapterUnavailable,
                "Live guitar editing is unavailable on this connection.",
            ))
        } else if !self.live_edit.permits(action) {
            Some((
                LiveSubmitEvent::GateClosed,
                "Live guitar editing is closed.",
            ))
        } else if self.has_historical_guitar_library() {
            Some((
                LiveSubmitEvent::HistoricalLibrary,
                "This guitar library belongs to a previous connection.",
            ))
        } else {
            None
        };
        if let Some((reason, message)) = refusal {
            self.local_edit(action, trace, reason, message);
            return;
        }
        let Some(model) = self.live_model() else {
            self.local_edit(
                action,
                trace,
                LiveSubmitEvent::NoPlayableModel,
                "No playable guitar model is selected.",
            );
            return;
        };
        // Disabling the only active pickup first enables the other one.
        // Workbench sends both parameter changes in that order.
        if let EditorAction::ModelEnabled {
            slot, new: false, ..
        } = edit
            && let Some(other) = match slot {
                super::PICKUP1 => Some(super::PICKUP2),
                super::PICKUP2 => Some(super::PICKUP1),
                _ => None,
            }
            && self.live_edit.seen.as_ref().is_some_and(|before| {
                before.same_location(&model)
                    && before
                        .preset
                        .model(other)
                        .is_some_and(|pickup| !pickup.enabled)
            })
        {
            let mut both = model.clone();
            if both.preset.set_enabled(slot, true).is_ok() {
                self.live_edit.stage(both, action, trace.clone(), None);
            }
        }
        self.live_edit.stage(
            model,
            action,
            trace.clone(),
            GestureControl::from_edit(edit),
        );
        self.dispatch_live_control();
    }

    fn local_edit(
        &mut self,
        action: Action,
        trace: &Operation,
        reason: LiveSubmitEvent,
        message: &str,
    ) {
        dispatch(trace, action, LiveStage::Admission, Disposition::Blocked);
        submit_event(trace, reason, Disposition::Blocked);
        self.status = format!("Edited locally. {message}");
    }

    // Local navigation does not establish the library as the attached guitar's
    // current baseline and does not send a device operation.
    pub(super) fn follow_retained_selection(
        &mut self,
        position: (usize, usize),
    ) -> Result<(), String> {
        let selection = Selection {
            position,
            input: WidgetInput::Other,
            trace: diagnostics::begin(),
            physical: true,
            reconnect: false,
        };
        self.apply_selection(&selection)
    }

    pub(super) fn follow_physical_selection(
        &mut self,
        position: (usize, usize),
    ) -> Result<(), String> {
        if self
            .document
            .as_ref()
            .is_some_and(|document| document.has_unassigned_working_buffer() && document.is_dirty())
        {
            self.pend(super::GuitarPending::Follow(position));
            return Ok(());
        }
        // Workbench's OnMIDIPatchChange enters SetCurrentPatch and asks
        // about the active standalone patch before adopting a device slot.
        match variax_workbench::session_patch::follow_physical_selection_decision(
            self.parked_follow_library().is_some(),
            self.ask_save_needed(),
            FOLLOW_DRAFT_REPLAY_LOCKED,
        ) {
            variax_workbench::session_patch::FollowSelectionDecision::AskSave => {
                self.pend(super::GuitarPending::Follow(position));
                return Ok(());
            }
            variax_workbench::session_patch::FollowSelectionDecision::RestoreLibrary => {
                self.restore_parked_library();
            }
            variax_workbench::session_patch::FollowSelectionDecision::Resume => {}
        }
        self.resume_follow_selection(position)
    }

    pub(super) fn continue_follow_selection(&mut self, position: (usize, usize)) {
        let parked = self.parked_follow_library().is_some();
        if parked {
            self.restore_parked_library();
        }
        if (parked
            || self
                .document
                .as_ref()
                .is_some_and(|document| document.has_unassigned_working_buffer()))
            && let Err(error) = self.resume_follow_selection(position)
        {
            self.error = Some(error);
        }
    }

    pub(super) fn cancel_follow_selection(&mut self, position: (usize, usize)) {
        let selection = Selection {
            position,
            input: WidgetInput::Other,
            trace: diagnostics::begin(),
            physical: true,
            reconnect: false,
        };
        self.record_selection(&selection, Disposition::Cancelled);
        if (self.parked_follow_library().is_some()
            || self
                .document
                .as_ref()
                .is_some_and(|document| document.has_unassigned_working_buffer()))
            && self.live_edit.ready(Action::FollowReplay)
        {
            // AskSave cancellation sends the retained working buffer after
            // the guitar has already moved. Leave the open document selected.
            let save_error = self.error.take();
            self.start_edit_buffer_with(Action::FollowReplay, self.live_model(), selection.trace);
            if let Some(save_error) = save_error {
                self.error = Some(match self.error.take() {
                    Some(replay_error) => format!("{save_error} {replay_error}"),
                    None => save_error,
                });
            }
        }
    }

    fn resume_follow_selection(&mut self, position: (usize, usize)) -> Result<(), String> {
        let selection = Selection {
            position,
            input: WidgetInput::Other,
            trace: diagnostics::begin(),
            physical: true,
            reconnect: false,
        };
        self.live_edit.discard_queue();
        if self.selection_target(position, true).is_some()
            && self.live_edit.ready(Action::FollowReplay)
        {
            self.live_edit.selections.push_back(selection);
            self.start_next_selection();
        } else {
            if FOLLOW_DRAFT_REPLAY_LOCKED
                && self.has_current_guitar_library()
                && self
                    .document
                    .as_ref()
                    .is_some_and(|document| document.slot_is_unsent(position.0, position.1))
            {
                record(&selection.trace, Action::Select, Disposition::Blocked);
                self.status = FOLLOW_DRAFT_REPLAY_LOCK_REASON.into();
            }
            self.apply_selection(&selection)?;
            if self.has_current_guitar_library()
                && self
                    .document
                    .as_ref()
                    .is_some_and(|document| !document.slot_is_unsent(position.0, position.1))
            {
                self.live_edit.remember_recall(self.live_model());
            }
        }
        Ok(())
    }

    /// Returns true when the UI must wait for a device result before selecting.
    pub(super) fn live_select_explicit(
        &mut self,
        position: (usize, usize),
        input: WidgetInput,
        trace: Operation,
    ) -> bool {
        let action = self
            .selection_target(position, false)
            .map(|(action, _)| action);
        let admitted = action.filter(|action| self.live_edit.ready(*action));
        if admitted.is_none() && !self.live_edit.selecting() {
            if let Some(action) = action {
                record(&trace, action, Disposition::Blocked);
            }
            return false;
        }
        let selection = Selection {
            position,
            input,
            trace,
            physical: false,
            reconnect: false,
        };
        if !self.edit_buffer_available() {
            self.record_selection(&selection, Disposition::Blocked);
            self.status = "Guitar is busy. The current preset was kept.".into();
            return true;
        }
        if let Some(action) = admitted {
            dispatch(
                &selection.trace,
                action,
                LiveStage::Queue,
                Disposition::Queued,
            );
        }
        self.live_edit.discard_queue();
        self.live_edit.selections.push_back(selection);
        self.start_next_selection();
        true
    }

    /// The same-guitar identity is verified, but its library is not rebound
    /// until this selection and the route's checked release both succeed.
    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    pub(super) fn start_reconnect_selection(
        &mut self,
        preset: Preset,
        dirty: bool,
        trace: Operation,
    ) -> Result<(), String> {
        if self.live_edit.busy() || self.live_edit.selecting() || !self.edit_buffer_available() {
            return Err("The guitar is busy; the offline selection was kept.".into());
        }
        let position = (usize::from(preset.bank()), usize::from(preset.slot()));
        let document = self
            .document
            .as_ref()
            .ok_or("The editor has no selected model.")?;
        let model = document
            .modified_copy(position)
            .or_else(|| document.banks()?.get(position.0)?.presets().get(position.1))
            .filter(|model| model.is_legacy_electric())
            .ok_or("The offline selection is unavailable.")?;
        let model = Model {
            generation: self.live_edit.generation,
            position: Some(position),
            preset: model.clone(),
        };
        let action = if dirty {
            Action::Select
        } else {
            Action::Program(preset)
        };
        let selection = Selection {
            position,
            input: WidgetInput::Other,
            trace: trace.clone(),
            physical: false,
            reconnect: true,
        };
        self.live_edit.start(
            action,
            Some(model),
            Some(selection),
            trace,
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
            &self.follow,
        )?;
        self.status = "Switching guitar preset…".into();
        Ok(())
    }

    fn selection_target(
        &self,
        (bank, slot): (usize, usize),
        physical: bool,
    ) -> Option<(Action, Model)> {
        if self.has_historical_guitar_library() || (physical && !self.has_current_guitar_library())
        {
            return None;
        }
        let document = self.document.as_ref()?;
        let position = (bank, slot);
        let sync = document.slot_sync(position);
        let source = if physical {
            SelectionSource::Hardware
        } else {
            SelectionSource::Editor
        };
        let action = match sync.selection(source) {
            PatchSelection::Follow => return None,
            PatchSelection::EditBuffer if physical => Action::FollowReplay,
            PatchSelection::ProgramChange if self.has_current_guitar_library() => Action::Program(
                Preset::new(u8::try_from(bank).ok()?, u8::try_from(slot).ok()?)?,
            ),
            PatchSelection::ProgramChange | PatchSelection::EditBuffer => Action::Select,
        };
        let preset = document
            .modified_copy(position)
            .or_else(|| document.banks()?.get(bank)?.presets().get(slot))?;
        if !preset.is_legacy_electric() {
            return None;
        }
        Some((
            action,
            Model {
                generation: self.live_edit.generation,
                position: Some((bank, slot)),
                preset: preset.clone(),
            },
        ))
    }

    fn start_next_selection(&mut self) {
        if self.live_edit.busy() || !self.edit_buffer_available() || self.opening_file {
            return;
        }
        let Some(selection) = self.live_edit.selections.pop_front() else {
            return;
        };
        let Some((action, model)) = self
            .selection_target(selection.position, selection.physical)
            .filter(|(action, _)| self.live_edit.ready(*action))
        else {
            match self.apply_selection(&selection) {
                Ok(()) => {
                    if !selection.physical {
                        self.status = "Preset selected offline.".into();
                        self.error = None;
                    }
                }
                Err(error) => {
                    self.record_selection(&selection, Disposition::Failed);
                    self.selection_failed(error);
                }
            }
            return;
        };
        let trace = selection.trace.clone();
        match self.live_edit.start(
            action,
            Some(model),
            Some(selection),
            trace.clone(),
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
            &self.follow,
        ) {
            Ok(()) => {
                self.error = None;
                self.status = "Switching guitar preset…".into();
            }
            Err(error) => {
                record(&trace, action, Disposition::Failed);
                self.selection_failed(error);
            }
        }
    }

    fn record_selection(&self, selection: &Selection, disposition: Disposition) {
        selection.trace.variax_editor(
            EditorAction::Selection {
                old: self
                    .document
                    .as_ref()
                    .and_then(|document| document.selection())
                    .map(Into::into),
                new: selection.position.into(),
                input: selection.input,
            },
            disposition,
        );
    }

    fn apply_selection(&mut self, selection: &Selection) -> Result<(), String> {
        let previous = self
            .document
            .as_ref()
            .and_then(|document| document.selection());
        let (bank, slot) = selection.position;
        self.document
            .as_mut()
            .ok_or("The guitar library was closed.")?
            .select(bank, slot)?;
        if selection.physical
            && self.connected_library_attachment().is_some()
            && self.has_current_guitar_library()
        {
            self.reconnect
                .remember_program(Preset::new(bank as u8, slot as u8));
        }
        selection.trace.variax_editor(
            EditorAction::Selection {
                old: previous.map(Into::into),
                new: selection.position.into(),
                input: selection.input,
            },
            Disposition::Applied,
        );
        self.drag_origin = None;
        self.clear_text_drafts();
        self.live_selection_followed();
        Ok(())
    }

    fn selection_failed(&mut self, error: String) {
        self.live_edit.sent = None;
        self.live_edit.recalled = None;
        self.status = "Guitar preset switch failed. The editor kept its current preset.".into();
        self.error = Some(error);
    }

    pub(super) fn live_paste_completed(&mut self) {
        // Copy/Paste changes the library locally. The next explicit edit or
        // model selection can send again from an unknown buffer baseline.
        self.live_edit.stop();
        self.live_edit.seen = self.live_model();
    }

    fn edit_buffer_available(&self) -> bool {
        !self.device_sync.stopped_after_store()
            && !self.is_reading()
            && !self.follow.disconnected()
            && !self.blocking_prompt()
    }

    fn has_edit_buffer_model(&self) -> bool {
        !self.has_historical_guitar_library()
            && self
                .document
                .as_ref()
                .and_then(|doc| doc.selected_preset())
                .is_some_and(PresetFile::is_legacy_electric)
    }

    pub(super) fn edit_buffer_actions(&mut self, ui: &mut egui::Ui) {
        let available = self.edit_buffer_available() && !self.live_edit.shows_operation_progress();
        let send = ui
            .add_enabled(
                available && self.has_edit_buffer_model() && self.live_edit.ready(Action::Send),
                egui::Button::new("Send Edit Buffer"),
            )
            .on_disabled_hover_text(if MANUAL_EDIT_BUFFER_SEND_LOCKED {
                MANUAL_SEND_LOCK_REASON
            } else {
                "The Variax edit buffer is unavailable."
            });
        #[cfg(test)]
        self.slot_file_buttons.insert("send-edit-buffer", send.rect);
        if let Some(input) = variax_workbench::ui::interaction::button_input(&send) {
            let trace = diagnostics::action(
                EditorAction::Command {
                    command: Command::SendEditBuffer,
                    input,
                },
                Disposition::Accepted,
            );
            if self.wait_for_live_send() {
                record(&trace, Action::Send, Disposition::Blocked);
            } else {
                self.start_edit_buffer_with(Action::Send, self.live_model(), trace);
            }
            ui.close();
        }
        let read = ui
            .add_enabled(
                available && self.live_edit.ready(Action::Get),
                egui::Button::new("Read current model from guitar…"),
            )
            .on_hover_text("Read the guitar’s working buffer (Get Edit Buffer in Workbench 1.75). Opens an editable model. Use Save As to write a file.");
        #[cfg(test)]
        self.slot_file_buttons.insert("get-edit-buffer", read.rect);
        if let Some(input) = variax_workbench::ui::interaction::button_input(&read) {
            let trace = diagnostics::action(
                EditorAction::Command {
                    command: Command::GetEditBuffer,
                    input,
                },
                Disposition::Accepted,
            );
            if self.wait_for_live_send() {
                record(&trace, Action::Get, Disposition::Blocked);
            } else {
                self.read_edit_buffer(trace);
            }
            ui.close();
        }
    }

    #[cfg(test)]
    pub(super) fn get_edit_buffer(&mut self) {
        self.read_edit_buffer(diagnostics::begin());
    }

    pub(super) fn try_open_audition(
        &mut self,
        document: &EditorDocument,
        trace: &Operation,
    ) -> Option<Disposition> {
        if document.banks().is_some()
            || self.live_edit.attachment.is_none()
            || !self.live_edit.permits(Action::OpenAudition)
        {
            return None;
        }
        let preset = document
            .selected_preset()
            .filter(|preset| preset.is_legacy_electric())?;
        let preset = preset.clone();
        Some(self.start_audition(Action::OpenAudition, preset, trace))
    }

    pub(super) fn restore_declined_open(&mut self, trace: &Operation) {
        let preset = self
            .document
            .as_ref()
            .and_then(EditorDocument::selected_preset);
        let retained = variax_workbench::variax_live_buffer::librarian_restore_target(
            variax_workbench::variax_live_buffer::LibrarianRestoreState::Pending,
            preset,
            |preset| preset.is_legacy_electric(),
        );
        self.try_librarian_audition(retained.cloned(), trace, true);
    }

    /// Admit a Librarian selection only after the optional working-buffer send.
    pub(super) fn try_librarian_audition(
        &mut self,
        preset: Option<PresetFile>,
        trace: &Operation,
        restore: bool,
    ) -> Option<Disposition> {
        let preset = preset.filter(PresetFile::is_legacy_electric)?;
        let action = Action::LibrarianAudition { restore };
        if !self.live_edit.ready(action) {
            if self.live_edit.attachment.is_some() {
                record(trace, action, Disposition::Blocked);
                if !self.live_edit.permits(action) {
                    self.status =
                        variax_workbench::variax_live_buffer::LIBRARIAN_AUDITION_LOCK_REASON.into();
                }
            }
            return None;
        }
        Some(self.start_audition(action, preset, trace))
    }

    fn start_audition(
        &mut self,
        action: Action,
        preset: PresetFile,
        trace: &Operation,
    ) -> Disposition {
        if !self.edit_buffer_available() || self.live_edit.busy() {
            record(trace, action, Disposition::Blocked);
            if matches!(action, Action::OpenAudition) {
                self.error =
                    Some("The Variax working buffer is busy. The file was not opened.".into());
            }
            return Disposition::Blocked;
        }
        let model = Model {
            generation: self.live_edit.generation,
            position: None,
            preset,
        };
        self.live_edit.discard_queue();
        match self.live_edit.start(
            action,
            Some(model),
            None,
            trace.clone(),
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
            &self.follow,
        ) {
            Ok(()) => {
                self.status = if matches!(action, Action::LibrarianAudition { restore: true }) {
                    "Restoring the retained guitar working buffer…"
                } else {
                    "Loading model into the guitar working buffer…"
                }
                .into();
                Disposition::Queued
            }
            Err(error) => {
                record(trace, action, Disposition::Failed);
                self.error = Some(error);
                Disposition::Failed
            }
        }
    }

    fn read_edit_buffer(&mut self, trace: Operation) {
        if !self.device_sync.stopped_after_store()
            && !self.is_reading()
            && !self.follow.disconnected()
        {
            self.start_edit_buffer_with(Action::Get, self.live_model(), trace);
        } else {
            record(&trace, Action::Get, Disposition::Blocked);
        }
    }

    pub(super) fn accept_get_edit_buffer(&mut self) {
        let Some((preset, trace)) = self.live_edit.fetched.take() else {
            return;
        };
        record(&trace, Action::Get, Disposition::Applied);
        self.adopt_opened_document(
            super::EditorDocument::from_preset(preset, "Guitar working buffer".into()),
            None,
        );
        let model = self.live_model();
        self.live_edit.seen = model.clone();
        self.live_edit.sent = None;
        self.live_edit.recalled = None;
        self.status = "Read the guitar working buffer.".into();
        if self.live_edit.ready(Action::GetPlayback) {
            self.start_edit_buffer_with(Action::GetPlayback, model, trace);
        }
    }

    pub(super) fn cancel_get_edit_buffer(&mut self) {
        if let Some((_, trace)) = self.live_edit.fetched.take() {
            record(&trace, Action::Get, Disposition::Cancelled);
            if self.live_edit.ready(Action::GetPlayback) {
                self.start_edit_buffer_with(Action::GetPlayback, self.live_model(), trace);
            }
        }
    }

    fn start_edit_buffer_with(&mut self, action: Action, model: Option<Model>, trace: Operation) {
        if !matches!(action, Action::Get) && self.has_historical_guitar_library() {
            record(&trace, action, Disposition::Blocked);
            return;
        }
        if matches!(action, Action::Send | Action::GetPlayback) {
            self.live_edit.seen = model.clone();
        }
        match self.live_edit.start(
            action,
            model,
            None,
            trace.clone(),
            #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
            &self.follow,
        ) {
            Ok(()) => {
                self.error = None;
                if !action.is_control_change() {
                    self.status = match action {
                        Action::Get => "Reading guitar working buffer…",
                        _ => "Updating guitar working buffer…",
                    }
                    .into();
                }
            }
            Err(error) => {
                record(&trace, action, Disposition::Failed);
                self.live_edit_failed(action, error);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn hold_fake_edit(&mut self) -> std::sync::mpsc::Sender<()> {
        self.hold_fake_send(Action::Send)
    }

    #[cfg(test)]
    pub(super) fn hold_fake_live_send(&mut self) -> std::sync::mpsc::Sender<()> {
        self.hold_fake_send(Action::Automatic)
    }

    #[cfg(test)]
    fn hold_fake_send(&mut self, action: Action) -> std::sync::mpsc::Sender<()> {
        let (finish, wait) = std::sync::mpsc::channel();
        self.live_edit.worker = Some(Work {
            trace: diagnostics::begin(),
            action,
            model: self.live_model(),
            selection: None,
            generation: self.live_edit.generation,
            cancel: Arc::new(AtomicBool::new(false)),
            thread: std::thread::spawn(move || {
                let _ = wait.recv();
                Ok(Reply::Sent(Box::new(
                    [0; line6_devices::family::variax::procedures::PROGRAM_BYTES],
                )))
            }),
        });
        finish
    }

    pub(super) fn poll_edit_buffer(&mut self, ctx: &egui::Context) {
        self.advance_edit_buffer();
        if !self.live_edit.background_send() {
            self.live_edit.waiting = false;
        }
        if self.live_edit.busy() || self.live_edit.selecting() {
            ctx.request_repaint_after(Duration::from_millis(10));
        }
    }

    fn advance_edit_buffer(&mut self) {
        if self.follow.disconnected() {
            self.live_edit.stop();
        }
        if self
            .live_edit
            .worker
            .as_ref()
            .is_some_and(|work| work.thread.is_finished())
        {
            self.finish_edit_buffer();
            if self.live_edit.selecting() {
                return;
            }
        }
        self.start_next_selection();
        self.dispatch_live_control();
    }

    pub(super) fn follow_selection_pending(&self) -> bool {
        let parked = self.parked_follow_library();
        let standalone = parked.is_some() && !FOLLOW_DRAFT_REPLAY_LOCKED;
        parked
            .or(self.document.as_ref())
            .is_some_and(|document| self.follow.pending_selection(document, standalone))
    }

    fn dispatch_live_control(&mut self) {
        if self.live_edit.selecting()
            || self.live_edit.busy()
            || !self.edit_buffer_available()
            || self.opening_file
        {
            return;
        }
        if self.follow_selection_pending() {
            if !self.live_edit.queued.is_empty() {
                self.status = "Edited locally. The guitar selector is changing presets.".into();
                for queued in &self.live_edit.queued {
                    submit_event(
                        &queued.trace,
                        LiveSubmitEvent::PhysicalSelectionPending,
                        Disposition::Blocked,
                    );
                }
                self.live_edit.discard_queue();
            }
            return;
        }
        if let Some(QueuedEdit {
            model,
            action,
            trace,
            ..
        }) = self.live_edit.queued.pop_front()
        {
            self.start_edit_buffer_with(action, Some(model), trace);
        }
    }

    fn live_edit_failed(&mut self, action: Action, error: String) {
        self.live_edit.stop();
        if action.is_control_change() {
            self.status = "Guitar edit kept locally.".into();
        } else if matches!(action, Action::History { .. }) {
            self.status = "Guitar history restore failed. The editor kept its changes.".into();
        }
        self.error = Some(error);
    }

    fn finish_edit_buffer(&mut self) {
        let work = self
            .live_edit
            .worker
            .take()
            .expect("finished edit-buffer worker");
        let result = work
            .thread
            .join()
            .unwrap_or_else(|_| Err("The Variax edit-buffer worker stopped unexpectedly.".into()));
        if work.cancel.load(Ordering::Relaxed) || work.generation != self.live_edit.generation {
            if let Some(selection) = &work.selection {
                if selection.reconnect {
                    self.reconnect
                        .finish_send(Err("Guitar reconnect send was cancelled.".into()));
                }
                self.record_selection(selection, Disposition::Cancelled);
            }
            record(
                &work.trace,
                work.action,
                if result.is_err() {
                    Disposition::Failed
                } else {
                    Disposition::Cancelled
                },
            );
            self.status = match work.action {
                Action::Get => "Guitar working-buffer read stopped.",
                _ => "Guitar operation stopped. The active model could not be confirmed.",
            }
            .into();
            self.error = result.err();
            if matches!(work.action, Action::OpenAudition) {
                self.auditioned_open = None;
                work.trace.variax_editor(
                    EditorAction::CommandResult {
                        command: Command::OpenFile,
                    },
                    Disposition::Cancelled,
                );
            }
            if matches!(work.action, Action::LibrarianAudition { restore: false }) {
                self.cancel_browser_load();
            }
            return;
        }
        if let Some(selection) = work.selection {
            let (result, release) = match result {
                Ok(Reply::Program(program)) => (program.send.map(|()| None), program.release),
                Ok(Reply::Sent(image)) => (Ok(Some(image)), Ok(())),
                Ok(Reply::Current(..) | Reply::ToneSent) => {
                    (Err("Unexpected Variax selection result.".into()), Ok(()))
                }
                Err(error) => (Err(error), Ok(())),
            };
            if selection.reconnect
                && let Err(error) = &release
            {
                self.reconnect.finish_send(Err(error.clone()));
                self.record_selection(&selection, Disposition::Failed);
                record(&work.trace, work.action, Disposition::Failed);
                self.selection_failed(error.clone());
                self.live_edit.stop();
                return;
            }
            if selection.physical && result.is_ok() && self.follow.has_unconsumed_program() {
                self.record_selection(&selection, Disposition::Cancelled);
                record(&work.trace, work.action, Disposition::Cancelled);
                self.live_edit.sent = None;
                self.live_edit.recalled = None;
                self.status = "A newer guitar selector position is pending.".into();
                if let Err(release) = release {
                    self.error = Some(release);
                    self.live_edit.stop();
                }
                return;
            }
            match result.and_then(|image| self.apply_selection(&selection).map(|()| image)) {
                Ok(image) => {
                    if selection.reconnect {
                        self.reconnect.finish_send(Ok(()));
                    }
                    if image.is_none() && release.is_ok() {
                        self.reconnect.remember_program(Preset::new(
                            selection.position.0 as u8,
                            selection.position.1 as u8,
                        ));
                    }
                    record(&work.trace, work.action, Disposition::Applied);
                    self.status = if let Some(image) = image {
                        self.live_edit.sent = work.model.map(|model| (model, image));
                        "Sent the guitar working buffer."
                    } else {
                        self.live_edit.remember_recall(work.model);
                        "Guitar preset selected."
                    }
                    .into();
                }
                Err(error) => {
                    if selection.reconnect {
                        self.reconnect.finish_send(Err(error.clone()));
                    }
                    self.record_selection(&selection, Disposition::Failed);
                    record(&work.trace, work.action, Disposition::Failed);
                    self.selection_failed(error);
                }
            }
            if let Err(release) = release {
                self.error = Some(match self.error.take() {
                    Some(error) => format!("{error}. {release}"),
                    None => release,
                });
                self.live_edit.stop();
            }
            return;
        }
        match (work.action, result) {
            (Action::OpenAudition, result) => {
                let document = self.auditioned_open.take().expect("queued Open candidate");
                let disposition = match result {
                    Ok(Reply::Sent(image)) => {
                        self.open_candidate(document);
                        self.live_edit.sent = self.live_model().map(|model| (model, image));
                        self.live_edit.seen = self.live_model();
                        Disposition::Applied
                    }
                    result => {
                        self.live_edit.sent = None;
                        self.live_edit.recalled = None;
                        self.status =
                            "Working-buffer audition failed. The file was not opened.".into();
                        self.error = Some(
                            result
                                .err()
                                .unwrap_or_else(|| "Unexpected Variax audition reply.".into()),
                        );
                        Disposition::Failed
                    }
                };
                record(&work.trace, work.action, disposition);
                work.trace.variax_editor(
                    EditorAction::CommandResult {
                        command: Command::OpenFile,
                    },
                    disposition,
                );
            }
            (Action::LibrarianAudition { restore }, Ok(Reply::Sent(image))) => {
                if restore {
                    self.status = "Restored the retained guitar working buffer.".into();
                } else {
                    self.finish_browser_audition(true);
                }
                let model = self.live_model();
                self.live_edit.sent = model.clone().map(|model| (model, image));
                self.live_edit.seen = model;
                self.live_edit.recalled = None;
                record(&work.trace, work.action, Disposition::Applied);
            }
            (Action::LibrarianAudition { .. }, result) => {
                self.finish_browser_audition(false);
                record(&work.trace, work.action, Disposition::Failed);
                self.selection_failed(
                    result
                        .err()
                        .unwrap_or_else(|| "Unexpected Variax audition reply.".into()),
                );
            }
            (Action::History { restore, .. }, Ok(reply @ (Reply::Sent(_) | Reply::ToneSent))) => {
                match (reply, &work.model) {
                    (Reply::Sent(image), Some(model)) => {
                        self.live_edit.sent = Some((model.clone(), image));
                        self.live_edit.recalled = None;
                    }
                    (Reply::ToneSent, Some(after)) => {
                        if let Some((before, _)) = &mut self.live_edit.sent
                            && before.same_location(after)
                        {
                            *before = after.clone();
                        }
                    }
                    _ => unreachable!("history sends its target model"),
                }
                self.live_edit.seen = work.model;
                self.apply_history(restore, true, &work.trace);
                self.status = "Restored the guitar working buffer.".into();
            }
            (
                Action::Automatic | Action::Send | Action::GetPlayback | Action::FollowReplay,
                Ok(Reply::Sent(image)),
            ) => {
                record(&work.trace, work.action, Disposition::Applied);
                self.live_edit.sent = work.model.map(|model| (model, image));
                self.live_edit.recalled = None;
                if matches!(work.action, Action::Send | Action::FollowReplay) {
                    self.status = "Sent the guitar working buffer.".into();
                }
            }
            (Action::Tone(_), Ok(Reply::ToneSent)) => {
                if let (Some((before, _)), Some(after)) = (&mut self.live_edit.sent, work.model)
                    && before.same_location(&after)
                {
                    *before = after;
                }
                record(&work.trace, work.action, Disposition::Applied);
            }
            (Action::Get, Ok(Reply::Current(preset))) if preset.is_legacy_electric() => {
                let current = self.live_model();
                let unchanged = match (&work.model, current.as_ref()) {
                    (Some(before), Some(after)) => before.same(after),
                    (None, None) => true,
                    _ => false,
                };
                if self.live_edit.generation != work.generation || !unchanged {
                    record(&work.trace, work.action, Disposition::Blocked);
                    self.error =
                        Some("The open model changed during the read. The editor kept it.".into());
                    self.live_edit.stop();
                    return;
                }
                self.live_edit.fetched = Some((preset, work.trace.clone()));
                if self.dirty() {
                    Self::with_operation(&work.trace, || {
                        self.pend(super::GuitarPending::Open(
                            super::OpenDestination::EditBuffer,
                        ));
                    });
                } else {
                    self.accept_get_edit_buffer();
                }
            }
            (_, result) => {
                record(&work.trace, work.action, Disposition::Failed);
                self.live_edit_failed(
                    work.action,
                    result
                        .err()
                        .unwrap_or_else(|| "Unexpected Variax edit-buffer result.".into()),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    mod held_audition;
    mod selection_tests;

    use super::*;
    use crate::editor::tests::app;
    use std::sync::{Mutex, mpsc};

    #[test]
    fn reconnect_four_cases_and_unknown_use_the_fake_device_without_losing_drafts() {
        use crate::editor::tabs::ReconnectProgress;
        use line6_devices::family::variax::editor_library::StartupSelection;
        use variax_workbench::session_log::{Endpoint, Operation, SessionLog, Severity};

        for (guitar_changed, app_changed, dirty, unknown, expected_case) in [
            (false, false, false, false, "unchanged"),
            (true, false, false, false, "guitar_changed"),
            (false, true, false, false, "app_changed_clean"),
            (false, true, true, false, "app_changed_dirty"),
            (true, true, true, false, "both_changed"),
            (false, true, true, true, "program_unknown"),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let (log, guard) =
                SessionLog::open_lossless_for_test(Some(folder.path().to_owned()), Severity::Trace);
            let trace = Operation::with_log(&log, Endpoint::Variax);
            let (ctx, mut app) = app();
            let editor = app.variax_mut();
            editor.open_example();
            let device = connect(editor, None);
            super::super::refresh::tests::download(editor, &ctx);
            let old = Preset::new(3, 2).unwrap();
            let other = Preset::new(3, 3).unwrap();
            let app_slot = Preset::new(3, 1).unwrap();
            editor.document.as_mut().unwrap().select(3, 2).unwrap();
            editor.reconnect.remember_program(Some(old));
            editor.observe_device(None);
            if app_changed {
                let document = editor.document.as_mut().unwrap();
                document.select(3, 1).unwrap();
                if dirty {
                    document
                        .apply(|model| model.rename("Offline draft"))
                        .unwrap();
                }
            }
            let tab = super::super::refresh::tests::verified_tab();
            editor.observe_device(Some(&tab));
            let current = if guitar_changed { other } else { old };
            editor.reconnect.inject_result(if unknown {
                StartupSelection::Unknown
            } else {
                StartupSelection::Bank {
                    bank: 3,
                    matches: 1,
                    slot: Some(current),
                }
            });
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match editor.poll_same_guitar_reconnect(&ctx, &trace) {
                    ReconnectProgress::Waiting => {
                        assert!(Instant::now() < deadline);
                        if editor.live_edit.worker.is_some() {
                            assert!(editor.reconnect.pending());
                            complete(editor);
                        }
                        std::thread::yield_now();
                    }
                    ReconnectProgress::Complete => break,
                    ReconnectProgress::Failed(error) => panic!("{expected_case}: {error}"),
                }
            }
            complete(editor);
            let expected_selection = if guitar_changed {
                (3, 3)
            } else if app_changed {
                (3, 1)
            } else {
                (3, 2)
            };
            assert_eq!(
                editor.document.as_ref().unwrap().selection(),
                Some(expected_selection),
                "{expected_case}"
            );
            let calls = device.calls.lock().unwrap();
            if app_changed && !guitar_changed && !unknown {
                if dirty {
                    assert_eq!(*calls, [Call::Full("Offline draft".into())]);
                } else {
                    assert_eq!(*calls, [Call::Program(app_slot)]);
                }
            } else {
                assert!(calls.is_empty(), "{expected_case}: {calls:?}");
            }
            if guitar_changed && app_changed && dirty {
                assert!(editor.document.as_ref().unwrap().slot_is_unsent(3, 1));
                assert_eq!(
                    editor.document.as_ref().unwrap().banks().unwrap()[3].presets()[1].name(),
                    "Offline draft"
                );
            }
            drop(calls);
            drop(guard);
            let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
            assert!(
                text.contains(&format!("\"case\":\"{expected_case}\"")),
                "{text}"
            );
            assert!(!text.contains("Offline draft"));
        }
    }

    #[test]
    fn live_body_edit_uses_each_returned_attachment_after_vdi_usb_vdi_replug() {
        use super::super::BODY;
        use crate::editor::detection::fixture_device_key;
        use crate::editor::tabs::ReconnectProgress;
        use line6_devices::family::variax::editor_library::StartupSelection;
        use variax_workbench::session_log::{Endpoint, Operation, SessionLog, Severity};

        let folder = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(folder.path().to_owned()), Severity::Trace);
        let trace = Operation::with_log(&log, Endpoint::Variax);
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        editor.open_example();
        let starting = super::super::refresh::tests::verified_tab();
        connect_to(editor, &starting, None);
        let original = starting.device.key.attachment;
        super::super::refresh::tests::download(editor, &ctx);
        let position = Preset::new(3, 2).unwrap();
        editor.document.as_mut().unwrap().select(3, 2).unwrap();

        // The first and third returns change only the VDI generation.
        // The USB replug also replaces the USB address, registry record and generation.
        let address = original.address.unwrap();
        let generation = original.generation;
        for (address, generation, registry, linked) in [
            (address, generation, original.registry_id, 100),
            (address + 1, generation + 1, Some(602), 101),
            (address + 1, generation + 1, Some(602), 102),
        ] {
            editor.reconnect.remember_program(Some(position));
            editor.observe_device(None);
            let mut returned = super::super::refresh::tests::verified_tab();
            returned.device.key = fixture_device_key(
                &original.path,
                address,
                generation,
                registry,
                "variax",
                Some(linked),
            );
            let device = connect_to(editor, &returned, None);
            if linked != 101 {
                editor.reconnect.inject_result(StartupSelection::Bank {
                    bank: 3,
                    matches: 1,
                    slot: Some(position),
                });
            }
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match editor.poll_same_guitar_reconnect(&ctx, &trace) {
                    ReconnectProgress::Complete => break,
                    ReconnectProgress::Waiting => {
                        assert!(Instant::now() < deadline);
                        std::thread::yield_now();
                    }
                    ReconnectProgress::Failed(error) => panic!("{error}"),
                }
            }
            assert!(editor.has_current_guitar_library());
            assert!(!editor.has_historical_guitar_library());
            let old = editor.model_id(BODY).unwrap();
            let new = if old == 0x03100003 {
                0x03100004
            } else {
                0x03100003
            };
            let outcome = editor.apply_change(|preset| preset.select_model(BODY, new));
            editor.record_edit(
                EditorAction::Model {
                    slot: BODY,
                    old,
                    new,
                    input: WidgetInput::Pointer,
                },
                outcome,
            );
            complete(editor);
            assert_eq!(device.calls.lock().unwrap().len(), 1, "{:?}", editor.error);
            assert_eq!(editor.model_id(BODY), Some(new));
        }
        drop(guard);
        let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        assert_eq!(text.matches("\"case\":\"unchanged\"").count(), 3, "{text}");
        assert!(!text.contains("historical_library"));
    }

    #[test]
    fn reconnect_waits_for_send_and_checked_release_and_reports_failures() {
        use crate::editor::tabs::ReconnectProgress;
        use line6_devices::family::variax::editor_library::StartupSelection;

        for dirty in [false, true] {
            for failure in ["send failed", "release failed"] {
                let (ctx, mut app) = app();
                let editor = app.variax_mut();
                editor.open_example();
                let device = connect(editor, None);
                super::super::refresh::tests::download(editor, &ctx);
                let old = Preset::new(3, 2).unwrap();
                editor.document.as_mut().unwrap().select(3, 2).unwrap();
                editor.reconnect.remember_program(Some(old));
                editor.observe_device(None);
                let document = editor.document.as_mut().unwrap();
                document.select(3, 1).unwrap();
                if dirty {
                    document
                        .apply(|model| model.rename("Offline draft"))
                        .unwrap();
                }
                let tab = super::super::refresh::tests::verified_tab();
                editor.observe_device(Some(&tab));
                *device.failure.lock().unwrap() = Some(failure);
                editor.reconnect.inject_result(StartupSelection::Bank {
                    bank: 3,
                    matches: 1,
                    slot: Some(old),
                });
                let trace = diagnostics::begin();
                let deadline = Instant::now() + Duration::from_secs(2);
                while editor.live_edit.worker.is_none() {
                    assert!(matches!(
                        editor.poll_same_guitar_reconnect(&ctx, &trace),
                        ReconnectProgress::Waiting
                    ));
                    assert!(Instant::now() < deadline);
                    std::thread::yield_now();
                }
                assert!(matches!(
                    editor.poll_same_guitar_reconnect(&ctx, &trace),
                    ReconnectProgress::Waiting
                ));
                assert!(editor.reconnect.pending());
                complete(editor);
                match editor.poll_same_guitar_reconnect(&ctx, &trace) {
                    ReconnectProgress::Failed(error) => assert!(error.contains(failure), "{error}"),
                    _ => panic!("{dirty} {failure}: reconnect must fail"),
                }
                assert!(editor.reconnect.pending());
                assert_eq!(editor.document.as_ref().unwrap().selection(), Some((3, 1)));
                if dirty {
                    assert!(editor.document.as_ref().unwrap().slot_is_unsent(3, 1));
                }
            }
        }
    }

    #[derive(Debug, PartialEq)]
    enum Call {
        Full(String),
        Transition(String),
        Tone(f32),
        Difference { before: String, after: String },
        Program(Preset),
        Get,
    }

    struct Fake {
        attachment: Attachment,
        calls: Mutex<Vec<Call>>,
        models: Mutex<Vec<Vec<u8>>>,
        result: PresetFile,
        cancelled: Option<mpsc::Sender<()>>,
        failure: Mutex<Option<&'static str>>,
    }

    impl EditBufferDevice for Fake {
        fn send(
            &self,
            attachment: &Attachment,
            model: &PresetFile,
            baseline: Option<&EditBaseline>,
            cancel: &Arc<AtomicBool>,
        ) -> Result<Image, String> {
            assert!(attachment == &self.attachment);
            self.models.lock().unwrap().push(model.as_bytes().to_vec());
            let call = match baseline {
                Some(EditBaseline::Recalled(before)) => Call::Difference {
                    before: before.name().into(),
                    after: model.name().into(),
                },
                Some(EditBaseline::Sent(previous)) if previous.tuning_transition => {
                    Call::Transition(model.name().into())
                }
                Some(EditBaseline::Sent(previous)) => {
                    let name = &previous.image[1..=usize::from(previous.image[0])];
                    Call::Difference {
                        before: String::from_utf8_lossy(name).into(),
                        after: model.name().into(),
                    }
                }
                None => Call::Full(model.name().into()),
            };
            self.calls.lock().unwrap().push(call);
            if let Some(error) = *self.failure.lock().unwrap() {
                return Err(error.into());
            }
            if let Some(ack) = &self.cancelled {
                while !cancel.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                ack.send(()).unwrap();
            }
            Ok(fake_image(model.name()))
        }

        fn tone(
            &self,
            attachment: &Attachment,
            position: f32,
            _: &Arc<AtomicBool>,
        ) -> Result<(), String> {
            assert!(attachment == &self.attachment);
            self.calls.lock().unwrap().push(Call::Tone(position));
            Ok(())
        }

        fn program(
            &self,
            attachment: &Attachment,
            preset: Preset,
            _: &Arc<AtomicBool>,
        ) -> Result<ProgramSend, String> {
            assert!(attachment == &self.attachment);
            self.calls.lock().unwrap().push(Call::Program(preset));
            let failure = *self.failure.lock().unwrap();
            Ok(ProgramSend {
                send: if failure == Some("send failed") {
                    Err("send failed".into())
                } else {
                    Ok(())
                },
                release: if failure == Some("release failed") {
                    Err("release failed".into())
                } else {
                    Ok(())
                },
            })
        }

        fn get(&self, attachment: &Attachment, _: &Arc<AtomicBool>) -> Result<PresetFile, String> {
            assert!(attachment == &self.attachment);
            self.calls.lock().unwrap().push(Call::Get);
            Ok(self.result.clone())
        }
    }

    fn fake_image(name: &str) -> Image {
        let mut image = [0; line6_devices::family::variax::procedures::PROGRAM_BYTES];
        image[0] = name.len() as u8;
        image[1..=name.len()].copy_from_slice(name.as_bytes());
        image
    }

    fn connect(editor: &mut VariaxEditor, cancelled: Option<mpsc::Sender<()>>) -> Arc<Fake> {
        let tab = super::super::refresh::tests::verified_tab();
        connect_to(editor, &tab, cancelled)
    }

    fn connect_to(
        editor: &mut VariaxEditor,
        tab: &DeviceTab,
        cancelled: Option<mpsc::Sender<()>>,
    ) -> Arc<Fake> {
        let mut preset = editor.document.as_ref().unwrap().preset().clone();
        preset.rename("Working buffer").unwrap();
        let device = Arc::new(Fake {
            attachment: Attachment::verified(tab).unwrap(),
            calls: Mutex::default(),
            models: Mutex::default(),
            result: preset,
            cancelled,
            failure: Mutex::new(None),
        });
        editor.observe_device(Some(tab));
        editor.live_edit.device = Some(device.clone());
        device
    }

    fn complete(editor: &mut VariaxEditor) {
        let timeout = Instant::now() + Duration::from_secs(2);
        while editor
            .live_edit
            .worker
            .as_ref()
            .is_some_and(|worker| !worker.thread.is_finished())
        {
            assert!(Instant::now() < timeout);
            std::thread::yield_now();
        }
        editor.advance_edit_buffer();
    }

    #[test]
    fn live_undo_redo_and_revert_send_before_publishing_history() {
        use HistoryAction::*;
        let (_, mut app) = app();
        let editor = app.variax_mut();
        let fake = connect(editor, None);
        let name =
            |editor: &VariaxEditor| editor.document.as_ref().unwrap().preset().name().to_owned();
        let original = name(editor);
        for new in ["History A", "History B"] {
            editor.change(|model| model.rename(new));
        }
        let trace = diagnostics::begin();
        let restores = [
            (Undo, "History B", "History A"),
            (Undo, "History A", original.as_str()),
            (Redo, original.as_str(), "History A"),
            (Redo, "History A", "History B"),
            (RevertToOriginal, "History B", original.as_str()),
        ];
        for (action, before, after) in restores {
            editor.history_action(action, &trace);
            assert_eq!(name(editor), before);
            complete(editor);
            assert_eq!(name(editor), after);
        }
        assert_eq!(
            *fake.calls.lock().unwrap(),
            [
                Call::Full("History A".into()),
                Call::Difference {
                    before: "History A".into(),
                    after: original.clone()
                },
                Call::Difference {
                    before: original.clone(),
                    after: "History A".into()
                },
                Call::Difference {
                    before: "History A".into(),
                    after: "History B".into()
                },
                Call::Difference {
                    before: "History B".into(),
                    after: original
                },
            ]
        );
    }

    #[test]
    fn cancelled_live_restore_keeps_the_draft_and_undo_entry() {
        let (_, mut app) = app();
        let editor = app.variax_mut();
        let (cancelled, acknowledged) = mpsc::channel();
        let fake = connect(editor, Some(cancelled));
        editor.change(|model| model.rename("Keep draft"));
        editor.undo();
        let deadline = Instant::now() + Duration::from_secs(2);
        while fake.calls.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        editor.live_edit.stop();
        acknowledged.recv_timeout(Duration::from_secs(2)).unwrap();
        complete(editor);
        let document = editor.document.as_ref().unwrap();
        assert_eq!(document.preset().name(), "Keep draft");
        assert!(document.can_undo());
        assert!(!document.can_redo());
    }

    #[test]
    fn librarian_audition_dispatches_one_full_program_before_selecting_a_file() {
        let (_, mut app) = app();
        let editor = app.variax_mut();
        let folder = tempfile::tempdir().unwrap();
        let mut preset = editor.document.as_ref().unwrap().preset().clone();
        for name in ["Offline file", "Audition target"] {
            preset.rename(name).unwrap();
            std::fs::write(folder.path().join(format!("{name}.vwm")), preset.as_bytes()).unwrap();
        }
        assert_eq!(
            editor.open_library_file(
                &folder.path().join("Offline file.vwm"),
                false,
                diagnostics::begin()
            ),
            Disposition::Applied
        );
        assert_eq!(
            editor.document.as_ref().unwrap().preset().name(),
            "Offline file"
        );

        let fake = connect(editor, None);
        assert_eq!(
            editor.open_library_file(
                &folder.path().join("Audition target.vwm"),
                false,
                diagnostics::begin()
            ),
            Disposition::Queued
        );
        assert_eq!(
            editor.document.as_ref().unwrap().preset().name(),
            "Offline file"
        );
        complete(editor);
        assert_eq!(
            editor.document.as_ref().unwrap().preset().name(),
            "Audition target"
        );
        assert_eq!(
            *fake.calls.lock().unwrap(),
            [Call::Full("Audition target".into())]
        );
    }

    #[test]
    fn cancelled_librarian_load_sends_the_retained_draft_without_selecting_target() {
        let (_, mut app) = app();
        let editor = app.variax_mut();
        use super::super::procedure_device::tests::CheckedWireDevice;

        connect(editor, None);
        editor.live_edit.device = Some(Arc::new(CheckedWireDevice {
            expected_model: Some("Retained draft"),
        }));
        editor.change(|model| model.rename("Retained draft"));

        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("incoming.vwm");
        let mut incoming = editor.document.as_ref().unwrap().preset().clone();
        incoming.rename("Incoming model").unwrap();
        std::fs::write(&path, incoming.as_bytes()).unwrap();
        let capture = super::super::diagnostics::TestCapture::open();
        let trace = Operation::with_log(
            &capture.log,
            variax_workbench::session_log::Endpoint::Variax,
        );
        assert_eq!(
            editor.open_library_file(&path, true, trace),
            Disposition::Queued
        );
        assert!(!editor.live_edit.busy());

        app.test_action(|editor: &mut VariaxEditor, services| editor.cancel_pending(services));
        let editor = app.variax_mut();
        complete(editor);

        assert!(editor.error.is_none());
        assert_eq!(
            editor.document.as_ref().unwrap().preset().name(),
            "Retained draft"
        );
        assert!(editor.dirty());
        let (log, records) = capture.finish();
        assert!(!log.contains("Retained draft"));
        assert!(!log.contains("Incoming model"));
        assert_eq!(
            records
                .iter()
                .filter(
                    |record| record["observation"]["variax"]["operation"] == "FullUpload"
                        && record["observation"]["outcome"] == "Sent"
                )
                .count(),
            1
        );
        assert!(records.iter().any(|record| {
            record["action"]["command"] == "audition_library_model"
                && record["disposition"] == "applied"
        }));
    }

    #[test]
    fn normal_slider_dispatches_each_difference_with_the_edit_operation() {
        use super::super::{
            PICKUP1, diagnostics::TestCapture, procedure_device::tests::CheckedWireDevice,
            value_format::ValueFormat,
        };
        use egui::{Event, PointerButton, Pos2, Rect};
        let (ctx, mut app) = app();
        let capture = TestCapture::open();
        ctx.style_mut(|style| style.spacing.slider_width = 200.);
        let editor = app.variax_mut();
        editor.load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/synthetic-host-preset.vwm"),
        );
        let tab = super::super::refresh::tests::verified_tab();
        editor.observe_device(Some(&tab));
        editor.live_edit.device = Some(Arc::new(CheckedWireDevice::default()));

        let frame = |editor: &mut VariaxEditor, events| {
            diagnostics::with_log(&capture.log, || {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            editor.edit_buffer_actions(ui);
                            editor.float_control(
                                ui,
                                PICKUP1,
                                0x200000,
                                "Position",
                                ValueFormat::POSITION,
                            );
                        });
                    },
                );
            });
        };
        let pointer = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let click = |editor: &mut VariaxEditor, pos| {
            frame(editor, vec![Event::PointerMoved(pos), pointer(pos, true)]);
            frame(editor, vec![pointer(pos, false)]);
        };
        frame(editor, vec![]);
        let send = editor.slot_file_buttons["send-edit-buffer"].center();
        click(editor, send);
        complete(editor);
        assert!(editor.error.is_none());

        let slider = editor.pickup_slider.unwrap();
        let start = Pos2::new(slider.left() + 30., slider.center().y);
        frame(
            editor,
            vec![Event::PointerMoved(start), pointer(start, true)],
        );
        for dx in [40., 70.] {
            frame(
                editor,
                vec![Event::PointerMoved(start + egui::vec2(dx, 0.))],
            );
            complete(editor);
        }
        let end = start + egui::vec2(70., 0.);
        frame(editor, vec![pointer(end, false)]);
        complete(editor);
        assert!(editor.error.is_none());

        editor.live_edit.stop();
        editor.document.as_mut().unwrap().discard_changes();
        frame(editor, vec![]);
        let get = editor.slot_file_buttons["get-edit-buffer"].center();
        click(editor, get);
        complete(editor);
        assert!(editor.error.is_none());
        assert_eq!(
            editor.document.as_ref().unwrap().preset().name(),
            "Original"
        );

        let (_, records) = capture.finish();
        let assert_wire = |operation: &serde_json::Value, reads| {
            let transport: Vec<_> = records
                .iter()
                .filter(|r| &r["operation"] == operation && r["category"] == "transport")
                .collect();
            assert!(
                transport
                    .iter()
                    .any(|r| r["observation"]["stage"] == "Send"),
                "{transport:?}"
            );
            assert_eq!(
                transport.iter().any(|r| r["observation"]["stage"] == "Poll"
                    && r["observation"]["outcome"] == "Packet"),
                reads,
            );
        };
        for command in ["send_edit_buffer", "get_edit_buffer", "live_edit_update"] {
            let rows: Vec<_> = records
                .iter()
                .filter(|r| r["action"]["command"] == command)
                .collect();
            let applied = rows
                .iter()
                .find(|r| r["action"]["id"] == "command" && r["disposition"] == "applied")
                .unwrap_or_else(|| {
                    panic!(
                        "missing applied {command}: {rows:?}; number edits: {:?}",
                        records
                            .iter()
                            .filter(|r| r["action"]["id"] == "parameter_number")
                            .collect::<Vec<_>>()
                    )
                });
            let operation = &applied["operation"];
            assert!(
                rows.iter()
                    .any(|r| &r["operation"] == operation && r["disposition"] == "accepted")
            );
            assert_wire(operation, command == "get_edit_buffer");
            if command == "live_edit_update" {
                for stage in ["queue", "dispatch"] {
                    assert!(
                        rows.iter()
                            .any(|r| &r["operation"] == operation && r["action"]["stage"] == stage),
                        "missing {stage}: {rows:?}"
                    );
                }
                let counts = |stage| {
                    rows.iter()
                        .filter(|r| &r["operation"] == operation && r["action"]["stage"] == stage)
                        .count()
                };
                assert!(counts("dispatch") >= 2);
                assert_eq!(counts("queue"), counts("dispatch"));
                assert_eq!(counts("coalesce"), 0);
            }
        }
    }

    #[test]
    fn save_tone_checkbox_sends_same_switch_with_or_without_observation() {
        use super::super::WIRING;
        use egui::{Event, PointerButton, Pos2, Rect};
        let run = |observed: bool| {
            let (ctx, mut app) = app();
            let editor = app.variax_mut();
            editor.open_example();
            let device = connect(editor, None);
            assert!(editor.live_edit.ready(Action::Automatic));
            editor.change(|preset| preset.set_parameter(WIRING, 0x200005, 0, 0));
            editor.live_selection_followed();
            let initial = editor.float(WIRING, 0x200004).unwrap();
            if observed {
                editor.follow.test_tone_position(31, Instant::now());
            }
            let frame = |editor: &mut VariaxEditor, events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400., 200.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            editor.boolean_control(ui, WIRING, 0x200005, "Save tone-knob position");
                        });
                    },
                )
            };
            let output = frame(editor, vec![]);
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Save tone-knob position" => {
                        Some(text.galley.rect.translate(text.pos.to_vec2()).center())
                    }
                    _ => None,
                })
                .unwrap();
            let click = |editor: &mut VariaxEditor| {
                for pressed in [true, false] {
                    let _ = frame(
                        editor,
                        vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                button: PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                    );
                }
            };
            click(editor);
            assert_eq!(editor.integer(WIRING, 0x200005), Some(1));
            assert_eq!(
                editor.float(WIRING, 0x200004),
                Some(if observed { 31.0 / 127.0 } else { initial })
            );
            complete(editor);
            let models = device.models.lock().unwrap().clone();
            assert_eq!(models.len(), 1);
            let calls = std::mem::take(&mut *device.calls.lock().unwrap());
            assert_eq!(calls.len(), 1);
            // Unticking keeps the normal switch send and does not copy the observation.
            click(editor);
            assert_eq!(editor.integer(WIRING, 0x200005), Some(0));
            assert_eq!(
                editor.float(WIRING, 0x200004),
                Some(if observed { 31.0 / 127.0 } else { initial })
            );
            complete(editor);
            assert_eq!(device.calls.lock().unwrap().len(), 1);
            (calls, models)
        };
        let without = run(false);
        let with = run(true);
        assert_eq!(with, without);
    }

    #[test]
    fn physical_tone_changes_only_saved_positions_and_never_queues_an_echo() {
        use super::super::WIRING;
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        editor.open_example();
        let device = connect(editor, None);
        editor.change(|preset| preset.set_parameter(WIRING, 0x200005, 0, 0));
        editor.live_selection_followed();

        let now = Instant::now();
        let before = editor.document.as_ref().unwrap().as_bytes().to_vec();
        editor.follow.test_tone_position(31, now);
        editor.advance_follow(&ctx);
        editor.advance_edit_buffer();
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), before);
        assert!(editor.live_edit.queued.is_empty());

        editor.change(|preset| preset.set_parameter(WIRING, 0x200005, 0, 1));
        editor.backfill_observed_tone();
        assert_eq!(editor.float(WIRING, 0x200004), Some(31.0 / 127.0));
        assert!(editor.live_edit.queued.is_empty());
        assert!(device.calls.lock().unwrap().is_empty());
        editor.live_selection_followed();
        editor
            .follow
            .test_tone_position(63, now + Duration::from_millis(120));
        editor.advance_follow(&ctx);
        editor.advance_edit_buffer();
        assert_eq!(editor.float(WIRING, 0x200004), Some(63.0 / 127.0));
        assert!(editor.live_edit.queued.is_empty());
        assert!(device.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn newer_physical_selector_prevents_stale_inflight_selection_from_painting() {
        let temp = tempfile::tempdir().unwrap();
        let (ctx, mut app) = app();
        app.defaults.preferences = Some(temp.path().join("preferences"));
        let editor = app.variax_mut();
        editor.open_example();
        let device = connect(editor, None);
        super::super::refresh::tests::download(editor, &ctx);
        let document = editor.document.as_mut().unwrap();
        let origin = document.selection().unwrap();
        let origin_name = document.preset().name().to_owned();
        document.select(4, 2).unwrap();
        document
            .apply(|preset| preset.rename("Destination draft"))
            .unwrap();
        document.select(origin.0, origin.1).unwrap();
        editor.live_selection_followed();
        let now = Instant::now() - Duration::from_secs(2);
        editor.follow.test_program(Preset::new(4, 2).unwrap(), now);
        editor.advance_follow(&ctx);
        assert!(editor.live_edit.selecting());
        // The selector returns to the displayed slot while the earlier draft
        // operation is still in flight. It must not paint the stale draft.
        editor.follow.test_program(
            Preset::new(origin.0 as u8, origin.1 as u8).unwrap(),
            now + Duration::from_millis(60),
        );
        complete(editor);
        assert_eq!(editor.document.as_ref().unwrap().selection(), Some(origin));
        editor.advance_follow(&ctx);
        complete(editor);
        assert_eq!(editor.document.as_ref().unwrap().selection(), Some(origin));
        assert_eq!(
            *device.calls.lock().unwrap(),
            [Call::Full("Destination draft".into())]
        );
        let paint = |app: &mut crate::editor::Workbench| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1120.0, 760.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.guitar_workspace(ui));
                },
            )
        };
        let _ = paint(&mut app);
        let output = paint(&mut app);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == origin_name)));
        let rect = app.variax().bank_slots[&origin.1];
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rectangle) if rectangle.rect == rect && rectangle.fill == egui::Color32::from_rgb(60, 39, 18))));
    }

    #[test]
    fn physical_selection_of_an_unslotted_edited_buffer_asks_and_cancel_restores_it() {
        use crate::editor::tests::click_prompt;
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        editor.open_example();
        let device = connect(editor, None);
        super::super::refresh::tests::download(editor, &ctx);
        let document = editor.document.as_mut().unwrap();
        let working = document.preset().clone();
        document
            .show_working_buffer(Some(2), working, Some(0))
            .unwrap();
        editor.change(|preset| preset.rename("Working edit"));
        editor.follow_physical_selection((2, 1)).unwrap();
        assert_eq!(
            editor.pending,
            Some(super::super::GuitarPending::Follow((2, 1)))
        );
        click_prompt(&ctx, &mut app, "cancel");
        let editor = app.variax_mut();
        complete(editor);
        assert_eq!(editor.document.as_ref().unwrap().selection(), None);
        assert_eq!(
            editor.document.as_ref().unwrap().preset().name(),
            "Working edit"
        );
        assert_eq!(
            *device.calls.lock().unwrap(),
            [Call::Full("Working edit".into())]
        );
    }

    #[test]
    fn physical_dirty_destination_replays_once_before_selection_and_never_sends_pc() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        editor.open_example();
        let device = connect(editor, None);
        super::super::refresh::tests::download(editor, &ctx);
        let document = editor.document.as_mut().unwrap();
        let origin = document.selection().unwrap();
        document.select(4, 2).unwrap();
        document
            .apply(|preset| preset.rename("Destination draft"))
            .unwrap();
        document.select(origin.0, origin.1).unwrap();
        editor.live_selection_followed();

        let dirty = Preset::new(4, 2).unwrap();
        let now = Instant::now();
        editor.follow.test_program(dirty, now);
        editor.advance_follow(&ctx);
        assert_eq!(editor.document.as_ref().unwrap().selection(), Some(origin));
        assert!(device.calls.lock().unwrap().is_empty());

        // A clean physical destination never echoes the PC.
        let clean = Preset::new(origin.0 as u8, origin.1 as u8).unwrap();
        editor
            .follow
            .test_program(clean, now - Duration::from_secs(2));
        editor.advance_follow(&ctx);
        assert_eq!(editor.document.as_ref().unwrap().selection(), Some(origin));
        assert!(device.calls.lock().unwrap().is_empty());

        editor
            .follow
            .test_program(dirty, now - Duration::from_secs(3));
        editor.advance_follow(&ctx);
        assert_eq!(editor.document.as_ref().unwrap().selection(), Some(origin));
        complete(editor);
        editor.advance_follow(&ctx);
        complete(editor);
        assert_eq!(editor.document.as_ref().unwrap().selection(), Some((4, 2)));
        assert_eq!(
            *device.calls.lock().unwrap(),
            [Call::Full("Destination draft".into())]
        );
        assert!(editor.document.as_ref().unwrap().slot_is_unsent(4, 2));

        // The last PC can settle back on the same dirty slot if intervening
        // knob movements happened inside the filter window.
        editor
            .follow
            .test_program(dirty, now - Duration::from_secs(4));
        editor.advance_follow(&ctx);
        complete(editor);
        editor.advance_follow(&ctx);
        complete(editor);
        assert_eq!(
            *device.calls.lock().unwrap(),
            [
                Call::Full("Destination draft".into()),
                Call::Full("Destination draft".into())
            ]
        );
    }

    #[test]
    fn physical_draft_waits_for_save_discard_or_cancel_of_the_standalone_model() {
        use super::super::{EditorDocument, GuitarPending};
        use crate::editor::{FakeDialogs, tests::click_prompt};

        for choice in ["save", "discard", "cancel"] {
            let (ctx, mut app) = app();
            ctx.style_mut(|style| style.animation_time = 0.);
            let folder = tempfile::tempdir().unwrap();
            let saved = folder.path().join("retained.vwm");
            app.dialogs = Box::new(FakeDialogs {
                save: [Some(saved.clone())].into(),
                ..Default::default()
            });
            let editor = app.variax_mut();
            editor.open_example();
            let device = connect(editor, None);
            super::super::refresh::tests::download(editor, &ctx);
            let destination = (4, 2);
            let document = editor.document.as_mut().unwrap();
            document.select(destination.0, destination.1).unwrap();
            document
                .apply(|preset| preset.rename("Device draft"))
                .unwrap();
            document.select(0, 0).unwrap();

            let draft = EditorDocument::from_preset(
                PresetFile::default_legacy_model().unwrap(),
                Default::default(),
            );
            editor.adopt_opened_document_with_library(draft, None, true);
            editor.change(|preset| preset.rename("Retained model"));
            editor.follow.test_program(
                Preset::new(4, 2).unwrap(),
                Instant::now() - Duration::from_secs(2),
            );
            editor.advance_follow(&ctx);
            assert_eq!(editor.pending, Some(GuitarPending::Follow(destination)));
            assert!(device.calls.lock().unwrap().is_empty());

            click_prompt(&ctx, &mut app, choice);
            let editor = app.variax_mut();
            assert!(editor.pending.is_none(), "{choice}");
            complete(editor);
            let current = editor.document.as_ref().unwrap();
            if choice == "cancel" {
                assert!(current.is_dirty());
                assert_eq!(current.preset().name(), "Retained model");
                assert_eq!(current.selection(), None);
                assert_eq!(
                    *device.calls.lock().unwrap(),
                    [Call::Full("Retained model".into())]
                );
            } else {
                assert_eq!(current.selection(), Some(destination));
                assert_eq!(
                    *device.calls.lock().unwrap(),
                    [Call::Full("Device draft".into())]
                );
            }
            assert_eq!(saved.exists(), choice == "save");
            if choice == "save" {
                assert_eq!(
                    EditorDocument::open(&saved).unwrap().preset().name(),
                    "Retained model"
                );
            }
        }
    }

    #[test]
    fn live_pointer_bank_and_keyboard_slot_use_full_upload_for_local_drafts() {
        use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};
        let (ctx, mut app) = app();
        ctx.style_mut(|style| style.animation_time = 0.);
        app.variax_mut().open_example();
        let device = connect(app.variax_mut(), None);
        let capture = diagnostics::TestCapture::open();
        let frame = |app: &mut crate::editor::Workbench, events| {
            diagnostics::with_log(&capture.log, || {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1120., 760.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| app.guitar_workspace(ui));
                    },
                );
            });
        };
        let click = |app: &mut crate::editor::Workbench, pos| {
            for pressed in [true, false] {
                frame(
                    app,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            frame(app, vec![]);
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        let slot = app.variax().bank_slots[&0].center();
        click(&mut app, slot);
        complete(app.variax_mut());
        assert_eq!(
            app.variax().document.as_ref().unwrap().selection(),
            Some((0, 0))
        );
        assert!(matches!(&device.calls.lock().unwrap()[..], [Call::Full(_)]));
        device.calls.lock().unwrap().clear();

        let editor = app.variax_mut();
        editor.change(|preset| preset.rename("Keep local draft"));
        let before = editor.document.as_ref().unwrap().as_bytes().to_vec();
        let combo = app.variax().bank_dropdown.unwrap().center();
        click(&mut app, combo);
        let option = app.variax().bank_options[&1].center();
        click(&mut app, option);
        let editor = app.variax_mut();
        assert_eq!(editor.document.as_ref().unwrap().selection(), Some((0, 0)));
        complete(editor);
        assert_eq!(editor.document.as_ref().unwrap().selection(), Some((1, 0)));
        let bank_model = editor.document.as_ref().unwrap().preset().name().to_owned();
        frame(&mut app, vec![]);

        let target = app.variax().bank_slots[&2];
        let tap = |app: &mut crate::editor::Workbench, key| {
            for pressed in [true, false] {
                frame(
                    app,
                    vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                );
            }
        };
        for _ in 0..80 {
            if ctx
                .memory(|memory| memory.focused())
                .and_then(|id| ctx.read_response(id))
                .is_some_and(|response| response.rect == target)
            {
                break;
            }
            tap(&mut app, Key::Tab);
        }
        tap(&mut app, Key::Enter);
        let editor = app.variax_mut();
        complete(editor);
        let document = editor.document.as_ref().unwrap();
        assert_eq!(document.selection(), Some((1, 2)));
        assert_eq!(document.as_bytes(), before);
        assert!(document.slot_is_dirty(0, 0));
        assert_eq!(
            *device.calls.lock().unwrap(),
            [
                Call::Full(bank_model),
                Call::Full(document.preset().name().into())
            ]
        );
        let (_, records) = capture.finish();
        let selections: Vec<_> = records
            .iter()
            .filter(|r| r["action"]["id"] == "selection")
            .collect();
        assert_eq!(selections[0]["action"]["input"], "pointer");
        for (index, input) in [(1, "pointer"), (2, "keyboard")] {
            let selection = selections[index];
            assert_eq!(selection["action"]["input"], input);
            assert!(
                records
                    .iter()
                    .any(|r| r["operation"] == selection["operation"]
                        && r["action"]["command"] == "load_slot"
                        && r["disposition"] == "applied")
            );
        }
    }

    #[test]
    fn body_and_pickup_choices_use_the_live_difference_sender() {
        use super::super::{BODY, PICKUP1, PICKUP2, procedure_device::tests::CheckedWireDevice};

        let (_, mut app) = app();
        let editor = app.variax_mut();
        editor.open_example();
        connect(editor, None);
        editor.live_edit.device = Some(Arc::new(CheckedWireDevice::default()));
        editor.start_edit_buffer_with(Action::Send, editor.live_model(), diagnostics::begin());
        complete(editor);
        assert!(editor.error.is_none());

        // The wire fixture accepts one 0x3B per dispatch once a baseline
        // exists. It rejects a full upload or an ACK wait.
        for slot in [BODY, PICKUP1, PICKUP2] {
            let trace = diagnostics::begin();
            editor.live_control_changed(
                EditorAction::Model {
                    slot,
                    old: 0,
                    new: 1,
                    input: WidgetInput::Other,
                },
                &trace,
            );
            complete(editor);
            assert!(editor.error.is_none());
        }
    }

    #[test]
    fn disabled_tuning_edits_are_saved_and_enable_uploads_the_complete_program() {
        use super::super::{BODY, procedure_device::tests::TuningWire};
        use variax_workbench::variax_tuning::{MIX, PITCH, Tuning, TwelveString};

        if !matches!(
            variax_workbench::math::PROFILE,
            "pinned-glibc-corpus-v1" | "host-std-v1"
        ) {
            return;
        }
        for body in [0x03100003, 0x0310000d] {
            let (_, mut app) = app();
            let editor = app.variax_mut();
            editor.open_example();
            let mut preset = editor.document.as_ref().unwrap().preset().clone();
            preset.select_model(BODY, body).unwrap();
            preset.set_enabled(TUNING, false).unwrap();
            editor.document = Some(super::super::EditorDocument::from_preset(
                preset,
                "example.vwm".into(),
            ));
            connect(editor, None);
            editor.live_edit.remember_recall(editor.live_model());
            let wire = Arc::new(TuningWire::default());
            editor.live_edit.device = Some(wire.clone());

            let outcome = editor
                .apply_change(|preset| preset.set_parameter(TUNING, PITCH, 0, (-5_i32) as u32));
            editor.record_edit(
                EditorAction::TuningShift {
                    string: 0,
                    old: Some(0),
                    new: -5,
                    release: false,
                },
                outcome,
            );
            complete(editor);
            wire.assert_no_writes();
            assert!(editor.document.as_ref().unwrap().is_dirty());
            editor.undo();
            complete(editor);
            wire.assert_no_writes();
            assert!(!editor.document.as_ref().unwrap().is_dirty());
            editor.redo();
            complete(editor);
            wire.assert_no_writes();

            let tuning = Tuning {
                shifts: [-2, -1, 0, 1, 2, 3],
                twelve_string: (body == 0x0310000d).then_some(TwelveString {
                    detune_bits: [12.0_f32.to_bits(); 6],
                    mix_bits: [0.25_f32.to_bits(); 6],
                }),
            };
            let outcome = editor.apply_change(|preset| tuning.apply(preset));
            editor.record_edit(
                EditorAction::Decision {
                    dialog: Dialog::TuningPresets,
                    decision: Decision::Load,
                    input: WidgetInput::Other,
                },
                outcome,
            );
            if tuning.twelve_string.is_some() {
                let outcome = editor
                    .apply_change(|preset| preset.set_parameter(TUNING, MIX, 1, 0.5_f32.to_bits()));
                editor.record_edit(
                    EditorAction::ParameterNumber {
                        slot: TUNING,
                        parameter: MIX,
                        old: Some(0.25),
                        new: 0.5,
                        input: WidgetInput::Other,
                        gesture: diagnostics::NumericGesture::Dial,
                    },
                    outcome,
                );
            }
            complete(editor);
            wire.assert_no_writes();
            let path = tempfile::tempdir().unwrap();
            let document = editor.document.as_mut().unwrap();
            document.save_as(&path.path().join("tuning")).unwrap();
            let saved = super::super::EditorDocument::open(&document.source).unwrap();
            assert_eq!(saved.preset().as_bytes(), document.preset().as_bytes());
            assert!(!saved.preset().model(TUNING).unwrap().enabled);
            let saved_tuning = Tuning::capture(saved.preset()).unwrap();
            assert_eq!(saved_tuning.shifts, tuning.shifts);
            if let Some(twelve) = saved_tuning.twelve_string {
                assert_eq!(twelve.mix_bits[0], 0.5_f32.to_bits());
                assert_eq!(twelve.detune_bits, [12.0_f32.to_bits(); 6]);
            }

            for enabled in [true, false] {
                let outcome = editor.apply_change(|preset| preset.set_enabled(TUNING, enabled));
                editor.record_edit(
                    EditorAction::ModelEnabled {
                        slot: TUNING,
                        old: !enabled,
                        new: enabled,
                        input: WidgetInput::Other,
                    },
                    outcome,
                );
                complete(editor);
                assert!(editor.error.is_none());
                let preset = editor.document.as_ref().unwrap().preset();
                assert_eq!(Tuning::capture(preset).unwrap(), saved_tuning);
                wire.assert_transition(preset);
            }
        }
    }

    #[test]
    fn sitar_controls_remain_unavailable_with_a_stored_tuning() {
        use super::super::{BODY, procedure_device::tests::TuningWire};
        use variax_workbench::{
            host::ModelLibrary,
            variax_live_buffer::render,
            variax_tuning::{PITCH, set_shifts},
        };

        let (_, mut app) = app();
        let editor = app.variax_mut();
        editor.open_example();
        let document = editor.document.as_mut().unwrap();
        document
            .apply(|preset| {
                set_shifts(preset, [-2; 6], true)?;
                preset.select_model(BODY, 0x03100018)
            })
            .unwrap();
        connect(editor, None);
        let wire = Arc::new(TuningWire::default());
        editor.live_edit.device = Some(wire.clone());

        let preset = editor.document.as_ref().unwrap().preset();
        let models = ModelLibrary::built_in().unwrap();
        let image = render(preset, models, false).unwrap();
        let mut disabled = preset.clone();
        assert!(!editor.tuning_parameter(PITCH, 0));
        assert_eq!(
            editor.apply_change(|preset| preset.set_enabled(TUNING, false)),
            Disposition::Failed
        );
        complete(editor);
        wire.assert_no_writes();

        // Workbench's forced sitar keeps the sitar and drone coefficients
        // with the pitch section off, even for an imported enabled flag.
        disabled.select_model(BODY, 0x03100003).unwrap();
        set_shifts(&mut disabled, [0; 6], false).unwrap();
        disabled.set_enabled(TUNING, false).unwrap();
        disabled.select_model(BODY, 0x03100018).unwrap();
        let unshifted = render(&disabled, models, false).unwrap();
        let metadata = line6_devices::family::variax::procedures::METADATA;
        assert_eq!(image[..metadata.start], unshifted[..metadata.start]);
        assert_ne!(image[metadata.clone()], unshifted[metadata]);
    }

    #[test]
    fn queued_drag_keeps_latest_sample_and_preserves_tone_and_tuning_order() {
        let (_, mut app) = app();
        let editor = app.variax_mut();
        editor.open_example();
        editor.change(|preset| preset.set_enabled(TUNING, true));
        let device = connect(editor, None);
        let first = editor.document.as_ref().unwrap().preset().name().to_owned();
        editor.live_control_changed(
            EditorAction::TuningShift {
                string: 0,
                old: Some(0),
                new: 1,
                release: false,
            },
            &diagnostics::begin(),
        );
        complete(editor);
        assert_eq!(*device.calls.lock().unwrap(), [Call::Full(first.clone())]);

        let trace = diagnostics::begin();
        let tone = EditorAction::ParameterNumber {
            slot: super::super::WIRING,
            parameter: 0x200004,
            old: Some(0.0),
            new: 0.5,
            gesture: diagnostics::NumericGesture::Slider,
            input: WidgetInput::Other,
        };
        let finish = editor.hold_fake_edit();
        editor.live_control_changed(tone, &trace);
        editor.change(|preset| preset.rename("First draft"));
        editor.live_control_changed(
            EditorAction::TuningShift {
                string: 0,
                old: Some(0),
                new: 1,
                release: false,
            },
            &trace,
        );
        editor.change(|preset| preset.rename("Second draft"));
        editor.live_control_changed(
            EditorAction::TuningShift {
                string: 0,
                old: Some(1),
                new: 2,
                release: false,
            },
            &trace,
        );
        let enabled = editor
            .document
            .as_ref()
            .unwrap()
            .preset()
            .model(TUNING)
            .unwrap()
            .enabled;
        editor.change(|preset| preset.set_enabled(TUNING, !enabled));
        editor.live_control_changed(
            EditorAction::ModelEnabled {
                slot: TUNING,
                old: enabled,
                new: !enabled,
                input: WidgetInput::Other,
            },
            &trace,
        );
        assert_eq!(editor.live_edit.queued.len(), 3);
        finish.send(()).unwrap();
        while editor.live_edit.busy() {
            complete(editor);
        }
        assert_eq!(
            &device.calls.lock().unwrap()[1..],
            [
                Call::Tone(0.5),
                Call::Difference {
                    before: String::new(),
                    after: "Second draft".into()
                },
                Call::Transition("Second draft".into()),
            ]
        );
    }

    #[test]
    fn manual_send_and_get_playback_upload_once_each_and_keep_the_library() {
        let (_, mut app) = app();
        let editor = app.variax_mut();
        editor.open_example();
        let device = connect(editor, None);
        let before = editor.document.as_ref().unwrap().as_bytes().to_vec();
        let initial = editor.document.as_ref().unwrap().preset().name().to_owned();
        editor.start_edit_buffer_with(Action::Send, editor.live_model(), diagnostics::begin());
        complete(editor);
        editor.get_edit_buffer();
        complete(editor);
        complete(editor);
        assert_eq!(
            *device.calls.lock().unwrap(),
            [
                Call::Full(initial),
                Call::Get,
                Call::Full("Working buffer".into())
            ]
        );
        assert_eq!(
            editor.document.as_ref().unwrap().preset().name(),
            "Working buffer"
        );
        assert_eq!(
            editor.parked_library.as_ref().unwrap().document.as_bytes(),
            before
        );
        assert!(!editor.dirty());
    }

    #[test]
    fn get_reads_before_asking_and_cancel_replays_the_dirty_model() {
        let (_, mut app) = app();
        let editor = app.variax_mut();
        editor.open_example();
        let device = connect(editor, None);
        editor.change(|preset| preset.rename("Unsaved model"));
        let bytes = editor.document.as_ref().unwrap().as_bytes().to_vec();

        editor.get_edit_buffer();
        assert!(editor.pending.is_none());
        complete(editor);
        assert!(matches!(
            editor.pending,
            Some(super::super::GuitarPending::Open(
                super::super::OpenDestination::EditBuffer,
            ))
        ));
        assert!(editor.live_edit.fetched.is_some());
        assert_eq!(*device.calls.lock().unwrap(), [Call::Get]);
        editor.cancel_get_edit_buffer();
        complete(editor);
        assert_eq!(
            *device.calls.lock().unwrap(),
            [Call::Get, Call::Full("Unsaved model".into())]
        );
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), bytes);
    }

    #[test]
    fn historical_library_cannot_supply_the_working_buffer_send() {
        use super::super::LibraryOrigin;
        use std::time::SystemTime;

        let (_, mut app) = app();
        let editor = app.variax_mut();
        editor
            .adopt_startup_library(
                variax_workbench::bundle::BundleFile::new_default_bundle().unwrap(),
                LibraryOrigin::Download(SystemTime::UNIX_EPOCH),
            )
            .unwrap();
        let device = connect(editor, None);
        editor.start_edit_buffer_with(Action::Send, editor.live_model(), diagnostics::begin());
        editor.advance_edit_buffer();
        editor.advance_edit_buffer();
        assert!(!editor.live_edit.busy());
        assert!(editor.live_edit.queued.is_empty());
        assert!(device.calls.lock().unwrap().is_empty());

        editor.get_edit_buffer();
        complete(editor);
        complete(editor);
        assert_eq!(
            *device.calls.lock().unwrap(),
            [Call::Get, Call::Full("Working buffer".into())]
        );
        editor.return_to_library();
        assert!(editor.has_historical_guitar_library());
    }

    #[test]
    fn disconnect_cancels_the_verified_attachment_worker_and_discards_queued_edits() {
        let (_, mut app) = app();
        let editor = app.variax_mut();
        let (tx, rx) = mpsc::channel();
        editor.open_example();
        editor.change(|preset| preset.set_enabled(TUNING, true));
        let device = connect(editor, Some(tx));
        editor.live_control_changed(
            EditorAction::TuningShift {
                string: 0,
                old: Some(0),
                new: 1,
                release: false,
            },
            &diagnostics::begin(),
        );
        let timeout = Instant::now() + Duration::from_secs(2);
        while device.calls.lock().unwrap().is_empty() {
            assert!(Instant::now() < timeout);
            std::thread::yield_now();
        }
        editor.change(|preset| preset.rename("Keep locally"));
        editor.advance_edit_buffer();
        editor.observe_device(None);
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        complete(editor);
        assert_eq!(device.calls.lock().unwrap().len(), 1);
        assert!(editor.live_edit.queued.is_empty() && editor.live_edit.sent.is_none());
        assert!(editor.dirty());
    }
}
