use super::*;
use crate::{
    device_stream::{
        FOLLOW_CONTROLLER_SETTLE, PODXT_PENDING_REPLY, PodxtEditorReadPolicy, TUNER_IN_TUNE_CENTS,
        TUNER_METER_LIMIT_CENTS, VariaxFollowPolicy,
    },
    session_log::{
        Control, EditorAction, PodxtAction, SharedWidget, TunerView, UiAction, WidgetInput,
    },
    session_patch::SessionCopies,
};
use line6_devices::family::{
    podxt::{self, ReadCommand, ReadUpdate},
    variax::FollowUpdate,
};
use line6_devices::gate::{GatePolicy, Operation};
use std::{
    cell::{Cell, RefCell},
    fmt,
    time::Instant,
};

fn choose_unsaved(
    request: &Request,
    stopping: impl Fn() -> bool,
) -> Result<super::FollowUnsavedChoice, String> {
    use super::FollowUnsavedChoice as Choice;
    use std::io::{IsTerminal, Write};
    if let Some(choice) = request.follow_unsaved {
        return Ok(choice);
    }
    let stdin = std::io::stdin();
    let stderr = std::io::stderr();
    if !stdin.is_terminal() || !stderr.is_terminal() {
        return Err("The standalone Variax model has unsaved changes. Use --if-unsaved save, --if-unsaved discard, or --if-unsaved cancel.".into());
    }
    let mut terminal = stderr.lock();
    write!(terminal, "Standalone Variax model has unsaved changes. Save, discard, or cancel this selection? Follow will continue. [save/discard/cancel] ")
        .and_then(|()| terminal.flush())
        .map_err(|error| format!("Cannot show the unsaved-model prompt: {error}"))?;
    let input = read_prompt_line(stopping)?;
    match input.trim().to_ascii_lowercase().as_str() {
        "save" | "s" => Ok(Choice::Save),
        "discard" | "d" => Ok(Choice::Discard),
        "cancel" | "c" => Ok(Choice::Cancel),
        _ => Err("Choose save, discard, or cancel for the unsaved standalone Variax model.".into()),
    }
}

fn read_prompt_line(stopping: impl Fn() -> bool) -> Result<String, String> {
    #[cfg(all(unix, feature = "usb"))]
    {
        use std::os::fd::AsRawFd;
        const POLL_INTERVAL: i32 = 50;
        let stdin = std::io::stdin();
        let fd = stdin.as_raw_fd();
        read_cancellable_prompt_line(
            stopping,
            || {
                let mut descriptor = libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: descriptor points to one initialized pollfd for this call.
                let ready = unsafe { libc::poll(&mut descriptor, 1, POLL_INTERVAL) };
                if ready < 0 {
                    let error = std::io::Error::last_os_error();
                    if error.kind() == std::io::ErrorKind::Interrupted {
                        return Ok(false);
                    }
                    return Err(format!("Cannot wait for the unsaved-model choice: {error}"));
                }
                Ok(ready > 0 && descriptor.revents & (libc::POLLIN | libc::POLLHUP) != 0)
            },
            || {
                let mut buffer = [0u8; 256];
                // SAFETY: buffer is writable for its full length and fd is stdin.
                let read = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
                if read < 0 {
                    let error = std::io::Error::last_os_error();
                    if error.kind() == std::io::ErrorKind::Interrupted {
                        return Ok(Some(Vec::new()));
                    }
                    return Err(format!("Cannot read the unsaved-model choice: {error}"));
                }
                if read == 0 {
                    return Ok(None);
                }
                Ok(Some(buffer[..read as usize].to_vec()))
            },
        )
    }

    #[cfg(not(all(unix, feature = "usb")))]
    {
        use std::io::BufRead;
        if stopping() {
            return Err("Follow cancelled while waiting for the unsaved-model choice.".into());
        }
        let mut input = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut input)
            .map(|_| input)
            .map_err(|error| format!("Cannot read the unsaved-model choice: {error}"))
    }
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn read_cancellable_prompt_line(
    stopping: impl Fn() -> bool,
    mut wait_readable: impl FnMut() -> Result<bool, String>,
    mut read_available: impl FnMut() -> Result<Option<Vec<u8>>, String>,
) -> Result<String, String> {
    let mut input = Vec::new();
    loop {
        if stopping() {
            return Err("Follow cancelled while waiting for the unsaved-model choice.".into());
        }
        if !wait_readable()? {
            continue;
        }
        let Some(bytes) = read_available()? else {
            return Ok(String::from_utf8_lossy(&input).into_owned());
        };
        for byte in bytes {
            if byte == b'\n' {
                return Ok(String::from_utf8_lossy(&input).into_owned());
            }
            input.push(byte);
        }
    }
}

