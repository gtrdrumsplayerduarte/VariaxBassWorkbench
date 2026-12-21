//! Inactive macOS direct-USB isochronous capture contract.
//!
//! This module models the adapter around a sealed fake transport. It contains
//! no USB library calls or device discovery/opening path. The six-byte source
//! tuple is the Linux PODxt declaration, not a Mac capture measurement.

use std::marker::PhantomData;
use std::rc::Rc;

use crate::pod_audio::RecordRoute;
use crate::recording::STREAM_CHUNK_BYTES_MAX;
use crate::recording::capture::{CaptureError, CaptureSession, InterfaceIdentity, ValidatedPlan};
use crate::rig::audio::SampleFormat;

pub const PODXT_USB_INTERFACE: u8 = 0;
pub const PODXT_USB_ALTERNATE: u8 = 1;
pub const PODXT_CAPTURE_ENDPOINT: u8 = 0x82;
pub const PODXT_MAX_ISO_PACKET_BYTES: usize = 252;
pub const ISO_PACKETS_PER_TRANSFER: usize = 8;
const MAX_TRANSFER_COUNT: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsoPacket {
    /// Zero is success; nonzero is this packet's terminal status.
    pub status: i32,
    pub actual_length: usize,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsoPacketCompletion {
    pub transfer_id: usize,
    /// One native transfer contains a fixed packet array, not one audio chunk.
    pub packets: Vec<IsoPacket>,
}

mod transport_sealed {
    pub trait Sealed {}
}

/// The adapter's only transport seam. It is sealed to this module's fake
/// tests, so this revision has no native USB caller or live implementation.
pub trait MacIsochronousTransport: transport_sealed::Sealed {
    fn submit(
        &mut self,
        transfer_id: usize,
        interface: u8,
        alternate: u8,
        endpoint: u8,
        packet_capacity: usize,
        packet_count: usize,
    ) -> Result<(), i32>;
    /// Cancels every outstanding transfer submitted for this endpoint.
    fn cancel_endpoint(&mut self, endpoint: u8);
    fn poll_completion(&mut self) -> Option<IsoPacketCompletion>;
    fn release_transfer(&mut self, transfer_id: usize);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MacUsbError {
    Capture(CaptureError),
    UnsupportedPlan,
    InvalidTransferCount,
    UnexpectedTransfer(usize),
    PacketStatus(i32),
    InvalidPacketLength,
    SubmitRefused(i32),
    CleanupPending,
}

pub struct MacUsbStartError<T: MacIsochronousTransport> {
    pub error: MacUsbError,
    /// Accepted submissions remain owned here until cancellation completions.
    pub capture: Option<Box<MacUsbCapture<T>>>,
}

impl From<CaptureError> for MacUsbError {
    fn from(value: CaptureError) -> Self {
        Self::Capture(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TransferSlot {
    bytes: Vec<u8>,
    in_flight: bool,
    released: bool,
}

/// Checked direct-USB declaration and a bounded number of caller-owned packet
/// buffers. Only software-synthetic plans are admitted; this is not a Mac
/// route admission or proof of the physical sample layout.
pub struct MacUsbCapturePlan {
    plan: ValidatedPlan,
    transfer_count: usize,
}

impl MacUsbCapturePlan {
    pub fn new(plan: ValidatedPlan, transfer_count: usize) -> Result<Self, MacUsbError> {
        plan.revalidate()?;
        let contract = plan.contract();
        if contract.identity != InterfaceIdentity::SoftwareSynthetic
            || contract.clock != (78_125, 2)
            || contract.format != SampleFormat::S24ThreeByteLe
            || contract.channels != 2
            || contract.channel_map != (crate::recording::capture::ChannelMap { left: 0, right: 1 })
            || plan.signal_route() != RecordRoute::SendProcessedGuitar
        {
            return Err(MacUsbError::UnsupportedPlan);
        }
        if !(1..=MAX_TRANSFER_COUNT).contains(&transfer_count) {
            return Err(MacUsbError::InvalidTransferCount);
        }
        Ok(Self {
            plan,
            transfer_count,
        })
    }

    pub fn prepare<T: MacIsochronousTransport>(self, transport: T) -> PreparedMacUsbCapture<T> {
        PreparedMacUsbCapture {
            plan: self.plan,
            transport,
            slots: (0..self.transfer_count)
                .map(|_| TransferSlot {
                    bytes: vec![0; PODXT_MAX_ISO_PACKET_BYTES * ISO_PACKETS_PER_TRANSFER],
                    in_flight: false,
                    released: false,
                })
                .collect(),
        }
    }
}

/// Prepared fake-backed adapter. `start` only initializes the shared software
/// session and records fake submissions; it cannot reach a device API.
pub struct PreparedMacUsbCapture<T: MacIsochronousTransport> {
    plan: ValidatedPlan,
    transport: T,
    slots: Vec<TransferSlot>,
}

impl<T: MacIsochronousTransport> PreparedMacUsbCapture<T> {
    pub fn start(self, generation: u64) -> Result<MacUsbCapture<T>, MacUsbStartError<T>> {
        let Self {
            plan,
            transport,
            slots,
        } = self;
        let session = match CaptureSession::start(plan, generation) {
            Ok(session) => session,
            Err(error) => {
                return Err(MacUsbStartError {
                    error: MacUsbError::Capture(error),
                    capture: None,
                });
            }
        };
        let mut stream = MacUsbCapture {
            transport,
            slots,
            session,
            state: State::Running,
            pending_end: None,
            owner: PhantomData,
        };
        for id in 0..stream.slots.len() {
            if let Err(code) = stream.transport.submit(
                id,
                PODXT_USB_INTERFACE,
                PODXT_USB_ALTERNATE,
                PODXT_CAPTURE_ENDPOINT,
                PODXT_MAX_ISO_PACKET_BYTES,
                ISO_PACKETS_PER_TRANSFER,
            ) {
                stream.slots[id].released = true;
                let _ = stream.session.adapter_failure(generation, code);
                stream.state = State::Cancelling;
                stream.pending_end = Some(EndKind::Failure);
                if stream.slots.iter().any(|slot| slot.in_flight) {
                    stream.transport.cancel_endpoint(PODXT_CAPTURE_ENDPOINT);
                } else {
                    stream.state = State::Ended;
                    let _ = stream.session.stop();
                }
                return Err(MacUsbStartError {
                    error: MacUsbError::SubmitRefused(code),
                    capture: Some(Box::new(stream)),
                });
            }
            stream.slots[id].in_flight = true;
        }
        Ok(stream)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EndKind {
    Stop,
    Cancel,
    Disconnect,
    Failure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Running,
    Cancelling,
    Ended,
}

/// Owns all submitted packet buffers until the last endpoint completion has
/// arrived. It is intentionally single-threaded, like the shared session.
pub struct MacUsbCapture<T: MacIsochronousTransport> {
    transport: T,
    slots: Vec<TransferSlot>,
    session: CaptureSession,
    state: State,
    pending_end: Option<EndKind>,
    owner: PhantomData<Rc<()>>,
}

impl<T: MacIsochronousTransport> MacUsbCapture<T> {
    pub fn session(&self) -> &CaptureSession {
        &self.session
    }

    /// Polls one variable-length isochronous packet. A short whole-frame
    /// packet is accepted; malformed or failed packets stop all transfers.
    pub fn poll(&mut self) -> Result<Option<usize>, MacUsbError> {
        if self.state == State::Ended {
            return Err(MacUsbError::Capture(CaptureError::Stopped));
        }
        if self.state == State::Cancelling {
            return self.advance_shutdown().map(|done| done.then_some(0));
        }
        let Some(completion) = self.transport.poll_completion() else {
            return Ok(None);
        };
        let Some(slot) = self.slots.get(completion.transfer_id) else {
            return self.fail(MacUsbError::UnexpectedTransfer(completion.transfer_id));
        };
        if !slot.in_flight || slot.released {
            return self.fail(MacUsbError::UnexpectedTransfer(completion.transfer_id));
        }
        self.slots[completion.transfer_id].in_flight = false;
        if completion.packets.len() > ISO_PACKETS_PER_TRANSFER {
            return self.completed_transfer_failed(
                completion.transfer_id,
                MacUsbError::InvalidPacketLength,
            );
        }
        let mut frames = 0;
        for packet in completion.packets {
            if packet.status != 0 {
                return self.completed_transfer_failed(
                    completion.transfer_id,
                    MacUsbError::PacketStatus(packet.status),
                );
            }
            if packet.actual_length != packet.bytes.len()
                || packet.actual_length > PODXT_MAX_ISO_PACKET_BYTES
                || packet.actual_length > STREAM_CHUNK_BYTES_MAX
            {
                return self.completed_transfer_failed(
                    completion.transfer_id,
                    MacUsbError::InvalidPacketLength,
                );
            }
            if packet.actual_length == 0 {
                continue;
            }
            if !packet.actual_length.is_multiple_of(6) {
                return self.completed_transfer_failed(
                    completion.transfer_id,
                    MacUsbError::Capture(CaptureError::MisalignedChunk),
                );
            }
            let slot = &mut self.slots[completion.transfer_id];
            slot.bytes[..packet.actual_length].copy_from_slice(&packet.bytes);
            if let Err(error) = self
                .session
                .callback_software_chunk(
                    self.session.generation(),
                    &slot.bytes[..packet.actual_length],
                )
                .and_then(|()| self.session.drain().map(|_| ()))
            {
                return self.completed_transfer_failed(
                    completion.transfer_id,
                    MacUsbError::Capture(error),
                );
            }
            frames += packet.actual_length / 6;
        }
        let id = completion.transfer_id;
        if let Err(code) = self.transport.submit(
            id,
            PODXT_USB_INTERFACE,
            PODXT_USB_ALTERNATE,
            PODXT_CAPTURE_ENDPOINT,
            PODXT_MAX_ISO_PACKET_BYTES,
            ISO_PACKETS_PER_TRANSFER,
        ) {
            self.transport.release_transfer(id);
            self.slots[id].released = true;
            return self.fail(MacUsbError::SubmitRefused(code));
        }
        self.slots[id].in_flight = true;
        Ok(Some(frames))
    }

    pub fn stop(&mut self) -> Result<(), MacUsbError> {
        self.begin_shutdown(EndKind::Stop)
    }

    pub fn cancel(&mut self) -> Result<(), MacUsbError> {
        self.begin_shutdown(EndKind::Cancel)
    }

    pub fn disconnect(&mut self) -> Result<(), MacUsbError> {
        self.begin_shutdown(EndKind::Disconnect)
    }

    fn completed_transfer_failed(
        &mut self,
        id: usize,
        error: MacUsbError,
    ) -> Result<Option<usize>, MacUsbError> {
        self.transport.release_transfer(id);
        self.slots[id].released = true;
        self.fail(error)
    }

    fn fail(&mut self, error: MacUsbError) -> Result<Option<usize>, MacUsbError> {
        let reported = error.clone();
        let capture = match error {
            MacUsbError::Capture(error) => error,
            MacUsbError::PacketStatus(code) | MacUsbError::SubmitRefused(code) => {
                CaptureError::AdapterFailure(code)
            }
            _ => CaptureError::AdapterFailure(i32::MIN),
        };
        let code = match &capture {
            CaptureError::AdapterFailure(code) => *code,
            CaptureError::MisalignedChunk => -2,
            _ => i32::MIN,
        };
        let _ = self
            .session
            .adapter_failure(self.session.generation(), code);
        self.state = State::Cancelling;
        self.pending_end = Some(EndKind::Failure);
        if self.slots.iter().any(|slot| slot.in_flight) {
            self.transport.cancel_endpoint(PODXT_CAPTURE_ENDPOINT);
        } else {
            let _ = self.finish_shutdown();
        }
        Err(reported)
    }

    fn begin_shutdown(&mut self, kind: EndKind) -> Result<(), MacUsbError> {
        if self.state == State::Ended {
            return Ok(());
        }
        if self.state == State::Running {
            self.state = State::Cancelling;
            self.pending_end = Some(kind);
            self.transport.cancel_endpoint(PODXT_CAPTURE_ENDPOINT);
        } else if kind == EndKind::Disconnect && self.pending_end != Some(EndKind::Failure) {
            self.pending_end = Some(EndKind::Disconnect);
            let _ = self.session.disconnect();
        }
        if self.pending_end != Some(kind)
            && self.pending_end != Some(EndKind::Failure)
            && !(kind == EndKind::Disconnect && self.pending_end == Some(EndKind::Disconnect))
        {
            return Err(MacUsbError::Capture(CaptureError::Stopped));
        }
        if self.advance_shutdown()? {
            Ok(())
        } else {
            Err(MacUsbError::CleanupPending)
        }
    }

    fn advance_shutdown(&mut self) -> Result<bool, MacUsbError> {
        if !self.slots.iter().any(|slot| slot.in_flight) {
            return self.finish_shutdown();
        }
        let Some(completion) = self.transport.poll_completion() else {
            return Ok(false);
        };
        let Some(slot) = self.slots.get_mut(completion.transfer_id) else {
            return Err(MacUsbError::UnexpectedTransfer(completion.transfer_id));
        };
        if !slot.in_flight || slot.released {
            return Err(MacUsbError::UnexpectedTransfer(completion.transfer_id));
        }
        slot.in_flight = false;
        self.transport.release_transfer(completion.transfer_id);
        self.slots[completion.transfer_id].released = true;
        if self.slots.iter().any(|slot| slot.in_flight) {
            return Ok(false);
        }
        self.finish_shutdown()
    }

    fn finish_shutdown(&mut self) -> Result<bool, MacUsbError> {
        let end = self.pending_end.take().unwrap_or(EndKind::Stop);
        let result = match end {
            EndKind::Stop => self.session.stop(),
            EndKind::Cancel => self.session.cancel(),
            EndKind::Disconnect => self.session.disconnect(),
            EndKind::Failure => self.session.stop(),
        };
        self.state = State::Ended;
        if end != EndKind::Failure {
            result.map_err(MacUsbError::Capture)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct FakeTransport {
        submissions: Vec<(usize, u8, u8, u8, usize, usize)>,
        submit_calls: usize,
        refuse_submit_at: Option<usize>,
        completions: VecDeque<IsoPacketCompletion>,
        cancels: Vec<u8>,
        releases: Vec<usize>,
    }

    impl transport_sealed::Sealed for FakeTransport {}
    impl MacIsochronousTransport for FakeTransport {
        fn submit(
            &mut self,
            transfer_id: usize,
            interface: u8,
            alternate: u8,
            endpoint: u8,
            capacity: usize,
            packet_count: usize,
        ) -> Result<(), i32> {
            self.submit_calls += 1;
            if self.refuse_submit_at == Some(self.submit_calls) {
                return Err(-9);
            }
            self.submissions.push((
                transfer_id,
                interface,
                alternate,
                endpoint,
                capacity,
                packet_count,
            ));
            Ok(())
        }
        fn cancel_endpoint(&mut self, endpoint: u8) {
            self.cancels.push(endpoint);
        }
        fn poll_completion(&mut self) -> Option<IsoPacketCompletion> {
            self.completions.pop_front()
        }
        fn release_transfer(&mut self, transfer_id: usize) {
            self.releases.push(transfer_id);
        }
    }

    fn plan() -> ValidatedPlan {
        ValidatedPlan::software_synthetic_podxt_clock(RecordRoute::SendProcessedGuitar, 4096)
            .unwrap()
    }

    fn start(count: usize) -> MacUsbCapture<FakeTransport> {
        MacUsbCapturePlan::new(plan(), count)
            .unwrap()
            .prepare(FakeTransport::default())
            .start(41)
            .unwrap_or_else(|error| panic!("unexpected start error: {:?}", error.error))
    }

    fn packet(bytes: Vec<u8>) -> IsoPacket {
        IsoPacket {
            status: 0,
            actual_length: bytes.len(),
            bytes,
        }
    }

    fn completion(id: usize, packets: Vec<IsoPacket>) -> IsoPacketCompletion {
        IsoPacketCompletion {
            transfer_id: id,
            packets,
        }
    }

    #[test]
    fn submits_owned_bounded_buffers_to_the_declared_mac_route_and_feeds_short_packets() {
        let mut stream = start(2);
        assert_eq!(
            stream.transport.submissions,
            [
                (0, 0, 1, 0x82, 252, ISO_PACKETS_PER_TRANSFER),
                (1, 0, 1, 0x82, 252, ISO_PACKETS_PER_TRANSFER),
            ]
        );
        stream
            .transport
            .completions
            .push_back(completion(0, vec![packet([1, 2, 3, 4, 5, 6].repeat(42))]));
        stream
            .transport
            .completions
            .push_back(completion(1, vec![packet(vec![7, 8, 9, 10, 11, 12])]));
        assert_eq!(stream.poll(), Ok(Some(42)));
        assert_eq!(stream.poll(), Ok(Some(1)));
        assert_eq!(
            stream.session().take().pcm(),
            [[1, 2, 3, 4, 5, 6].repeat(42), vec![7, 8, 9, 10, 11, 12]].concat()
        );
    }

    #[test]
    fn stop_cancels_the_endpoint_and_releases_each_buffer_after_its_completion() {
        let mut stream = start(2);
        assert_eq!(stream.stop(), Err(MacUsbError::CleanupPending));
        assert_eq!(stream.transport.cancels, [PODXT_CAPTURE_ENDPOINT]);
        assert!(stream.transport.releases.is_empty());
        stream
            .transport
            .completions
            .push_back(completion(0, vec![]));
        assert_eq!(stream.poll(), Ok(None));
        assert_eq!(stream.transport.releases, [0]);
        stream
            .transport
            .completions
            .push_back(completion(1, vec![]));
        assert_eq!(stream.poll(), Ok(Some(0)));
        assert_eq!(stream.transport.releases, [0, 1]);
        assert_eq!(
            stream.session().take().phase(),
            crate::recording::Phase::Stopped
        );
    }

    #[test]
    fn one_transfer_failure_finishes_without_waiting_for_a_nonexistent_completion() {
        let mut stream = start(1);
        stream.transport.completions.push_back(completion(
            0,
            vec![IsoPacket {
                status: -5,
                actual_length: 0,
                bytes: vec![],
            }],
        ));
        assert_eq!(stream.poll(), Err(MacUsbError::PacketStatus(-5)));
        assert_eq!(stream.transport.releases, [0]);
        assert!(stream.transport.cancels.is_empty());
        assert_eq!(
            stream.session().retained_error(),
            Some(CaptureError::AdapterFailure(-5))
        );
        assert_eq!(stream.stop(), Ok(()));
    }

    #[test]
    fn one_transfer_completion_contains_multiple_independent_packets_and_empty_packets_resubmit() {
        let mut stream = start(1);
        stream
            .transport
            .completions
            .push_back(completion(0, vec![packet(vec![])]));
        assert_eq!(stream.poll(), Ok(Some(0)));
        assert_eq!(stream.transport.submissions.len(), 2);

        let short = vec![1, 2, 3, 4, 5, 6];
        let full = [7, 8, 9, 10, 11, 12].repeat(42);
        stream.transport.completions.push_back(completion(
            0,
            vec![packet(short.clone()), packet(full.clone())],
        ));
        assert_eq!(stream.poll(), Ok(Some(43)));
        assert_eq!(stream.session().take().pcm(), [short, full].concat());
    }

    #[test]
    fn refused_initial_and_resubmissions_report_errors_and_wait_for_accepted_transfers() {
        let capture_plan = MacUsbCapturePlan::new(plan(), 3).unwrap();
        let transport = FakeTransport {
            refuse_submit_at: Some(3),
            ..Default::default()
        };
        let mut start_error = match capture_plan.prepare(transport).start(41) {
            Err(error) => error,
            Ok(_) => panic!("expected fake submission refusal"),
        };
        assert_eq!(start_error.error, MacUsbError::SubmitRefused(-9));
        assert_eq!(
            start_error.capture.as_ref().unwrap().transport.cancels,
            [PODXT_CAPTURE_ENDPOINT]
        );
        let capture = start_error.capture.as_mut().unwrap();
        capture
            .transport
            .completions
            .push_back(completion(0, vec![]));
        assert_eq!(capture.poll(), Ok(None));
        assert_eq!(capture.transport.releases, [0]);
        capture
            .transport
            .completions
            .push_back(completion(1, vec![]));
        assert_eq!(capture.poll(), Ok(Some(0)));
        assert_eq!(capture.transport.releases, [0, 1]);
        assert_eq!(
            capture.session().retained_error(),
            Some(CaptureError::AdapterFailure(-9))
        );

        let capture_plan = MacUsbCapturePlan::new(plan(), 1).unwrap();
        let transport = FakeTransport {
            refuse_submit_at: Some(1),
            ..Default::default()
        };
        assert_eq!(
            match capture_plan.prepare(transport).start(41) {
                Err(error) => error.error,
                Ok(_) => panic!("expected fake submission refusal"),
            },
            MacUsbError::SubmitRefused(-9)
        );

        let mut stream = start(1);
        stream.transport.refuse_submit_at = Some(2);
        stream
            .transport
            .completions
            .push_back(completion(0, vec![packet(vec![1, 2, 3, 4, 5, 6])]));
        assert_eq!(stream.poll(), Err(MacUsbError::SubmitRefused(-9)));
        assert_eq!(stream.transport.releases, [0]);
        assert!(stream.transport.cancels.is_empty());
        assert_eq!(
            stream.session().retained_error(),
            Some(CaptureError::AdapterFailure(-9))
        );
        assert_eq!(stream.stop(), Ok(()));
    }

    #[test]
    fn packet_failure_and_disconnect_preserve_session_errors_and_cancel_every_transfer() {
        let mut failed = start(2);
        failed.transport.completions.push_back(completion(
            0,
            vec![IsoPacket {
                status: -5,
                actual_length: 0,
                bytes: vec![],
            }],
        ));
        assert_eq!(failed.poll(), Err(MacUsbError::PacketStatus(-5)));
        assert_eq!(failed.transport.cancels, [PODXT_CAPTURE_ENDPOINT]);
        failed
            .transport
            .completions
            .push_back(completion(1, vec![]));
        assert_eq!(failed.poll(), Ok(Some(0)));
        assert_eq!(
            failed.session().retained_error(),
            Some(CaptureError::AdapterFailure(-5))
        );

        let mut disconnected = start(1);
        assert_eq!(disconnected.stop(), Err(MacUsbError::CleanupPending));
        assert_eq!(disconnected.disconnect(), Err(MacUsbError::CleanupPending));
        disconnected
            .transport
            .completions
            .push_back(completion(0, vec![]));
        assert_eq!(
            disconnected.poll(),
            Err(MacUsbError::Capture(CaptureError::Disconnected))
        );
        assert_eq!(
            disconnected.session().retained_error(),
            Some(CaptureError::Disconnected)
        );
    }

    #[test]
    fn rejects_unaligned_failed_oversized_and_non_podxt_source_plans() {
        let mut unaligned = start(1);
        unaligned
            .transport
            .completions
            .push_back(completion(0, vec![packet(vec![1, 2, 3])]));
        assert_eq!(
            unaligned.poll(),
            Err(MacUsbError::Capture(CaptureError::MisalignedChunk))
        );
        let mut oversized = start(1);
        oversized
            .transport
            .completions
            .push_back(completion(0, vec![packet(vec![0; 258])]));
        assert_eq!(oversized.poll(), Err(MacUsbError::InvalidPacketLength));
        let integer = ValidatedPlan::software_synthetic(
            44_100,
            2,
            crate::recording::capture::ChannelMap { left: 0, right: 1 },
            RecordRoute::SendProcessedGuitar,
            crate::recording::TAKE_BYTES_CEILING,
        )
        .unwrap();
        assert!(matches!(
            MacUsbCapturePlan::new(integer, 1),
            Err(MacUsbError::UnsupportedPlan)
        ));
        assert!(matches!(
            MacUsbCapturePlan::new(plan(), 0),
            Err(MacUsbError::InvalidTransferCount)
        ));
    }
}
