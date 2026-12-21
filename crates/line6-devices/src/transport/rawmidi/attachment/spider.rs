//! The Spider V30 identity route uses the verified ALSA read/write descriptor.

use super::{
    NodeIdentity, RawMidiAttachment, RawMidiLink, inventory, native, open_port, open_verified_port,
};
use crate::family::spider_v::{BufferedReply, IDENTITY_PATH, IdentityLink, ReadError, USB_ID};
use crate::midi::{Assembler, Event};
use crate::session::{Link, Path, RouteClass, Stage, observe_boundary};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::time::{Duration, Instant};

const ROUTE: RouteClass = RouteClass::LinuxSpiderV30RawMidi;

pub fn open_spider_v30(cancelled: impl Fn() -> bool) -> Result<impl IdentityLink, String> {
    observe_boundary(ROUTE, Stage::Open, || {
        if cancelled() {
            return Err("Spider V30 identity stopped before opening MIDI.".into());
        }
        let (usb_path, address, identity) = inventory::probe_spider()?;
        let selected = RawMidiAttachment {
            usb_path,
            address,
            identity,
            route: ROUTE,
        };
        let port = open_verified_port(
            &selected,
            &cancelled,
            || {
                let (path, now, identity) = inventory::probe_spider()?;
                if path != selected.usb_path || now != selected.address {
                    return Err("selected Spider V30 attachment changed".into());
                }
                Ok(identity)
            },
            |node| open_port(node, libc::O_NOFOLLOW).map_err(describe_open),
            |port| NodeIdentity::from_metadata(&port.metadata()?),
            native::close_once,
        )
        .map_err(|error| error.to_string())?;
        let link = RawMidiLink {
            port,
            opened: Instant::now(),
            path: IDENTITY_PATH,
            device: selected.identity.device,
        };
        if let Err(error) = native::configure_spider(&link.port) {
            let release = observe_boundary(ROUTE, Stage::Release, || super::finish_link(link));
            return Err(match release {
                Ok(()) => format!(
                    "Spider V30 MIDI timestamp configuration failed: {error}. MIDI released."
                ),
                Err(close) => {
                    format!("Spider V30 MIDI timestamp configuration failed: {error}. {close}")
                }
            });
        }
        Ok(SpiderLink::new(link))
    })
}

fn describe_open(error: io::Error) -> io::Error {
    match error.raw_os_error() {
        Some(libc::EBUSY | libc::EAGAIN) => {
            io::Error::new(error.kind(), "Spider V30 MIDI port is busy")
        }
        Some(libc::EACCES | libc::EPERM) => {
            io::Error::new(error.kind(), "Spider V30 MIDI port is inaccessible")
        }
        _ => error,
    }
}

trait TimestampPort: Link + Sized {
    fn timestamp(&self) -> io::Result<Duration>;
    fn read_records(&mut self, buffer: &mut [u8]) -> io::Result<usize>;
    fn close(self) -> Result<(), String>;
}

impl TimestampPort for RawMidiLink {
    fn timestamp(&self) -> io::Result<Duration> {
        native::monotonic_time()
    }

    fn read_records(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.port.read(buffer)
    }

    fn close(self) -> Result<(), String> {
        super::finish_link(self).map_err(|error| error.to_string())
    }
}

struct SpiderLink<P> {
    port: Option<P>,
    sent: Option<Duration>,
    assembler: Assembler,
    replies: VecDeque<Vec<u8>>,
}

impl<P> SpiderLink<P> {
    fn new(port: P) -> Self {
        Self {
            port: Some(port),
            sent: None,
            assembler: Assembler::default(),
            replies: VecDeque::new(),
        }
    }
}

impl<P: TimestampPort> Link for SpiderLink<P> {
    fn path(&self) -> Path {
        IDENTITY_PATH
    }