mod podxt_draft;
mod replay;

struct FollowSessionPolicy {
    library_download: bool,
}

impl GatePolicy for FollowSessionPolicy {
    fn allows(&self, operation: Operation) -> bool {
        VariaxFollowPolicy.allows(operation)
            || self.library_download
                && crate::variax_editor_library::Action::Refresh.allows(operation)
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(in crate::cli_device) enum Event {
    Preset {
        bank: &'static str,
        slot: u8,
    },
    Volume {
        value: u8,
    },
    Tone {
        value: u8,
    },
    TuningOverride {
        enabled: bool,
    },
    Connected,
    Disconnected,
    DspOverload,
    MidiQueueOverflow,
    Clip,
    Tap,
    Channel {
        label: String,
    },
    Controller {
        number: u8,
        value: u8,
    },
    TunerMode {
        active: bool,
    },
    Save {
        bank: &'static str,
        slot: String,
    },
    SavedTone {
        bank: &'static str,
        slot: String,
        name: String,
    },
    BaselineProgress {
        read: usize,
        total: usize,
    },
    StartupSelection {
        bank_match: &'static str,
        matches: Option<u8>,
        bank: Option<u8>,
        slot: Option<u8>,
    },
    CurrentTone {
        name: String,
    },
    Tuner {
        note: Option<&'static str>,
        cents: Option<i16>,
        #[serde(rename = "pitch_status")]
        status: &'static str,
    },
    Warning {
        detail: String,
    },
    Backup {
        path: std::path::PathBuf,
        complete: bool,
        captured_entries: usize,
    },
    Ended {
        outcome: &'static str,
    },
    Error {
        state: State,
        detail: String,
    },
}

impl Event {
    pub(in crate::cli_device) fn status(&self) -> Status {
        match self {
            Self::Ended { outcome: "stopped" } => Status::Cancelled,
            Self::Ended {
                outcome: "disconnected",
            } => Status::Incomplete,
            Self::Backup {
                complete: false, ..
            } => Status::Incomplete,
            Self::Error { state, .. } => state.status(),
            _ => Status::Ok,
        }
    }

    pub(in crate::cli_device) fn error(&self) -> Option<&str> {
        match self {
            Self::Ended { outcome: "stopped" } => Some("Device stream stopped."),
            Self::Ended {
                outcome: "disconnected",
            } => Some("Device disconnected during the stream."),
            Self::Error { detail, .. } => Some(detail),
            _ => None,
        }
    }

    pub(in crate::cli_device) fn write(
        &self,
        unit: &str,
        json: bool,
        analog: bool,
        output: &mut impl std::io::Write,
    ) -> Result<(), CommandError> {
        crate::cli_output::write_output(
            output,
            format_args!("{}\n", self.render(unit, json, analog)?),
        )
    }

    pub(in crate::cli_device) fn render(
        &self,
        unit: &str,
        json: bool,
        analog: bool,
    ) -> Result<String, String> {
        if json {
            #[derive(Serialize)]
            struct Line<'a> {
                unit: &'a str,
                #[serde(flatten)]
                event: &'a Event,
            }
            Envelope::new(self.status(), self.error(), Line { unit, event: self })
                .render()
                .map_err(|error| error.detail)
        } else if analog
            && let Self::Tuner {
                note: Some(note),
                cents: Some(cents),
                status,
            } = self
        {
            let limit = TUNER_METER_LIMIT_CENTS;
            let position = ((*cents).clamp(-limit, limit) + limit + 2) / 5;
            let mut meter = ['·'; 21];
            meter[10] = '|';
            meter[position as usize] = '▲';
            let meter: String = meter.into_iter().collect();
            Ok(format!(
                "{unit}  {note}  −50 [{meter}] +50 cents ({status})"
            ))
        } else {
            Ok(format!("{unit}  {self}"))
        }
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preset { bank, slot } => write!(f, "Preset {bank} {slot}"),
            Self::Volume { value } => write!(f, "Volume {value}"),
            Self::Tone { value } => write!(f, "Tone {value}"),
            Self::TuningOverride { enabled } => write!(f, "Tuning override {}", on_off(*enabled)),
            Self::Connected => f.write_str("Guitar connected"),
            Self::Disconnected => f.write_str("Guitar disconnected"),
            Self::DspOverload => f.write_str("DSP overload"),
            Self::MidiQueueOverflow => f.write_str("MIDI queue overflow"),
            Self::Clip => f.write_str("Clip"),
            Self::Tap => f.write_str("Tap"),
            Self::Channel { label } => write!(f, "Channel {label}"),
            Self::Controller { number, value } => write!(f, "Control {number} = {value}"),
            Self::TunerMode { active } => write!(f, "Tuner mode {}", on_off(*active)),
            Self::Save { bank, slot } => write!(f, "Save at {bank} {slot}"),
            Self::SavedTone { bank, slot, name } => write!(f, "Refreshed {bank} {slot} {name:?}"),
            Self::BaselineProgress { read, total } => {
                write!(f, "Reading guitar library: program {read} of {total}")
            }
            Self::StartupSelection {
                bank_match,
                matches,
                bank,
                slot,
            } => match (bank, slot, matches) {
                (Some(bank), Some(slot), _) => {
                    write!(f, "Guitar startup: bank {bank}, slot {slot}")
                }
                (Some(bank), None, Some(0)) => write!(
                    f,
                    "Guitar startup: bank {bank}, edited; move the selector to identify a slot"
                ),
                (Some(bank), None, _) => write!(
                    f,
                    "Guitar startup: bank {bank}, slot ambiguous; move the selector to identify it"
                ),
                _ => write!(
                    f,
                    "Guitar startup: bank {bank_match}; move the selector to identify it"
                ),
            },
            Self::CurrentTone { name } => write!(f, "Playing tone {name:?}"),
            Self::Tuner {
                note: Some(note),
                cents: Some(cents),
                status,
            } => {
                write!(f, "{note} {cents:+} cents ({status})")
            }
            Self::Tuner {
                note: Some(note),
                cents: None,
                status,
            } => write!(f, "{note} ({status})"),
            Self::Tuner {
                note: None, status, ..
            } => f.write_str(status),
            Self::Backup {
                path,
                complete,
                captured_entries,
            } => {
                let outcome = if *complete { "succeeded" } else { "failed" };
                write!(
                    f,
                    "Library backup {outcome}. Entries captured: {captured_entries}. Saved in {}.",
                    path.display()
                )
            }
            Self::Warning { detail } => f.write_str(detail),
            Self::Ended { outcome } => write!(f, "Session ended ({outcome})."),
            Self::Error { detail, .. } => f.write_str(detail),
        }
    }
}

