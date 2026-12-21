use super::*;

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(in crate::cli_device) mod live;
mod patch;
use crate::{
    cli_device::{
        podxt_edit::intent,
        podxt_session::{DirectInput, Send, Session as EditSession},
    },
    hardware_gates::{PodxtEditorRead, PodxtEditorWrite},
    podxt_live_actions::{WholeToneWrite, direct},
};
use line6_devices::family::podxt::{
    self, EditorBuffer, EditorEdit, LiveTarget, TonePayload, VerifiedToneBackup, WholeToneSource,
};

pub(in crate::cli_device) struct Playing {
    attachment: Location,
    original: EditorBuffer,
    current: EditorBuffer,
    patch_models: Option<crate::pod_preset::PodTone>,
}

/// Acquire the same discovered attachment and rig lease used by one-shot work,
/// and keep them for one Live input session.
#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(in crate::cli_device) fn with_live_session<B: Backend, T>(
    unit: Option<&str>,
    trace: &Trace,
    inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
    backend: &B,
    session: impl FnOnce(&super::podxt_live::LiveHandle, Location) -> Result<T, Failure>,
) -> Result<T, Failure> {
    run_if_unlocked(Gate::CurrentSettingsRead, || {
        let bridges = discover(trace, inventory)?;
        let candidates = list(&bridges).units;
        let index = select_units(Some(DeviceFamily::PodXt), unit, &candidates)?[0];
        let bridge = crate::cli_device::bridge_for(&bridges, index);
        Ok(trace.observe_device(|| {
            let location = bridge.location.as_ref().ok_or_else(|| {
                Failure::refused(
                    bridge
                        .detail
                        .as_deref()
                        .unwrap_or("Device route unavailable."),
                )
            })?;
            let lease = backend.begin()?;
            backend.with_podxt_live(&lease, location, trace, |handle| {
                session(handle, location.clone())
            })
        }))
    })
    .map_err(Failure::refused)?
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(in crate::cli_device) fn accept_live_initial(
    editor: &mut EditSession,
    location: Location,
    handle: &super::podxt_live::LiveHandle,
) -> String {
    let buffer = handle.initial.clone();
    let channel = buffer.channel.label();
    editor.follow_context = Some((location.clone(), buffer.packs));
    editor.drafts.set_history_baseline(&buffer);
    editor.playing = Some(Playing {
        attachment: location,
        original: buffer.clone(),
        current: buffer,
        patch_models: None,
    });
    if !editor.manual_dirty {
        editor.manual = None;
    }
    format!("{channel}: playing tone read. PODxt session is in Live mode.")
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(in crate::cli_device) fn verify_live_reattachment(
    editor: &mut EditSession,
    location: &Location,
    handle: &super::podxt_live::LiveHandle,
) -> Result<(), Failure> {
    let playing = editor
        .playing
        .as_mut()
        .ok_or_else(|| Failure::refused("The Live buffer is no longer available."))?;
    if &playing.attachment != location {
        return Err(Failure::refused(
            "The PODxt attachment changed during reattachment.",
        ));
    }
    if playing.current.channel != handle.initial.channel {
        playing.original = handle.initial.clone();
        editor.drafts.set_history_baseline(&handle.initial);
    } else if playing.current.packs != handle.initial.packs
        || !crate::podxt_live_actions::restore::same_tone(&playing.current, &handle.initial)
    {
        editor.drafts.observe_playing_snapshot();
    }
    playing.current = handle.initial.clone();
    editor.follow_context = Some((location.clone(), handle.initial.packs));
    playing.patch_models = None;
    Ok(())
}

/// Apply Follow events that do not require a notification-driven device read.
#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(in crate::cli_device) fn apply_live_follow(
    editor: &mut EditSession,
    notice: podxt::FollowNotice,
) -> Option<String> {
    apply_live_update(editor, notice.update()?)
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(in crate::cli_device) fn apply_live_update(
    editor: &mut EditSession,
    update: podxt::ReadUpdate,
) -> Option<String> {
    match update {
        podxt::ReadUpdate::Current(mut tone) => {
            let playing = editor.playing.as_mut()?;
            tone.raw[7..23].copy_from_slice(&playing.current.tone.raw[7..23]);
            playing.current.tone = tone;
            playing.patch_models = None;
            editor.drafts.observe_playing_snapshot();
            Some("PODxt playing tone refreshed.".into())
        }
        podxt::ReadUpdate::Stored(stored) => {
            editor.drafts.reset_history(stored.location);
            editor.drafts.attached.remove(&stored.location.address());
            if stored.location.kind() != podxt::BankKind::Tones {
                return None;
            }
            let current = if let Some(playing) = editor.playing.as_mut() {
                let mut current = playing.current.clone();
                current.channel = stored.location;
                current.tone.raw[7..23].copy_from_slice(&stored.tone.raw[7..23]);
                playing.current = current.clone();
                playing.original = current.clone();
                playing.patch_models = None;
                current
            } else {
                let (attachment, packs) = editor.follow_context.clone()?;
                let current = EditorBuffer {
                    channel: stored.location,
                    tone: stored.tone,
                    packs,
                };
                editor.playing = Some(Playing {
                    attachment,
                    original: current.clone(),
                    current: current.clone(),
                    patch_models: None,
                });
                current
            };
            editor.drafts.set_history_baseline(&current);
            Some(format!(
                "PODxt saved tone {} refreshed.",
                stored.location.label()
            ))
        }
        podxt::ReadUpdate::Controller { number, value } => {
            let playing = editor.playing.as_mut()?;
            let before = playing.current.clone();
            crate::podxt_live_actions::apply_follow_controller(
                &mut playing.current.tone,
                number,
                value,
            );
            if number != 7
                && let Some(payload) = playing.current.changed_draft_from(&before)
            {
                editor
                    .drafts
                    .mark_unsynchronized(playing.current.channel, payload);
            }
            editor.drafts.observe_playing_snapshot();
            playing.patch_models = None;
            Some(format!("PODxt control {number} changed to {value}."))
        }
        podxt::ReadUpdate::Channel(channel) => {
            editor.drafts.observe_playing_snapshot();
            editor.playing = None;
            Some(format!(
                "PODxt channel changed to {}. Recover before editing.",
                channel.label()
            ))
        }
        _ => None,
    }
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(in crate::cli_device) fn prepare_live_direct(
    editor: &EditSession,
    send: Send<'_>,
) -> Result<(EditorBuffer, direct::Transaction), Failure> {
    let before = editor
        .playing
        .as_ref()
        .ok_or_else(|| Failure::refused("Enter Live to read the playing buffer before editing."))?
        .current
        .clone();
    let transaction = match send {
        Send::History(action) => {
            let target = editor
                .drafts
                .history_target(&before, action)
                .ok_or_else(|| Failure::refused("The history step is no longer available."))?;
            crate::podxt_live_actions::restore::Restore::prepare(&before, target)
                .map(direct::Transaction::Restore)
        }
        Send::Direct(input) => match input {
            DirectInput::Set(key, value) => direct::Edit::displayed(&before, key, value),
            DirectInput::LinkedVariax(control, bits) => {
                direct::Edit::linked_variax(&before, control, bits)
            }
            DirectInput::Choice(key, bits) => direct::Edit::choice(&before, key, bits),
            DirectInput::Tap(bpm) => direct::Edit::displayed(&before, "TEMPO", bpm),
            DirectInput::EqBand(band, hz, db) => direct::Edit::eq_band(&before, band, hz, db),
            DirectInput::ResetEq => direct::Edit::reset_eq(&before),
        }
        .map(direct::Transaction::Gesture),
        _ => return Err(Failure::refused("This command is not a direct Live edit.")),
    }
    .map_err(Failure::refused)?;
    Ok((before, transaction))
}

#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub(in crate::cli_device) fn accept_live_direct(
    editor: &mut EditSession,
    send: Send<'_>,
    before: EditorBuffer,
    after: EditorBuffer,
) -> String {
    let playing = editor.playing.as_mut().expect("Live edit has a baseline");
    if let Send::History(action) = send {
        editor
            .drafts
            .accept_history(&playing.original, &before, &after, action);
    } else {
        editor
            .drafts
            .record_direct(&playing.original, &before, &after, false);
        if !matches!(send, Send::Direct(DirectInput::Set("VOL_PEDAL_LEVEL", _))) {
            editor
                .drafts
                .record_edit(&playing.original, &before, &after);
        }
    }
    let channel = after.channel.label();
    playing.current = after;
    playing.patch_models = None;
    if matches!(send, Send::History(_)) {
        format!("{channel}: playing history restored.")
    } else {
        format!("{channel}: direct edit sent.")
    }
}

impl Playing {
    pub(in crate::cli_device) fn current_patch(
        &self,
    ) -> Result<crate::pod_preset::PodTone, String> {
        if let Some(tone) = &self.patch_models {
            return Ok(tone.clone());
        }
        crate::podxt_edit_buffer::decode(&TonePayload::from_dump(&self.current.tone)?)
    }
}

pub(in crate::cli_device) fn send<B: Backend>(
    editor: &mut EditSession,
    send: Send<'_>,
    unit: Option<&str>,
    trace: &Trace,
    inventory: impl FnOnce() -> Result<Vec<Bridge>, String>,
    backend: &B,
) -> Result<String, (Disposition, String)> {
    if let Send::Patch(command, decision) = send {
        return patch::run(editor, command, decision, unit, trace, inventory, backend);
    }
    if let Send::History(action) = send {
        let before = editor.playing.as_ref().ok_or_else(|| {
            (
                Disposition::Blocked,
                "Enter Live to read the playing tone first.".into(),
            )
        })?;
        if editor
            .drafts
            .history_target(&before.current, action)
            .is_none()
        {
            return Err((
                Disposition::NoOp,
                "There is no PODxt history step for this action.".into(),
            ));
        }
    }
    let mut queued = Vec::new();
    let work = || {
        run_if_unlocked(Gate::CurrentSettingsRead, || {
            if matches!(send, Send::Undo) && editor.playing.is_none() {
                return Ok(Err(Failure::refused(
                    "There is no captured playing snapshot to Undo.",
                )));
            }
            let whole_tone = match send {
                Send::WholeTone { backup, replay } => {
                    match prepare_whole_tone(editor, backup, replay) {
                        Ok(whole_tone) => Some(whole_tone),
                        Err(failure) => return Ok(Err(failure)),
                    }
                }
                _ => None,
            };
            let bridges = discover(trace, inventory)?;
            let candidates = list(&bridges).units;
            let index = select_units(Some(DeviceFamily::PodXt), unit, &candidates)?[0];
            let bridge = crate::cli_device::bridge_for(&bridges, index);
            let result = trace.observe_device(|| {
                let attachment = bridge.location.as_ref().ok_or_else(|| {
                    Failure::refused(
                        bridge
                            .detail
                            .as_deref()
                            .unwrap_or("Device route unavailable."),
                    )
                })?;
                if editor
                    .playing
                    .as_ref()
                    .is_some_and(|playing| &playing.attachment != attachment)
                {
                    return Err(Failure::refused(
                        "The PODxt attachment changed. Start a new session to edit it.",
                    ));
                }
                let lease = backend.begin()?;
                let (before, after) = backend.with_link(
                    &lease,
                    attachment,
                    ProductProfile::PodxtLive,
                    trace,
                    |link| {
                        on_link(
                            link,
                            send,
                            editor,
                            whole_tone.as_ref(),
                            &|| backend.stopping(),
                            trace,
                            &mut queued,
                        )
                    },
                )?;
                if backend.stopping() {
                    return Err(Failure::cancelled());
                }
                Ok((attachment.clone(), before, after))
            });
            Ok(result)
        })
    };
    let result = if send.is_read() {
        work()
    } else if matches!(send, Send::WholeTone { .. }) {
        WholeToneWrite::run(work)
    } else {
        PodxtEditorWrite::run(work)
    };

    let (attachment, before, after) = match result {
        Ok(Ok(result)) => result,
        Ok(Err(failure)) => {
            let disposition = match failure.state {
                State::Refused | State::Unverified => Disposition::Blocked,
                State::Cancelled => Disposition::Cancelled,
                _ => Disposition::Failed,
            };
            if matches!(send, Send::History(_)) && disposition == Disposition::Failed {
                editor.playing = None;
            }
            for (control, old, requested) in queued {
                trace.podxt_control(
                    control,
                    intent(matches!(send, Send::Apply), control)(Some(old), Some(requested)),
                    disposition,
                );
            }
            return Err((disposition, failure.detail));
        }
        Err(error) => return Err((Disposition::Blocked, error)),
    };
    if send.is_read() {
        let channel = after.channel.label();
        let playing = editor.playing.get_or_insert_with(|| Playing {
            attachment,
            original: after.clone(),
            current: after.clone(),
            patch_models: None,
        });
        if playing.original.channel != after.channel {
            playing.original = after.clone();
        }
        editor.drafts.set_history_baseline(&after);
        playing.current = after;
        playing.patch_models = None;
        if matches!(send, Send::EnterLive) && !editor.manual_dirty {
            editor.manual = None;
        }
        return Ok(match send {
            Send::EnterLive => {
                format!("{channel}: playing tone read. PODxt session is in Live mode.")
            }
            _ => format!("{channel}: edit buffer read. PODxt edit session recovered."),
        });
    }
    let mut readback = Vec::new();
    for (control, old, requested) in queued {
        let observed = control.read(&after.tone);
        readback.push(format!(
            "{} {} → {} (read-back {})",
            control.name(),
            old,
            requested,
            observed
        ));
        trace.podxt_control(
            control,
            intent(matches!(send, Send::Apply), control)(Some(old), Some(observed)),
            Disposition::Applied,
        );
    }
    let playing = editor.playing.get_or_insert_with(|| Playing {
        attachment,
        original: before.clone(),
        current: before.clone(),
        patch_models: None,
    });
    if let Send::History(action) = send {
        editor
            .drafts
            .accept_history(&playing.original, &before, &after, action);
    } else {
        if matches!(send, Send::Direct(_)) {
            editor
                .drafts
                .record_direct(&playing.original, &before, &after, false);
        }
        if !matches!(send, Send::Direct(DirectInput::Set("VOL_PEDAL_LEVEL", _))) {
            editor
                .drafts
                .record_edit(&playing.original, &before, &after);
        }
    }
    let channel = after.channel.label();
    playing.current = after;
    playing.patch_models = None;
    if matches!(send, Send::Apply) {
        editor.targets.clear();
    }
    let mut message = match send {
        Send::Patch(..) => unreachable!("handled by patch transfer"),
        Send::Apply => {
            if editor.drafts.counts().0 != 0 {
                format!(
                    "{channel}: staged edit verified by read-back. The playing tone has an unsaved draft."
                )
            } else {
                format!("{channel}: staged edit verified by read-back. No pending channel draft.")
            }
        }
        Send::Undo => format!("{channel}: original playing snapshot verified byte for byte."),
        Send::Control { .. } => {
            format!("{channel}: live control verified by read-back.")
        }
        Send::Direct(_) => format!("{channel}: direct edit sent."),
        Send::History(_) => format!("{channel}: playing history restored."),
        Send::WholeTone { replay: true, .. } => {
            format!("{channel}: session draft restored and read back.")
        }
        Send::WholeTone { replay: false, .. } => {
            format!("{channel}: whole tone sent and read back.")
        }
        Send::EnterLive | Send::Recover => unreachable!("read handled above"),
    };
    if !readback.is_empty() {
        message.push('\n');
        message.push_str(&readback.join("\n"));
    }
    Ok(message)
}

struct WholeTone<'a> {
    backup: VerifiedToneBackup,
    draft: Option<&'a TonePayload>,
}

fn prepare_whole_tone<'a>(
    editor: &'a EditSession,
    backup: &str,
    replay: bool,
) -> Result<WholeTone<'a>, Failure> {
    let current = &editor
        .playing
        .as_ref()
        .ok_or_else(|| {
            Failure::refused("Read the playing edit buffer before sending a whole tone.")
        })?
        .current;
    let draft = if replay {
        let draft = editor
            .drafts
            .attached
            .get(&current.channel.address())
            .ok_or_else(|| {
                Failure::refused(
                    "There is no retained draft for the playing channel and attachment.",
                )
            })?;
        if TonePayload::from_dump(&current.tone).as_ref() == Ok(&draft.payload) {
            return Err(Failure::refused(
                "The retained draft already matches the playing tone.",
            ));
        }
        Some(&draft.payload)
    } else {
        None
    };
    let backup = podxt::verify_tone_backup(std::path::Path::new(backup), current.channel)
        .map_err(Failure::refused)?;
    Ok(WholeTone { backup, draft })
}

