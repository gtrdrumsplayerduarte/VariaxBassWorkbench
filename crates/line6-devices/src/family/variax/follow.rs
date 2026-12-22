//! Read-only live input from a Variax 300/600 through the PODxt Live bridge.

use std::time::Duration;

use super::{
    Preset, VariaxRequest,
    diagnostic::{Observation, Operation as Trace, Reason, Reply},
    is_reply, with_bridged_read_session_reporting_cleanup,
};
use crate::{
    device_lock::DeviceLock,
    gate::Operation,
    midi::{Event, hex},
    session::{Link, Outcome, POLL, Path, Session},
};

/// Cadence for attachment presence checks on a held PODxt Variax link.
pub const FOLLOW_PRESENCE_INTERVAL: Duration = Duration::from_millis(500);
/// Quiet period after a user command before the next presence request.
pub const FOLLOW_EDIT_QUIET_INTERVAL: Duration = Duration::from_secs(1);

/// A passive indication that warrants a fresh identity check. This is not
/// itself proof of a connected guitar and never sends a device message.
pub fn reconnect_presence_hint(event: &Event) -> bool {
    let Event::Sysex(frame) = event else {
        return false;
    };
    if let Some(identity) = crate::identity::Identity::parse(frame) {
        return super::procedures::check_identity(&identity).is_ok();
    }
    matches!(decode_follow_event(event), Some(FollowUpdate::Connected))
        || [0x69, 0x6a, 0x6b]
            .into_iter()
            .any(|command| is_reply(frame, command))
}

/// A device event delivered in MIDI arrival order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FollowUpdate {
    /// Live CC 7 value (0–127).
    Volume(u8),
    /// Live CC 79 value (0–127). This carries no saved-tone mode change.
    TonePosition(u8),
    /// Live CC 84 tuning override. This carries no preset change.
    TuningOverride(bool),
    /// The bank and selector position decoded from the incoming program.
    ProgramChange(Preset),
    Clip,
    DspOverload,
    MidiQueueOverflow,
    /// The first nonzero connection state reported during this run.
    Connected,
    /// Guitar presence was lost. Follow ends after cleanup.
    Disconnected,
}

/// Follow the verified Variax 300/600 firmware 3.10 on the open guitar link.
///
/// Acquire the rig lock before opening the verified PODxt Live attachment
/// and retain it until the caller releases the USB interface. The session policy must grant Variax identity
/// and G3 read operations. Run this blocking call on a worker. The callback
/// receives unsolicited updates only, without an initial preset snapshot.
/// Program changes are labeled from the Workbench mapping and need no read.
///
/// Cancellation and a reported guitar disconnect return normally after
/// successful cleanup. A transport or cleanup failure is returned to the caller. The session-off and bridge-off
/// sends are both attempted after the listening session starts.
pub fn follow<L: Link>(
    rig: &DeviceLock,
    session: &mut Session<L>,
    cancelled: impl Fn() -> bool,
    publish: impl FnMut(FollowUpdate),
) -> Result<(), String> {
    follow_reporting_cleanup(rig, session, cancelled, publish, || {})
}