fn on_off(active: bool) -> &'static str {
    if active { "on" } else { "off" }
}

fn guitar_event(update: FollowUpdate) -> Event {
    match update {
        FollowUpdate::ProgramChange(preset) => Event::Preset {
            bank: preset.bank_name(),
            slot: preset.slot() + 1,
        },
        FollowUpdate::Volume(value) => Event::Volume { value },
        FollowUpdate::TonePosition(value) => Event::Tone { value },
        FollowUpdate::TuningOverride(enabled) => Event::TuningOverride { enabled },
        FollowUpdate::Connected => Event::Connected,
        FollowUpdate::Disconnected => Event::Disconnected,
        FollowUpdate::DspOverload => Event::DspOverload,
        FollowUpdate::MidiQueueOverflow => Event::MidiQueueOverflow,
        FollowUpdate::Clip => Event::Clip,
    }
}

fn pod_event(update: ReadUpdate) -> Option<Event> {
    Some(match update {
        ReadUpdate::Current(tone) => Event::CurrentTone { name: tone.name() },
        ReadUpdate::Stored(stored) => Event::SavedTone {
            bank: stored.location.kind().slug(),
            slot: stored.location.label(),
            name: stored.tone.name(),
        },
        ReadUpdate::SaveNotice(slot) => Event::Save {
            bank: slot.kind().slug(),
            slot: slot.label(),
        },
        ReadUpdate::Tuner(pair) => {
            let name = pair.note.map(podxt::tuner_note_name);
            let note = name.filter(|&name| name != "-");
            let cents = note.and(pair.deviation).map(|raw| raw as i16);
            let status = match (name, cents) {
                (Some("-"), _) => "No signal",
                (_, Some(cents)) if cents < -TUNER_IN_TUNE_CENTS => "Flat",
                (_, Some(cents)) if cents > TUNER_IN_TUNE_CENTS => "Sharp",
                (_, Some(_)) => "In tune",
                _ => "Waiting for pitch",
            };
            Event::Tuner {
                note,
                cents,
                status,
            }
        }
        ReadUpdate::TunerMode(active) => Event::TunerMode { active },
        ReadUpdate::Controller { number, value } => Event::Controller { number, value },
        ReadUpdate::Clip => Event::Clip,
        ReadUpdate::Tap => Event::Tap,
        ReadUpdate::Channel(channel) => Event::Channel {
            label: channel.label(),
        },
        ReadUpdate::FollowWarning(detail) => Event::Warning { detail },
        ReadUpdate::LibraryStarted
        | ReadUpdate::RefreshProgram(_)
        | ReadUpdate::RefreshSelection { .. }
        | ReadUpdate::Packs(_)
        | ReadUpdate::Globals(_) => return None,
    })
}

