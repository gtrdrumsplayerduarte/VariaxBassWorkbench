//! Spider V first identity, based on the pinned Remote 2.01 Windows
//! and macOS traces in docs/reference/spider-v-wire-transactions.md.

use crate::gate::{GatePolicy, Operation};
use crate::identity;
use crate::session::{
    Link, Log, Outcome, Path, ReplyKind, Request, Session, Stage, observe_boundary,
};
use std::time::Duration;

pub const IDENTITY_PATH: Path = Path::new("spider-v30-identity");
pub const USB_ID: (u16, u16) = Member::V30.usb_id();
pub const PRODUCT: u32 = Member::V30.product();

/// Member bindings verified in the Remote 2.01 tables and driver INF.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Member {
    V30 = 0,
    V60 = 1,
    V120 = 2,
    V240 = 3,
    V240HC = 4,
    V20 = 5,
}

impl Member {
    pub const ALL: [Self; 6] = [
        Self::V30,
        Self::V60,
        Self::V120,
        Self::V240,
        Self::V240HC,
        Self::V20,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::V30 => "Spider V30",
            Self::V60 => "Spider V60",
            Self::V120 => "Spider V120",
            Self::V240 => "Spider V240",
            Self::V240HC => "Spider V240HC",
            Self::V20 => "Spider V20",
        }
    }

    pub const fn usb_id(self) -> (u16, u16) {
        (
            0x0e41,
            match self {
                Self::V30 => 0x5068,
                Self::V60 => 0x5069,
                Self::V120 => 0x506a,
                Self::V240 => 0x506b,
                Self::V240HC => 0x506c,
                Self::V20 => 0x506f,
            },
        )
    }

    pub const fn subtype(self) -> u8 {
        self as u8
    }

    pub const fn product(self) -> u32 {
        0x220000 + self.subtype() as u32
    }

    pub const fn operation(self) -> Operation {
        match self {
            Self::V30 => Operation::SpiderV30Identity,
            _ => Operation::SpiderVIdentity,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct IdentityRequest(Member);

impl Request for IdentityRequest {
    fn bytes(self) -> Vec<u8> {
        identity::REQUEST.to_vec()
    }

    fn path(self) -> Path {
        IDENTITY_PATH
    }

    fn operation(self) -> Operation {
        self.0.operation()
    }
}

/// Buffered, already assembled input from the selected attachment.
#[derive(Debug, PartialEq, Eq)]
pub enum BufferedReply {
    Empty,
    Received(usize),
    /// Input known to predate the inquiry or belong to a closed exchange.
    Late,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReadError {
    Disconnected,
    Transport(String),
}

/// Identity-only extension for a link bound to one physical USB attachment.
pub trait IdentityLink: Link {
    fn usb_id(&self) -> (u16, u16);

    /// Copy one buffered reply into the requested length without blocking.
    /// The route must account for stale input before exposing it to the exchange.
    fn read_buffered(&mut self, buffer: &mut [u8]) -> Result<BufferedReply, ReadError>;

    /// Stop receiving, discard buffered input and check release of both ports.
    fn release_checked(&mut self) -> Result<(), String>;
}

/// Firmware text from the normal-mode reply. Its meaning and wire bounds
/// still need hardware verification. Keep its contents out of diagnostics.
#[derive(PartialEq, Eq)]
pub struct UnvalidatedFirmware(String);

impl UnvalidatedFirmware {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for UnvalidatedFirmware {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UnvalidatedFirmware")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum IdentityResult {
    Normal {
        firmware: Option<UnvalidatedFirmware>,
    },
    UpdaterMode,
    UnknownMode,
    IncompleteMode,
    WrongUsbId {
        vendor: u16,
        product: u16,
    },
    WrongManufacturer,
    WrongFamily {
        family: u8,
    },
    WrongSubtype {
        subtype: u8,
    },
    Timeout,
    Stopped,
    Disconnected,
    LateReply,
    Transport(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct IdentityReport {
    pub result: IdentityResult,
    pub release: Result<(), String>,
}

impl IdentityReport {
    pub fn is_identified(&self) -> bool {
        matches!(self.result, IdentityResult::Normal { .. }) && self.release.is_ok()
    }
}

/// Run a single G2 exchange on an owned link and always check release.
/// Application callers admit the path before opening the link.
pub fn identify(
    link: impl IdentityLink,
    policy: &dyn GatePolicy,
    log: &mut dyn Log,
    stop_requested: impl Fn() -> bool,
) -> IdentityReport {
    identify_member(Member::V30, link, policy, log, stop_requested)
}

/// Run the common inquiry for the selected member and report checked release.
pub fn identify_member(
    member: Member,
    link: impl IdentityLink,
    policy: &dyn GatePolicy,
    log: &mut dyn Log,
    stop_requested: impl Fn() -> bool,
) -> IdentityReport {
    let route = link.route_class();
    let mut session = Session::new(link, policy, log);
    let start = session.link.elapsed();
    let result = exchange(member, &mut session, &stop_requested).unwrap_or_else(|error| error);
    let outcome = match result {
        IdentityResult::Normal { .. } => Outcome::Reply,
        IdentityResult::Timeout => Outcome::Timeout,
        IdentityResult::Stopped => Outcome::Cancelled,
        IdentityResult::Transport(_) | IdentityResult::Disconnected => Outcome::Failed,
        IdentityResult::IncompleteMode => Outcome::Incomplete,
        _ => Outcome::Rejected,
    };
    session.observe_reply(
        outcome,
        None,
        Some(session.link.elapsed().saturating_sub(start)),
    );
    let release = observe_boundary(route, Stage::Release, || session.link.release_checked());
    IdentityReport { result, release }
}

fn exchange<L: IdentityLink>(
    member: Member,
    session: &mut Session<'_, L>,
    stop_requested: &impl Fn() -> bool,
) -> Result<IdentityResult, IdentityResult> {
    let (vendor, product) = session.link.usb_id();
    if (vendor, product) != member.usb_id() {
        return Err(IdentityResult::WrongUsbId { vendor, product });
    }
    check_stop(stop_requested)?;
    session
        .send(IdentityRequest(member))
        .map_err(IdentityResult::Transport)?;

    let mut first = [0; 20];
    for _ in 0..2 {
        let frame = poll(
            session,
            stop_requested,
            Duration::from_millis(200),
            &mut first,
        )?;
        let valid = matches!(frame, [_, 0x7e, _, 6, 2, ..] if frame.len() == 17);
        if valid || identity::is_complete_reply(frame) {
            if frame.get(5..8) != Some(&identity::LINE6) {
                session.observe_reply_class(Outcome::Rejected, ReplyKind::Identity);
                return Err(IdentityResult::WrongManufacturer);
            }
            if valid {
                session.observe_reply_class(Outcome::Reply, ReplyKind::Identity);
                return detail(member, session, stop_requested);
            }
        }
        observe_miss(session, frame);
    }
    Err(IdentityResult::Timeout)
}

fn detail<L: IdentityLink>(
    member: Member,
    session: &mut Session<'_, L>,
    stop_requested: &impl Fn() -> bool,
) -> Result<IdentityResult, IdentityResult> {
    let mut buffer = [0; 128];
    let mut miss = IdentityResult::Timeout;
    for _ in 0..10 {
        let frame = poll(
            session,
            stop_requested,
            Duration::from_millis(100),
            &mut buffer,
        )?;
        if frame.len() < 12 || frame[8..10] != [6, 2] {
            observe_miss(session, frame);
            continue;
        }
        if frame[1..4] != identity::LINE6 {
            session.observe_reply_class(Outcome::Rejected, ReplyKind::Identity);
            return Err(IdentityResult::WrongManufacturer);
        }
        let family = frame[4];
        if family != ((member.product() >> 16) as u8 & 0x7f) {
            session.observe_reply_class(Outcome::Rejected, ReplyKind::Identity);
            miss = IdentityResult::WrongFamily { family };
            continue;
        }
        let subtype = frame[5];
        if subtype != member.subtype() {
            session.observe_reply_class(Outcome::Rejected, ReplyKind::Identity);
            return Err(IdentityResult::WrongSubtype { subtype });
        }
        session.observe_reply_class(Outcome::Reply, ReplyKind::Identity);
        return Ok(mode(frame));
    }
    Err(miss)
}

fn check_stop(stop_requested: &impl Fn() -> bool) -> Result<(), IdentityResult> {
    if stop_requested() {
        return Err(IdentityResult::Stopped);
    }
    Ok(())
}

fn poll<'a, L: IdentityLink>(
    session: &mut Session<'_, L>,
    stop_requested: &impl Fn() -> bool,
    delay: Duration,
    buffer: &'a mut [u8],
) -> Result<&'a [u8], IdentityResult> {
    check_stop(stop_requested)?;
    session.link.pause(delay);
    check_stop(stop_requested)?;
    let received = session.link.read_buffered(buffer);
    check_stop(stop_requested)?;
    match received {
        Ok(BufferedReply::Empty) => Ok(&[]),
        Ok(BufferedReply::Received(len)) => buffer.get(..len).ok_or_else(|| {
            IdentityResult::Transport(
                "Spider V identity read exceeded its requested length.".into(),
            )
        }),
        Ok(BufferedReply::Late) => Err(IdentityResult::LateReply),
        Err(ReadError::Disconnected) => Err(IdentityResult::Disconnected),
        Err(ReadError::Transport(error)) => Err(IdentityResult::Transport(error)),
    }
}

fn observe_miss<L: Link>(session: &mut Session<'_, L>, frame: &[u8]) {
    if frame.is_empty() {
        session.observe_reply(Outcome::NoPacket, None, None);
    } else {
        session.observe_reply_class(Outcome::Rejected, ReplyKind::sysex(frame));
    }
}

fn terminated_text(bytes: &[u8], start: usize) -> Option<&[u8]> {
    let tail = bytes.get(start..)?;
    let end = tail.iter().position(|&byte| byte == 0)?;
    Some(&tail[..end])
}

fn mode(frame: &[u8]) -> IdentityResult {
    // Both pinned images compare a NUL-terminated value starting at byte 22.
    match terminated_text(frame, 22) {
        Some(b"main") => {
            // Both hosts add 21 to the length of the value at byte 10.
            let firmware = terminated_text(frame, 10)
                .and_then(|name| terminated_text(frame, 21 + name.len()))
                .filter(|text| !text.is_empty() && text.iter().all(u8::is_ascii_graphic))
                .map(|text| UnvalidatedFirmware(String::from_utf8_lossy(text).into_owned()));
            IdentityResult::Normal { firmware }
        }
        Some(b"updater") => IdentityResult::UpdaterMode,
        Some(_) => IdentityResult::UnknownMode,
        None => IdentityResult::IncompleteMode,
    }
}

#[cfg(test)]
mod tests;
