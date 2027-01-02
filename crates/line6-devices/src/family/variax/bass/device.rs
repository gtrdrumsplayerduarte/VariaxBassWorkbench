//! Read-only device requests shared by direct and relayed Variax links.

use super::{BassBlock, BassSlot, HEADER, INTERRUPTED, block_words, read_request};
use crate::{
    family::variax::{IDENTITY_FAMILY, identify_if_present_cancellable},
    gate::Operation,
    session::{IdentityInput, Link, POLL, Path, Request, Session, Wait},
};
use std::time::Duration;

const REPLY_WINDOW: Duration = Duration::from_secs(10);
/// Reads of one block before a complete but invalid reply is reported.
const ATTEMPTS: usize = 3;
const RETRY_DELAY: Duration = Duration::from_millis(500);
/// A real Bass 705 sometimes misses the first identity request on a new link.
pub(super) const IDENTITY_RETRY: Option<Duration> = Some(Duration::from_millis(500));
/// Silence that ends the rest of a reply after a cleared input stall, and the
/// longest time to wait for it. One reply takes about 2.5 s.
const DRAIN_QUIET: Duration = Duration::from_millis(500);
const DRAIN_LIMIT: Duration = Duration::from_secs(10);
const INVALID: &str = "The same read failed three times. Switch the bass off and on and read it again. If it still fails, the sound may be damaged: restore it from a backup.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    Current,
    Slot(BassSlot),
    AllSlots,
}

#[derive(Clone, Copy, Debug)]
struct Fetch(BassSlot);

impl Request for Fetch {
    fn bytes(self) -> Vec<u8> {
        read_request(self.0).into()
    }

    fn path(self) -> Path {
        Path::VariaxViaPodxt
    }

    fn operation(self) -> Operation {
        Operation::VariaxSlotRead
    }
}

/// Recheck identity on the held link, then request only the selected blocks.
/// The caller owns route admission, the lease and checked link release.
pub fn read_blocks<L: Link>(
    session: &mut Session<L>,
    read: Read,
    stopping: impl Fn() -> bool,
) -> Result<Vec<BassBlock>, String> {
    if matches!(read, Read::Slot(slot) if slot.program().is_none()) {
        return Err("Choose a stored Variax Bass slot from 40 through 6F.".into());
    }
    if !session.allows(Operation::VariaxIdentity) || !session.allows(Operation::VariaxSlotRead) {
        return Err("Variax Bass requires identity and read permission.".into());
    }
    let identified = identify_if_present_cancellable(session, IDENTITY_RETRY, &stopping)?
        .ok_or("No Variax Bass identity reply.")?;
    let identity = identified.identity;
    if !identity.is_line6()
        || identity.family != IDENTITY_FAMILY
        || block_words(identity.member).is_none()
    {
        return Err("Expected a Variax Bass 700 or 705. No model read was sent.".into());
    }

    let mut fetch = |slot| {
        check_cancel(&stopping)?;
        fetch_block(session, identity.member, slot, &stopping)
    };
    match read {
        Read::Current => fetch(BassSlot::CURRENT).map(|block| vec![block]),
        Read::Slot(slot) => fetch(slot).map(|block| vec![block]),
        Read::AllSlots => BassSlot::all_stored().map(fetch).collect(),
    }
}

pub(super) fn check_cancel(stopping: &impl Fn() -> bool) -> Result<(), String> {
    if stopping() {
        return Err("Variax Bass operation cancelled.".into());
    }
    Ok(())
}

pub(super) fn fetch_block<L: Link>(
    session: &mut Session<L>,
    member: u16,
    slot: BassSlot,
    stopping: &impl Fn() -> bool,
) -> Result<BassBlock, String> {
    let interrupted = |error| format!("{slot}: {error} {INTERRUPTED}");
    // Shortly after power-on or a sound change the bass can answer with a
    // complete reply whose contents are wrong. Its reply has ended, so the same
    // read is safe to repeat. So is a reply that a stalled USB input damaged,
    // once the stall is cleared and the rest has been read. Any other missing
    // or cut reply is never repeated: the bass may still be waiting inside it.
    for _ in 1..ATTEMPTS {
        match fetch_reply(session, slot, stopping) {
            Ok(reply) => {
                if let Ok(block) = BassBlock::decode(member, slot, &reply) {
                    return Ok(block);
                }
            }
            Err(error) if session.link.clear_input_stall() => {
                check_cancel(stopping).map_err(interrupted)?;
                drain(session).map_err(|_| interrupted(error))?;
            }
            Err(error) => return Err(interrupted(error)),
        }
        session.link.pause(RETRY_DELAY);
        check_cancel(stopping)?;
    }
    let reply = fetch_reply(session, slot, stopping).map_err(interrupted)?;
    BassBlock::decode(member, slot, &reply).map_err(|error| format!("{slot}: {error} {INVALID}"))
}

/// Read and drop the rest of a damaged reply until the bass falls silent.
fn drain<L: Link>(session: &mut Session<L>) -> Result<(), String> {
    let start = session.link.elapsed();
    let mut last = start;
    while session.link.elapsed() - last < DRAIN_QUIET {
        if session.link.elapsed() - start > DRAIN_LIMIT {
            return Err("The bass did not stop sending.".into());
        }
        match session.link.read(POLL) {
            Ok(None) => {}
            Ok(Some(_)) => last = session.link.elapsed(),
            Err(error) if !session.link.clear_input_stall() => return Err(error),
            Err(_) => last = session.link.elapsed(),
        }
    }
    session.discard_identity_input(&mut IdentityInput::default());
    Ok(())
}

fn fetch_reply<L: Link>(
    session: &mut Session<L>,
    slot: BassSlot,
    stopping: &impl Fn() -> bool,
) -> Result<Vec<u8>, String> {
    session.send(Fetch(slot))?;
    let reply = session.wait_for_checked(
        REPLY_WINDOW,
        |reply| reply.starts_with(&HEADER) && reply.get(6) == Some(&0x45),
        false,
        || check_cancel(stopping),
    )?;
    match reply {
        Wait::Found(reply) => Ok(reply),
        Wait::Timeout | Wait::OrphanQuiet if session.has_partial_sysex() => {
            Err("Incomplete Variax Bass read reply.".into())
        }
        Wait::Timeout | Wait::OrphanQuiet => Err("No Variax Bass read reply.".into()),
    }
}

#[cfg(test)]
mod tests;