#[derive(Clone, Copy)]
enum Stream {
    Variax,
    Podxt(ReadCommand),
}

struct FollowDecisions<'a, Proceed, ChooseUnsaved> {
    proceed: Proceed,
    choose_unsaved: ChooseUnsaved,
    podxt_drafts: &'a podxt_draft::Drafts,
}

impl Stream {
    fn profile(self) -> ProductProfile {
        match self {
            Self::Variax => ProductProfile::Variax600,
            Self::Podxt(_) => ProductProfile::PodxtLive,
        }
    }

    fn record(self, trace: &Trace, disposition: Disposition, start: bool) {
        match self {
            Self::Variax => trace.variax_editor(
                EditorAction::Follow {
                    old: !start,
                    new: start,
                    input: WidgetInput::Other,
                },
                disposition,
            ),
            Self::Podxt(ReadCommand::Tuner) => trace.podxt_action(
                if start {
                    PodxtAction::OpenTuner
                } else {
                    PodxtAction::StopTuner
                },
                disposition,
            ),
            Self::Podxt(_) => trace.podxt_action(PodxtAction::FollowPlayingTone, disposition),
        }
    }

    fn on_link(
        self,
        link: &mut dyn Link,
        trace: &Trace,
        drafts: &mut replay::Drafts,
        stopping: impl Fn() -> bool,
        mut publish: impl FnMut(Event),
        decisions: FollowDecisions<
            impl FnOnce() -> bool,
            impl FnMut() -> Result<super::FollowUnsavedChoice, String>,
        >,
    ) -> Result<&'static str, Failure> {
        let FollowDecisions {
            proceed,
            mut choose_unsaved,
            podxt_drafts,
        } = decisions;
        let mut log = Quiet;
        match self {
            Self::Variax => {
                let policy = FollowSessionPolicy {
                    library_download: drafts.needs_baseline_download(),
                };
                let mut session = Session::new(link, &policy, &mut log);
                session.log_packets = false;
                let cleanup_failed = Cell::new(false);
                let disconnected = Cell::new(false);
                let last_program = Cell::new(None);
                let publish = RefCell::new(&mut publish);
                let latest = Cell::new(None);
                let pending = Cell::new(None);
                let standalone_edit_failure = RefCell::new(None);
                let drafts = RefCell::new(drafts);
                let result = variax::follow_after_identity(
                    &mut session,
                    &stopping,
                    |update| {
                        let now = Instant::now();
                        match update {
                            FollowUpdate::ProgramChange(preset) => {
                                last_program.set(Some(now));
                                pending.set(None);
                                if drafts.borrow().is_standalone()
                                    || !drafts.borrow().is_ready()
                                    || drafts
                                        .borrow()
                                        .selection(replay::position(preset))
                                        .is_some()
                                {
                                    latest.set(Some(preset));
                                    return;
                                }
                                latest.set(None);
                                drafts.borrow_mut().note_selection(replay::position(preset));
                            }
                            FollowUpdate::TonePosition(_)
                                if latest.get().is_some()
                                    || pending.get().is_some()
                                    || last_program.get().is_some_and(|changed| {
                                        now.duration_since(changed) <= FOLLOW_CONTROLLER_SETTLE
                                    }) =>
                            {
                                return;
                            }
                            FollowUpdate::TonePosition(value) => {
                                if let Err(error) = drafts.borrow_mut().apply_tone_position(value) {
                                    *standalone_edit_failure.borrow_mut() = Some(error);
                                    return;
                                }
                            }
                            FollowUpdate::Volume(_)
                                if latest.get().is_some()
                                    || pending.get().is_some()
                                    || last_program.get().is_some_and(|changed| {
                                        now.duration_since(changed) <= FOLLOW_CONTROLLER_SETTLE
                                    }) =>
                            {
                                return;
                            }
                            FollowUpdate::Disconnected => disconnected.set(true),
                            _ => (),
                        }
                        publish.borrow_mut()(guitar_event(update));
                    },
                    || cleanup_failed.set(true),
                    |_| {},
                    |session| {
                        if stopping() {
                            return Ok(());
                        }
                        if let Some(error) = standalone_edit_failure.borrow_mut().take() {
                            return Err(error);
                        }
                        let now = session.link.elapsed();
                        if !drafts.borrow().is_ready() {
                            let startup = drafts.borrow_mut().download_baseline(
                                session,
                                &stopping,
                                |read, total| {
                                    publish.borrow_mut()(Event::BaselineProgress { read, total });
                                },
                            )?;
                            if let Some(selection) = startup {
                                use line6_devices::family::variax::editor_library::StartupSelection;
                                trace.variax_startup_selection(selection);
                                let (bank_match, matches, bank, slot) = match selection {
                                    StartupSelection::Unknown => ("missing", None, None, None),
                                    StartupSelection::DuplicateBank => {
                                        ("duplicate", None, None, None)
                                    }
                                    StartupSelection::Bank {
                                        bank,
                                        matches,
                                        slot,
                                    } => (
                                        "unique",
                                        Some(matches),
                                        Some(bank),
                                        slot.map(|slot| slot.slot()),
                                    ),
                                };
                                publish.borrow_mut()(Event::StartupSelection {
                                    bank_match,
                                    matches,
                                    bank,
                                    slot,
                                });
                            }
                            if let Some(preset) = latest.get() {
                                if drafts.borrow().is_standalone()
                                    || drafts
                                        .borrow()
                                        .selection(replay::position(preset))
                                        .is_some()
                                {
                                    let deadline = last_program.get().unwrap_or_else(Instant::now)
                                        + drafts.borrow().settle_time(preset);
                                    pending.set(Some((
                                        preset,
                                        now + deadline.saturating_duration_since(Instant::now()),
                                    )));
                                } else {
                                    latest.set(None);
                                    drafts.borrow_mut().note_selection(replay::position(preset));
                                    publish.borrow_mut()(guitar_event(
                                        FollowUpdate::ProgramChange(preset),
                                    ));
                                }
                            }
                        }
                        if let Some(preset) = latest.take()
                            && pending
                                .get()
                                .is_none_or(|(pending_preset, _)| pending_preset != preset)
                        {
                            pending.set(Some((preset, now + drafts.borrow().settle_time(preset))));
                        }
                        if let Some((preset, _)) = pending.get().filter(|(_, ready)| now >= *ready)
                        {
                            pending.set(None);
                            let position = replay::position(preset);
                            let previous = drafts.borrow().selected_position();
                            let decision = {
                                let drafts = drafts.borrow();
                                crate::session_patch::follow_physical_selection_decision(
                                    drafts.is_standalone(),
                                    drafts.needs_save(),
                                    crate::variax_live_buffer::FOLLOW_DRAFT_REPLAY_LOCKED,
                                )
                            };
                            match decision {
                                crate::session_patch::FollowSelectionDecision::AskSave => {
                                    let choice = choose_unsaved()?;
                                    if stopping() {
                                        return Err(Failure::cancelled().detail);
                                    }
                                    if choice == super::FollowUnsavedChoice::Cancel {
                                        replay::cancel_selection(trace, preset, previous);
                                        let draft = drafts
                                            .borrow_mut()
                                            .resolve_unsaved(choice)?
                                            .expect("Cancel keeps the standalone model for replay");
                                        drafts.borrow_mut().restore_selection(previous);
                                        replay::send_buffer(session, trace, &draft, &stopping)?;
                                        return Ok(());
                                    }
                                    drafts.borrow_mut().resolve_unsaved(choice)?;
                                }
                                crate::session_patch::FollowSelectionDecision::RestoreLibrary => {
                                    drafts.borrow_mut().close_standalone();
                                }
                                crate::session_patch::FollowSelectionDecision::Resume => {}
                            }
                            if let Some(draft) = drafts.borrow().send(position) {
                                replay::send(session, trace, preset, previous, draft, &stopping)?;
                            }
                            drafts.borrow_mut().note_selection(position);
                            publish.borrow_mut()(guitar_event(FollowUpdate::ProgramChange(preset)));
                        }
                        Ok(())
                    },
                    proceed,
                );
                result.map_err(|detail| {
                    if cleanup_failed.get() {
                        Failure {
                            state: State::CleanupFailed,
                            detail,
                        }
                    } else if stopping() {
                        Failure::cancelled()
                    } else {
                        incomplete(detail)
                    }
                })?;
                Ok(if disconnected.get() {
                    "disconnected"
                } else {
                    "stopped"
                })
            }
            Self::Podxt(command) => {
                let _ = &mut choose_unsaved;
                let policy = podxt_draft::Policy(command, !podxt_drafts.is_empty());
                let mut session = Session::new(link, &policy, &mut log);
                session.log_packets = false;
                let mut outstanding = false;
                let publish = |update| {
                    if let Some(event) = pod_event(update) {
                        publish(event);
                    }
                };
                let result = if podxt_drafts.is_empty() {
                    podxt::read_live_after_identity(
                        &mut session,
                        command,
                        &stopping,
                        &mut outstanding,
                        publish,
                        proceed,
                    )
                } else {
                    podxt::follow_after_identity(
                        &mut session,
                        &stopping,
                        &mut outstanding,
                        publish,
                        proceed,
                        |session, channel| {
                            podxt_draft::select(session, podxt_drafts, channel, trace)
                        },
                    )
                };
                match result {
                    Ok(()) => Ok(if stopping() { "stopped" } else { "completed" }),
                    Err(detail)
                        if matches!(command, ReadCommand::Tuner)
                            && (detail.starts_with("Tuner off failed:")
                                || detail.contains(" Tuner off also failed:")) =>
                    {
                        Err(Failure {
                            state: State::CleanupFailed,
                            detail,
                        })
                    }
                    Err(detail) if outstanding => {
                        Err(incomplete(format!("{detail} {PODXT_PENDING_REPLY}")))
                    }
                    Err(detail) if stopping() && detail == "PODxt read cancelled." => Ok("stopped"),
                    Err(detail) => Err(incomplete(detail)),
                }
            }
        }
    }
}

