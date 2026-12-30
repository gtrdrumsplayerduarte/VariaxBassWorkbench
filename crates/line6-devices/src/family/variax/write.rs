//! Workbench 1.75 write messages and transactions for the Variax 300/600.
//!
//! The caller supplies an already-open link and the G6/G7 policy. This module
//! has no device discovery, USB open, or application entry point.

use super::{
    BANK_NAME_SIZE as NAME_SIZE, BRIDGE_CHUNK, HEADER, Preset, SESSION_SETTLE, VariaxRequest,
    bridge_message,
    diagnostic::{Operation as Trace, Reason, Reply},
    is_reply, read_current_bank_name, read_current_bank_name_within,
};
pub use super::{bank_name_store_refusal, read_bank_name};
use crate::gate::Operation;
use crate::midi::Event;
use crate::session::{Link, Outcome, POLL, Path, Request, Session};
use std::time::Duration;

const WORDS: usize = super::span_read::BUFFER_WORDS as usize;
const CHECKSUM_WORD: usize = WORDS - 1;
const HOST_SUM_WORDS: usize = 1089;
const WORD_MASK: u64 = 0xff_ffff;
const NAME_OFFSET: usize = 2553;
const STORE_SETTLE: Duration = Duration::from_millis(100);
const VARIAX_500_UPLOAD_QUIET: Duration = Duration::from_millis(500);
const DIFFERENCE_ACK: Duration = Duration::from_secs(1);
pub(super) const STORE_ACK: Duration = Duration::from_secs(15);
const BANK_SELECT_SETTLE: Duration = Duration::from_millis(200);
const BANK_WRITE_SETTLE: Duration = Duration::from_millis(700);

/// A compiled program in original Workbench byte order, with its source name.
/// The source name is required because the compiler can truncate it.
pub struct Program<'a>(&'a [u8; WORDS * 3]);

impl<'a> Program<'a> {
    pub fn new(name: &str, packed: &'a [u8; WORDS * 3]) -> Result<Self, String> {
        let expected = name_field(name, b' ')?;
        if packed[NAME_OFFSET..NAME_OFFSET + NAME_SIZE] != expected {
            return Err("The compiled Variax program contains a different model name.".into());
        }
        let program = Self(packed);
        let host_sum = (0..HOST_SUM_WORDS).map(|i| program.word(i)).sum::<u64>();
        let checksum = program.word(CHECKSUM_WORD);
        if host_sum & WORD_MASK != checksum {
            return Err("The compiled Variax program has an invalid host checksum.".into());
        }
        let firmware_sum = host_sum
            + (HOST_SUM_WORDS..CHECKSUM_WORD)
                .map(|i| program.word(i))
                .sum::<u64>();
        if firmware_sum & WORD_MASK != checksum {
            return Err("The compiled Variax program has an invalid firmware checksum.".into());
        }
        Ok(program)
    }

    pub fn bytes(&self) -> &'a [u8; WORDS * 3] {
        self.0
    }

    // A difference can retain the previous checksum word in the active buffer.
    pub fn difference_baseline(packed: &'a [u8; WORDS * 3]) -> Self {
        Self(packed)
    }

    fn word(&self, index: usize) -> u64 {
        let bytes = &self.0[index * 3..][..3];
        u64::from(u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]))
    }
}

fn name_field(name: &str, padding: u8) -> Result<[u8; NAME_SIZE], String> {
    if name.len() > NAME_SIZE || name.bytes().any(|byte| !matches!(byte, 0x20..=0x7e)) {
        return Err("Variax names must contain at most 18 printable ASCII characters.".into());
    }
    let mut bytes = [padding; NAME_SIZE];
    bytes[..name.len()].copy_from_slice(name.as_bytes());
    Ok(bytes)
}

fn push_word(bytes: &mut Vec<u8>, word: u64) {
    bytes.extend((0..6).map(|n| ((word >> (n * 4)) & 0xf) as u8));
}

fn sysex(command: u8, body: impl IntoIterator<Item = u8>) -> Vec<u8> {
    HEADER
        .into_iter()
        .chain([0, command])
        .chain(body)
        .chain([0xf7])
        .collect()
}

fn full(program: &Program<'_>) -> Vec<u8> {
    let mut payload = Vec::with_capacity((WORDS + 1) * 6);
    push_word(&mut payload, WORDS as u64);
    for index in 0..WORDS {
        push_word(&mut payload, program.word(index));
    }
    sysex(0x43, payload)
}

