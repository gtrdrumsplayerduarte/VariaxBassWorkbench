use super::podxt_edit::parse_target;
use crate::{
    HistoryAction,
    pod_preset::PodTone,
    pod_preset::{PodBundleLibrary, load_complete_podxt_backup, read_podxt_file},
    podxt_edit_buffer::{self as patch, Command as PatchCommand, SwapAction, SwapBuffer},
    podxt_live_actions::{linked_variax::Panel, tapped_bpm, whole_tone_admission},
    podxt_live_drafts::{self, Drafts, LockerDrafts},
    session_log::{
        self, Disposition, Endpoint, Operation, PodxtAction, PodxtCommandInput, UiAction,
    },
};
use line6_devices::family::podxt::{
    BankKind, LiveTarget, Location, Setting, linked_variax::ElectricControl,
};
use std::{
    collections::VecDeque,
    ffi::OsString,
    io::{self, BufRead, BufReader, Write},
    path::Path,
    sync::{Mutex, OnceLock, mpsc},
    time::Duration,
};

pub(super) type InputLine = Result<String, String>;
pub(super) const DIRECT_QUEUED: &str = "PODxt direct edit queued.";
static STDIN_LINES: OnceLock<Mutex<mpsc::Receiver<InputLine>>> = OnceLock::new();

fn shared_lines(
    cell: &OnceLock<Mutex<mpsc::Receiver<InputLine>>>,
    create: impl FnOnce() -> mpsc::Receiver<InputLine>,
) -> &Mutex<mpsc::Receiver<InputLine>> {
    cell.get_or_init(|| Mutex::new(create()))
}

fn stdin_lines() -> &'static Mutex<mpsc::Receiver<InputLine>> {
    shared_lines(&STDIN_LINES, || {
        let (send, receive) = mpsc::sync_channel(64);
        std::thread::spawn(move || {
            for line in io::stdin().lock().lines() {
                if send.send(line.map_err(|error| error.to_string())).is_err() {
                    break;
                }
            }
        });
        receive
    })
}

