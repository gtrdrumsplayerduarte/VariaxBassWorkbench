//! A gated, logged conversation with one device over one link.

use crate::gate::{GatePolicy, Operation};
use crate::midi::{Assembler, ControllerTally, Event, ReceiveObserver, describe_short, hex};
use std::fmt::Debug;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

mod diagnostic;
pub(crate) use diagnostic::emit;
pub use diagnostic::{
    Boundary, IdentityInput, Observation, Outcome, ReplyKind, RequestKind, RouteClass, SendSize,
    Stage, observe_boundary, with_observer,
};

pub(crate) use diagnostic::{observe_boundary_result, record_boundary};

mod route_caps;
pub use route_caps::{
    LibraryRefreshMode, LibrarySyncMode, PodxtFollowMode, PodxtMidi, RouteCaps, VariaxFollowMode,
    WorkbenchHdCaps,
};

impl RouteClass {
    /// Whether the route supports the Variax Device Check library sweep.
    pub const fn variax_library_backup(self) -> bool {
        matches!(
            self,
            Self::LinuxVariaxViaPodxtUsb
                | Self::MacVariaxViaPodxtUsb
                | Self::WindowsVariaxViaPodxtUsb
                | Self::LinuxVariaxUsbInterface
                | Self::MacVariaxUsbInterface
                | Self::WindowsVariaxUsbInterface
        )
    }

    /// Whether the route supports Workbench's Variax working-buffer read.
    pub const fn working_buffer_read(self) -> bool {
        self.capabilities().working_buffer_read
    }
}

static NEXT_EXCHANGE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy)]
struct Exchange {
    operation: Operation,
    kind: Option<RequestKind>,
    send_size: Option<SendSize>,
    sequence: u64,
}

#[derive(Clone, Copy)]
struct TimedObservation {
    start: Instant,
    request: Option<Exchange>,
}

/// The path a link reaches. A request is only ever sent on its own path.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Path(&'static str);

impl Path {
    /// Create a path identifier. Families define these in their descriptors
    /// and use a distinct name for each incompatible link.
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }
}

impl Debug for Path {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

/// A message a family allows. Families define these as closed enums whose
/// parameters are validated types, so no caller can hand a session arbitrary
/// bytes.
pub trait Request: Copy + Debug {
    fn bytes(self) -> Vec<u8>;
    fn path(self) -> Path;
    fn operation(self) -> Operation;
    fn changed_words(self) -> Option<usize> {
        None
    }
}

/// A transport receive step. A terminal gap can carry bytes the transport
/// has already received and can account for.
#[derive(Debug, PartialEq, Eq)]
pub enum Receive {
    Deadline,
    Packet(Vec<u8>),
    Gap { prefix: Vec<u8>, reason: String },
}

/// Raw byte transport used by gated session requests.
pub trait Link {
    fn path(&self) -> Path;
    /// Physical VDI sense when this link has a standalone Variax USB Interface.
    fn physical_variax_presence(&self) -> Result<Option<bool>, String> {
        Ok(None)
    }

    fn route_class(&self) -> RouteClass {
        RouteClass::Unspecified
    }
    /// Capabilities of the route reported by the open link.
    fn route_caps(&self) -> RouteCaps {
        self.route_class().capabilities()
    }
    /// Interrupt packet size when this link packetizes each write directly.
    fn usb_packet_size(&self) -> Option<usize> {
        None
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), String>;
    /// Write a chunk of an ordinary live program using native transport pacing.
    fn write_live_program(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.write(bytes)
    }
    /// One packet or chunk, or `None` when `wait` passes with nothing.
    fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String>;
    /// Report a counted prefix and a terminal gap together. Links without
    /// this distinction can use the default packet/deadline mapping.
    fn receive(&mut self, wait: Duration) -> Result<Receive, String> {
        self.read(wait)
            .map(|packet| packet.map_or(Receive::Deadline, Receive::Packet))
    }
    /// Check for transport-reported input loss on a link with ordered coverage.
    fn check_receive_continuity(&mut self) -> Result<(), String> {
        Err("This link cannot check for MIDI input loss.".into())
    }
    /// Clear an input endpoint that the last read found stalled, so that
    /// reading can go on. Bytes may be missing. `false` when the last read did
    /// not stall or the link cannot clear it.
    fn clear_input_stall(&mut self) -> bool {
        false
    }
    /// Time since the link opened (a test link uses a virtual clock).
    fn elapsed(&self) -> Duration;
    fn pause(&mut self, duration: Duration);
}

/// Lets a caller lend a link to a session and keep using it afterwards
/// (for example to release a USB interface).
impl<L: Link + ?Sized> Link for &mut L {
    fn physical_variax_presence(&self) -> Result<Option<bool>, String> {
        (**self).physical_variax_presence()
    }