fn on_link(
    link: &mut dyn Link,
    send: Send<'_>,
    editor: &EditSession,
    whole_tone: Option<&WholeTone<'_>>,
    stopping: &dyn Fn() -> bool,
    trace: &Trace,
    queued: &mut Vec<(podxt::LiveControl, u16, u16)>,
) -> Result<(EditorBuffer, EditorBuffer), Failure> {
    let policy: &dyn GatePolicy = if send.is_read() {
        &PodxtEditorRead
    } else if whole_tone.is_some() {
        &WholeToneWrite
    } else {
        &PodxtEditorWrite
    };
    if matches!(send, Send::Direct(_) | Send::History(_)) {
        let before = &editor
            .playing
            .as_ref()
            .ok_or_else(|| {
                Failure::refused("Enter Live to read the playing buffer before editing.")
            })?
            .current;
        let transaction = match send {
            Send::History(action) => {
                let target = editor
                    .drafts
                    .history_target(before, action)
                    .ok_or_else(|| Failure::refused("The history step is no longer available."))?;
                crate::podxt_live_actions::restore::Restore::prepare(before, target)
                    .map(direct::Transaction::Restore)
            }
            Send::Direct(input) => match input {
                DirectInput::Set(key, value) => direct::Edit::displayed(before, key, value),
                DirectInput::LinkedVariax(control, bits) => {
                    direct::Edit::linked_variax(before, control, bits)
                }
                DirectInput::Choice(key, bits) => direct::Edit::choice(before, key, bits),
                DirectInput::Tap(bpm) => direct::Edit::displayed(before, "TEMPO", bpm),
                DirectInput::EqBand(band, hz, db) => direct::Edit::eq_band(before, band, hz, db),
                DirectInput::ResetEq => direct::Edit::reset_eq(before),
            }
            .map(direct::Transaction::Gesture),
            _ => unreachable!("checked direct operation"),
        }
        .map_err(Failure::refused)?;
        let mut log = trace.clone();
        let mut session = Session::new(link, policy, &mut log);
        session.log_packets = false;
        podxt::identify_podxt_live(&mut session).map_err(incomplete)?;
        if stopping() {
            return Err(Failure::cancelled());
        }
        let after = transaction
            .send(&mut session, !editor.keep_amp_settings, &mut false)
            .map_err(incomplete)?;
        return Ok((before.clone(), after));
    }
    if !send.is_read() {
        podxt::check_editor_write(|operation| policy.allows(operation))
            .map_err(Failure::refused)?;
    }
    let mut log = trace.clone();
    let mut session = Session::new(link, policy, &mut log);
    session.log_packets = false;
    let mut outstanding = false;
    let before = podxt::get_editor_buffer_tracking_reply(&mut session, stopping, &mut outstanding)
        .map_err(|error| {
            if stopping() {
                Failure::cancelled()
            } else if outstanding {
                incomplete(format!(
                    "{error} A PODxt reply may still be pending. Reconnect the PODxt Live."
                ))
            } else {
                incomplete(error)
            }
        })?;
    if send.is_read() {
        return Ok((before.clone(), before));
    }
    if let Some(playing) = &editor.playing {
        if before.channel != playing.current.channel || before.packs != playing.current.packs {
            return Err(Failure::refused(
                "The playing channel or pack set changed. Start a new session to edit it.",
            ));
        }
        if !before.tone.same_tone(&playing.current.tone)
            || before.tone.raw[23..39] != playing.current.tone.raw[23..39]
        {
            return Err(Failure::refused(
                "The playing tone changed outside this session. Read the buffer before editing again.",
            ));
        }
    }
    let result = match send {
        Send::Patch(..) => unreachable!("handled by patch transfer"),
        Send::Apply => apply(
            &mut session,
            &before,
            &editor.targets,
            stopping,
            trace,
            queued,
        ),
        Send::Control { target, .. } => {
            queue(&before, &[target], trace, queued, false)?;
            podxt::edit_editor_buffer(
                &mut session,
                &before,
                EditorEdit::Controls(&[target]),
                stopping,
            )
            .map_err(incomplete)
        }
        Send::WholeTone { .. } => {
            let WholeTone { backup, draft } =
                whole_tone.expect("whole tone has preflight evidence");
            let source = draft.map_or(WholeToneSource::Current, WholeToneSource::Payload);
            podxt::send_whole_tone(&mut session, &before, source, backup, stopping)
                .map_err(incomplete)
        }
        Send::EnterLive | Send::Recover => unreachable!("read handled above"),
        Send::Direct(_) | Send::History(_) => unreachable!("direct operation handled above"),
        Send::Undo => {
            let snapshot = &editor.playing.as_ref().expect("Undo has snapshot").original;
            podxt::edit_editor_buffer(&mut session, &before, EditorEdit::Undo(snapshot), stopping)
                .map_err(incomplete)
        }
    };
    let after = result.map_err(|failure| {
        if stopping() {
            let mut failure = Failure::cancelled();
            failure
                .detail
                .push_str(" Read the playing buffer before retrying an interrupted send.");
            failure
        } else {
            failure
        }
    })?;
    Ok((before, after))
}

fn apply(
    session: &mut Session<&mut dyn Link>,
    before: &EditorBuffer,
    targets: &[LiveTarget],
    stopping: &dyn Fn() -> bool,
    trace: &Trace,
    queued: &mut Vec<(podxt::LiveControl, u16, u16)>,
) -> Result<EditorBuffer, Failure> {
    queue(before, targets, trace, queued, true)?;
    podxt::apply_staged_editor_buffer(session, before, targets, stopping).map_err(incomplete)
}

fn queue(
    before: &EditorBuffer,
    targets: &[LiveTarget],
    trace: &Trace,
    queued: &mut Vec<(podxt::LiveControl, u16, u16)>,
    staged: bool,
) -> Result<(), Failure> {
    *queued = before.preview_controls(targets).map_err(Failure::refused)?;
    for &(control, old, requested) in &*queued {
        trace.podxt_control(
            control,
            intent(staged, control)(Some(old), Some(requested)),
            Disposition::Queued,
        );
    }
    Ok(())
}