pub(super) enum LineSource {
    Stdin(&'static Mutex<mpsc::Receiver<InputLine>>),
    Script(mpsc::Receiver<InputLine>),
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) enum LiveKind {
    Edit { volume: bool },
    History(HistoryAction),
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) struct PendingLive {
    pub(super) ticket:
        super::workflow::podxt_live::LiveTicket<line6_devices::family::podxt::EditorBuffer>,
    pub(super) before: line6_devices::family::podxt::EditorBuffer,
    pub(super) generation: crate::podxt_ordered::ChannelGeneration,
    pub(super) kind: LiveKind,
    pub(super) undo: Option<
        crate::podxt_live_drafts::PendingDirectUndo<
            crate::podxt_ordered::ChannelGeneration,
            Operation,
        >,
    >,
    pub(super) operation: Operation,
    pub(super) action: Option<PodxtAction>,
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(super) struct PendingFollow {
    ticket: super::workflow::podxt_live::FollowTicket,
    operation: Operation,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
#[derive(Default)]
pub(super) struct NativeLiveState {
    #[cfg(not(test))]
    retained: Option<super::workflow::podxt_live::NativeLiveManager>,
    pub(super) handle: Option<super::workflow::podxt_live::LiveHandle>,
    pub(super) pending: Option<PendingLive>,
    pub(super) follow_pending: VecDeque<(
        std::time::Instant,
        line6_devices::family::podxt::FollowNotice,
    )>,
    pub(super) follow_read: Option<PendingFollow>,
    pub(super) follow_lost: bool,
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
impl NativeLiveState {
    pub(super) fn start_direct(
        &mut self,
        editor: &mut Session,
        send: Send<'_>,
        trace: &Operation,
    ) -> Result<String, CommandError> {
        let failure = |failure: super::workflow::Failure| (Disposition::Failed, failure.detail);
        let handle = self
            .handle
            .as_ref()
            .ok_or_else(|| blocked("The retained PODxt session ended."))?
            .with_trace(trace.clone());
        let (before, transaction) =
            super::workflow::podxt_session::prepare_live_direct(editor, send).map_err(failure)?;
        let amp_defaults = !editor.keep_amp_settings;
        let pending_handle = handle.clone();
        let run = move |session: &mut line6_devices::session::Session<
            '_,
            &mut dyn line6_devices::session::Link,
        >| {
            let mut outstanding = false;
            let result = transaction.send(session, amp_defaults, &mut outstanding);
            if outstanding {
                pending_handle.mark_pending_reply();
            }
            result
        };
        if let Some(generation) = handle.binding() {
            let ticket = handle.start(generation.clone(), run).map_err(failure)?;
            let kind = match send {
                Send::History(action) => LiveKind::History(action),
                Send::Direct(input) => LiveKind::Edit {
                    volume: matches!(input, DirectInput::Set("VOL_PEDAL_LEVEL", _)),
                },
                _ => unreachable!(),
            };
            self.pending = Some(PendingLive {
                ticket,
                before,
                generation,
                kind,
                undo: None,
                operation: trace.clone(),
                action: send.action(),
            });
            return Ok(DIRECT_QUEUED.into());
        }
        let after = handle.submit_synchronous(run).map_err(failure)?;
        Ok(super::workflow::podxt_session::accept_live_direct(
            editor, send, before, after,
        ))
    }

    pub(super) fn service(
        &mut self,
        editor: &mut Session,
        words: Option<&[&str]>,
        trace: &Operation,
    ) -> (bool, Option<Result<String, CommandError>>) {
        let Some(pending) = self.pending.as_mut() else {
            #[cfg(not(test))]
            if !editor.live
                && editor.follow_context.is_none()
                && let Some(live) = self.retained.take()
            {
                self.handle = None;
                if let Err(failure) = live.close() {
                    return (false, Some(Err((Disposition::Failed, failure.detail))));
                }
            }
            if words.is_some() {
                if matches!(words, Some(["quit"] | ["enter-edit"])) {
                    if let Some(read) = &self.follow_read {
                        read.stop.store(true, std::sync::atomic::Ordering::Release);
                    } else {
                        self.follow_pending.clear();
                        if let Some(handle) = &self.handle {
                            handle.take_follow();
                        }
                    }
                }
                return (
                    self.follow_read.is_some() || !self.follow_pending.is_empty(),
                    None,
                );
            }
            if let Some(read) = &self.follow_read {
                let result = match read.ticket.try_result() {
                    Err(mpsc::TryRecvError::Empty) => return (true, None),
                    Err(mpsc::TryRecvError::Disconnected) | Ok(None) => {
                        Err("The PODxt Follow receiver stopped before completion.".into())
                    }
                    Ok(Some(result)) => result,
                };
                let read = self.follow_read.take().expect("Follow read exists");
                let mut notices = read.ticket.take_notices();
                if let Some(handle) = &self.handle {
                    notices.append(&mut handle.take_follow());
                }
                self.follow_pending.append(&mut notices);
                self.follow_pending
                    .make_contiguous()
                    .sort_by_key(|item| item.0);
                return match result {
                    Ok(update) => {
                        read.operation
                            .podxt_action(PodxtAction::FollowPlayingTone, Disposition::Applied);
                        read.operation.finished(true);
                        let update = match update {
                            super::workflow::podxt_live::FollowUpdate::Read(update) => Some(update),
                            super::workflow::podxt_live::FollowUpdate::Saved(saved) => saved
                                .and_then(|saved| self.handle.as_ref()?.current_saved(saved))
                                .map(line6_devices::family::podxt::ReadUpdate::Stored),
                        };
                        let message = update.and_then(|update| {
                            super::workflow::podxt_session::apply_live_update(editor, update)
                        });
                        (!self.follow_pending.is_empty(), message.map(Ok))
                    }
                    Err(error) => {
                        if read.stop.load(std::sync::atomic::Ordering::Acquire)
                            && matches!(
                                error.as_str(),
                                "PODxt Live operation cancelled." | "PODxt read cancelled."
                            )
                        {
                            read.operation.podxt_action(
                                PodxtAction::FollowPlayingTone,
                                Disposition::Cancelled,
                            );
                            read.operation.finished(false);
                            self.follow_lost = true;
                            self.follow_pending.clear();
                            editor.playing = None;
                            return (false, None);
                        }
                        read.operation
                            .podxt_action(PodxtAction::FollowPlayingTone, Disposition::Failed);
                        read.operation.finished(false);
                        editor.playing = None;
                        (
                            !self.follow_pending.is_empty(),
                            Some(Err((Disposition::Failed, error))),
                        )
                    }
                };
            }
            if self
                .handle
                .as_ref()
                .is_some_and(|handle| !handle.follows_stream())
                && !self.follow_lost
            {
                self.follow_lost = true;
                self.follow_pending.clear();
                editor.playing = None;
                return (
                    false,
                    Some(Err((
                        Disposition::Failed,
                        "PODxt Follow lost receive coverage. Recover before editing.".into(),
                    ))),
                );
            }
            if self.follow_lost {
                return (false, None);
            }
            if let Some(handle) = &self.handle {
                self.follow_pending.append(&mut handle.take_follow());
            }
            while let Some((at, notice)) = self.follow_pending.front().copied() {
                if crate::podxt_live_actions::NOTIFICATION_READS_APPROVED
                    && let Some((delay, request)) = notice.read()
                {
                    if std::time::Instant::now() < at + delay {
                        return (true, None);
                    }
                    let Some(handle) = &self.handle else {
                        return (false, None);
                    };
                    let operation = trace.child(Endpoint::Podxt);
                    operation.podxt_action(PodxtAction::FollowPlayingTone, Disposition::Accepted);
                    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let ticket = match handle.start_follow(
                        request,
                        operation.clone(),
                        std::sync::Arc::clone(&stop),
                    ) {
                        Ok(ticket) => ticket,
                        Err(error) => {
                            operation.finished(false);
                            editor.playing = None;
                            self.follow_pending.clear();
                            return (false, Some(Err((Disposition::Failed, error.detail))));
                        }
                    };
                    self.follow_pending.pop_front();
                    let message = super::workflow::podxt_session::apply_live_follow(editor, notice);
                    self.follow_read = Some(PendingFollow {
                        ticket,
                        operation,
                        stop,
                    });
                    return (true, message.map(Ok));
                }
                self.follow_pending.pop_front();
                if matches!(
                    notice,
                    line6_devices::family::podxt::FollowNotice::Channel(_)
                ) {
                    crate::podxt_live_actions::retain_latest_follow_channel(
                        &mut self.follow_pending,
                    );
                }
                if let Some(message) =
                    super::workflow::podxt_session::apply_live_follow(editor, notice)
                {
                    return (!self.follow_pending.is_empty(), Some(Ok(message)));
                }
            }
            return (false, None);
        };
        if let Some(words) = words {
            if matches!(
                words,
                ["history", "undo", "--cancel"] | ["undo", "--cancel"]
            ) {
                return (
                    true,
                    Some(if let Some(undo) = pending.undo.take() {
                        undo.log
                            .podxt_action(PodxtAction::CancelLiveUndo, Disposition::Cancelled);
                        undo.log.finished(false);
                        Ok("Pending PODxt Undo cancelled.".into())
                    } else {
                        Err(blocked("There is no pending PODxt Undo."))
                    }),
                );
            }
            if matches!(
                words,
                ["history", "undo", "--yes", "--confirm"]
                    | ["history", "undo", "--confirm", "--yes"]
            ) {
                if !matches!(pending.kind, LiveKind::Edit { .. }) || pending.undo.is_some() {
                    return (
                        true,
                        Some(Err(blocked(
                            "A PODxt Undo is already pending or restoring.",
                        ))),
                    );
                }
                let operation = trace.child(Endpoint::Podxt);
                operation.podxt_action(PodxtAction::UndoStageEdit, Disposition::Queued);
                pending.undo = Some(crate::podxt_live_drafts::PendingDirectUndo {
                    binding: pending.generation.clone(),
                    target: pending.before.clone(),
                    previous_target: editor
                        .drafts
                        .history_target(&pending.before, HistoryAction::Undo)
                        .cloned(),
                    history_revision: editor.drafts.history_revision(),
                    log: operation,
                });
                return (
                    true,
                    Some(Ok("PODxt Undo queued behind the direct edit.".into())),
                );
            }
            return (true, None);
        }
        let Some(result) = pending.ticket.poll() else {
            return (true, None);
        };
        let pending = self.pending.take().expect("pending edit exists");
        let after = match result {
            Ok(after) => after,
            Err(error) => {
                if let Some(action) = pending.action {
                    pending.operation.podxt_command(
                        action,
                        PodxtCommandInput::Cli,
                        Disposition::Failed,
                    );
                }
                pending.operation.finished(false);
                if let Some(undo) = pending.undo {
                    undo.log.finished(false);
                }
                editor.playing = None;
                return (false, Some(Err((Disposition::Failed, error.detail))));
            }
        };
        let undo_valid = pending
            .undo
            .as_ref()
            .is_none_or(|undo| undo.history_revision == editor.drafts.history_revision());
        let synthetic = match pending.kind {
            LiveKind::Edit { volume: true } => {
                Send::Direct(DirectInput::Set("VOL_PEDAL_LEVEL", 0.0))
            }
            LiveKind::Edit { volume: false } => Send::Direct(DirectInput::ResetEq),
            LiveKind::History(action) => Send::History(action),
        };
        let target = pending
            .undo
            .as_ref()
            .and_then(|undo| undo.target_after(&after))
            .cloned();
        let message = super::workflow::podxt_session::accept_live_direct(
            editor,
            synthetic,
            pending.before,
            after,
        );
        if let Some(action) = pending.action {
            pending
                .operation
                .podxt_command(action, PodxtCommandInput::Cli, Disposition::Applied);
        }
        pending.operation.finished(true);
        if let Some(undo) = pending.undo {
            if !undo_valid {
                undo.log.finished(false);
                return (
                    false,
                    Some(Err(blocked("Undo cancelled: edit history changed."))),
                );
            }
            let Some(target) = target else {
                undo.log.finished(true);
                return (
                    false,
                    Some(Ok("Nothing to undo after the direct edit.".into())),
                );
            };
            let Some(handle) = self.handle.as_ref() else {
                undo.log.finished(false);
                return (
                    false,
                    Some(Err(blocked("Undo cancelled: Live session ended."))),
                );
            };
            let (before, transaction) = match super::workflow::podxt_session::prepare_live_direct(
                editor,
                Send::History(HistoryAction::Undo),
            ) {
                Ok(value) => value,
                Err(error) => {
                    undo.log.finished(false);
                    return (false, Some(Err(blocked(error.detail))));
                }
            };
            if editor
                .drafts
                .history_target(&before, HistoryAction::Undo)
                .is_none_or(|actual| {
                    !crate::podxt_live_actions::restore::same_tone(actual, &target)
                })
            {
                undo.log.finished(false);
                return (
                    false,
                    Some(Err(blocked("Undo cancelled: edit history changed."))),
                );
            }
            let active_handle = handle.clone();
            let amp_defaults = !editor.keep_amp_settings;
            match handle.start(undo.binding.clone(), move |session| {
                let mut outstanding = false;
                let result = transaction.send(session, amp_defaults, &mut outstanding);
                if outstanding {
                    active_handle.mark_pending_reply();
                }
                result
            }) {
                Ok(ticket) => {
                    self.pending = Some(PendingLive {
                        ticket,
                        before,
                        generation: undo.binding,
                        kind: LiveKind::History(HistoryAction::Undo),
                        undo: None,
                        operation: undo.log,
                        action: Some(PodxtAction::UndoStageEdit),
                    });
                    return (true, Some(Ok(message)));
                }
                Err(error) => {
                    undo.log.finished(false);
                    return (false, Some(Err(blocked(error.detail))));
                }
            }
        }
        (false, Some(Ok(message)))
    }
}

impl LineSource {
    fn script(reader: impl BufRead + std::marker::Send + 'static) -> Self {
        let (send, receive) = mpsc::sync_channel(64);
        std::thread::spawn(move || {
            for line in reader.lines() {
                if send.send(line.map_err(|error| error.to_string())).is_err() {
                    break;
                }
            }
        });
        Self::Script(receive)
    }

    fn receive(&self) -> Result<InputLine, mpsc::RecvTimeoutError> {
        let timeout = Duration::from_millis(20);
        match self {
            Self::Stdin(lines) => lines.lock().expect("stdin reader").recv_timeout(timeout),
            Self::Script(lines) => lines.recv_timeout(timeout),
        }
    }
}

pub const HELP: &str = "One command per line. Use quotes for paths and # for comments.
  stage CONTROL VALUE [CONTROL VALUE ...]
  apply --yes --confirm | apply --cancel
  undo --yes --confirm | undo --cancel
  history undo|redo|revert-to-original --yes --confirm
  history undo|redo|revert-to-original --cancel
  enter-edit
  enter-live --yes | enter-live --cancel
  recover --yes | recover --cancel
  end-edit-session --confirm | end-edit-session --cancel
  control CONTROL VALUE --yes --confirm
  tap-tempo INTERVAL_MS [--yes --confirm | --cancel]
  load-amp-defaults on|off
  direct set KEY VALUE --yes --confirm
  direct choice KEY ID --yes --confirm
  direct tap INTERVAL_MS --yes --confirm
  direct eq-band BAND FREQUENCY GAIN --yes --confirm
  direct reset-eq --yes --confirm
  get-edit-buffer [--discard | --keep-current | --save-to FILE] --yes --confirm
  send-edit-buffer --yes --confirm
  copy-to-swap
  paste-from-swap [--yes --confirm]
  exchange-swap [--yes --confirm]
  linked-variax panel none|electric|acoustic|bass
  linked-variax model ORDINAL --yes --confirm
  linked-variax tone VALUE --yes --confirm
  resend-whole-tone VERIFIED_BACKUP --yes --confirm
  replay-draft VERIFIED_BACKUP --yes --confirm
  locker-stage BUNDLE VERIFIED_BACKUP
  locker-history undo|redo|revert-to-original
  pending
  discard staged|drafts|locker|manual --confirm
  discard locker-slot SLOT --confirm
  quit
Get takes the reply before applying the selected save decision. A dirty
manual tone without a decision stays selected. --save-to creates a new file.
Copy to Swap and an empty Swap Buffer need no device connection.
Use device edit --help for control names and values. Control sends in Live mode.
Tap uses the interval between two taps. In Edit mode it stages tempo locally.
Direct gestures use one editor event and the current model and pack selection.
Direct sends audition in the working buffer and require both consent flags.
The linked panel selection is local. Model and Tone send wrapped electric
Variax changes and remain closed until the separate owner-run rig test (#392).
End edit session clears the snapshot and staged controls and retains channel drafts
for the pending-work decision. Whole-tone sends accept --cancel by itself.
Discard drops local work. Undo restores the playing buffer.
Use Ctrl+C during device activity to stop and allow checked release.";

#[derive(Clone, Copy)]
pub(super) enum SaveDecision<'a> {
    Default,
    Discard,
    Keep,
    SaveTo(&'a str),
}

#[derive(Clone, Copy)]
pub(super) enum Send<'a> {
    Apply,
    Undo,
    History(HistoryAction),
    EnterLive,
    Recover,
    Control { target: LiveTarget, tap: bool },
    Direct(DirectInput<'a>),
    WholeTone { backup: &'a str, replay: bool },
    Patch(PatchCommand, SaveDecision<'a>),
}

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
#[derive(Clone, Copy)]
pub(super) enum DirectInput<'a> {
    Set(&'a str, f64),
    LinkedVariax(ElectricControl, u32),
    Choice(&'a str, u32),
    Tap(f64),
    EqBand(usize, f64, f64),
    ResetEq,
}

impl Send<'_> {
    fn action(self) -> Option<PodxtAction> {
        Some(match self {
            Self::Patch(command, _) => command.action(),
            Self::Apply => PodxtAction::ApplyStagedEdits,
            Self::Undo => PodxtAction::UndoLiveEdits,
            Self::History(action) => PodxtAction::stage_history(action),
            Self::EnterLive => PodxtAction::EnterLive,
            Self::Recover => PodxtAction::RecoverEditSession,
            Self::Control { tap: true, .. } | Self::Direct(DirectInput::Tap(_)) => {
                PodxtAction::TapTempo
            }
            Self::Direct(DirectInput::ResetEq) => PodxtAction::ResetLiveEq,
            Self::Direct(DirectInput::LinkedVariax(..)) => PodxtAction::EditLinkedVariax,
            Self::Direct(_) => PodxtAction::DirectEdit,
            Self::Control { tap: false, .. } => return None,
            Self::WholeTone { replay: true, .. } => PodxtAction::ReplaySessionDraft,
            Self::WholeTone { replay: false, .. } => PodxtAction::ResendWholeTone,
        })
    }

    fn record(self, trace: &Operation, disposition: Disposition) {
        if let Some(action) = self.action() {
            trace.podxt_command(action, PodxtCommandInput::Cli, disposition);
        } else if let Self::Control { target, .. } = self {
            trace.podxt_control(target.control(), UiAction::Button, disposition);
        }
    }

    pub(super) fn is_read(self) -> bool {
        matches!(self, Self::EnterLive | Self::Recover)
    }

    fn admit(self, editor: &Session) -> Result<(), CommandError> {
        match self {
            Self::Direct(input) => {
                use line6_devices::family::podxt::{controls::direct_edit, linked_variax};
                match input {
                    DirectInput::LinkedVariax(..) => linked_variax::admission(),
                    _ => direct_edit::admission(),
                }
                .map_err(blocked)?;
                if !editor.live || !editor.targets.is_empty() {
                    return Err(blocked(
                        "Enter Live with no staged edits before a direct gesture.",
                    ));
                }
            }
            Self::History(_) => {
                line6_devices::family::podxt::controls::direct_edit::admission()
                    .map_err(blocked)?;
                if !editor.live || !editor.targets.is_empty() {
                    return Err(blocked(
                        "Enter Live with no staged edits before restoring history.",
                    ));
                }
            }
            Self::Patch(command, decision) => {
                if let SaveDecision::SaveTo(path) = decision
                    && path.is_empty()
                {
                    return Err(blocked("Supply a path after --save-to."));
                }
                if command.sends(&editor.swap) {
                    patch::send_admission().map_err(blocked)?;
                }
            }
            Self::WholeTone { backup, replay } => {
                if backup.is_empty() || backup.starts_with('-') {
                    return Err(blocked("Supply a verified backup folder."));
                }
                whole_tone_admission(replay).map_err(blocked)?;
                if replay && !editor.live {
                    return Err(blocked("Enter Live before replaying a session draft."));
                }
            }
            Self::Apply if editor.targets.is_empty() => {
                return Err(blocked("Stage at least one control before Apply."));
            }
            Self::Control { .. } if !editor.live => {
                return Err(blocked(
                    "Enter Live before using control. Use stage in Edit mode.",
                ));
            }
            _ => {}
        }
        if !editor.targets.is_empty()
            && matches!(
                self,
                Self::EnterLive | Self::Recover | Self::Undo | Self::WholeTone { .. }
            )
        {
            return Err(blocked("Apply or discard staged edits first."));
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Session {
    pub(super) targets: Vec<LiveTarget>,
    pub(super) swap: SwapBuffer,
    pub(super) manual: Option<PodTone>,
    pub(super) manual_dirty: bool,
    pub(super) drafts: Drafts,
    locker: LockerDrafts,
    live: bool,
    pub(super) keep_amp_settings: bool,
    variax_panel: Panel,
    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    pub(super) playing: Option<super::workflow::podxt_session::Playing>,
    #[cfg(all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    pub(super) follow_context: Option<(super::Location, line6_devices::family::podxt::Packs)>,
}

type CommandError = (Disposition, String);

fn parse_history(action: &str) -> Result<HistoryAction, CommandError> {
    match action {
        "undo" => Ok(HistoryAction::Undo),
        "redo" => Ok(HistoryAction::Redo),
        "revert-to-original" => Ok(HistoryAction::RevertToOriginal),
        _ => Err(blocked("Use undo, redo or revert-to-original.")),
    }
}

fn blocked(message: impl Into<String>) -> CommandError {
    (Disposition::Blocked, message.into())
}

pub fn run(args: &[OsString]) -> Result<(), super::CommandError> {
    let usage = || {
        super::CommandError::usage(format!(
            "Usage: variax-workbench {}",
            crate::cli_actions::WorkbenchCommand::DevicePodxtSession
                .spec()
                .usage()
        ))
    };
    let [family, rest @ ..] = args else {
        return Err(usage());
    };
    if family != "podxt" {
        return Err(usage());
    }
    let (unit, files) = match rest {
        [flag, unit, files @ ..] if flag == "--unit" => (
            Some(
                unit.to_str()
                    .filter(|id| !id.is_empty() && !id.starts_with('-'))
                    .ok_or_else(usage)?,
            ),
            files,
        ),
        _ => (None, rest),
    };
    let script = match files {
        [] => None,
        [path] if !path.as_encoded_bytes().starts_with(b"-") => Some(BufReader::new(
            crate::open_regular_file(Path::new(path)).map_err(|e| e.to_string())?,
        )),
        _ => return Err(usage()),
    };
    let _guard = session_log::start(crate::output_paths::log());
    #[cfg(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    let live_state = std::rc::Rc::new(std::cell::RefCell::new(NativeLiveState::default()));
    #[cfg(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    let execute_state = std::rc::Rc::clone(&live_state);
    let mut execute = |session: &mut Session, send: Send<'_>, trace: &Operation| {
        super::require_native_devices().map_err(|error| blocked(error.detail))?;
        #[cfg(all(
            not(test),
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        {
            use super::workflow::{podxt_live::NativeLiveManager, podxt_session as workflow};
            let mut state = execute_state.borrow_mut();
            let failure = |failure: super::workflow::Failure| (Disposition::Failed, failure.detail);
            if matches!(send, Send::EnterLive) {
                if let Some(handle) = state.handle.clone() {
                    let message = workflow::live::send(session, Send::Recover, &handle, trace)?;
                    state.follow_lost = false;
                    return Ok(format!("{message} PODxt session is in Live mode."));
                }
                if let Some(old) = state.retained.take() {
                    state.handle = None;
                    old.close().map_err(failure)?;
                }
                let live = NativeLiveManager::open(unit, trace).map_err(failure)?;
                let message =
                    workflow::accept_live_initial(session, live.location.clone(), &live.handle);
                state.handle = Some(live.handle.clone());
                state.follow_lost = false;
                state.retained = Some(live);
                return Ok(message);
            }
            if matches!(send, Send::Direct(_) | Send::History(_)) && state.handle.is_some() {
                return state.start_direct(session, send, trace);
            }
            if let Some(handle) = state.handle.clone() {
                let result = workflow::live::send(session, send, &handle, trace);
                if matches!(send, Send::Recover) && result.is_ok() {
                    state.follow_lost = false;
                }
                return result;
            }
            if let Some(live) = state.retained.take() {
                state.handle = None;
                state.follow_pending.clear();
                let handoff = super::workflow::podxt_live::handoff(
                    session,
                    || live.close(),
                    |session| {
                        workflow::send(
                            session,
                            send,
                            unit,
                            trace,
                            super::system_inventory,
                            &super::native::Native,
                        )
                    },
                    |session| {
                        NativeLiveManager::open(unit, trace).and_then(|live| {
                            if let Err(mut error) = workflow::verify_live_reattachment(
                                session,
                                &live.location,
                                &live.handle,
                            ) {
                                if let Err(close) = live.close() {
                                    error.detail.push_str(&format!(
                                        " Checked release also failed: {}",
                                        close.detail
                                    ));
                                }
                                return Err(error);
                            }
                            Ok(live)
                        })
                    },
                );
                let (result, reattached) = match handoff {
                    Ok(result) => result,
                    Err(error) => {
                        session.live = false;
                        session.playing = None;
                        return Err((
                            Disposition::Failed,
                            format!(
                                "PODxt Live ended because checked release failed: {}",
                                error.detail
                            ),
                        ));
                    }
                };
                match reattached {
                    Ok(live) => {
                        state.handle = Some(live.handle.clone());
                        state.follow_lost = false;
                        state.retained = Some(live);
                        return result.map(|message| format!("PODxt Live route briefly released and reattached.\n{message}"))
                            .map_err(|(disposition, message)| (disposition, format!("PODxt Live route briefly released and reattached. {message}")));
                    }
                    Err(error) => {
                        session.live = false;
                        session.playing = None;
                        let prior = result
                            .err()
                            .map_or_else(String::new, |(_, message)| format!("{message} "));
                        return Err((
                            Disposition::Failed,
                            format!(
                                "{prior}PODxt Live ended because reattachment failed: {}",
                                error.detail
                            ),
                        ));
                    }
                }
            }
        }
        #[cfg(all(
            not(test),
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        return super::workflow::podxt_session::send(
            session,
            send,
            unit,
            trace,
            super::system_inventory,
            &super::native::Native,
        );
        #[cfg(not(all(
            not(test),
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )))]
        {
            let _ = (session, send, unit, trace);
            Err(blocked(
                "PODxt Live session device commands require a supported USB build.",
            ))
        }
    };
    let mut session = Session::default();
    let trace = Operation::begin(Endpoint::Podxt);
    let output = io::stdout().lock();
    let errors = io::stderr().lock();
    let input = script.map_or_else(|| LineSource::Stdin(stdin_lines()), LineSource::script);
    #[cfg(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    let mut service = |session: &mut Session, words: Option<&[&str]>, trace: &Operation| {
        live_state.borrow_mut().service(session, words, trace)
    };
    #[cfg(not(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    )))]
    let mut service = |_: &mut Session, _: Option<&[&str]>, _: &Operation| (false, None);
    let result = session.run(input, output, errors, &trace, (&mut execute, &mut service));
    #[cfg(all(
        not(test),
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    {
        if let Some(live) = live_state.borrow_mut().retained.take() {
            live.close().map_err(|failure| failure.detail)?;
        }
    }
    result
}

impl Session {
    fn pending(&self) -> Vec<String> {
        let mut changes = podxt_live_drafts::pending_changes(
            !self.locker.slots.is_empty(),
            !self.targets.is_empty(),
            self.drafts.counts(),
        );
        if self.manual_dirty {
            changes.push("Unsaved manual PODxt tone".into());
        }
        changes
    }

    pub(super) fn run(
        &mut self,
        input: LineSource,
        mut output: impl Write,
        mut errors: impl Write,
        trace: &Operation,
        (execute, service): (
            &mut impl FnMut(&mut Self, Send<'_>, &Operation) -> Result<String, CommandError>,
            &mut impl FnMut(
                &mut Self,
                Option<&[&str]>,
                &Operation,
            ) -> (bool, Option<Result<String, CommandError>>),
        ),
    ) -> Result<(), super::CommandError> {
        let mut failed = false;
        let mut index = 0;
        let mut deferred = VecDeque::new();
        let mut input_closed = false;
        loop {
            let (active, event) = service(self, None, trace);
            if let Some(event) = event {
                match event {
                    Ok(message) => {
                        crate::cli_output::write_output(&mut output, format_args!("{message}\n"))?
                    }
                    Err((_, error)) => {
                        writeln!(errors, "{error}").map_err(|e| e.to_string())?;
                        failed = true;
                    }
                }
            }
            if input_closed && deferred.is_empty() && !active {
                break;
            }
            let queued = if !active { deferred.pop_front() } else { None };
            let (current_index, line) = if let Some(queued) = queued {
                queued
            } else {
                if input_closed {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
                let line = match input.receive() {
                    Ok(line) => line,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        input_closed = true;
                        continue;
                    }
                };
                let current_index = index;
                index += 1;
                (
                    current_index,
                    line.map_err(|error| format!("Cannot read PODxt session: {error}"))?,
                )
            };
            let Some(words) = shlex::split(&line) else {
                writeln!(errors, "Line {}: invalid quoting.", current_index + 1)
                    .map_err(|e| e.to_string())?;
                failed = true;
                continue;
            };
            let words: Vec<_> = words.iter().map(String::as_str).collect();
            if words.is_empty() {
                continue;
            }
            if active {
                let (_, intercepted) = service(self, Some(&words), trace);
                if let Some(intercepted) = intercepted {
                    match intercepted {
                        Ok(message) => crate::cli_output::write_output(
                            &mut output,
                            format_args!("{message}\n"),
                        )?,
                        Err((_, error)) => {
                            writeln!(errors, "Line {}: {error}", current_index + 1)
                                .map_err(|e| e.to_string())?;
                            failed = true;
                        }
                    }
                } else {
                    deferred.push_back((current_index, line));
                }
                continue;
            }
            if words == ["quit"] && self.pending().is_empty() {
                break;
            }
            match self.command(&words, trace, &mut *execute) {
                Ok(message) => {
                    crate::cli_output::write_output(&mut output, format_args!("{message}\n"))?
                }
                Err((Disposition::NoOp, message)) => {
                    crate::cli_output::write_output(&mut output, format_args!("{message}\n"))?
                }
                Err((_, error)) => {
                    writeln!(errors, "Line {}: {error}", current_index + 1)
                        .map_err(|e| e.to_string())?;
                    failed = true;
                }
            }
        }
        let pending = self.pending();
        if !pending.is_empty() {
            return Err(super::CommandError::new(
                super::Status::Incomplete,
                format!(
                    "PODxt session input ended with unsaved work: {}. The session's local drafts were lost.",
                    pending.join("; ")
                ),
            ));
        }
        if failed {
            return Err("One or more PODxt session commands stopped.".into());
        }
        Ok(())
    }

    pub(super) fn command(
        &mut self,
        words: &[&str],
        trace: &Operation,
        execute: impl FnOnce(&mut Self, Send<'_>, &Operation) -> Result<String, CommandError>,
    ) -> Result<String, CommandError> {
        match words {
            ["help"] => Ok(HELP.into()),
            ["pending"] => {
                let pending = self.pending();
                Ok(if pending.is_empty() {
                    "No pending PODxt changes.".into()
                } else {
                    pending.join("\n")
                })
            }
            ["stage", words @ ..] => {
                if self.live {
                    return Err(blocked("Enter Edit before staging controls."));
                }
                let (pairs, remainder) = words.as_chunks::<2>();
                if pairs.is_empty() || !remainder.is_empty() {
                    return Err(blocked("Use stage CONTROL VALUE [CONTROL VALUE ...]."));
                }
                let targets = pairs
                    .iter()
                    .map(|[control, value]| parse_target(control, value))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(blocked)?;
                let trace = trace.child(Endpoint::Podxt);
                for target in targets {
                    trace.podxt_control(
                        target.control(),
                        crate::session_log::UiAction::Button,
                        Disposition::Queued,
                    );
                    podxt_live_drafts::stage_control(&mut self.targets, target);
                }
                trace.finished(true);
                Ok(format!("{} PODxt controls staged.", self.targets.len()))
            }
            ["apply", flags @ ..] => self.send(Send::Apply, flags, trace, execute),
            ["undo", flags @ ..] => self.send(Send::Undo, flags, trace, execute),
            ["locker-history", action] => {
                let action = parse_history(action)?;
                let changed = self.locker.restore(action);
                trace.podxt_command(
                    PodxtAction::locker_history(action),
                    PodxtCommandInput::Cli,
                    if changed {
                        Disposition::Applied
                    } else {
                        Disposition::NoOp
                    },
                );
                Ok(if changed {
                    "Tone Locker history restored."
                } else {
                    "No Tone Locker history step."
                }
                .into())
            }
            ["history", action, flags @ ..] => {
                self.send(Send::History(parse_history(action)?), flags, trace, execute)
            }

            ["enter-edit"] => {
                self.live = false;
                record(
                    &trace.child(Endpoint::Podxt),
                    PodxtAction::EnterEdit,
                    &Ok(String::new()),
                );
                Ok("PODxt session is in Edit mode.".into())
            }
            ["enter-live", flags @ ..] => self.send(Send::EnterLive, flags, trace, execute),
            ["recover", flags @ ..] => self.send(Send::Recover, flags, trace, execute),
            ["end-edit-session", flags @ ..] => self.end(flags, trace),
            ["control", control, value, flags @ ..] => {
                let target = parse_target(control, value).map_err(blocked)?;
                self.send(Send::Control { target, tap: false }, flags, trace, execute)
            }
            ["tap-tempo", "--cancel"] => {
                let result = Err((Disposition::Cancelled, "PODxt tap cancelled.".into()));
                record(
                    &trace.child(Endpoint::Podxt),
                    PodxtAction::TapTempo,
                    &result,
                );
                result
            }
            ["tap-tempo", interval, flags @ ..] => {
                let bpm = interval
                    .parse::<u64>()
                    .ok()
                    .map(|ms| 60.0 / Duration::from_millis(ms).as_secs_f64())
                    .filter(|bpm| (30.0..=240.0).contains(bpm))
                    .ok_or_else(|| blocked("Use a tap interval of 250 to 2000 milliseconds."))?;
                let target = LiveTarget::Additional(Setting::Tempo, (bpm * 10.0).round() as u16);
                if self.live {
                    self.send(Send::Control { target, tap: true }, flags, trace, execute)
                } else if flags.is_empty() {
                    podxt_live_drafts::stage_control(&mut self.targets, target);
                    let result = Ok(format!("Staged tempo at {bpm:.1} BPM."));
                    record(
                        &trace.child(Endpoint::Podxt),
                        PodxtAction::TapTempo,
                        &result,
                    );
                    result
                } else {
                    Err(blocked(
                        "Use tap-tempo INTERVAL_MS to stage tempo in Edit mode.",
                    ))
                }
            }
            ["load-amp-defaults", mode @ ("on" | "off")] => {
                let old = !self.keep_amp_settings;
                let enabled = *mode == "on";
                self.keep_amp_settings = !enabled;
                let child = trace.child(Endpoint::Podxt);
                child.podxt_extended_control(
                    crate::session_log::PodxtFileControl::LoadAmpDefaults,
                    crate::session_log::PodxtEditScope::Direct,
                    crate::session_log::PodxtGesture::Switch(crate::session_log::PodxtInput::Other),
                    Some(crate::session_log::PodxtEditValue::Switch(old)),
                    crate::session_log::PodxtEditValue::Switch(enabled),
                    Disposition::Applied,
                );
                child.finished(true);
                Ok(format!("Load Amp Defaults is {mode}."))
            }
            ["direct", operation, rest @ ..] => {
                let number = |text: &str| {
                    text.parse::<f64>()
                        .ok()
                        .filter(|value| value.is_finite())
                        .ok_or_else(|| blocked("Use a finite number."))
                };
                let (input, flags) = match (*operation, rest) {
                    ("set", [key, value, flags @ ..]) => {
                        (DirectInput::Set(key, number(value)?), flags)
                    }
                    ("choice", [key, choice, flags @ ..]) => {
                        let id = choice
                            .strip_prefix("0x")
                            .map_or_else(|| choice.parse(), |hex| u32::from_str_radix(hex, 16))
                            .map_err(|_| {
                                blocked("Use a numeric choice or hexadecimal model ID.")
                            })?;
                        (DirectInput::Choice(key, id), flags)
                    }
                    ("tap", [interval, flags @ ..]) => {
                        let bpm = interval
                            .parse::<u64>()
                            .ok()
                            .and_then(|ms| tapped_bpm(Duration::from_millis(ms)))
                            .ok_or_else(|| {
                                blocked("Use a tap interval from 1 to 2399 milliseconds.")
                            })?;
                        (DirectInput::Tap(bpm), flags)
                    }
                    ("eq-band", [band, hz, db, flags @ ..]) => {
                        let band = band
                            .parse::<usize>()
                            .ok()
                            .filter(|band| (1..=4).contains(band))
                            .ok_or_else(|| blocked("Use an EQ band from 1 to 4."))?;
                        (
                            DirectInput::EqBand(band - 1, number(hz)?, number(db)?),
                            flags,
                        )
                    }
                    ("reset-eq", flags) => (DirectInput::ResetEq, flags),
                    _ => {
                        return Err(blocked(
                            "Use direct set, choice, tap, eq-band, or reset-eq.",
                        ));
                    }
                };
                self.send(Send::Direct(input), flags, trace, execute)
            }
            ["linked-variax", "panel", name] => {
                let panel = Panel::parse(name)
                    .ok_or_else(|| blocked("Choose none, electric, acoustic or bass."))?;
                let old = std::mem::replace(&mut self.variax_panel, panel);
                trace.podxt_command(
                    PodxtAction::SelectLinkedVariaxPanel,
                    PodxtCommandInput::Cli,
                    if old == panel {
                        Disposition::NoOp
                    } else {
                        Disposition::Applied
                    },
                );
                Ok(format!("{}: {}", panel.label(), panel.fields().join(", ")))
            }
            [
                "linked-variax",
                control @ ("model" | "tone"),
                value,
                flags @ ..,
            ] => {
                let parameter = if *control == "model" {
                    ElectricControl::Model
                } else {
                    ElectricControl::Tone
                };
                let maximum = u32::from(parameter.maximum());
                let value = value
                    .parse::<u32>()
                    .ok()
                    .filter(|value| *value <= maximum)
                    .ok_or_else(|| {
                        blocked(format!("Use a linked {control} value from 0 to {maximum}."))
                    })?;
                self.send(
                    Send::Direct(DirectInput::LinkedVariax(parameter, value)),
                    flags,
                    trace,
                    execute,
                )
            }
            ["get-edit-buffer", args @ ..] => {
                let (decision, flags) = match args {
                    ["--discard", flags @ ..] => (SaveDecision::Discard, flags),
                    ["--keep-current", flags @ ..] => (SaveDecision::Keep, flags),
                    ["--save-to", path, flags @ ..] => (SaveDecision::SaveTo(path), flags),
                    _ => (SaveDecision::Default, args),
                };
                self.send(
                    Send::Patch(PatchCommand::Get, decision),
                    flags,
                    trace,
                    execute,
                )
            }
            ["send-edit-buffer", flags @ ..] => self.send(
                Send::Patch(PatchCommand::Send, SaveDecision::Default),
                flags,
                trace,
                execute,
            ),
            [
                verb @ ("copy-to-swap" | "paste-from-swap" | "exchange-swap"),
                flags @ ..,
            ] => {
                let action = match *verb {
                    "copy-to-swap" => SwapAction::Copy,
                    "paste-from-swap" => SwapAction::Paste,
                    _ => SwapAction::Exchange,
                };
                let command = PatchCommand::Swap(action);
                if command.sends(&self.swap) || *flags == ["--cancel"] {
                    self.send(
                        Send::Patch(command, SaveDecision::Default),
                        flags,
                        trace,
                        execute,
                    )
                } else {
                    let trace = trace.child(Endpoint::Podxt);
                    let result = if flags.is_empty() {
                        self.local_swap(action)
                    } else {
                        Err(blocked("This local Swap Buffer action takes no flags."))
                    };
                    record(&trace, command.action(), &result);
                    result
                }
            }
            [verb @ ("resend-whole-tone" | "replay-draft"), rest @ ..] => {
                let replay = *verb == "replay-draft";
                match rest {
                    ["--cancel"] => {
                        self.send(Send::WholeTone { backup: "", replay }, rest, trace, execute)
                    }
                    [backup, flags @ ..] => {
                        self.send(Send::WholeTone { backup, replay }, flags, trace, execute)
                    }
                    _ => Err(blocked(
                        "Supply VERIFIED_BACKUP --yes --confirm or --cancel.",
                    )),
                }
            }
            ["locker-stage", bundle, backup] => {
                let trace = trace.child(Endpoint::Podxt);
                let result = self.stage_locker(Path::new(bundle), Path::new(backup));
                record(&trace, PodxtAction::StageDeviceBundle, &result);
                result
            }
            ["discard", "locker-slot", slot, flags @ ..] => {
                self.discard("locker-slot", Some(slot), flags, trace)
            }
            ["discard", "manual", "--confirm"] => {
                self.manual = None;
                self.manual_dirty = false;
                Ok("Manual editor tone discarded.".into())
            }
            ["discard", area, flags @ ..] => self.discard(area, None, flags, trace),
            ["quit"] => Err(blocked(format!(
                "Pending PODxt changes: {}. Use confirmed discard or Undo before quitting.",
                self.pending().join("; ")
            ))),
            _ => Err(blocked(
                "Unknown PODxt session command or arguments. Use help.",
            )),
        }
    }

    fn local_swap(&mut self, action: SwapAction) -> Result<String, CommandError> {
        if action == SwapAction::Paste {
            return Ok("The PODxt Swap Buffer is empty.".into());
        }
        let tone = self
            .current_patch()
            .map_err(blocked)?
            .ok_or_else(|| blocked("Read or enter a PODxt tone first."))?;
        self.swap.apply(action, &tone).map_err(blocked)?;
        Ok("Copied the current tone to the PODxt Swap Buffer.".into())
    }

    pub(super) fn current_patch(&self) -> Result<Option<PodTone>, String> {
        if let Some(tone) = &self.manual {
            return Ok(Some(tone.clone()));
        }
        #[cfg(any(
            test,
            all(
                feature = "usb",
                any(target_os = "linux", target_os = "macos", target_os = "windows")
            )
        ))]
        if let Some(playing) = &self.playing {
            return playing.current_patch().map(Some);
        }
        Ok(None)
    }

    fn stage_locker(&mut self, bundle: &Path, backup: &Path) -> Result<String, CommandError> {
        if !self.locker.slots.is_empty() {
            return Err(blocked("Discard the existing Tone Locker changes first."));
        }
        let bundle = read_podxt_file(bundle)
            .and_then(PodBundleLibrary::parse)
            .map_err(|error| blocked(error.detail()))?;
        let library = load_complete_podxt_backup(backup)
            .map_err(blocked)?
            .entries
            .into_iter()
            .map(|entry| (entry.location.address(), entry.tone))
            .collect();
        self.locker
            .replace_staged(podxt_live_drafts::stage_bundle(&bundle, &library).map_err(blocked)?);
        Ok(format!(
            "{} Tone Locker slots staged.",
            self.locker.slots.len()
        ))
    }

    fn discard(
        &mut self,
        area: &str,
        slot: Option<&str>,
        flags: &[&str],
        trace: &Operation,
    ) -> Result<String, CommandError> {
        let action = match area {
            "staged" => PodxtAction::DiscardStagedEdits,
            "drafts" => PodxtAction::DiscardDraftsOnClose,
            "locker" => PodxtAction::RevertStagedSlots,
            "locker-slot" if slot.is_some() => PodxtAction::RevertSelectedSlot,
            _ => {
                return Err(blocked(
                    "Use discard staged|drafts|locker --confirm, or discard locker-slot SLOT --confirm.",
                ));
            }
        };
        let trace = trace.child(Endpoint::Podxt);
        let result = match flags {
            ["--cancel"] => Err((Disposition::Cancelled, "PODxt discard cancelled.".into())),
            ["--confirm"] if let Some(slot) = slot => {
                let location = Location::all(&BankKind::ALL)
                    .find(|location| location.slot_name().eq_ignore_ascii_case(slot));
                if location.is_some_and(|location| self.locker.discard_slot(location)) {
                    Ok("Staged Tone Locker slot discarded.".into())
                } else {
                    Err(blocked(
                        "Choose a staged Tone Locker slot such as 1A, 'AMP 1' or 'FX 1'.",
                    ))
                }
            }
            ["--confirm"] => {
                let message = match area {
                    "staged" => {
                        self.targets.clear();
                        "Staged controls discarded."
                    }
                    "drafts" => {
                        self.drafts.discard();
                        "Retained channel drafts discarded. The playing buffer was left as-is."
                    }
                    _ => {
                        self.locker.discard();
                        "Staged Tone Locker changes discarded."
                    }
                };
                Ok(message.into())
            }
            _ => Err(blocked("Discard requires --confirm.")),
        };
        if area == "locker" && result.is_ok() {
            trace.podxt_action(
                PodxtAction::DiscardLockerChangesOnClose,
                Disposition::Applied,
            );
        }
        record(&trace, action, &result);
        result
    }

    fn end(&mut self, flags: &[&str], trace: &Operation) -> Result<String, CommandError> {
        let trace = trace.child(Endpoint::Podxt);
        let result = match flags {
            ["--confirm"] => {
                self.live = false;
                self.targets.clear();
                self.drafts.end_attachment();
                #[cfg(all(
                    feature = "usb",
                    any(target_os = "linux", target_os = "macos", target_os = "windows")
                ))]
                {
                    self.follow_context = None;
                }
                #[cfg(any(
                    test,
                    all(
                        feature = "usb",
                        any(target_os = "linux", target_os = "macos", target_os = "windows")
                    )
                ))]
                {
                    self.playing = None;
                }
                Ok("PODxt edit session ended. Retained drafts still count as pending work.".into())
            }
            ["--cancel"] => Err((
                Disposition::Cancelled,
                "PODxt end edit session cancelled.".into(),
            )),
            _ => Err(blocked("Ending the edit session requires --confirm.")),
        };
        record(&trace, PodxtAction::EndEditSession, &result);
        result
    }

    fn send(
        &mut self,
        send: Send<'_>,
        flags: &[&str],
        trace: &Operation,
        execute: impl FnOnce(&mut Self, Send<'_>, &Operation) -> Result<String, CommandError>,
    ) -> Result<String, CommandError> {
        let trace = trace.child(Endpoint::Podxt);
        let result = if flags == ["--cancel"] {
            Err((
                Disposition::Cancelled,
                "PODxt device operation cancelled.".into(),
            ))
        } else if send.is_read() && flags != ["--yes"] {
            Err(blocked("Reading the PODxt playing tone requires --yes."))
        } else if !send.is_read()
            && !matches!(flags, ["--yes", "--confirm"] | ["--confirm", "--yes"])
        {
            Err(blocked("PODxt sends require both --yes and --confirm."))
        } else {
            send.admit(self).and_then(|()| {
                send.record(&trace, Disposition::Accepted);
                let result = execute(self, send, &trace);
                if result.is_ok() && matches!(send, Send::EnterLive) {
                    self.live = true;
                }
                result
            })
        };
        if matches!(send, Send::Undo) && matches!(&result, Err((Disposition::Cancelled, _))) {
            trace.podxt_action(PodxtAction::CancelLiveUndo, Disposition::Cancelled);
        }
        if result
            .as_ref()
            .is_ok_and(|message| message == DIRECT_QUEUED)
        {
            send.record(&trace, Disposition::Queued);
            return result;
        }
        send.record(&trace, result_disposition(&result));
        trace.finished(result.is_ok());
        result
    }
}