/// As in [follow], reporting failed session or relay shutdown separately
/// from identity and listener errors.
pub fn follow_reporting_cleanup<L: Link>(
    rig: &DeviceLock,
    session: &mut Session<L>,
    cancelled: impl Fn() -> bool,
    publish: impl FnMut(FollowUpdate),
    cleanup_failed: impl Fn(),
) -> Result<(), String> {
    follow_reporting_preflight(rig, session, cancelled, publish, cleanup_failed, |_| {})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowIdentityMiss {
    Silent,
    Partial,
}

/// Report an expected identity reply that was absent or incomplete before
/// opening a Follow session. The caller still has to check native release.
pub fn follow_reporting_preflight<L: Link>(
    _rig: &DeviceLock,
    session: &mut Session<L>,
    cancelled: impl Fn() -> bool,
    publish: impl FnMut(FollowUpdate),
    cleanup_failed: impl Fn(),
    identity_missed: impl Fn(FollowIdentityMiss),
) -> Result<(), String> {
    follow_on_link(session, cancelled, publish, cleanup_failed, identity_missed)
}

/// Run the continuous editor Follow session on an already locked link.
///
/// The caller owns the rig lock from before opening the exact attachment
/// until after checked native release.
pub fn follow_on_link<L: Link>(
    session: &mut Session<L>,
    cancelled: impl Fn() -> bool,
    publish: impl FnMut(FollowUpdate),
    cleanup_failed: impl Fn(),
    identity_missed: impl Fn(FollowIdentityMiss),
) -> Result<(), String> {
    follow_on_link_serviced(
        session,
        cancelled,
        publish,
        cleanup_failed,
        identity_missed,
        |_| Ok(()),
    )
}

/// Service optional work after reading each event batch on the checked Follow
/// link. The caller supplies the policy for any scoped exchange it runs.
pub fn follow_on_link_serviced<L: Link>(
    session: &mut Session<L>,
    cancelled: impl Fn() -> bool,
    publish: impl FnMut(FollowUpdate),
    cleanup_failed: impl Fn(),
    identity_missed: impl Fn(FollowIdentityMiss),
    service: impl FnMut(&mut Session<L>) -> Result<(), String>,
) -> Result<(), String> {
    follow_after_identity(
        session,
        cancelled,
        publish,
        cleanup_failed,
        identity_missed,
        service,
        || true,
    )
}

/// Ask whether to start listening on the already identity-checked link.
pub fn follow_after_identity<L: Link>(
    session: &mut Session<L>,
    cancelled: impl Fn() -> bool,
    publish: impl FnMut(FollowUpdate),
    cleanup_failed: impl Fn(),
    identity_missed: impl Fn(FollowIdentityMiss),
    service: impl FnMut(&mut Session<L>) -> Result<(), String>,
    proceed: impl FnOnce() -> bool,
) -> Result<(), String> {
    if !verify_follow_link(session, &cancelled, identity_missed)? {
        return Ok(());
    }
    if !proceed() {
        return Ok(());
    }
    listen_updates(
        session,
        None,
        true,
        cancelled,
        publish,
        cleanup_failed,
        service,
    )
}

#[cfg(test)]
fn follow_on<L: Link>(
    session: &mut Session<L>,
    window: Option<Duration>,
    cancelled: impl Fn() -> bool,
    publish: impl FnMut(FollowUpdate),
) -> Result<(), String> {
    if !verify_follow_link(session, &cancelled, |_| {})? {
        return Ok(());
    }
    listen_updates(
        session,
        window,
        window.is_none(),
        cancelled,
        publish,
        || {},
        |_| Ok(()),
    )
}

/// Run editor work inside one identity-checked relay and MIDI session.
pub fn with_editor_connection<L: Link>(
    session: &mut Session<L>,
    cancelled: impl Fn() -> bool,
    cleanup_failed: impl Fn(),
    identity_missed: impl Fn(FollowIdentityMiss),
    run: impl FnOnce(&mut Session<L>) -> Result<(), String>,
) -> Result<(), String> {
    if !verify_follow_link(session, &cancelled, identity_missed)? {
        return Ok(());
    }
    with_bridged_read_session_reporting_cleanup(
        session,
        super::span_read::BRIDGE_SETTLE,
        |session| {
            Trace::FollowSetup
                .event()
                .record(session, Outcome::Succeeded);
            session.note("Listening window open for Variax Follow.");
            run(session)
        },
        cleanup_failed,
    )
}

fn verify_follow_link<L: Link>(
    session: &mut Session<L>,
    cancelled: impl Fn() -> bool,
    identity_missed: impl Fn(FollowIdentityMiss),
) -> Result<bool, String> {
    let event = Trace::FollowSetup.event();
    if session.link.path() != Path::VariaxViaPodxt
        || !session.allows(Operation::VariaxIdentity)
        || !session.allows(Operation::VariaxRead)
    {
        event
            .reason(Reason::PolicyOrRoute)
            .record(session, Outcome::Blocked);
        return Err(
            "Variax Follow requires the PODxt Live bridge and Variax identity and read gates."
                .into(),
        );
    }
    if cancelled() {
        event
            .reason(Reason::Cancelled)
            .record(session, Outcome::Succeeded);
        return Ok(false);
    }
    let packets = session.packets_in;
    // Like discovery and refresh, let the identity exchange resend once on
    // the already-armed link after complete silence. Only opted-in routes
    // need this policy during Follow setup.
    let silence_delay = session.link.route_caps().variax_identity_silence;
    let stopping = silence_delay.map(|_| &cancelled as &dyn Fn() -> bool);
    let exchange =
        super::identify_exchange(session, silence_delay, silence_delay.is_some(), stopping);
    let identity = match exchange {
        Ok(Some(identified)) => {
            super::require_variax(identified)
                .inspect_err(|_| {
                    event
                        .reply(Reply::Identity)
                        .reason(Reason::UnsupportedIdentity)
                        .record(session, Outcome::Rejected);
                })?
                .identity
        }
        Ok(None) => {
            let reason = if super::has_partial_identity_reply(session) {
                identity_missed(FollowIdentityMiss::Partial);
                Reason::Incomplete
            } else if session.packets_in == packets {
                identity_missed(FollowIdentityMiss::Silent);
                Reason::Silence
            } else {
                Reason::UnrelatedTraffic
            };
            event
                .reply(Reply::Identity)
                .reason(reason)
                .record(session, Outcome::Timeout);
            return Err(
                "No reply to the identity request: nothing arrived from the guitar.".into(),
            );
        }
        Err(
            error @ (super::IdentityExchangeError::IncompleteReply
            | super::IdentityExchangeError::IncompleteSecondReply),
        ) => {
            identity_missed(FollowIdentityMiss::Partial);
            event
                .reply(Reply::Identity)
                .reason(Reason::Incomplete)
                .record(session, Outcome::Incomplete);
            return Err(error.into());
        }
        Err(super::IdentityExchangeError::Other(error)) if error == super::IDENTITY_CANCELLED => {
            event
                .reason(Reason::Cancelled)
                .record(session, Outcome::Succeeded);
            return Ok(false);
        }
        Err(error) => {
            event
                .reply(Reply::Identity)
                .reason(Reason::ReadFailed)
                .record(session, Outcome::Failed);
            return Err(error.into());
        }
    };
    // OUR TESTS ONLY: the same check as every other path (admits the 500).
    if super::procedures::check_identity(&identity).is_err() {
        event
            .reply(Reply::Identity)
            .reason(Reason::UnsupportedIdentity)
            .record(session, Outcome::Rejected);
        return Err("The open link did not verify as Variax 300/600 firmware 3.10.".into());
    }
    event.reply(Reply::Identity).record(session, Outcome::Reply);
    if cancelled() {
        event
            .reason(Reason::Cancelled)
            .record(session, Outcome::Succeeded);
        return Ok(false);
    }

    Ok(true)
}

/// Bounded Follow for an already locked diagnostic link. While waiting for
/// a replug the prior identity is required from the caller, since the guitar
/// cannot answer yet. Reverify that identity once it reconnects.
pub fn follow_window<L: Link>(
    session: &mut Session<L>,
    window: Duration,
    waiting_for_replug: bool,
    cancelled: impl Fn() -> bool,
    publish: impl FnMut(FollowUpdate),
) -> Result<(), String> {
    if waiting_for_replug {
        listen_updates(
            session,
            Some(window),
            false,
            cancelled,
            publish,
            || {},
            |_| Ok(()),
        )
    } else {
        if !verify_follow_link(session, &cancelled, |_| {})? {
            return Ok(());
        }
        listen_updates(
            session,
            Some(window),
            false,
            cancelled,
            publish,
            || {},
            |_| Ok(()),
        )
    }
}

/// Follow on a locked link until the caller finishes or the guitar disconnects.
/// The caller is responsible for verifying the rig's identity before the
/// guided check and rechecking a guitar when it reconnects.
pub fn follow_action<L: Link>(
    session: &mut Session<L>,
    cancelled: impl Fn() -> bool,
    publish: impl FnMut(FollowUpdate),
) -> Result<(), String> {
    let event = Trace::FollowSetup.event();
    if session.link.path() != Path::VariaxViaPodxt
        || !session.allows(Operation::VariaxIdentity)
        || !session.allows(Operation::VariaxRead)
    {
        event
            .reason(Reason::PolicyOrRoute)
            .record(session, Outcome::Blocked);
        return Err(
            "Variax Follow requires the PODxt Live relay and identity and read permissions.".into(),
        );
    }
    listen_updates(session, None, false, cancelled, publish, || {}, |_| Ok(()))
}

fn listen_updates<L: Link>(
    session: &mut Session<L>,
    window: Option<Duration>,
    check_presence: bool,
    cancelled: impl Fn() -> bool,
    mut publish: impl FnMut(FollowUpdate),
    cleanup_failed: impl Fn(),
    mut service: impl FnMut(&mut Session<L>) -> Result<(), String>,
) -> Result<(), String> {
    let setup = Trace::FollowSetup.event();
    setup.record(session, Outcome::Started);
    with_bridged_read_session_reporting_cleanup(
        session,
        Duration::ZERO,
        |session| {
            setup.record(session, Outcome::Succeeded);
            let mut reported_connected = false;
            let start = session.link.elapsed();
            let mut next_presence = start + FOLLOW_PRESENCE_INTERVAL;
            session.note("Listening window open for Variax Follow.");
            while !cancelled()
                && window.is_none_or(|window| session.link.elapsed().saturating_sub(start) < window)
            {
                if check_presence
                    && !session.link.route_class().is_variax_usb_interface()
                    && session.link.elapsed() >= next_presence
                {
                    if !check_follow_presence(
                        session,
                        &cancelled,
                        &mut publish,
                        &mut reported_connected,
                    )? {
                        break;
                    }
                    next_presence = session.link.elapsed() + FOLLOW_PRESENCE_INTERVAL;
                }
                if !poll_follow_updates(
                    session,
                    POLL,
                    &cancelled,
                    &mut publish,
                    &mut reported_connected,
                )? {
                    break;
                }
                let sent_before = session.sent.len();
                service(session)?;
                if session.sent.len() > sent_before {
                    next_presence = session.link.elapsed() + FOLLOW_EDIT_QUIET_INTERVAL;
                }
            }
            Ok(())
        },
        cleanup_failed,
    )
}

/// Read one interval of live input between editor commands.
pub fn poll_follow_updates<L: Link>(
    session: &mut Session<L>,
    wait: Duration,
    cancelled: impl Fn() -> bool,
    mut publish: impl FnMut(FollowUpdate),
    reported_connected: &mut bool,
) -> Result<bool, String> {
    let receive = Trace::FollowReceive.event();
    let events = session.poll(wait).inspect_err(|_| {
        receive
            .reason(Reason::TransportOrFraming)
            .record(session, Outcome::Failed);
    })?;
    for event in events.into_iter().flatten() {
        if cancelled() {
            receive
                .reason(Reason::Cancelled)
                .record(session, Outcome::Succeeded);
            return Ok(false);
        }
        if !publish_follow_event(session, &event, &mut publish, reported_connected) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Check for the same identity used by discovery without releasing the link.
/// Keep delivering unsolicited input while the identity reply is pending.
pub fn check_follow_presence<L: Link>(
    session: &mut Session<L>,
    cancelled: impl Fn() -> bool,
    mut publish: impl FnMut(FollowUpdate),
    reported_connected: &mut bool,
) -> Result<bool, String> {
    let sent_before = session.sent.len();
    let result = (|| {
        if cancelled() {
            return Ok(false);
        }
        for attempt in 0..2 {
            if attempt == 1 {
                Trace::Identity
                    .event()
                    .attempt(2)
                    .reason(Reason::Silence)
                    .retry(session);
            }
            Trace::Identity
                .event()
                .send(session, VariaxRequest::Identity, Reason::SendFailed)?;
            let deadline = session.link.elapsed() + FOLLOW_PRESENCE_INTERVAL;
            while !cancelled() {
                let left = deadline.saturating_sub(session.link.elapsed());
                if left.is_zero() {
                    break;
                }
                let mut verified = false;
                for event in session.poll(left.min(POLL))?.into_iter().flatten() {
                    if cancelled() {
                        return Ok(false);
                    }
                    if let Event::Sysex(bytes) = &event
                        && let Some(identity) = crate::identity::Identity::parse(bytes)
                    {
                        verified |= super::procedures::check_identity(&identity).is_ok();
                    } else if !publish_follow_event(
                        session,
                        &event,
                        &mut publish,
                        reported_connected,
                    ) {
                        return Ok(false);
                    }
                }
                if verified {
                    return Ok(true);
                }
            }
            if cancelled() {
                return Ok(false);
            }
        }
        if !cancelled() {
            publish(FollowUpdate::Disconnected);
        }
        Ok(false)
    })();
    session.sent.truncate(sent_before);
    if result.is_err() && !cancelled() {
        publish(FollowUpdate::Disconnected);
    }
    result
}

fn publish_follow_event<L: Link>(
    session: &mut Session<L>,
    event: &Event,
    publish: &mut impl FnMut(FollowUpdate),
    reported_connected: &mut bool,
) -> bool {
    let update = decode_follow_event(event)
        .or_else(|| reconnect_presence_hint(event).then_some(FollowUpdate::Connected));
    match update {
        Some(FollowUpdate::Connected) if *reported_connected => {}
        Some(update) => {
            observation(update).record(session, Outcome::Reply);
            publish(update);
            match update {
                FollowUpdate::Connected => *reported_connected = true,
                FollowUpdate::Disconnected => return false,
                _ => {}
            }
        }
        None => {
            Trace::FollowReceive
                .event()
                .reply(Reply::other(event))
                .reason(Reason::UnexpectedReply)
                .record(session, Outcome::Rejected);
            let (kind, frame) = match event {
                Event::Sysex(frame) => ("SysEx", frame),
                Event::Short(frame) => ("MIDI", frame),
            };
            session.note(format!(
                "Ignored unrecognized Follow {kind} frame: {}",
                hex(frame)
            ));
        }
    }
    true
}

fn observation(update: FollowUpdate) -> Observation {
    let event = Trace::FollowReceive.event();
    let reply = match update {
        FollowUpdate::Volume(_) => Reply::Volume,
        FollowUpdate::TonePosition(_) => Reply::TonePosition,
        FollowUpdate::TuningOverride(_) => Reply::TuningOverride,
        FollowUpdate::ProgramChange(preset) => {
            return event.reply(Reply::ProgramChange).preset(preset);
        }
        FollowUpdate::Clip => Reply::Clip,
        FollowUpdate::DspOverload => Reply::DspOverload,
        FollowUpdate::MidiQueueOverflow => Reply::MidiQueueOverflow,
        FollowUpdate::Connected => Reply::Connected,
        FollowUpdate::Disconnected => Reply::Disconnected,
    };
    event.reply(reply)
}

pub fn decode_follow_event(event: &Event) -> Option<FollowUpdate> {
    match event {
        Event::Short(message) => match message.as_slice() {
            [status, 7, value] if status & 0xf0 == 0xb0 => Some(FollowUpdate::Volume(*value)),
            [status, 79, value] if status & 0xf0 == 0xb0 => {
                Some(FollowUpdate::TonePosition(*value))
            }
            [status, 84, value] if status & 0xf0 == 0xb0 => {
                Some(FollowUpdate::TuningOverride(*value != 0))
            }
            [status, program] if status & 0xf0 == 0xc0 => Preset::all()
                .find(|preset| preset.program_number() == *program)
                .map(FollowUpdate::ProgramChange),
            _ => None,
        },
        Event::Sysex(frame) if is_reply(frame, 0x28) => Some(FollowUpdate::Clip),
        Event::Sysex(frame) if is_reply(frame, 0x4d) => Some(FollowUpdate::DspOverload),
        Event::Sysex(frame) if is_reply(frame, 0x74) => Some(FollowUpdate::MidiQueueOverflow),
        Event::Sysex(frame) => match frame.as_slice() {
            // Workbench 1.75 L6VariaxPatchManager.OnSysex. Keep the length
            // checks implicit in these complete Line 6 SysEx patterns.
            [0xf0, 0, 1, 0x0c, 0x03, 0x11, _, _, _, state, 0xf7] => Some(if *state == 0 {
                FollowUpdate::Disconnected
            } else {
                FollowUpdate::Connected
            }),
            [0xf0, 0, 1, 0x0c, 0x7f, 0x03, _, _, _, _, _, 0xf7] => Some(FollowUpdate::Disconnected),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests;