    fn route_class(&self) -> RouteClass {
        (**self).route_class()
    }

    fn route_caps(&self) -> RouteCaps {
        (**self).route_caps()
    }

    fn usb_packet_size(&self) -> Option<usize> {
        (**self).usb_packet_size()
    }

    fn path(&self) -> Path {
        (**self).path()
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        (**self).write(bytes)
    }
    fn write_live_program(&mut self, bytes: &[u8]) -> Result<(), String> {
        (**self).write_live_program(bytes)
    }
    fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
        (**self).read(wait)
    }
    fn receive(&mut self, wait: Duration) -> Result<Receive, String> {
        (**self).receive(wait)
    }
    fn check_receive_continuity(&mut self) -> Result<(), String> {
        (**self).check_receive_continuity()
    }
    fn clear_input_stall(&mut self) -> bool {
        (**self).clear_input_stall()
    }
    fn elapsed(&self) -> Duration {
        (**self).elapsed()
    }
    fn pause(&mut self, duration: Duration) {
        (**self).pause(duration)
    }
}

/// The existing trace text may include raw packets. Structured observers
/// receive only this fixed set of stages and outcomes.
pub trait Log {
    fn line(&mut self, text: String);

    fn observing(&self) -> bool {
        false
    }

    fn observe(&mut self, _: Observation) {}
}

/// Discards everything.
pub struct Quiet;

impl Log for Quiet {
    fn line(&mut self, _: String) {}
}

pub enum Wait {
    Found(Vec<u8>),
    /// Orphan bytes arrived and then the link went quiet.
    OrphanQuiet,
    Timeout,
}

pub const POLL: Duration = Duration::from_millis(100);
const ORPHAN_QUIET: Duration = Duration::from_millis(300);

pub struct Session<'a, L: Link> {
    pub link: L,
    pub(crate) variax_500_identified: bool,
    policy: &'a dyn GatePolicy,
    log: &'a mut dyn Log,
    pub assembler: Assembler,
    receive_observer: Option<&'a dyn ReceiveObserver>,
    /// Bytes of every request sent, in order.
    pub sent: Vec<Vec<u8>>,
    /// When false, received packets are tallied but not logged line by line
    /// (long library reads). Sent requests are always logged.
    pub log_packets: bool,
    pub packets_in: usize,
    require_expected_sysex: bool,
    pub(crate) reply_rejections: usize,
    last_request: Option<Exchange>,
    last_packet_bytes: Option<usize>,
    monitor_input: bool,
}

fn sysex_segments(bytes: &[u8], header_len: Option<usize>) -> [&[u8]; 3] {
    let (header_end, payload_end) =
        header_len.map_or((0, bytes.len()), |len| (len, bytes.len() - 1));
    [
        &bytes[..header_end],
        &bytes[header_end..payload_end],
        &bytes[payload_end..],
    ]
}

impl<'a, L: Link> Session<'a, L> {
    pub fn new(link: L, policy: &'a dyn GatePolicy, log: &'a mut dyn Log) -> Self {
        Self {
            link,
            variax_500_identified: false,
            policy,
            log,
            assembler: Assembler::default(),
            receive_observer: None,
            sent: Vec::new(),
            log_packets: true,
            packets_in: 0,
            require_expected_sysex: false,
            reply_rejections: 0,
            last_request: None,
            last_packet_bytes: None,
            monitor_input: false,
        }
    }

    /// The identity read on this link belongs to a Variax 500/700.
    pub fn variax_500_identified(&self) -> bool {
        self.variax_500_identified
    }

    /// Install one observer before receiving on this session. Keep the
    /// session across passive polling and request/reply transactions so the
    /// assembler and observation window follow the same byte stream. Call
    /// [Self::receive_gap] before closing or yielding an observed descriptor.
    pub fn with_receive_observer(mut self, observer: &'a dyn ReceiveObserver) -> Self {
        assert!(self.receive_observer.is_none() && self.packets_in == 0);
        self.receive_observer = Some(observer);
        self
    }

