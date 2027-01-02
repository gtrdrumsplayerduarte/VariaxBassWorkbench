//! Stored-slot writes and RAM-only live edits of a Variax Bass 705 (#723).
//!
//! The protocol is recorded in `docs/research/variax-bass.md`. The bass has no
//! edit-buffer upload (0x43) and no difference message (0x3B): 0x45 always
//! stores and then reloads the current program, so a live edit is limited to
//! the partial commands below.

use super::{
    BassBlock, BassSlot, HEADER, INTERRUPTED, MEMBER_BASS_705,
    device::{IDENTITY_RETRY, check_cancel, fetch_block},
};
use crate::{
    family::variax::{BRIDGE_CHUNK, IDENTITY_FAMILY, identify_if_present_cancellable},
    gate::Operation,
    session::{Link, Path, Request, Session, Wait},
};
use std::time::Duration;

/// Word 1 bit that stops the knobs, the model selector and SysEx until a power
/// cycle when it is stored. The active buffer can hold it after power-on.
pub const LOCKING_ENABLE: u32 = 0x10_0000;
/// The word 1 bits that 0x40 writes. The bass applies the same mask.
pub const LIVE_ENABLES: u32 = 0x29_bfff;

/// The store and the live edits were confirmed on this firmware only.
const FIRMWARE: [u8; 4] = *b"0201";
const STORE_ACK: Duration = Duration::from_secs(15);
/// The bass reloads its current program from flash after the reply.
const STORE_SETTLE: Duration = Duration::from_millis(1500);
/// Margin for the interface's own buffer after a live edit.
const LIVE_SETTLE: Duration = Duration::from_millis(300);
const STORED: u8 = 0x71;
const REJECTED: u8 = 0x72;
const NOT_SENT: &str = "Nothing was sent to the bass.";
const UNKNOWN: &str = "The slot may be incomplete. Keep the bass connected for two minutes, then read the slot and restore it from a backup if it differs.";

/// The part of the active model that one RAM-only command replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LivePart {
    /// 0x28: words 1115–1205, both pickup filters.
    Filters,
    /// 0x15: words 562–567, the string levels.
    Levels,
    /// 0x40: word 1, the block enables.
    Enables,
}

impl LivePart {
    pub const ALL: [Self; 3] = [Self::Filters, Self::Levels, Self::Enables];

    const fn message(self) -> (u8, std::ops::Range<usize>) {
        match self {
            Self::Filters => (0x28, 1115..1206),
            Self::Levels => (0x15, 562..568),
            Self::Enables => (0x40, 1..2),
        }
    }
}

pub(super) fn push_words(out: &mut Vec<u8>, words: impl IntoIterator<Item = u32>) {
    for word in words {
        out.extend((0..6).map(|nibble| ((word >> (4 * nibble)) & 0x0f) as u8));
    }
}

fn message(opcode: u8) -> Vec<u8> {
    let mut out = HEADER.to_vec();
    out.extend([0, opcode]);
    out
}

/// Why this block cannot be stored in this slot, checked before any access.
pub fn store_refusal(slot: BassSlot, block: &BassBlock) -> Option<&'static str> {
    if slot.program().is_none() || slot.is_factory() {
        return Some("Choose a user slot from 40 through 57.");
    }
    if block.member() != MEMBER_BASS_705 {
        return Some("Only Variax Bass 705 sounds can be stored.");
    }
    locked(block).then_some(
        "This sound has word 1 bit 100000 set, which locks the bass until it is switched off. An active-buffer read taken just after power-on can hold it. Change the sound on the bass and read it again.",
    )
}

/// Why this part of the block cannot be sent to the active buffer.
pub fn live_refusal(part: LivePart, block: &BassBlock) -> Option<&'static str> {
    if block.member() != MEMBER_BASS_705 {
        return Some("Only Variax Bass 705 sounds can be sent.");
    }
    // The bass replaces the whole word at power-on, so the remaining bits are
    // not the enables of any sound.
    (part == LivePart::Enables && locked(block)).then_some(
        "Word 1 of this read holds the power-on value, not the sound's enables. Change the sound on the bass and read it again.",
    )
}

fn locked(block: &BassBlock) -> bool {
    block.words()[1] & LOCKING_ENABLE != 0
}

#[derive(Clone, Copy, Debug)]
struct Store<'a> {
    slot: BassSlot,
    block: &'a BassBlock,
}

impl<'a> Store<'a> {
    fn new(slot: BassSlot, block: &'a BassBlock) -> Result<Self, String> {
        match store_refusal(slot, block) {
            Some(reason) => Err(format!("{reason} {NOT_SENT}")),
            None => Ok(Self { slot, block }),
        }
    }
}

/// The index a store sends: `00`–`17`, as the bass sends itself when its player
/// saves a sound. The store keeps a temporary copy in sector
/// `7C + index / 20` and erases it at the end. With `50`–`57` that sector is
/// `40`, so a store in U9–U12 erased U1 green on a real Bass 705. The store
/// selects the upper half of the flash, so `17` and `57` are the same slot.
const fn store_index(slot: BassSlot) -> u8 {
    slot.value() & 0x3f
}

impl Request for Store<'_> {
    fn bytes(self) -> Vec<u8> {
        let mut out = message(0x45);
        out.push(store_index(self.slot));
        // The last word is the checksum. Every block holds a matching one.
        push_words(&mut out, self.block.words().iter().copied());
        out.push(0xf7);
        out
    }

    fn path(self) -> Path {
        Path::VariaxViaPodxt
    }

    fn operation(self) -> Operation {
        Operation::VariaxStoreRestore
    }
}