#[cfg(test)]
pub(in crate::cli_device) fn run<B: Backend>(
    request: &Request,
    trace: &Trace,
    inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
    backend: &B,
    emit: impl FnMut(&str, Event) -> Result<(), CommandError>,
) -> Result<(), CommandError> {
    run_with_offer(request, trace, inventory, backend, emit, |_| Ok(None))
}

pub(in crate::cli_device) fn run_with_offer<B: Backend>(
    request: &Request,
    trace: &Trace,
    inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
    backend: &B,
    mut emit: impl FnMut(&str, Event) -> Result<(), CommandError>,
    resolve: impl FnOnce(&UnitReport) -> Result<Option<Request>, CommandError>,
) -> Result<(), CommandError> {
    let stream = match (request.family, &request.action) {
        (Some(DeviceFamily::VariaxWorkbench), Action::Follow) => Stream::Variax,
        (Some(DeviceFamily::PodXt), Action::Follow) => Stream::Podxt(ReadCommand::Follow),
        (Some(DeviceFamily::PodXt), Action::Tuner) => Stream::Podxt(ReadCommand::Tuner),
        _ => unreachable!("stream command requires a supported family"),
    };
    let trace = trace.child(if matches!(stream, Stream::Variax) {
        Endpoint::Variax
    } else {
        Endpoint::Podxt
    });
    stream.record(
        &trace,
        if request.yes {
            Disposition::Accepted
        } else {
            Disposition::Blocked
        },
        true,
    );
    if request.analog {
        let widget = SharedWidget::TunerView {
            old: TunerView::Digital,
            new: TunerView::Analog,
        };
        trace.ui(
            Control::SharedWidget,
            UiAction::SharedWidget {
                input: WidgetInput::Other,
                gesture: widget.gesture(),
                widget,
            },
            Disposition::Applied,
        );
    }
    let result = if request.yes {
        let retain = |observation: &line6_devices::session::Observation| {
            use line6_devices::session::{Outcome, Stage};
            !matches!(
                (observation.stage, observation.outcome),
                (Stage::Poll, Outcome::Started | Outcome::NoPacket)
            )
        };
        let admitted = trace.observe_device_filtered(retain, || {
            run_if_unlocked(Gate::OsDiscovery, || {
                let run = || {
                    run_if_unlocked(Gate::CurrentSettingsRead, || {
                        let preferences = crate::session_log::default_data_root()
                            .map(|root| root.join("editor-preferences.txt"));
                        let mut drafts = replay::prepare(request, preferences.as_deref())?;
                        let podxt_drafts = podxt_draft::prepare(request)?;
                        let bridges = discover(&trace, inventory)?;
                        let mut candidates = list(&bridges).units;
                        let index = select(request, &candidates)?[0];
                        let mut selected = candidates.swap_remove(index);
                        let unit = &selected.id;
                        let bridge = crate::cli_device::bridge_for(&bridges, index);
                        let location = bridge.location.as_ref().ok_or_else(|| {
                            bridge
                                .detail
                                .as_deref()
                                .unwrap_or("The device route is unavailable.")
                        })?;
                        let mut resolve = Some(resolve);
                        selected.state = State::Verified;
                        loop {
                            let lease = backend.begin().map_err(|error| error.detail)?;
                            let output_failed = Cell::new(false);
                            let mut output_error = None;
                            let stopping = || backend.stopping() || output_failed.get();
                            trace.connection(
                                ConnectionRoute::Unspecified,
                                ConnectionStage::Follow,
                                Outcome::Started,
                            );
                            let mut choice = Ok(None);
                            let result = backend.with_link(
                                &lease,
                                location,
                                stream.profile(),
                                &trace,
                                |link| {
                                    stream.on_link(
                                        link,
                                        &trace,
                                        &mut drafts,
                                        stopping,
                                        |event| {
                                            if !stopping()
                                                && let Err(error) = emit(unit, event)
                                            {
                                                output_error = Some(error);
                                                output_failed.set(true);
                                            }
                                        },
                                        FollowDecisions {
                                            proceed: || {
                                                if let Some(resolve) = resolve.take() {
                                                    choice = resolve(&selected);
                                                }
                                                matches!(choice, Ok(None))
                                            },
                                            choose_unsaved: || choose_unsaved(request, stopping),
                                            podxt_drafts: &podxt_drafts,
                                        },
                                    )
                                },
                            );
                            let stopped = stopping();
                            if stopped {
                                stream.record(&trace, Disposition::Cancelled, false);
                            }
                            drop(lease);
                            if result.is_err() || stopped {
                                return Ok(finish(unit, &trace, result, output_error, &mut emit));
                            }
                            match choice {
                                Ok(Some(backup)) => {
                                    let report = super::run(
                                        &backup,
                                        &trace,
                                        || Ok(vec![bridge.clone()]),
                                        backend,
                                    );
                                    let status = report.status();
                                    let published =
                                        report.units.first().and_then(|unit| unit.backup.as_ref());
                                    if let Some(backup) = published
                                        && let Err(error) = emit(
                                            unit,
                                            Event::Backup {
                                                path: backup.path.clone(),
                                                complete: backup.complete,
                                                captured_entries: backup.captured_entries,
                                            },
                                        )
                                    {
                                        return Ok(Err(error));
                                    }
                                    if let Some(mut error) = report.error {
                                        error.status = status;
                                        return Ok(Err(error));
                                    }
                                }
                                Ok(None) => {
                                    return Ok(finish(
                                        unit,
                                        &trace,
                                        result,
                                        output_error,
                                        &mut emit,
                                    ));
                                }
                                Err(error) => return Ok(Err(error)),
                            }
                        }
                    })
                };
                match stream {
                    Stream::Variax => run_if_unlocked(Gate::IdentityRequest, run),
                    Stream::Podxt(ReadCommand::Follow) if !is_locked(Gate::FullBackupRead) => {
                        run_if_unlocked(Gate::FullBackupRead, run)
                    }
                    Stream::Podxt(_) => run(),
                }
            })
        });
        match admitted {
            Ok(result) => result,
            Err(detail) => Err(crate::cli_device::admission_error(detail)),
        }
    } else {
        Err(CommandError::refused(STREAM_CONSENT))
    };
    trace.finished(result.is_ok());
    result
}