fn record(trace: &Operation, action: PodxtAction, result: &Result<String, CommandError>) {
    trace.podxt_command(action, PodxtCommandInput::Cli, result_disposition(result));
    trace.finished(result.is_ok());
}

fn result_disposition(result: &Result<String, CommandError>) -> Disposition {
    result
        .as_ref()
        .map_or_else(|(disposition, _)| *disposition, |_| Disposition::Applied)
}

#[cfg(test)]
mod input_tests {
    use super::*;

    #[test]
    fn a_second_session_reuses_the_same_injected_reader() {
        let cell = OnceLock::new();
        let (sender, receiver) = mpsc::channel();
        let first = shared_lines(&cell, || receiver);
        let second = shared_lines(&cell, || panic!("must not start a second reader"));
        assert!(std::ptr::eq(first, second));
        sender.send(Ok("first".into())).unwrap();
        sender.send(Ok("second".into())).unwrap();
        assert_eq!(first.lock().unwrap().recv().unwrap().unwrap(), "first");
        assert_eq!(second.lock().unwrap().recv().unwrap().unwrap(), "second");
    }

    #[test]
    fn quit_returns_while_input_producer_remains_open() {
        let (send, receive) = mpsc::channel();
        send.send(Ok("quit".into())).unwrap();
        let mut session = Session::default();
        let mut execute =
            |_: &mut Session, _: Send<'_>, _: &Operation| -> Result<String, CommandError> {
                panic!("quit does not execute a device operation")
            };
        session
            .run(
                LineSource::Script(receive),
                Vec::new(),
                Vec::new(),
                &Operation::begin(Endpoint::Podxt),
                (&mut execute, &mut |_, _, _| (false, None)),
            )
            .unwrap();
        assert!(send.send(Ok("unused".into())).is_err());
    }
}