#[derive(Clone, Copy, Debug)]
struct Live<'a> {
    part: LivePart,
    block: &'a BassBlock,
}

impl<'a> Live<'a> {
    fn new(part: LivePart, block: &'a BassBlock) -> Result<Self, String> {
        match live_refusal(part, block) {
            Some(reason) => Err(format!("{reason} {NOT_SENT}")),
            None => Ok(Self { part, block }),
        }
    }
}

impl Request for Live<'_> {
    fn bytes(self) -> Vec<u8> {
        let (opcode, range) = self.part.message();
        let mask = match self.part {
            LivePart::Enables => LIVE_ENABLES,
            LivePart::Filters | LivePart::Levels => 0xff_ffff,
        };
        let mut out = message(opcode);
        push_words(&mut out, self.block.words()[range].iter().map(|w| w & mask));
        out.push(0xf7);
        out
    }

    fn path(self) -> Path {
        Path::VariaxViaPodxt
    }

    fn operation(self) -> Operation {
        Operation::VariaxEditBufferWrite
    }
}

/// Store one block in a user slot, wait for the bass to accept it and read the
/// slot back. `stopping` is honoured until the store starts: an interrupted
/// store can leave the slot erased.
pub fn store_block<L: Link>(
    session: &mut Session<L>,
    slot: BassSlot,
    block: &BassBlock,
    stopping: impl Fn() -> bool,
) -> Result<(), String> {
    let request = Store::new(slot, block)?;
    admit(
        session,
        &[Operation::VariaxStoreRestore, Operation::VariaxSlotRead],
        &stopping,
    )?;
    stream(session, request).map_err(|error| format!("{slot}: {error} {UNKNOWN}"))?;
    let reply = session
        .wait_for(
            STORE_ACK,
            |reply| {
                matches!(reply, [.., STORED | REJECTED, 0xf7])
                    && reply.len() == HEADER.len() + 3
                    && reply.starts_with(&HEADER)
                    && reply[HEADER.len()] == MEMBER_BASS_705 as u8
            },
            false,
        )
        .map_err(|error| format!("{slot}: {error} {UNKNOWN}"))?;
    match reply {
        Wait::Found(reply) if reply[HEADER.len() + 1] == STORED => {}
        Wait::Found(_) => {
            return Err(format!(
                "{slot}: the bass rejected the sound (72). Nothing was stored."
            ));
        }
        Wait::Timeout | Wait::OrphanQuiet => {
            return Err(format!(
                "{slot}: the bass did not confirm the store (71). {UNKNOWN}"
            ));
        }
    }
    session.link.pause(STORE_SETTLE);
    let stored = fetch_block(session, MEMBER_BASS_705, slot, &|| false)
        .map_err(|error| format!("The bass accepted the store, but the check failed. {error}"))?;
    if stored.words() != block.words() {
        return Err(format!(
            "{slot}: the bass accepted the store, but the slot holds different data. Restore it from a backup."
        ));
    }
    Ok(())
}

/// Replace one part of the active model in RAM. The stored slot stays as it
/// was, and a program change restores the sound.
///
/// The bass sends no reply to the edit, and USB accepts the message faster
/// than the 31250 baud link to the bass carries it. Releasing the interface
/// at once cut the end of the message on a real Bass 705, which then waited
/// for the missing words and stopped answering. So keep the link open for the
/// whole transmission and then ask for the identity: the bass answers only
/// after it has taken the edit.
pub fn send_live<L: Link>(
    session: &mut Session<L>,
    part: LivePart,
    block: &BassBlock,
    stopping: impl Fn() -> bool,
) -> Result<(), String> {
    let request = Live::new(part, block)?;
    admit(session, &[Operation::VariaxEditBufferWrite], &stopping)?;
    stream(session, request).map_err(|error| format!("{error} {INTERRUPTED}"))?;
    session
        .link
        .pause(transmission(request.bytes().len()) + LIVE_SETTLE);
    identify_if_present_cancellable(session, IDENTITY_RETRY, &|| false)
        .and_then(|answer| {
            answer.ok_or_else(|| "The bass did not answer after the live edit.".into())
        })
        .map_err(|error| format!("{error} {INTERRUPTED}"))?;
    Ok(())
}

/// Ten bits per byte at the MIDI rate of 31250 baud.
const fn transmission(bytes: usize) -> Duration {
    Duration::from_micros(bytes as u64 * 320)
}

fn stream<L: Link>(session: &mut Session<L>, request: impl Request) -> Result<(), String> {
    session.stream_sysex(request, BRIDGE_CHUNK, None, || Ok(()), L::write)
}

/// Check the caller's policy and the exact bass on this link before a write.
fn admit<L: Link>(
    session: &mut Session<L>,
    operations: &[Operation],
    stopping: &impl Fn() -> bool,
) -> Result<(), String> {
    if !session.allows(Operation::VariaxIdentity)
        || !operations
            .iter()
            .all(|&operation| session.allows(operation))
    {
        return Err(format!("Variax Bass writes are not permitted. {NOT_SENT}"));
    }
    let identified = identify_if_present_cancellable(session, IDENTITY_RETRY, stopping)?
        .ok_or("No Variax Bass identity reply.")?;
    let identity = identified.identity;
    if !identity.is_line6()
        || (identity.family, identity.member) != (IDENTITY_FAMILY, MEMBER_BASS_705)
        || identity.version != FIRMWARE
    {
        return Err(format!(
            "Expected a Variax Bass 705 with firmware 2.01. {NOT_SENT}"
        ));
    }
    check_cancel(stopping)
}

#[cfg(test)]
mod tests;