fn difference(previous: &Program<'_>, next: &Program<'_>) -> Option<Vec<u8>> {
    let mut payload = Vec::new();
    let changed = |index| previous.word(index) != next.word(index);
    let mut index = 0;
    while index < CHECKSUM_WORD {
        if !changed(index) {
            index += 1;
            continue;
        }
        let start = index;
        while index < CHECKSUM_WORD && changed(index) {
            index += 1;
        }
        let count = index - start;
        // Firmware 3.10 reads count/start even for a run reaching word 1,090.
        push_word(&mut payload, count as u64);
        push_word(&mut payload, start as u64);
        for word in start..index {
            push_word(&mut payload, next.word(word));
        }
    }
    (!payload.is_empty()).then(|| sysex(0x3b, payload))
}

#[derive(Clone, Copy, Debug)]
enum Message<'a> {
    Bridge(bool),
    Session(bool),
    DspEnabled(bool),
    Full(&'a [u8]),
    Difference(&'a [u8]),
    Tone(u8),
    Store(Preset),
    SelectBank(Preset),
    BankName(&'a [u8; NAME_SIZE]),
}

#[derive(Clone, Copy, Debug)]
struct WriteRequest<'a>(Operation, Message<'a>);

impl Request for WriteRequest<'_> {
    fn bytes(self) -> Vec<u8> {
        match self.1 {
            Message::Bridge(on) => bridge_message(on),
            Message::Session(true) => VariaxRequest::SessionOn.bytes(),
            Message::Session(false) => VariaxRequest::SessionOff.bytes(),
            Message::DspEnabled(on) => sysex(0x4c, [u8::from(!on)]),
            Message::Full(bytes) | Message::Difference(bytes) => bytes.to_vec(),
            Message::Tone(value) => vec![0xb0, 79, value],
            Message::Store(preset) => sysex(0x61, [preset.bank() * 5 + (4 - preset.slot())]),
            Message::SelectBank(preset) => vec![0xc0, preset.program_number()],
            Message::BankName(name) => sysex(0x6c, *name),
        }
    }

    fn changed_words(self) -> Option<usize> {
        let Message::Difference(bytes) = self.1 else {
            return None;
        };
        let mut runs = bytes[7..bytes.len() - 1].as_chunks::<6>().0;
        let mut words = 0;
        while let Some(count) = runs.first() {
            let count = count.iter().enumerate().fold(0, |value, (i, &nibble)| {
                value | (usize::from(nibble) << (4 * i))
            });
            words += count;
            // Skip the count, start and changed words of this encoded run.
            runs = &runs[2 + count..];
        }
        Some(words)
    }

    fn path(self) -> Path {
        Path::VariaxViaPodxt
    }

    fn operation(self) -> Operation {
        self.0
    }
}