    fn route_class(&self) -> RouteClass {
        ROUTE
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        let port = self.port.as_mut().ok_or("Spider V30 MIDI port is closed")?;
        // A nonblocking read starts ALSA's input stream before the inquiry.
        // Anything returned by this arming read necessarily predates it.
        let mut stale = [0; 512];
        match port.read_records(&mut stale) {
            Ok(0) => return Err("Spider V30 MIDI port disconnected before inquiry".into()),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(format!("Cannot start Spider V30 MIDI input: {error}")),
        }
        port.write(bytes)?;
        // Use the end of the write as a conservative cutoff. A response
        // already arriving during the write is ineligible.
        self.sent = Some(
            port.timestamp()
                .map_err(|error| format!("MIDI clock: {error}"))?,
        );
        Ok(())
    }

    fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
        Err("Spider V30 identity requires timestamped buffered reads".into())
    }

    fn elapsed(&self) -> Duration {
        self.port.as_ref().map_or(Duration::ZERO, Link::elapsed)
    }

    fn pause(&mut self, duration: Duration) {
        if let Some(port) = &mut self.port {
            port.pause(duration);
        }
    }
}

impl<P: TimestampPort> IdentityLink for SpiderLink<P> {
    fn usb_id(&self) -> (u16, u16) {
        USB_ID
    }

    fn read_buffered(&mut self, output: &mut [u8]) -> Result<BufferedReply, ReadError> {
        let cutoff = self
            .sent
            .ok_or_else(|| ReadError::Transport("MIDI inquiry has not been sent".into()))?;
        let port = self.port.as_mut().ok_or(ReadError::Disconnected)?;
        let mut records = [0; 512];
        // Bound work per poll even when unrelated MIDI is arriving continuously.
        for _ in 0..4 {
            if !self.replies.is_empty() {
                break;
            }
            match port.read_records(&mut records) {
                Ok(0) => return Err(ReadError::Disconnected),
                Ok(size) => {
                    self.replies.extend(
                        feed_records(&records[..size], cutoff, &mut self.assembler)
                            .map_err(ReadError::Transport)?,
                    );
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error)
                    if matches!(
                        error.raw_os_error(),
                        Some(libc::ENODEV | libc::ENXIO | libc::EIO)
                    ) =>
                {
                    return Err(ReadError::Disconnected);
                }
                Err(error) => {
                    return Err(ReadError::Transport(format!(
                        "MIDI timestamped read: {error}"
                    )));
                }
            }
        }
        let Some(reply) = self.replies.pop_front() else {
            return Ok(BufferedReply::Empty);
        };
        // Keep a complete oversized reply away from the predicate, which
        // otherwise could treat a truncated prefix as a valid detail reply.
        let Some(buffer) = output.get_mut(..reply.len()) else {
            return Ok(BufferedReply::Empty);
        };
        buffer.copy_from_slice(&reply);
        Ok(BufferedReply::Received(reply.len()))
    }

    fn release_checked(&mut self) -> Result<(), String> {
        self.replies.clear();
        self.assembler = Assembler::default();
        self.sent = None;
        self.port
            .take()
            .ok_or("Spider V30 MIDI port was already released")?
            .close()
    }
}

fn feed_records(
    bytes: &[u8],
    cutoff: Duration,
    assembler: &mut Assembler,
) -> Result<Vec<Vec<u8>>, String> {
    const RECORD: usize = 32;
    let records = bytes.as_chunks::<RECORD>();
    if !records.1.is_empty() {
        return Err("ALSA returned an incomplete MIDI timestamp record".into());
    }
    let mut replies = Vec::new();
    for record in records.0 {
        if record[0] != 0 {
            continue; // future frame type
        }
        let length = usize::from(record[1]);
        let nanos = u32::from_ne_bytes(record[4..8].try_into().unwrap());
        let secs = u64::from_ne_bytes(record[8..16].try_into().unwrap());
        if nanos >= 1_000_000_000 || length > 16 {
            return Err("ALSA returned an invalid MIDI timestamp record".into());
        }
        if Duration::new(secs, nanos) <= cutoff {
            assembler.discard_partial_sysex();
            continue;
        }
        for event in assembler.feed(&record[16..16 + length])? {
            if let Event::Sysex(reply) = event {
                replies.push(reply);
            }
        }
    }
    Ok(replies)
}

#[cfg(test)]
mod tests;