    /// Run one scoped exchange on this descriptor and return framing to the
    /// passive reader. A gap reported by the exchange ends the parent's coverage.
    pub fn exchange<T>(
        &mut self,
        policy: &dyn GatePolicy,
        log: &mut dyn Log,
        run: impl FnOnce(&mut Session<'_, &mut dyn Link>) -> T,
    ) -> T {
        let mut scoped = Session::new(&mut self.link as &mut dyn Link, policy, log);
        scoped.assembler = std::mem::take(&mut self.assembler);
        scoped.receive_observer = self.receive_observer;
        scoped.log_packets = self.log_packets;
        scoped.monitor_input = self.monitor_input;
        scoped.variax_500_identified = self.variax_500_identified;
        let result = run(&mut scoped);
        self.assembler = scoped.assembler;
        self.variax_500_identified = scoped.variax_500_identified;
        if scoped.receive_observer.is_none() {
            self.receive_observer = None;
        }
        result
    }
    /// Check for reported input loss now and at every subsequent poll and send.
    pub fn monitor_receive_continuity(&mut self) -> Result<(), String> {
        self.monitor_input = true;
        self.check_receive_continuity()
    }

    /// Sample the input-loss counter if monitoring has been enabled.
    pub fn check_receive_continuity(&mut self) -> Result<(), String> {
        if self.monitor_input {
            let result = self.link.check_receive_continuity();
            if result.is_err() {
                self.receive_gap();
                self.observe_stage(Stage::Continuity, Outcome::Failed);
            }
            result?;
        }
        Ok(())
    }

    /// End the window when the caller cancels, yields without catch-up, or
    /// cannot account for received data. A later session needs new evidence.
    pub fn receive_gap(&mut self) {
        if let Some(observer) = self.receive_observer.take() {
            observer.gap();
        }
    }

    /// Stop on unexpected SysEx or a program change during a reply wait.
    /// Identity discovery may still request the existing orphan-tail retry.
    pub fn require_expected_sysex(&mut self) {
        self.require_expected_sysex = true;
    }

    pub fn note(&mut self, text: impl Into<String>) {
        let line = format!("{:8.3}s {}", self.link.elapsed().as_secs_f64(), text.into());
        self.log.line(line);
    }

    pub(crate) fn allows(&self, operation: Operation) -> bool {
        self.policy.allows(operation)
    }

    /// The only way bytes reach a device.
    pub fn send<R: Request>(&mut self, request: R) -> Result<(), String> {
        let (started, bytes) = self.begin_send(request, None)?;
        self.note_send(&bytes);
        let result = self.link.write(&bytes);
        self.end_send(
            started,
            if result.is_ok() {
                Outcome::Sent
            } else {
                Outcome::Failed
            },
        );
        if result.is_err() {
            self.receive_gap();
        }
        result?;
        self.sent.push(bytes);
        Ok(())
    }

    fn note_send(&mut self, bytes: &[u8]) {
        // Keep the existing text trace's command prefix for Rig Check reports.
        let header = match bytes {
            [0xf0, 0, 1, 0x0c, 7, 0, 0x3b | 0x43 | 0x45, ..] => Some(&bytes[..7]),
            [0xf0, 0, 1, 0x0c, 3, 0x71, ..] => Some(&bytes[..6]),
            _ => None,
        };
        if let Some(header) = header {
            self.note(format!(
                "OUT {} ({} payload bytes)",
                hex(header),
                SendSize::new(bytes, None, None).payload_bytes
            ));
        } else {
            self.note(format!("OUT {}", hex(bytes)));
        }
    }

    fn observing(&self) -> bool {
        self.log.observing() || diagnostic::observing()
    }

    fn observe(
        &mut self,
        stage: Stage,
        request: Option<Exchange>,
        outcome: Outcome,
        duration: Option<Duration>,
        reply_kind: Option<ReplyKind>,
    ) {
        let observation = Observation {
            stage,
            request: request.map(|request| request.operation),
            outcome,
            duration,
            route: self.link.route_class(),
            request_kind: request.and_then(|request| request.kind),
            send_size: (stage == Stage::Send)
                .then(|| request.and_then(|request| request.send_size))
                .flatten(),
            received_bytes: (stage == Stage::Poll && outcome != Outcome::Started)
                .then_some(self.last_packet_bytes)
                .flatten(),
            reply_kind,
            sequence: request.map(|request| request.sequence),
        };
        if self.log.observing() {
            self.log.observe(observation);
        } else {
            diagnostic::emit(observation);
        }
    }

    /// Add a bounded protocol decision to the current exchange.
    pub fn observe_stage(&mut self, stage: Stage, outcome: Outcome) {
        if self.observing() {
            self.observe(stage, self.last_request, outcome, None, None);
        }
    }

    /// A family fact can describe a whole phase or a request which has not
    /// been sent yet. Do not attach the preceding request's sequence to it.
    pub(crate) fn observe_variax(
        &mut self,
        fact: crate::family::variax::diagnostic::Observation,
        outcome: Outcome,
    ) {
        if self.observing() {
            self.observe(Stage::Variax(fact), None, outcome, None, None);
        }
    }

    pub(crate) fn observe_podxt(
        &mut self,
        fact: crate::family::podxt::diagnostic::Observation,
        outcome: Outcome,
    ) {
        use crate::family::podxt::diagnostic::Observation::{
            Retry, StoredReadFailed, UnexpectedMessage, Verify,
        };
        if self.observing() {
            // An attempt or a bank starts before its first send. Retry and
            // verification refer to the preceding exchange.
            let request = match fact {
                Retry { .. }
                | Verify { .. }
                | StoredReadFailed { .. }
                | UnexpectedMessage { .. } => self.last_request,
                _ => None,
            };
            self.observe(Stage::Podxt(fact), request, outcome, None, None);
        }
    }

    pub(crate) fn observe_reply_class(&mut self, outcome: Outcome, reply: ReplyKind) {
        if self.observing() {
            self.observe(Stage::Reply, self.last_request, outcome, None, Some(reply));
        }
    }

    /// Report the terminal outcome from a family-owned reply loop.
    pub fn observe_reply(
        &mut self,
        outcome: Outcome,
        reply: Option<ReplyKind>,
        duration: Option<Duration>,
    ) {
        if self.observing() {
            self.observe(
                Stage::WaitForReply,
                self.last_request,
                outcome,
                duration,
                reply,
            );
        }
    }

    fn begin_observation(
        &mut self,
        stage: Stage,
        request: Option<Exchange>,
    ) -> Option<TimedObservation> {
        if !self.observing() {
            return None;
        }
        self.observe(stage, request, Outcome::Started, None, None);
        Some(TimedObservation {
            start: Instant::now(),
            request,
        })
    }

    fn end_observation(&mut self, start: Option<TimedObservation>, stage: Stage, outcome: Outcome) {
        if let Some(TimedObservation { start, request }) = start {
            self.observe(stage, request, outcome, Some(start.elapsed()), None);
        }
    }

    fn begin_send<R: Request>(
        &mut self,
        request: R,
        stream: Option<(usize, Option<usize>)>,
    ) -> Result<(Option<TimedObservation>, Vec<u8>), String> {
        self.check_receive_continuity()?;
        let allowed = self.check_request(request);
        let bytes = allowed.is_ok().then(|| request.bytes());
        let exchange = self.observing().then(|| Exchange {
            operation: request.operation(),
            kind: bytes
                .as_deref()
                .map(|bytes| RequestKind::classify(request.operation(), bytes)),
            send_size: bytes.as_deref().map(|bytes| {
                let usb_packets = self.link.usb_packet_size().map(|packet| match stream {
                    None => bytes.len().div_ceil(packet),
                    Some((chunk, header)) => sysex_segments(bytes, header)
                        .iter()
                        .map(|segment| {
                            let whole_chunks = segment.len() / chunk;
                            let tail = segment.len() % chunk;
                            whole_chunks * chunk.div_ceil(packet) + tail.div_ceil(packet)
                        })
                        .sum(),
                });
                SendSize::new(bytes, usb_packets, request.changed_words())
            }),
            sequence: NEXT_EXCHANGE.fetch_add(1, Ordering::Relaxed),
        });
        let started = self.begin_observation(Stage::Send, exchange);
        if let Err(error) = allowed {
            self.end_observation(started, Stage::Send, Outcome::Blocked);
            return Err(error);
        }
        Ok((started, bytes.expect("allowed request was encoded")))
    }

    fn end_send(&mut self, start: Option<TimedObservation>, outcome: Outcome) {
        if outcome == Outcome::Sent
            && let Some(TimedObservation { request, .. }) = start
        {
            self.last_request = request;
        }
        self.end_observation(start, Stage::Send, outcome);
    }

    fn check_request<R: Request>(&self, request: R) -> Result<(), String> {
        if request.path() != self.link.path() {
            return Err(format!("{request:?} is not sent on {:?}", self.link.path()));
        }
        if !self.policy.allows(request.operation()) {
            return Err(format!(
                "{request:?} needs {:?}, which this build does not allow",
                request.operation()
            ));
        }
        Ok(())
    }

    /// Stream one permitted SysEx message using the caller's chunk size. A
    /// separate header length keeps the header and terminator
    /// in their own sends. On a partial send, attempt EOX before cleanup.
    pub(crate) fn send_chunked_sysex<R: Request>(
        &mut self,
        request: R,
        chunk_size: usize,
        separate_header_len: Option<usize>,
        check_stop: impl FnMut() -> Result<(), &'static str>,
    ) -> Result<(), String> {
        self.stream_sysex(
            request,
            chunk_size,
            separate_header_len,
            check_stop,
            L::write,
        )
    }

    pub(crate) fn stream_sysex<R: Request>(
        &mut self,
        request: R,
        chunk_size: usize,
        separate_header_len: Option<usize>,
        mut check_stop: impl FnMut() -> Result<(), &'static str>,
        mut write: impl FnMut(&mut L, &[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let (started, bytes) = self.begin_send(request, Some((chunk_size, separate_header_len)))?;
        self.note_send(&bytes);
        let chunks = sysex_segments(&bytes, separate_header_len)
            .into_iter()
            .flat_map(|segment| segment.chunks(chunk_size));
        for (index, chunk) in chunks.enumerate() {
            let (result, possibly_partial, outcome) = match check_stop() {
                Err(message) => (Err(message.into()), index != 0, Outcome::Cancelled),
                Ok(()) => (write(&mut self.link, chunk), true, Outcome::Failed),
            };
            if let Err(error) = result {
                let cleanup = if possibly_partial {
                    write(&mut self.link, &[0xf7])
                } else {
                    Ok(())
                };
                self.end_send(started, outcome);
                if possibly_partial && let Some(observation) = started {
                    self.observe(
                        Stage::Cleanup,
                        observation.request,
                        if cleanup.is_ok() {
                            Outcome::Succeeded
                        } else {
                            Outcome::Failed
                        },
                        None,
                        None,
                    );
                }
                if let Err(end) = cleanup {
                    return Err(format!("{error} SysEx termination also failed: {end}"));
                }
                return Err(error);
            }
        }
        self.end_send(started, Outcome::Sent);
        self.sent.push(bytes);
        Ok(())
    }

    /// Whether a split SysEx message is still awaiting its terminal byte.
    pub fn has_partial_sysex(&self) -> bool {
        self.assembler.partial_sysex().is_some()
    }

    /// Discard the receive assembler at the start of a new identity exchange.
    /// Account for a partial frame without carrying its bytes into the reply.
    pub fn discard_identity_input(&mut self, counts: &mut IdentityInput) {
        if let Some(partial) = self.assembler.partial_sysex() {
            counts.record_sysex(partial);
        }
        self.assembler = Assembler::default();
    }

    /// Reads at most one packet, logs it, and returns the events it completed.
    /// `None` means nothing arrived within `wait`.
    pub fn poll(&mut self, wait: Duration) -> Result<Option<Vec<Event>>, String> {
        self.poll_with(wait, |_| Ok(()))
    }

    pub(crate) fn poll_with(
        &mut self,
        wait: Duration,
        validate_packet: impl FnOnce(&[u8]) -> Result<(), String>,
    ) -> Result<Option<Vec<Event>>, String> {
        let started = self.begin_observation(Stage::Poll, self.last_request);
        let result = self.poll_packet(wait, validate_packet);
        if let Some(TimedObservation { start, request }) = started {
            let (outcome, reply) = match &result {
                Ok(Some(events)) => (
                    Outcome::Packet,
                    match events.as_slice() {
                        [] => None,
                        [event] => Some(ReplyKind::classify(event)),
                        _ => Some(ReplyKind::Multiple),
                    },
                ),
                Ok(None) => (Outcome::NoPacket, None),
                Err(_) => (Outcome::Failed, None),
            };
            self.observe(Stage::Poll, request, outcome, Some(start.elapsed()), reply);
            // The PODxt's optional stored-read end can share a packet with
            // the dump. Keep its class even when Poll reports Multiple.
            if request.is_some_and(|request| request.kind == Some(RequestKind::PodxtStoredTone))
                && let Ok(Some(events)) = &result
                && events
                    .iter()
                    .any(|event| ReplyKind::classify(event) == ReplyKind::PodxtStoredReadEnd)
            {
                self.observe_reply_class(Outcome::Packet, ReplyKind::PodxtStoredReadEnd);
            }
        }
        result
    }

    fn poll_packet(
        &mut self,
        wait: Duration,
        validate_packet: impl FnOnce(&[u8]) -> Result<(), String>,
    ) -> Result<Option<Vec<Event>>, String> {
        self.last_packet_bytes = None;
        let received = match self.link.receive(wait.max(Duration::from_millis(1))) {
            Ok(received) => received,
            Err(error) => {
                self.receive_gap();
                return Err(error);
            }
        };
        let packet = match received {
            Receive::Deadline => None,
            Receive::Packet(packet) => Some(packet),
            Receive::Gap { prefix, reason } => {
                self.last_packet_bytes = Some(prefix.len());
                if !prefix.is_empty() {
                    self.packets_in += 1;
                    // A complete notice may precede the missing bytes, but
                    // a reply on this boundary cannot complete the exchange.
                    let _ = self.assembler.feed_observed(&prefix, self.receive_observer);
                }
                self.receive_gap();
                self.assembler = Assembler::default();
                return Err(reason);
            }
        };
        self.check_receive_continuity()?;
        let Some(packet) = packet else {
            return Ok(None);
        };
        self.packets_in += 1;
        self.last_packet_bytes = Some(packet.len());
        let shown: Vec<u8> = packet.iter().copied().filter(|b| *b < 0xf8).collect();
        let events = self
            .assembler
            .feed_observed(&packet, self.receive_observer)?;
        if self.log_packets && !shown.is_empty() {
            // One line per packet; channel messages are decoded on the same line.
            let decoded: Vec<String> = events
                .iter()
                .filter_map(|event| match event {
                    Event::Short(message) => Some(describe_short(message)),
                    Event::Sysex(_) => None,
                })
                .collect();
            let suffix = if decoded.is_empty() {
                String::new()
            } else {
                format!("   [{}]", decoded.join("; "))
            };
            self.note(format!("IN  {}{suffix}", hex(&shown)));
        }
        if let Err(error) = validate_packet(&packet) {
            self.receive_gap();
            return Err(error);
        }
        Ok(Some(events))
    }

    /// Whether new orphan MIDI bytes arrived after the baseline and the link
    /// has since been quiet for the identity recovery interval.
    pub fn orphaned_then_quiet(&self, orphans_before: usize, quiet_for: Duration) -> bool {
        self.assembler.orphans > orphans_before && quiet_for >= ORPHAN_QUIET
    }

    /// Waits up to `window` for a SysEx message that `wanted` accepts.
    pub fn wait_for(
        &mut self,
        window: Duration,
        wanted: impl Fn(&[u8]) -> bool,
        stop_on_orphan_quiet: bool,
    ) -> Result<Wait, String> {
        self.wait_for_checked(window, wanted, stop_on_orphan_quiet, || Ok(()))
    }

    pub(crate) fn wait_for_checked(
        &mut self,
        window: Duration,
        wanted: impl Fn(&[u8]) -> bool,
        stop_on_orphan_quiet: bool,
        mut check: impl FnMut() -> Result<(), String>,
    ) -> Result<Wait, String> {
        let started = self.begin_observation(Stage::WaitForReply, self.last_request);
        let stopped = std::cell::Cell::new(false);
        let result = self.wait_for_reply(window, wanted, stop_on_orphan_quiet, || {
            check().inspect_err(|_| stopped.set(true))
        });
        if let Some(TimedObservation { start, request }) = started {
            let (outcome, kind) = match &result {
                Ok(Wait::Found(reply)) => (Outcome::Reply, Some(ReplyKind::sysex(reply))),
                Ok(Wait::Timeout) if self.has_partial_sysex() => (Outcome::Incomplete, None),
                Ok(Wait::Timeout) => (Outcome::Timeout, None),
                Ok(Wait::OrphanQuiet) => (Outcome::OrphanQuiet, None),
                Err(_) if stopped.get() => (Outcome::Cancelled, None),
                Err(_) => (Outcome::Failed, None),
            };
            self.observe(
                Stage::WaitForReply,
                request,
                outcome,
                Some(start.elapsed()),
                kind,
            );
        }
        result
    }

    fn wait_for_reply(
        &mut self,
        window: Duration,
        wanted: impl Fn(&[u8]) -> bool,
        stop_on_orphan_quiet: bool,
        mut check: impl FnMut() -> Result<(), String>,
    ) -> Result<Wait, String> {
        let start = self.link.elapsed();
        let orphans_before = self.assembler.orphans;
        let mut last_packet = start;
        loop {
            check()?;
            let now = self.link.elapsed();
            let used = now.saturating_sub(start);
            if used >= window {
                return Ok(Wait::Timeout);
            }
            if stop_on_orphan_quiet
                && self.orphaned_then_quiet(orphans_before, now.saturating_sub(last_packet))
            {
                return Ok(Wait::OrphanQuiet);
            }
            let Some(events) = self.poll((window - used).min(POLL))? else {
                continue;
            };
            check()?;
            last_packet = self.link.elapsed();
            if self.require_expected_sysex
                && !stop_on_orphan_quiet
                && self.assembler.orphans > orphans_before
            {
                self.reply_rejections += 1;
                return Err("Unexpected orphan MIDI bytes while waiting for a reply.".into());
            }

            let mut expected = None;
            for event in events {
                match event {
                    Event::Sysex(message) if wanted(&message) && expected.is_none() => {
                        if !self.require_expected_sysex {
                            return Ok(Wait::Found(message));
                        }
                        expected = Some(message);
                    }
                    event
                        if self.link.path() == Path::PodxtMidi
                            && crate::family::podxt::is_unsolicited_notification(&event) => {}
                    Event::Sysex(message) if self.require_expected_sysex => {
                        let kind = ReplyKind::sysex(&message);
                        if self.link.path() == Path::PodxtMidi {
                            self.observe_podxt(
                                crate::family::podxt::diagnostic::Observation::UnexpectedMessage {
                                    kind,
                                    length: message.len(),
                                },
                                Outcome::Rejected,
                            );
                        }
                        self.observe_reply_class(Outcome::Rejected, kind);
                        self.reply_rejections += 1;
                        return Err(format!("Unexpected SysEx reply: {}", hex(&message)));
                    }
                    Event::Sysex(message) => {
                        self.note(format!(
                            "    (other SysEx message, {} bytes)",
                            message.len()
                        ));
                    }
                    Event::Short(message)
                        if self.require_expected_sysex && message[0] & 0xf0 == 0xc0 =>
                    {
                        self.observe_reply_class(Outcome::Rejected, ReplyKind::ProgramChange);
                        self.reply_rejections += 1;
                        return Err(format!("Unexpected program change: {}", hex(&message)));
                    }
                    Event::Short(_) => {}
                }
            }
            if let Some(reply) = expected {
                return Ok(Wait::Found(reply));
            }
        }
    }

    /// Logs everything that arrives for `window`. Sends nothing.
    /// Returns a tally of every controller message seen.
    pub fn listen(&mut self, window: Duration) -> Result<ControllerTally, String> {
        self.listen_checked(window, || Ok(()))
    }

    pub(crate) fn listen_checked(
        &mut self,
        window: Duration,
        check: impl Fn() -> Result<(), String>,
    ) -> Result<ControllerTally, String> {
        let mut tally = ControllerTally::default();
        let end = self.link.elapsed() + window;
        while self.link.elapsed() < end {
            check().inspect_err(|_| self.observe_stage(Stage::Poll, Outcome::Cancelled))?;
            let left = end.saturating_sub(self.link.elapsed());
            if let Some(events) = self.poll(left.min(POLL))? {
                for event in events {
                    if let Event::Sysex(message) = &event {
                        self.note(format!("    (SysEx message, {} bytes)", message.len()));
                    }
                    tally.add(&event);
                }
            }
        }
        Ok(tally)
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use crate::gate::Operation;
    use std::collections::VecDeque;

    pub struct AllowAll;
    impl GatePolicy for AllowAll {
        fn allows(&self, _: Operation) -> bool {
            true
        }
    }

    pub fn packets(message: &[u8]) -> Vec<Vec<u8>> {
        message.chunks(16).map(<[u8]>::to_vec).collect()
    }

    /// Scripted device: each expected write releases its reply packets.
    pub struct Fake {
        path: Path,
        pub route: RouteClass,
        clock: Duration,
        script: VecDeque<(Vec<u8>, Vec<Vec<u8>>)>,
        inbox: VecDeque<Vec<u8>>,
        pub writes: Vec<Vec<u8>>,
        pub write_times: Vec<Duration>,
        pub on_pause: Option<Box<dyn FnMut(Duration)>>,
        pub fail_at: Vec<usize>,
    }

    impl Fake {
        pub fn new<R: Request>(path: Path, script: Vec<(R, Vec<Vec<u8>>)>) -> Self {
            Self::from_bytes(
                path,
                script
                    .into_iter()
                    .map(|(r, replies)| (r.bytes(), replies))
                    .collect(),
            )
        }

        pub fn from_bytes(path: Path, script: Vec<(Vec<u8>, Vec<Vec<u8>>)>) -> Self {
            Self {
                path,
                route: RouteClass::Unspecified,
                clock: Duration::ZERO,
                script: script.into(),
                inbox: VecDeque::new(),
                writes: Vec::new(),
                write_times: Vec::new(),
                on_pause: None,
                fail_at: Vec::new(),
            }
        }

        pub fn assert_finished(&self) {
            assert!(self.script.is_empty(), "expected more writes");
            assert!(self.inbox.is_empty(), "expected more reads");
        }
    }

    impl Link for Fake {
        fn route_class(&self) -> RouteClass {
            self.route
        }
        fn path(&self) -> Path {
            self.path
        }
        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.writes.push(bytes.to_vec());
            self.write_times.push(self.clock);
            let (expected, replies) = self.script.pop_front().expect("unexpected write");
            assert_eq!(bytes, expected, "write out of script order");
            if self.fail_at.contains(&(self.writes.len() - 1)) {
                return Err("simulated write failure".into());
            }
            self.inbox.extend(replies);
            Ok(())
        }
        fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
            match self.inbox.pop_front() {
                Some(packet) => {
                    self.clock += Duration::from_millis(4);
                    Ok(Some(packet))
                }
                None => {
                    self.clock += wait;
                    Ok(None)
                }
            }
        }
        fn elapsed(&self) -> Duration {
            self.clock
        }
        fn pause(&mut self, duration: Duration) {
            if let Some(on_pause) = &mut self.on_pause {
                on_pause(duration);
            }
            self.clock += duration;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;
    use crate::family::{podxt::PodxtRequest, variax::VariaxRequest};
    use crate::gate::AllClosed;

    #[test]
    fn counted_terminal_prefix_is_observed_but_cannot_complete_a_reply() {
        use std::{cell::RefCell, collections::VecDeque};

        struct Observed(RefCell<Vec<Option<Event>>>);
        impl ReceiveObserver for Observed {
            fn event(&self, event: &Event) {
                self.0.borrow_mut().push(Some(event.clone()));
            }
            fn gap(&self) {
                self.0.borrow_mut().push(None);
            }
        }

        struct Ingress(VecDeque<Receive>);
        impl Link for Ingress {
            fn path(&self) -> Path {
                Path::new("scripted terminal receive")
            }
            fn write(&mut self, _: &[u8]) -> Result<(), String> {
                panic!("the pure receive script must not write")
            }
            fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
                panic!("the borrowed link must forward the ordered receive contract")
            }
            fn receive(&mut self, _: Duration) -> Result<Receive, String> {
                Ok(self.0.pop_front().expect("scripted receive"))
            }
            fn elapsed(&self) -> Duration {
                Duration::ZERO
            }
            fn pause(&mut self, _: Duration) {}
        }

        let observed = Observed(RefCell::default());
        let mut link = Ingress(VecDeque::from([
            Receive::Packet(vec![0xf0, 1]),
            Receive::Deadline,
            Receive::Gap {
                prefix: vec![2, 0xf7, 0xf0, 3],
                reason: "interrupt ended with a receive gap".into(),
            },
            Receive::Packet(vec![4, 0xf7]),
            Receive::Packet(vec![0xf0, 5, 0xf7]),
        ]));
        let wait = Duration::from_millis(20);
        let mut log = Quiet;
        let mut session =
            Session::new(&mut link, &AllowAll, &mut log).with_receive_observer(&observed);

        assert_eq!(session.poll(wait), Ok(Some(Vec::new())));
        assert_eq!(session.poll(wait), Ok(None));
        assert_eq!(
            session
                .wait_for(
                    wait,
                    |_| panic!("a terminal gap cannot accept a reply"),
                    false
                )
                .err()
                .as_deref(),
            Some("interrupt ended with a receive gap")
        );
        assert_eq!(
            *observed.0.borrow(),
            [Some(Event::Sysex(vec![0xf0, 1, 2, 0xf7])), None]
        );
        assert_eq!(session.poll(wait), Ok(Some(Vec::new())));
        assert_eq!(
            session.poll(wait),
            Ok(Some(vec![Event::Sysex(vec![0xf0, 5, 0xf7])]))
        );
        assert_eq!(observed.0.borrow().len(), 2);
    }

    #[test]
    fn requests_are_refused_on_the_wrong_path() {
        let mut log = Quiet;
        let mut s = Session::new(
            Fake::new::<VariaxRequest>(Path::VariaxViaPodxt, vec![]),
            &AllowAll,
            &mut log,
        );
        assert!(s.send(PodxtRequest::EditBuffer).is_err());
        assert!(s.link.writes.is_empty());
    }

    #[test]
    fn a_closed_policy_sends_nothing() {
        let mut log = Quiet;
        let mut s = Session::new(
            Fake::new::<VariaxRequest>(Path::VariaxViaPodxt, vec![]),
            &AllClosed,
            &mut log,
        );
        assert!(s.send(VariaxRequest::Identity).is_err());
        assert!(s.link.writes.is_empty() && s.sent.is_empty());
    }
}

#[cfg(test)]
mod diagnostic_tests;