impl WriteRequest<'_> {
    fn send<L: Link>(self, session: &mut Session<L>) -> Result<(), String> {
        self.send_until(session, || false)
    }

    fn send_until<L: Link>(
        self,
        session: &mut Session<L>,
        stopping: impl FnMut() -> bool,
    ) -> Result<(), String> {
        self.send_with(session, stopping, L::write)
    }

    fn send_with<L: Link>(
        self,
        session: &mut Session<L>,
        mut stopping: impl FnMut() -> bool,
        write: fn(&mut L, &[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let check_stop = || {
            if stopping() {
                Err("Variax transfer stopped.")
            } else {
                Ok(())
            }
        };
        let event = match self.1 {
            Message::Bridge(true) => Trace::BridgeOn.event(),
            Message::Bridge(false) => Trace::BridgeOff.event(),
            Message::Session(true) => Trace::SessionOn.event(),
            Message::Session(false) => Trace::SessionOff.event(),
            Message::DspEnabled(false) => Trace::DspBypass.event(),
            Message::DspEnabled(true) => Trace::DspRestore.event(),
            Message::Full(_) => Trace::FullUpload.event(),
            Message::Difference(_) => Trace::Difference.event(),
            Message::Tone(_) => Trace::ToneEdit.event(),
            Message::Store(preset) => Trace::Store.event().preset(preset),
            Message::SelectBank(preset) => Trace::PresetSelect.event().preset(preset),
            Message::BankName(_) => Trace::BankRename.event(),
        };
        let failure = match self.1 {
            Message::Bridge(false) | Message::Session(false) | Message::DspEnabled(true) => {
                Reason::CleanupFailed
            }
            _ => Reason::SendFailed,
        };
        event.record(session, Outcome::Started);
        let variax_500 = session.variax_500_identified;
        let result = match self.1 {
            Message::Bridge(_) | Message::Tone(_) | Message::SelectBank(_) => session.send(self),
            Message::Full(_) => {
                session.stream_sysex(self, BRIDGE_CHUNK, None, check_stop, |link, bytes| {
                    let result = write(link, bytes);
                    // A failed write can still have delivered bytes. Wait before
                    // stream termination or any other cleanup. Also wait after a
                    // terminator sent to finish a partial or ambiguous upload.
                    if variax_500 && (bytes.ends_with(&[0xf7]) || result.is_err()) {
                        link.pause(VARIAX_500_UPLOAD_QUIET);
                    }
                    result
                })
            }
            _ => session.stream_sysex(
                self,
                BRIDGE_CHUNK,
                Some(HEADER.len() + 1),
                check_stop,
                write,
            ),
        };
        event.sent(session, result, failure)
    }
}

const G6: Operation = Operation::VariaxEditBufferWrite;
const G7: Operation = Operation::VariaxStoreRestore;

fn transaction<L: Link, T, E: From<String> + std::fmt::Display>(
    session: &mut Session<L>,
    operation: Operation,
    bypass_dsp: bool,
    body: impl FnOnce(&mut Session<L>) -> Result<T, E>,
) -> Result<T, E> {
    transaction_with_post(session, operation, true, bypass_dsp, body, |_| Ok(()))
}

fn transaction_with_post<L: Link, T, E: From<String> + std::fmt::Display>(
    session: &mut Session<L>,
    operation: Operation,
    owns_connection: bool,
    bypass_dsp: bool,
    body: impl FnOnce(&mut Session<L>) -> Result<T, E>,
    post: impl FnOnce(&mut Session<L>) -> Result<(), E>,
) -> Result<T, E> {
    if session.link.path() != Path::VariaxViaPodxt || !session.allows(operation) {
        return Err(
            format!("Variax transaction requires a guitar USB link and {operation:?}.").into(),
        );
    }
    let send = |session: &mut Session<L>, message| WriteRequest(operation, message).send(session);
    let owns_bridge = owns_connection && !session.link.route_class().is_variax_usb_interface();
    let result = (|| {
        if owns_bridge {
            send(session, Message::Bridge(true))?;
        }
        if owns_connection {
            send(session, Message::Session(true))?;
            session.link.pause(SESSION_SETTLE);
        }
        if bypass_dsp {
            send(session, Message::DspEnabled(false))?;
        }
        body(session)
    })();
    // On success this is the patch block's End. After an error it is the
    // checked-release DSP restore, sent before session off and bridge off.
    // Attempt all cleanup sends even if an earlier write failed partway.
    let mut cleanup = Vec::new();
    let dsp_result = send(session, Message::DspEnabled(true));
    if let Err(error) = &dsp_result {
        cleanup.push(format!("DspEnabled(true): {error}"));
    }
    let result = result.and_then(|value| {
        if dsp_result.is_ok() {
            post(session)?;
        }
        Ok(value)
    });
    if owns_connection && let Err(error) = send(session, Message::Session(false)) {
        cleanup.push(format!("Session(false): {error}"));
    }
    if owns_bridge && let Err(error) = send(session, Message::Bridge(false)) {
        cleanup.push(format!("Bridge(false): {error}"));
    }
    if cleanup.is_empty() {
        return result;
    }
    let cleanup = format!("Variax cleanup failed ({})", cleanup.join(", "));
    match result {
        Ok(_) => Err(cleanup.into()),
        Err(error) => Err(format!("{error} {cleanup}").into()),
    }
}

/// Upload only the full working buffer in a read-style bridged session.
/// The owner audition does not bypass DSP or send a store command.
pub fn audition<L: Link>(
    session: &mut Session<L>,
    program: &Program<'_>,
    mut stopping: impl FnMut() -> bool,
) -> Result<(), String> {
    if session.link.path() != Path::VariaxViaPodxt
        || !session.allows(G6)
        || !session.allows(Operation::VariaxRead)
    {
        return Err("Variax audition requires the bridged read and edit gates.".into());
    }
    if stopping() {
        return Err("Variax transfer stopped.".into());
    }
    super::with_bridged_read_session(session, super::span_read::BRIDGE_SETTLE, |session| {
        WriteRequest(G6, Message::Full(&full(program))).send_until(session, &mut stopping)
    })
}

/// A G6 edit within one open Workbench-style session.
pub enum Edit<'a> {
    /// Upload the final program when the current edit-buffer contents are unknown.
    Full(&'a Program<'a>),
    /// The caller supplies the program currently in the guitar's edit buffer.
    Difference {
        previous: &'a Program<'a>,
        next: &'a Program<'a>,
    },
    /// The original generates the diff target with its tuning-transition flag
    /// set, then regenerates the full program with the flag cleared.
    /// Supply the current program as the baseline, or upload the final program
    /// with `Edit::Full` when the baseline is unknown.
    AlternateTuning {
        previous: &'a Program<'a>,
        transition: &'a Program<'a>,
        full: &'a Program<'a>,
    },
    Tone(f32),
}