fn finish(
    unit: &str,
    trace: &Trace,
    result: Result<&'static str, Failure>,
    output_error: Option<CommandError>,
    emit: &mut impl FnMut(&str, Event) -> Result<(), CommandError>,
) -> Result<(), CommandError> {
    use Outcome as O;
    let (event, outcome, error) = match result {
        Ok("disconnected") => (
            Event::Ended {
                outcome: "disconnected",
            },
            O::Detached,
            None,
        ),
        Ok("stopped")
        | Err(Failure {
            state: State::Cancelled,
            ..
        }) => (Event::Ended { outcome: "stopped" }, O::Cancelled, None),
        Ok(outcome) => (Event::Ended { outcome }, O::Observed, None),
        Err(Failure { state, detail }) => (
            Event::Error {
                state,
                detail: detail.clone(),
            },
            if state == State::CleanupFailed {
                O::CleanupFailed
            } else {
                O::Failed
            },
            Some(detail),
        ),
    };
    trace.connection(
        ConnectionRoute::Unspecified,
        ConnectionStage::Follow,
        outcome,
    );
    match (output_error.map_or_else(|| emit(unit, event), Err), error) {
        (Err(output_error), Some(detail)) if outcome == O::CleanupFailed => {
            Err(output_error.with_failed_cleanup(&detail))
        }
        (Err(output_error), _) => Err(output_error),
        (Ok(()), Some(detail)) => Err(detail.into()),
        (Ok(()), None) => Ok(()),
    }
}

#[cfg(test)]
mod tests;