/// Send G6 edits in order while ordinary live-edit DSP processing stays active.
pub fn edit<L: Link>(
    session: &mut Session<L>,
    edits: &[Edit<'_>],
    mut stopping: impl FnMut() -> bool,
) -> Result<(), String> {
    validate_edits(edits)?;
    transaction(session, G6, false, |session| {
        send_edits(session, edits, &mut stopping, true)
    })
}

/// Workbench's ordinary sends leave acknowledgement dispatch to the receiver.
pub fn edit_editor<L: Link>(
    session: &mut Session<L>,
    edit: Edit<'_>,
    mut stopping: impl FnMut() -> bool,
) -> Result<(), String> {
    check_editor_edit(session, &edit)?;
    super::with_bridged_read_session(session, super::span_read::BRIDGE_SETTLE, |session| {
        send_edits(session, &[edit], &mut stopping, false)
    })
}

/// Send on the editor connection whose relay and MIDI session are already on.
pub fn edit_editor_connected<L: Link>(
    session: &mut Session<L>,
    edit: Edit<'_>,
    mut stopping: impl FnMut() -> bool,
) -> Result<(), String> {
    check_editor_edit(session, &edit)?;
    send_edits(session, &[edit], &mut stopping, false)
}

fn check_editor_edit<L: Link>(session: &Session<L>, edit: &Edit<'_>) -> Result<(), String> {
    validate_edits(std::slice::from_ref(edit))?;
    if !session.allows(G6) || !session.allows(Operation::VariaxRead) {
        return Err("Variax editor sends require the bridged read and edit gates.".into());
    }
    Ok(())
}

fn validate_edits(edits: &[Edit<'_>]) -> Result<(), String> {
    if edits
        .iter()
        .any(|edit| matches!(edit, Edit::Tone(value) if !(0.0..=1.0).contains(value)))
    {
        return Err("The Variax tone knob position must be between 0 and 1.".into());
    }
    Ok(())
}

fn send_edits<L: Link>(
    session: &mut Session<L>,
    edits: &[Edit<'_>],
    mut stopping: impl FnMut() -> bool,
    wait_for_ack: bool,
) -> Result<(), String> {
    let write = if wait_for_ack {
        L::write
    } else {
        L::write_live_program
    };
    let send_diff = |session: &mut Session<L>,
                     previous: &Program<'_>,
                     next: &Program<'_>,
                     stopping: &mut dyn FnMut() -> bool| {
        let Some(bytes) = difference(previous, next) else {
            return Ok(());
        };
        if wait_for_ack {
            send_difference(session, &bytes, stopping)
        } else {
            WriteRequest(G6, Message::Difference(&bytes)).send_with(session, stopping, write)
        }
    };
    for edit in edits {
        if stopping() {
            return Err("Variax transfer stopped.".into());
        }
        match edit {
            Edit::Full(program) => WriteRequest(G6, Message::Full(&full(program))).send_with(
                session,
                &mut stopping,
                write,
            )?,
            Edit::Difference { previous, next } => {
                send_diff(session, previous, next, &mut stopping)?;
            }
            Edit::AlternateTuning {
                previous,
                transition,
                full: program,
            } => {
                send_diff(session, previous, transition, &mut stopping)?;
                WriteRequest(G6, Message::Full(&full(program))).send_with(
                    session,
                    &mut stopping,
                    write,
                )?;
            }
            Edit::Tone(value) => {
                WriteRequest(G6, Message::Tone((127.0 * value) as u8)).send(session)?
            }
        }
    }
    Ok(())
}

fn send_difference<L: Link>(
    session: &mut Session<L>,
    bytes: &[u8],
    mut stopping: impl FnMut() -> bool,
) -> Result<(), String> {
    require_quiet_reply_stream(session)?;
    let mut attempted = false;
    let sent = WriteRequest(G6, Message::Difference(bytes)).send_until(session, || {
        let stopped = stopping();
        attempted |= !stopped;
        stopped
    });
    // EOX recovery after cancellation or a transport error can still elicit
    // 0x71. Finish this wait before sending another command.
    if !attempted {
        return sent;
    }
    let reply = wait_for_confirmation(
        session,
        DIFFERENCE_ACK,
        ConfirmationKind::Difference,
        || Ok(()),
    )
    .and_then(|reply| match reply {
        Confirmation::Received => Ok(()),
        Confirmation::TimedOut => Err("Timed out waiting for the Variax difference reply.".into()),
    });
    match (sent, reply) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(error),
        (Ok(()), Err(error)) => Err(format!("{error} Reopen the link before writing.")),
        (Err(send), Err(reply)) => Err(format!("{send} {reply} Reopen the link before writing.")),
    }
}

fn require_quiet_reply_stream<L: Link>(session: &mut Session<L>) -> Result<(), String> {
    if session.poll(Duration::from_millis(1))?.is_some() {
        return Err(
            "Unread MIDI data in the Variax session. Reopen the link before writing.".into(),
        );
    }
    Ok(())
}

/// The guitar sends 0x74 when its MIDI queue overflowed. The upload is then
/// incomplete, and 0x61 would store the sound that was loaded before it.
fn require_complete_upload<L: Link>(session: &mut Session<L>) -> Result<(), String> {
    while let Some(events) = session.poll(Duration::from_millis(1))? {
        for event in events {
            if let Event::Sysex(reply) = event {
                return Err(if is_reply(&reply, 0x74) {
                    "The guitar's MIDI queue overflowed (0x74) and the sound did not arrive complete. Nothing was stored in this slot.".into()
                } else {
                    "Unexpected Variax message before the slot store. Nothing was stored in this slot.".into()
                });
            }
        }
    }
    Ok(())
}

/// Store one slot. The preparatory edit buffer and cleanup belong to G7.
/// Cancellation after sending the store request leaves the slot state unknown.
pub fn store<L: Link>(
    session: &mut Session<L>,
    preset: Preset,
    program: &Program<'_>,
    stopping: impl FnMut() -> bool,
) -> Result<(), String> {
    store_checked(session, preset, program, stopping).map_err(|error| error.to_string())
}

#[derive(Debug, PartialEq, Eq)]
pub enum StoreError {
    /// The store was sent, the reply window expired, and cleanup sends succeeded.
    NoConfirmation,
    Other(String),
}

impl From<String> for StoreError {
    fn from(error: String) -> Self {
        Self::Other(error)
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoConfirmation => {
                f.write_str("Timed out waiting for the Variax store reply. Slot state is unknown.")
            }
            Self::Other(error) => f.write_str(error),
        }
    }
}

/// Store with a distinct error for a silent reply timeout after successful
/// cleanup sends. Unexpected traffic and transport failures remain errors.
pub fn store_checked<L: Link>(
    session: &mut Session<L>,
    preset: Preset,
    program: &Program<'_>,
    stopping: impl FnMut() -> bool,
) -> Result<(), StoreError> {
    store_observing_commit(session, preset, program, stopping, || {})
}

/// Call the observer immediately before attempting the irreversible slot command.
pub fn store_observing_commit<L: Link>(
    session: &mut Session<L>,
    preset: Preset,
    program: &Program<'_>,
    mut stopping: impl FnMut() -> bool,
    committing: impl FnOnce(),
) -> Result<(), StoreError> {
    if stopping() {
        return Err(StoreError::Other("Variax transfer stopped.".into()));
    }
    // A G6-enabled session can have edit acknowledgements on this stream.
    // Dedicated G7 procedures supply an exclusive, known reply stream.
    let shared_with_editing = session.allows(G6);
    if shared_with_editing && session.link.path() == Path::VariaxViaPodxt && session.allows(G7) {
        require_quiet_reply_stream(session)?;
    }
    transaction(session, G7, true, |session| {
        send_store(session, preset, program, &mut stopping, |session| {
            if shared_with_editing {
                require_quiet_reply_stream(session)?;
            }
            committing();
            Ok(())
        })?;
        let unknown = |error| format!("{error} Slot state is unknown.");
        match wait_for_confirmation(session, STORE_ACK, ConfirmationKind::Store(preset), || {
            check_store_wait(&mut stopping)
        })
        .map_err(unknown)?
        {
            Confirmation::Received => Ok(()),
            Confirmation::TimedOut => Err(StoreError::NoConfirmation),
        }
    })
}

fn send_store<L: Link>(
    session: &mut Session<L>,
    preset: Preset,
    program: &Program<'_>,
    mut stopping: impl FnMut() -> bool,
    committing: impl FnOnce(&mut Session<L>) -> Result<(), String>,
) -> Result<(), StoreError> {
    WriteRequest(G7, Message::Full(&full(program))).send_until(session, &mut stopping)?;
    if !session.variax_500_identified {
        session.link.pause(STORE_SETTLE);
    }
    if stopping() {
        return Err("Variax transfer stopped before the slot store."
            .to_owned()
            .into());
    }
    committing(session)?;
    WriteRequest(G7, Message::Store(preset))
        .send(session)
        .map_err(|error| format!("{error} Slot state is unknown."))?;
    Ok(())
}

/// Workbench opens one DSP bypass block across all selected stored positions.
/// The read block uses the same bypass commands under the preset-switch gate.
pub fn editor_patch_block<L: Link, T>(
    session: &mut Session<L>,
    writing: bool,
    body: impl FnOnce(&mut Session<L>) -> Result<T, String>,
    post: impl FnOnce(&mut Session<L>) -> Result<(), String>,
) -> Result<T, String> {
    transaction_with_post(
        session,
        editor_patch_operation(writing),
        true,
        true,
        body,
        post,
    )
}

/// Run the same DSP block on an already enabled, identity-checked editor session.
pub fn editor_patch_block_connected<L: Link, T>(
    session: &mut Session<L>,
    writing: bool,
    body: impl FnOnce(&mut Session<L>) -> Result<T, String>,
    post: impl FnOnce(&mut Session<L>) -> Result<(), String>,
) -> Result<T, String> {
    transaction_with_post(
        session,
        editor_patch_operation(writing),
        false,
        true,
        body,
        post,
    )
}

fn editor_patch_operation(writing: bool) -> Operation {
    if writing {
        G7
    } else {
        Operation::VariaxPresetSwitch
    }
}

/// Open a bridged session for standalone post-task playback.
pub fn editor_playback_session<L: Link, T>(
    session: &mut Session<L>,
    body: impl FnOnce(&mut Session<L>) -> Result<T, String>,
) -> Result<T, String> {
    super::with_bridged_read_session(session, super::span_read::BRIDGE_SETTLE, body)
}

pub(super) fn editor_library_dsp<L: Link>(
    session: &mut Session<L>,
    enabled: bool,
) -> Result<(), String> {
    WriteRequest(Operation::VariaxPresetSwitch, Message::DspEnabled(enabled)).send(session)
}

/// The editor already owns the bridged session during a bulk task.
pub(super) fn editor_play_buffer<L: Link>(
    session: &mut Session<L>,
    program: &Program<'_>,
) -> Result<(), String> {
    WriteRequest(G6, Message::Full(&full(program))).send(session)
}

/// Workbench's SendDevicePatch, within an already enabled patch block.
pub fn store_editor_patch<L: Link>(
    session: &mut Session<L>,
    preset: Preset,
    program: &Program<'_>,
    stopping: impl FnMut() -> bool,
) -> Result<(), super::procedures::VerifiedStoreError> {
    store_editor_patch_impl(session, preset, program, true, stopping)
}

/// Finish the patch transfer and commit, then honor Stop during the ACK wait.
pub fn store_editor_patch_with_cancellable_ack<L: Link>(
    session: &mut Session<L>,
    preset: Preset,
    program: &Program<'_>,
    stopping: impl FnMut() -> bool,
) -> Result<(), super::procedures::VerifiedStoreError> {
    store_editor_patch_impl(session, preset, program, false, stopping)
}

fn store_editor_patch_impl<L: Link>(
    session: &mut Session<L>,
    preset: Preset,
    program: &Program<'_>,
    cancel_before_commit: bool,
    mut stopping: impl FnMut() -> bool,
) -> Result<(), super::procedures::VerifiedStoreError> {
    use super::procedures::VerifiedStoreError;
    use crate::session::Wait;

    let mut committing = false;
    let result = send_store(
        session,
        preset,
        program,
        || cancel_before_commit && stopping(),
        |session| {
            if session.variax_500_identified {
                require_complete_upload(session)?;
            }
            committing = true;
            Ok(())
        },
    );
    result.map_err(|error| {
        if committing {
            VerifiedStoreError::Unknown(error.to_string())
        } else {
            VerifiedStoreError::BeforeCommit(error.to_string())
        }
    })?;
    match session.wait_for_checked(
        STORE_ACK,
        |_| true,
        false,
        || {
            check_store_wait(&mut stopping)
                .map_err(|error| format!("{error} Slot state is unknown."))
        },
    ) {
        Ok(Wait::Found(reply)) if reply.len() == 8 && is_reply(&reply, 0x71) => Ok(()),
        Ok(Wait::Found(_)) => Err(VerifiedStoreError::Unknown(
            "Unexpected Variax store acknowledgement. Slot state is unknown.".into(),
        )),
        Ok(_) => Err(VerifiedStoreError::Unknown(
            StoreError::NoConfirmation.to_string(),
        )),
        Err(error) => Err(VerifiedStoreError::Unknown(error)),
    }
}

fn check_store_wait(stopping: &mut impl FnMut() -> bool) -> Result<(), String> {
    if stopping() {
        Err("Cancelled while waiting for the Variax store reply.".into())
    } else {
        Ok(())
    }
}

enum Confirmation {
    Received,
    TimedOut,
}

enum ConfirmationKind {
    Difference,
    Store(Preset),
}

fn wait_for_confirmation<L: Link>(
    session: &mut Session<L>,
    timeout: Duration,
    kind: ConfirmationKind,
    mut check: impl FnMut() -> Result<(), String>,
) -> Result<Confirmation, String> {
    let (command, event) = match kind {
        ConfirmationKind::Difference => (
            "difference",
            Trace::Difference.event().reply(Reply::DifferenceAck),
        ),
        ConfirmationKind::Store(preset) => (
            "store",
            Trace::Store.event().reply(Reply::StoreAck).preset(preset),
        ),
    };
    event.record(session, Outcome::Started);
    let unexpected = || format!("Unexpected Variax {command} reply.");
    let mut check = |session: &mut Session<L>| {
        check().inspect_err(|_| {
            event
                .reason(Reason::Cancelled)
                .record(session, Outcome::Cancelled);
        })
    };
    let start = session.link.elapsed();
    let orphans = session.assembler.orphans;
    let mut unexpected_data = false;
    loop {
        check(session)?;
        let remaining = timeout.saturating_sub(session.link.elapsed().saturating_sub(start));
        if remaining.is_zero() {
            return if unexpected_data {
                event
                    .reason(Reason::UnexpectedReply)
                    .record(session, Outcome::Failed);
                Err(unexpected())
            } else {
                event
                    .reason(Reason::Silence)
                    .record(session, Outcome::Timeout);
                Ok(Confirmation::TimedOut)
            };
        }
        let Some(events) = session
            .poll_with(remaining.min(POLL), |packet| {
                unexpected_data |= packet
                    .iter()
                    .any(|byte| matches!(byte, 0xf1..=0xf6 | 0xf8..=0xff));
                Ok(())
            })
            .inspect_err(|_| {
                event
                    .reason(Reason::TransportOrFraming)
                    .record(session, Outcome::Failed);
            })?
        else {
            continue;
        };
        check(session)?;
        unexpected_data |= session.assembler.orphans != orphans;
        let mut acknowledged = false;
        for received in events {
            match received {
                Event::Sysex(reply)
                    if !acknowledged && reply.len() == 8 && is_reply(&reply, 0x71) =>
                {
                    acknowledged = true;
                }
                Event::Sysex(reply) if is_reply(&reply, 0x28) => {
                    event.reply(Reply::Clip).record(session, Outcome::Rejected);
                    session.note(format!(
                        "Skipped Variax clip notice (0x28) during {command}."
                    ));
                }
                Event::Sysex(reply) if is_reply(&reply, 0x4d) => {
                    event
                        .reply(Reply::DspOverload)
                        .record(session, Outcome::Rejected);
                    session.note(format!(
                        "Skipped Variax DSP overload notice (0x4D) during {command}."
                    ));
                }
                Event::Sysex(reply) if is_reply(&reply, 0x74) => {
                    event
                        .reply(Reply::MidiQueueOverflow)
                        .record(session, Outcome::Rejected);
                    session.note(format!(
                        "Skipped Variax MIDI queue overflow notice (0x74) during {command}."
                    ));
                }
                other => {
                    unexpected_data = true;
                    event
                        .reply(Reply::other(&other))
                        .reason(Reason::UnexpectedReply)
                        .record(session, Outcome::Rejected);
                }
            }
        }
        // Difference and store share 0x71. Keep reading a difference reply
        // after unexpected traffic so its acknowledgement does not leak into
        // a later wait. For a store, unexpected traffic ends the wait.
        if unexpected_data && (acknowledged || matches!(kind, ConfirmationKind::Store(_))) {
            event
                .reason(Reason::UnexpectedReply)
                .record(session, Outcome::Failed);
            return Err(unexpected());
        }
        if acknowledged {
            event.record(session, Outcome::Reply);
            return Ok(Confirmation::Received);
        }
    }
}

/// Request the addressed name inside an open Workbench patch block.
pub fn read_editor_bank_name<L: Link>(
    session: &mut Session<L>,
    bank: u8,
) -> Result<String, String> {
    Ok(read_editor_bank_name_reply(session, bank)?.name)
}

fn read_editor_bank_name_reply<L: Link>(
    session: &mut Session<L>,
    bank: u8,
) -> Result<super::BankName, String> {
    if !session.allows(Operation::VariaxBankNameRead) {
        return Err("Reading the Variax bank name requires VariaxBankNameRead.".into());
    }
    let location = Preset::new(bank, 0).ok_or("Invalid Variax bank.")?;
    WriteRequest(Operation::VariaxPresetSwitch, Message::SelectBank(location)).send(session)?;
    session.link.pause(BANK_SELECT_SETTLE);
    read_current_bank_name(session)
}

/// Workbench 1.75 L6VariaxPatchManager.SendBankName inside an open patch block.
pub fn store_editor_bank_name<L: Link>(
    session: &mut Session<L>,
    bank: u8,
    name: &str,
) -> Result<(), String> {
    if let Some(reason) = bank_name_store_refusal() {
        return Err(reason.into());
    }
    let location = Preset::new(bank, 0).ok_or("Invalid Variax bank.")?;
    let bytes = name_field(name, 0)?;
    send_bank_name(session, location, &bytes)
}

/// Wait until the guitar has written a bank name and can take an upload.
///
/// 0x6C has no acknowledgement, and the guitar does not parse MIDI while it
/// erases flash. On a Variax 500 an upload sent after the 700 ms pause caused
/// 0x74, and a slot ended with a copy of the bank's first sound. The guitar
/// parses 0x6D only after it has finished the name.
pub fn confirm_editor_bank_name<L: Link>(
    session: &mut Session<L>,
    name: &str,
) -> Result<(), String> {
    let expected = name_field(name, 0)?;
    let saved = read_current_bank_name_within(session, STORE_ACK)?;
    if saved.reply[7..7 + NAME_SIZE] != expected {
        return Err("The saved bank name differs from the requested name".into());
    }
    Ok(())
}

/// Verify and rewrite the bank's exact saved field inside a diagnostic patch block.
pub fn store_own_editor_bank_name<L: Link>(
    session: &mut Session<L>,
    bank: u8,
    backup_reply: &[u8],
    stopping: impl FnOnce() -> bool,
    before_store: impl FnOnce(),
) -> Result<(), String> {
    if let Some(reason) = bank_name_store_refusal() {
        return Err(reason.into());
    }
    let saved = super::BankName::from_reply(backup_reply.to_vec())?;
    let field = 7..7 + NAME_SIZE;
    let expected: [u8; NAME_SIZE] = saved.reply[field.clone()]
        .try_into()
        .expect("validated field");
    if read_editor_bank_name_reply(session, bank)?.reply[field.clone()] != expected {
        return Err("The current bank name differs from the backup. Nothing was saved.".into());
    }
    let location = Preset::new(bank, 0).ok_or("Invalid Variax bank.")?;
    WriteRequest(G7, Message::SelectBank(location)).send(session)?;
    session.link.pause(BANK_SELECT_SETTLE);
    if stopping() {
        return Err("Cancelled before sending the bank name.".into());
    }
    before_store();
    WriteRequest(G7, Message::BankName(&expected)).send(session)?;
    session.link.pause(BANK_WRITE_SETTLE);
    if read_current_bank_name(session)?.reply[field] != expected {
        return Err("Bank-name read-back differs from the original backup.".into());
    }
    Ok(())
}

fn send_bank_name<L: Link>(
    session: &mut Session<L>,
    location: Preset,
    bytes: &[u8; NAME_SIZE],
) -> Result<(), String> {
    WriteRequest(G7, Message::SelectBank(location)).send(session)?;
    session.link.pause(BANK_SELECT_SETTLE);
    WriteRequest(G7, Message::BankName(bytes)).send(session)?;
    session.link.pause(BANK_WRITE_SETTLE);
    Ok(())
}

/// Store the selected bank name using the Workbench 1.75 send sequence.
pub fn rename_bank<L: Link>(session: &mut Session<L>, bank: u8, name: &str) -> Result<(), String> {
    if let Some(reason) = bank_name_store_refusal() {
        return Err(reason.into());
    }
    let location = Preset::new(bank, 0).ok_or("Invalid Variax bank.")?;
    let bytes = name_field(name, 0)?;
    transaction(session, G7, true, |session| {
        send_bank_name(session, location, &bytes)
    })
}

#[cfg(test)]
fn rename_bank_with_readback<L: Link>(
    session: &mut Session<L>,
    bank: u8,
    name: &str,
) -> Result<String, String> {
    let location = Preset::new(bank, 0).ok_or("Invalid Variax bank.")?;
    let name_bytes = name_field(name, 0)?;
    if !session.allows(Operation::VariaxBankNameRead) {
        return Err("Variax rename requires VariaxBankNameRead for verification.".into());
    }
    transaction(session, G7, true, |session| {
        send_bank_name(session, location, &name_bytes)?;
        let read_back = read_current_bank_name(session)?.name;
        let result = if read_back == name.trim_end_matches(' ') {
            Ok(read_back)
        } else {
            Err("Variax bank-name readback differs from the requested name.".into())
        };
        Trace::BankRename
            .event()
            .preset(location)
            .reply(Reply::BankName)
            .result(session, result, Reason::ReadbackMismatch)
    })
}

#[cfg(test)]
mod tests;
