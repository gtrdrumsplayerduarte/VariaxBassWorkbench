#[cfg(test)]
use super::FamilyTab;
use super::diagnostics::{
    self, Command, Decision, Dialog, Disposition, EditorAction, Endpoint, Operation, RecallFallback,
};
use super::{EditorDocument, VariaxEditor, egui, live_attachment::Attachment};
use crate::editor::{
    detection::DeviceKey,
    tabs::{DeviceEvent, DeviceTab},
};
use line6_devices::family::variax::{FollowUpdate, Preset};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
    thread::JoinHandle,
    time::{Duration, Instant},
};
use variax_workbench::{
    device_stream::FOLLOW_CONTROLLER_SETTLE as CONTROLLER_SETTLE,
    session_log::{ConnectionOutcome, ConnectionReason, ConnectionStage},
};

use variax_workbench::variax_live_buffer::{
    FOLLOW_DRAFT_REPLAY_LOCKED, FOLLOW_DRAFT_SETTLE as EDITED_SLOT_SETTLE,
    FOLLOW_SLOT_SETTLE as SLOT_SETTLE,
};
const CLIP_PULSE: Duration = Duration::from_millis(200);
const RESUME_DELAY: Duration = Duration::from_millis(100);
const RIG_RETRY: Duration = Duration::from_millis(150);
const PAUSE_NOTICE_DELAY: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConnectionNotice {
    Connected,
    Disconnected,
}

#[derive(Clone, Copy, Default)]
struct Snapshot {
    program: Option<(Preset, Instant)>,
    volume: Option<u8>,
    tone: Option<(u8, Instant)>,
    tuning_override: Option<bool>,
    clip_until: Option<Instant>,
    dsp_overload: bool,
    #[cfg(test)]
    queue_overflow: bool,
    notice: Option<ConnectionNotice>,
}

impl Snapshot {
    fn receive(&mut self, update: FollowUpdate, now: Instant) {
        let accept_controller = self
            .program
            .is_none_or(|(_, changed)| now.saturating_duration_since(changed) > CONTROLLER_SETTLE);
        match update {
            FollowUpdate::ProgramChange(preset) => {
                self.program = Some((preset, now));
                self.tone = None;
            }
            FollowUpdate::Volume(value) if accept_controller => self.volume = Some(value),
            FollowUpdate::TonePosition(value) if accept_controller => {
                self.tone = Some((value, now))
            }
            FollowUpdate::Volume(_) | FollowUpdate::TonePosition(_) => {}
            FollowUpdate::TuningOverride(enabled) => self.tuning_override = Some(enabled),
            FollowUpdate::Clip => self.clip_until = Some(now + CLIP_PULSE),
            FollowUpdate::DspOverload => self.dsp_overload = true,
            FollowUpdate::MidiQueueOverflow => {
                #[cfg(test)]
                {
                    self.queue_overflow = true;
                }
            }
            FollowUpdate::Connected => {
                // Retain a queued disconnect until the shell can invalidate its identity.
                self.notice.get_or_insert(ConnectionNotice::Connected);
            }
            FollowUpdate::Disconnected => self.notice = Some(ConnectionNotice::Disconnected),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ListenEnd {
    Busy,
    Stopped,
    #[cfg(all(
        not(test),
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    Detached,
    Yielded,
    IdentityMiss(line6_devices::family::variax::FollowIdentityMiss),
}

type Source = fn(
    &Attachment,
    &AtomicBool,
    &AtomicBool,
    &WorkerConnection,
    &mut dyn FnMut(),
    &mut dyn FnMut(FollowUpdate, Instant),
) -> Result<ListenEnd, String>;

#[derive(Clone, Copy)]
enum ListenProgress {
    Starting,
    Waiting(Instant),
    Listening,
}

struct WorkerProgress {
    snapshot: Snapshot,
    state: ListenProgress,
    slot_program: Result<(Preset, Instant), RecallFallback>,
}

/// Test observation of the selector's continuity through a foreground handoff.
#[cfg(test)]
struct ObservedSlot {
    pub(super) preset: Preset,
    changed: Instant,
    stop: Arc<AtomicBool>,
    #[cfg(test)]
    continuous: Arc<AtomicBool>,
    progress: Arc<Mutex<WorkerProgress>>,
}

#[cfg(test)]
impl ObservedSlot {
    pub(super) fn validate(&self) -> Result<(), RecallFallback> {
        let progress = self
            .progress
            .lock()
            .map_err(|_| RecallFallback::ListenerGap)?;
        if !self.continuous.load(Ordering::Acquire) || self.stop.load(Ordering::Relaxed) {
            return Err(RecallFallback::ListenerGap);
        }
        if progress.slot_program? != (self.preset, self.changed) {
            return Err(RecallFallback::StaleProof);
        }
        Ok(())
    }
}

/// Follow and the held editor commands share one interface and release owner.
struct WorkerConnection {
    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    held: Arc<super::held::Held>,
    #[cfg(test)]
    held_fixture: bool,
    reason: Mutex<Option<ConnectionReason>>,
    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    trace: Operation,
    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    route: line6_devices::session::RouteClass,
}

impl WorkerConnection {
    fn stopping(&self, reason: ConnectionReason) {
        self.reason
            .lock()
            .expect("Variax release reason")
            .get_or_insert(reason);
    }

    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    fn finish_interface(
        &self,
        fallback: ConnectionReason,
        finish: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let reason = self
            .reason
            .lock()
            .expect("Variax release reason")
            .unwrap_or(fallback);
        let record = |outcome| {
            self.trace.connection_reason(
                self.route.into(),
                ConnectionStage::Release,
                outcome,
                reason,
            )
        };
        record(ConnectionOutcome::Started);
        let result = finish();
        if result.is_ok() {
            record(ConnectionOutcome::Verified);
        } else {
            self.trace.connection_cleanup_failed(
                self.route.into(),
                ConnectionStage::Release,
                reason,
                variax_workbench::session_log::CleanupCause::ReleaseUnconfirmed,
            );
        }
        result
    }
}

struct Worker {
    attachment: Attachment,
    trace: Operation,
    stop: Arc<AtomicBool>,
    #[cfg(test)]
    continuous: Arc<AtomicBool>,
    retry_allowed: Arc<AtomicBool>,
    connection: Arc<WorkerConnection>,
    progress: Arc<Mutex<WorkerProgress>>,
    thread: JoinHandle<Result<ListenEnd, String>>,
}

impl Worker {
    fn finish(self) -> (Attachment, Result<ListenEnd, String>) {
        let result = self
            .thread
            .join()
            .unwrap_or_else(|_| Err("The Variax Follow worker stopped unexpectedly.".into()));
        (self.attachment, result)
    }
}

#[derive(Clone, Copy)]
enum ResumeCause {
    ForegroundOperation,
    VerificationLost,
    ObservedDetach,
}

impl ResumeCause {
    fn reason(self) -> Option<ConnectionReason> {
        match self {
            Self::ForegroundOperation => None,
            Self::VerificationLost => Some(ConnectionReason::VerificationLost),
            Self::ObservedDetach => Some(ConnectionReason::ObservedDetach),
        }
    }
}

#[derive(Default)]
pub(super) struct Follow {
    device_key: Option<DeviceKey>,
    attachment: Option<Attachment>,
    worker: Option<Worker>,
    opted_out: bool,
    deferred_for_podxt: bool,
    waiting_for_verification: bool,
    intent: Option<Operation>,
    verified_by: Option<Operation>,
    resume_cause: Option<ResumeCause>,
    resume: Option<Instant>,
    paused_since: Option<Instant>,
    close_deadline: Option<Instant>,
    #[cfg(test)]
    test_source: Option<Source>,
    #[cfg(test)]
    held_fixture: bool,
    snapshot: Snapshot,
    consumed_program: Option<(Preset, Instant)>,
    consumed_tone: Option<(u8, Instant)>,
    device_event: Option<DeviceEvent>,
    notice: Option<ConnectionNotice>,
    error: Option<String>,
}

impl Follow {
    #[cfg(test)]
    pub(super) fn use_held_fixture(&mut self, following: bool) {
        self.held_fixture = true;
        self.set_following(following);
    }

    #[cfg(test)]
    pub(super) fn test_program(&mut self, preset: Preset, at: Instant) {
        self.snapshot
            .receive(FollowUpdate::ProgramChange(preset), at);
    }

    #[cfg(test)]
    pub(super) fn test_tone_position(&mut self, position: u8, at: Instant) {
        self.snapshot
            .receive(FollowUpdate::TonePosition(position), at);
    }

    #[cfg(test)]
    pub(super) fn queue_disconnect(&mut self, ctx: &egui::Context) {
        self.start(
            |_, _, _, _, _, publish| {
                publish(FollowUpdate::Disconnected, Instant::now());
                Ok(ListenEnd::Stopped)
            },
            ctx,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !self.worker.as_ref().unwrap().thread.is_finished() {
            assert!(
                Instant::now() < deadline,
                "fake Follow worker did not finish"
            );
            std::thread::yield_now();
        }
    }

    pub(super) fn observe(&mut self, device: Option<&DeviceTab>, trace: Option<&Operation>) {
        let deferred = device.is_some_and(|tab| tab.defer_variax_follow);
        if deferred && !self.deferred_for_podxt {
            self.stop();
        }
        self.deferred_for_podxt = deferred;
        let was_waiting = self.waiting_for_verification;
        self.waiting_for_verification = device.is_some_and(|tab| {
            matches!(
                tab.device.support,
                crate::editor::detection::DeviceSupport::PresenceUncertain,
            )
        });
        let device_key = device.map(|device| device.device.key.clone());
        let attachment = device.and_then(Attachment::verified);
        if !was_waiting
            && self.waiting_for_verification
            && let Some(attachment) = &self.attachment
            && let Some(worker) = &self.worker
        {
            worker.trace.connection_reason(
                attachment.diagnostic_route(),
                ConnectionStage::Follow,
                ConnectionOutcome::WaitingForVerification,
                ConnectionReason::VerificationLost,
            );
            self.resume_cause = Some(ResumeCause::VerificationLost);
        }
        if self.device_key != device_key || self.attachment != attachment {
            let detached = device
                .is_some_and(|tab| tab.connection == crate::editor::tabs::Connection::Disconnected);
            if !self.opted_out && self.intent.is_some() && detached {
                self.resume_cause = Some(ResumeCause::ObservedDetach);
            }
            self.stop_for(if detached {
                ConnectionReason::ObservedDetach
            } else {
                ConnectionReason::VerificationLost
            });
            if attachment.is_some() {
                self.verified_by = trace.cloned();
            }
            // The shell can invalidate the attachment before the disconnected
            // worker finishes releasing it. Keep that tab's diagnostic visible.
            if self.device_key != device_key || attachment.is_some() || !self.disconnected() {
                self.error = None;
            }
            if device_key.is_some() && (self.device_key != device_key || attachment.is_some()) {
                self.notice = None;
            }
            self.device_key = device_key;
            self.attachment = attachment;
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.worker.is_some()
    }

    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
    pub(super) fn held(&self, attachment: &Attachment) -> Option<Arc<super::held::Held>> {
        self.worker
            .as_ref()
            .filter(|worker| {
                &worker.attachment == attachment && !worker.stop.load(Ordering::Acquire)
            })
            .map(|worker| worker.connection.held.clone())
    }

    pub(super) fn tuning_label(&self) -> Option<&'static str> {
        self.snapshot.tuning_override.map(|enabled| {
            if enabled {
                "Guitar: alternate tuning on"
            } else {
                "Guitar: alternate tuning off"
            }
        })
    }

    pub(super) fn active(&self) -> bool {
        // Keep the surrounding connection and tuning layout stable while
        // a requested Follow session gives up or reacquires the rig.
        self.wants_follow()
    }

    #[cfg(test)]
    fn observed_slot(&self, attachment: &Attachment) -> Result<ObservedSlot, RecallFallback> {
        if self.attachment.as_ref() != Some(attachment) {
            return Err(RecallFallback::StaleProof);
        }
        let worker = self.worker.as_ref().ok_or(RecallFallback::ListenerGap)?;
        if &worker.attachment != attachment {
            return Err(RecallFallback::StaleProof);
        }
        if worker.thread.is_finished() || self.disconnected() {
            return Err(RecallFallback::ListenerGap);
        }
        let (preset, changed) = worker
            .progress
            .lock()
            .map_err(|_| RecallFallback::ListenerGap)?
            .slot_program?;
        let observed = ObservedSlot {
            preset,
            changed,
            stop: worker.stop.clone(),
            continuous: worker.continuous.clone(),
            progress: worker.progress.clone(),
        };
        observed.validate()?;
        Ok(observed)
    }

    pub(super) fn take_device_event(&mut self) -> Option<DeviceEvent> {
        self.device_event.take()
    }

    pub(super) fn disconnected(&self) -> bool {
        self.notice == Some(ConnectionNotice::Disconnected)
    }

    fn source(&self) -> Option<Source> {
        #[cfg(test)]
        {
            self.test_source.or_else(|| {
                let attachment = self.attachment.as_ref()?;
                let companion = attachment.companion.as_ref()?;
                companion
                    .owns(&attachment.key.attachment)
                    .then_some(paired_follow_fixture::unavailable)
            })
        }
        #[cfg(all(
            not(test),
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        {
            use line6_devices::session::VariaxFollowMode;

            let attachment = self.attachment.as_ref()?;
            match attachment.route_class().capabilities().variax_follow {
                VariaxFollowMode::Open => Some(read_updates),
                VariaxFollowMode::CompanionOnly => attachment
                    .companion
                    .as_ref()
                    .map(|_| wait_for_companion as Source),
                VariaxFollowMode::None => None,
            }
        }
        #[cfg(all(
            not(any(target_os = "linux", target_os = "macos", target_os = "windows")),
            not(test)
        ))]
        {
            None
        }
    }

    fn can_follow(&self) -> bool {
        self.attachment.is_some() && !self.disconnected() && self.source().is_some()
    }

    fn wants_follow(&self) -> bool {
        self.can_follow() && !self.opted_out && self.error.is_none()
    }

    fn uses_held_connection(&self) -> bool {
        #[cfg(test)]
        return self.held_fixture;
        #[cfg(not(test))]
        cfg!(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "windows"
        ))
    }

    fn set_following(&mut self, following: bool) {
        self.opted_out = !following;
        if following {
            self.error = None;
        } else if self.uses_held_connection() {
            self.snapshot = Snapshot::default();
            self.consumed_program = None;
            self.consumed_tone = None;
        } else {
            self.stop();
        }
    }

    pub(super) fn stop(&mut self) {
        self.stop_for(ConnectionReason::ForegroundYield);
    }

    fn stop_for(&mut self, reason: ConnectionReason) {
        if let Some(worker) = &self.worker {
            worker.connection.stopping(reason);
            worker.stop.store(true, Ordering::Relaxed);
            worker.thread.thread().unpark();
        }
        self.resume = None;
        self.paused_since = None;
        self.snapshot = Snapshot::default();
        self.consumed_program = None;
        self.consumed_tone = None;
        if self.notice == Some(ConnectionNotice::Connected) {
            self.notice = None;
        }
    }

    fn start(&mut self, source: Source, ctx: &egui::Context) -> Result<(), String> {
        if self.busy() {
            return Ok(());
        }
        let attachment = self
            .attachment
            .clone()
            .ok_or("Follow needs a verified Variax attachment.")?;
        if self.disconnected() {
            return Err("Follow needs the guitar connection to be verified again.".into());
        }
        let route = attachment.diagnostic_route();
        let verified_by = self.verified_by.take();
        let intent = self
            .intent
            .get_or_insert_with(|| verified_by.clone().unwrap_or_else(diagnostics::begin));
        let trace = intent.child(Endpoint::Variax);
        if let Some(cause) = self.resume_cause.take() {
            match (cause.reason(), verified_by) {
                (Some(reason), Some(verification)) => trace.connection_caused_by(
                    route,
                    ConnectionStage::Follow,
                    ConnectionOutcome::Resumed,
                    reason,
                    &verification,
                ),
                (Some(reason), None) => trace.connection_reason(
                    route,
                    ConnectionStage::Follow,
                    ConnectionOutcome::Resumed,
                    reason,
                ),
                (None, _) => {
                    trace.connection(route, ConnectionStage::Follow, ConnectionOutcome::Resumed)
                }
            }
        }
        trace.connection(route, ConnectionStage::Follow, ConnectionOutcome::Started);
        let worker_trace = trace.clone();
        let worker_attachment = attachment.clone();
        let worker_ctx = ctx.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let continuous = Arc::new(AtomicBool::new(false));
        let retry_allowed = Arc::new(AtomicBool::new(true));
        let progress = Arc::new(Mutex::new(WorkerProgress {
            snapshot: Snapshot {
                dsp_overload: false,
                ..self.snapshot
            },
            state: ListenProgress::Starting,
            slot_program: Err(RecallFallback::StaleProof),
        }));
        let worker_stop = stop.clone();
        let worker_continuous = continuous.clone();
        let worker_retry_allowed = retry_allowed.clone();
        let worker_progress = progress.clone();
        let connection = Arc::new(WorkerConnection {
            #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
            held: Arc::new(super::held::Held::new(
                trace.clone(),
                route,
                attachment
                    .companion
                    .as_ref()
                    .and_then(|companion| companion.presence_gate()),
                attachment.companion.clone(),
            )),
            #[cfg(test)]
            held_fixture: self.held_fixture,
            reason: Mutex::new(None),
            #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
            trace: trace.clone(),
            #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
            route: attachment.route_class(),
        });
        let worker_connection = connection.clone();
        let thread = std::thread::Builder::new()
            .name("variax-follow".into())
            .spawn(move || {
                let result = loop {
                    if worker_stop.load(Ordering::Relaxed) {
                        break Ok(ListenEnd::Stopped);
                    }
                    if !worker_retry_allowed.load(Ordering::Relaxed) {
                        std::thread::park_timeout(RIG_RETRY);
                        continue;
                    }
                    #[cfg(any(
                        test,
                        target_os = "linux",
                        target_os = "macos",
                        target_os = "windows"
                    ))]
                    let shared = {
                        let (ready, publish) = callbacks(
                            worker_progress.clone(),
                            worker_continuous.clone(),
                            worker_ctx.clone(),
                            worker_trace.clone(),
                            route,
                        );
                        read_on_companion(
                            &worker_attachment,
                            &worker_stop,
                            worker_continuous.clone(),
                            worker_connection.clone(),
                            &worker_trace,
                            ready,
                            publish,
                        )
                    };
                    #[cfg(not(any(
                        test,
                        target_os = "linux",
                        target_os = "macos",
                        target_os = "windows"
                    )))]
                    let shared: Option<Result<ListenEnd, String>> = None;
                    let result = shared.unwrap_or_else(|| {
                        let (mut ready, mut publish) = callbacks(
                            worker_progress.clone(),
                            worker_continuous.clone(),
                            worker_ctx.clone(),
                            worker_trace.clone(),
                            route,
                        );
                        worker_trace.observe_device(|| {
                            source(
                                &worker_attachment,
                                &worker_stop,
                                &worker_continuous,
                                &worker_connection,
                                &mut ready,
                                &mut publish,
                            )
                        })
                    });
                    worker_continuous.store(false, Ordering::Release);
                    if result != Ok(ListenEnd::Busy) {
                        break result;
                    }

                    // A busy acquisition has opened no device. Keep one
                    // worker waiting until the foreground releases the rig.
                    if let Ok(mut state) = worker_progress.lock()
                        && !matches!(state.state, ListenProgress::Waiting(_))
                    {
                        state.state = ListenProgress::Waiting(Instant::now());
                        worker_trace.connection_reason(
                            route,
                            ConnectionStage::Follow,
                            ConnectionOutcome::Busy,
                            ConnectionReason::RouteBusy,
                        );
                        worker_ctx.request_repaint();
                    }
                    std::thread::park_timeout(RIG_RETRY);
                };
                let detached = worker_progress.lock().is_ok_and(|mut state| {
                    state.slot_program = Err(RecallFallback::ListenerGap);
                    state.snapshot.notice == Some(ConnectionNotice::Disconnected)
                });
                let disposition = match &result {
                    Ok(_) if detached => None,
                    #[cfg(all(
                        not(test),
                        any(target_os = "linux", target_os = "macos", target_os = "windows")
                    ))]
                    Ok(ListenEnd::Detached) => None,
                    Ok(ListenEnd::IdentityMiss(_)) => None,
                    Ok(ListenEnd::Yielded) => Some(ConnectionOutcome::Yielded),
                    Ok(ListenEnd::Stopped) if worker_stop.load(Ordering::Relaxed) => {
                        Some(ConnectionOutcome::Cancelled)
                    }
                    Ok(ListenEnd::Stopped | ListenEnd::Busy) | Err(_) => {
                        Some(ConnectionOutcome::Failed)
                    }
                };
                if let Some(outcome) = disposition {
                    if outcome == ConnectionOutcome::Failed {
                        worker_trace.connection_reason(
                            route,
                            ConnectionStage::Follow,
                            outcome,
                            if result.is_err() {
                                ConnectionReason::ListenerFailed
                            } else {
                                ConnectionReason::ListenerStopped
                            },
                        );
                    } else {
                        worker_trace.connection(route, ConnectionStage::Follow, outcome);
                    }
                }
                worker_ctx.request_repaint();
                result
            })
            .map_err(|error| {
                trace.connection_reason(
                    route,
                    ConnectionStage::Follow,
                    ConnectionOutcome::Failed,
                    ConnectionReason::SpawnRefused,
                );
                format!("Could not start the listener: {error}")
            })?;
        self.error = None;
        self.worker = Some(Worker {
            attachment,
            trace,
            stop,
            #[cfg(test)]
            continuous,
            retry_allowed,
            connection,
            progress,
            thread,
        });
        ctx.request_repaint();
        Ok(())
    }

    pub(super) fn begin_close(&mut self, reason: ConnectionReason) {
        self.stop_for(reason);
        self.device_event = None;
        self.close_deadline = self.worker.as_ref().and_then(|worker| {
            worker.attachment.key.attachment.usb_registry_id()?;
            Some(Instant::now() + Duration::from_secs(2))
        });
    }

    pub(super) fn poll_close(&mut self) -> Poll<crate::editor::tabs::CloseRelease> {
        use crate::editor::tabs::CloseRelease;
        let Some(worker) = &self.worker else {
            return Poll::Ready(CloseRelease::Idle);
        };
        if !worker.thread.is_finished() {
            if self
                .close_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
            {
                self.worker.take();
                return Poll::Ready(CloseRelease::Checked(Err("Variax Follow cleanup is still pending. The USB worker retains the rig until it finishes.".into())));
            }
            return Poll::Pending;
        }
        // Only collect the checked result. Observations from the departing
        // listener must never be applied to a document or a replacement rig.
        let (attachment, result) = self.worker.take().expect("finished Follow worker").finish();
        Poll::Ready(CloseRelease::Checked(result.map(|_| ()).map_err(|error| {
            format!(
                "Variax Follow cleanup on USB {} (address {}): {error}",
                attachment.path, attachment.address,
            )
        })))
    }

    fn listen(&mut self, ctx: &egui::Context) {
        let Some(worker) = &self.worker else {
            return;
        };
        let stopping = worker.stop.load(Ordering::Relaxed);
        let finished = worker.thread.is_finished();
        let update = worker.progress.lock().ok().map(|mut progress| {
            let notice = progress.snapshot.notice.take();
            let snapshot = progress.snapshot;
            progress.snapshot.dsp_overload = false;
            (snapshot, notice, progress.state)
        });
        if let Some((snapshot, notice, state)) = update
            && self.attachment.as_ref() == Some(&worker.attachment)
            && (worker.attachment.current_for_companion()
                || notice == Some(ConnectionNotice::Disconnected))
        {
            match notice {
                Some(ConnectionNotice::Disconnected) => {
                    worker.trace.connection_reason(
                        worker.attachment.diagnostic_route(),
                        ConnectionStage::Follow,
                        ConnectionOutcome::Detached,
                        ConnectionReason::ObservedDetach,
                    );
                    self.device_event = Some(DeviceEvent::GuitarDisconnected(
                        worker.attachment.key.clone(),
                    ));
                    self.notice = notice;
                    self.resume_cause = Some(ResumeCause::ObservedDetach);
                    self.stop_for(ConnectionReason::ObservedDetach);
                }
                _ if !stopping => {
                    if notice.is_some() {
                        self.notice = notice;
                    }
                    if !self.opted_out {
                        self.snapshot = Snapshot {
                            dsp_overload: snapshot.dsp_overload || self.snapshot.dsp_overload,
                            ..snapshot
                        };
                    }
                    match state {
                        ListenProgress::Listening => self.paused_since = None,
                        ListenProgress::Waiting(since) => {
                            self.paused_since.get_or_insert(since);
                        }
                        ListenProgress::Starting => {}
                    }
                }
                _ => {}
            }
        }

        if finished {
            let worker = self.worker.take().expect("finished Follow worker");
            let cancelled = worker.stop.load(Ordering::Relaxed);
            let trace = worker.trace.clone();
            let (attachment, result) = worker.finish();
            let route = attachment.diagnostic_route();
            if self.attachment.as_ref() != Some(&attachment) {
                trace.connection_reason(
                    route,
                    ConnectionStage::Publication,
                    ConnectionOutcome::Stale,
                    ConnectionReason::StaleAttempt,
                );
                if self.attachment.is_none()
                    && self.disconnected()
                    && self.device_key.as_ref() == Some(&attachment.key)
                    && let Err(error) = result
                {
                    self.error = Some(error);
                }
                return;
            }
            match result {
                Ok(ListenEnd::Yielded) if !cancelled => {
                    let now = Instant::now();
                    self.paused_since.get_or_insert(now);
                    self.resume = Some(now + RESUME_DELAY);
                    self.resume_cause = Some(ResumeCause::ForegroundOperation);
                    // A selector event can arrive before this listener yields
                    // but after the last UI publication. Preserve that pending
                    // event; retiring it here would lose the newest position.
                    // Controller data remains tied to the old receive window.
                    self.consumed_tone = self.snapshot.tone;
                    ctx.request_repaint_after(RESUME_DELAY);
                }
                Ok(ListenEnd::IdentityMiss(reason)) if !cancelled => {
                    self.stop();
                    let diagnostic = match reason {
                        line6_devices::family::variax::FollowIdentityMiss::Silent => {
                            ConnectionReason::IdentitySilent
                        }
                        line6_devices::family::variax::FollowIdentityMiss::Partial => {
                            ConnectionReason::IdentityIncomplete
                        }
                    };
                    trace.connection_reason(
                        route,
                        ConnectionStage::Follow,
                        ConnectionOutcome::WaitingForVerification,
                        diagnostic,
                    );
                    self.device_event = Some(DeviceEvent::FollowIdentityMiss(
                        attachment.key.clone(),
                        reason,
                        trace,
                    ));
                    self.resume_cause = Some(ResumeCause::VerificationLost);
                    // Keep intent. Only a newly checked attachment can restart
                    // the worker after the shell withdraws control proof.
                    self.resume = Some(Instant::now() + RIG_RETRY);
                    self.waiting_for_verification = true;
                    self.error = None;
                }
                Ok(ListenEnd::Stopped) if !cancelled => {
                    self.stop();
                    self.error = Some("The listener ended. Turn Follow on to try again.".into());
                }
                Ok(_) => {}
                Err(error) => {
                    self.stop();
                    self.error = Some(error);
                }
            }
        } else {
            // Also repaint on reap if the last worker repaint arrived just
            // before the thread's result became joinable.
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn allow_retry(&self, allowed: bool) {
        if let Some(worker) = &self.worker
            && !worker.retry_allowed.swap(allowed, Ordering::Relaxed)
            && allowed
        {
            worker.thread.thread().unpark();
        }
    }

    fn start_if_ready(&mut self, ctx: &egui::Context, now: Instant) {
        let wants_connection = self.can_follow()
            && self.error.is_none()
            && (self.uses_held_connection() || !self.opted_out);
        if self.busy() || !wants_connection {
            return;
        }
        if let Some(after) = self.resume
            && now < after
        {
            ctx.request_repaint_after(after - now);
            return;
        }
        self.resume = None;
        let source = self.source().expect("available Follow source");
        if let Err(error) = self.start(source, ctx) {
            self.error = Some(error);
        }
    }

    /// A later selector event supersedes an in-flight physical selection,
    /// including when it returns to the currently displayed slot. Inspect the
    /// worker too: it can receive a packet after the last UI poll.
    pub(super) fn has_unconsumed_program(&self) -> bool {
        let worker_program = self.worker.as_ref().and_then(|worker| {
            (self.attachment.as_ref() == Some(&worker.attachment))
                .then(|| worker.progress.lock().ok().and_then(|p| p.snapshot.program))
                .flatten()
        });
        [self.snapshot.program, worker_program]
            .into_iter()
            .flatten()
            .any(|(preset, at)| {
                self.consumed_program.is_none_or(|(old, consumed)| {
                    at > consumed || (at == consumed && preset != old)
                })
            })
    }

    pub(super) fn pending_selection(&self, document: &EditorDocument, standalone: bool) -> bool {
        self.snapshot.program.is_some_and(|(preset, at)| {
            self.consumed_program != Some((preset, at))
                && (standalone
                    || document.selection().is_some_and(|position| {
                        let destination = (usize::from(preset.bank()), usize::from(preset.slot()));
                        position != destination
                            || document.slot_is_unsent(destination.0, destination.1)
                    }))
                && Self::matches_layout(document)
        })
    }

    fn matches_layout(document: &EditorDocument) -> bool {
        document.extension() == "vwb"
            && document.banks().is_some_and(|banks| {
                banks.len() == 12 && banks.iter().all(|bank| bank.presets().len() == 5)
            })
    }

    fn take_settled_slot(
        &mut self,
        document: &EditorDocument,
        standalone: bool,
        now: Instant,
        ctx: &egui::Context,
    ) -> Option<(usize, usize)> {
        let program = self.snapshot.program?;
        if self.consumed_program == Some(program) {
            return None;
        }
        let (preset, changed) = program;
        let bank = usize::from(preset.bank());
        let slot = usize::from(preset.slot());
        let unsent = document.slot_is_unsent(bank, slot);
        if !Self::matches_layout(document)
            || (!standalone && !unsent && document.selection() == Some((bank, slot)))
        {
            self.consumed_program = Some(program);
            return None;
        }
        let delay = if unsent {
            EDITED_SLOT_SETTLE
        } else {
            SLOT_SETTLE
        };
        let wait = (changed + delay).saturating_duration_since(now);
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return None;
        }
        self.consumed_program = Some(program);
        Some((bank, slot))
    }

    fn take_tone_position(&mut self) -> Option<(u8, Instant)> {
        let observation = self.snapshot.tone?;
        if self.consumed_tone == Some(observation) {
            return None;
        }
        self.consumed_tone = Some(observation);
        Some(observation)
    }

    fn clip_visible(&self, ctx: &egui::Context, now: Instant) -> bool {
        let Some(until) = self.snapshot.clip_until.filter(|until| *until > now) else {
            return false;
        };
        ctx.request_repaint_after(until - now);
        true
    }

    pub(super) fn dsp_overload_pending(&self) -> bool {
        self.snapshot.dsp_overload
    }

    pub(super) fn dsp_overload_dialog(&mut self, ctx: &egui::Context) {
        if !self.dsp_overload_pending() {
            return;
        }
        let modal = egui::Modal::new(egui::Id::new("variax-dsp-overload")).show(ctx, |ui| {
            ui.heading("DSP Overload");
            ui.label("DSP Overload!");
            let ok = ui.button("OK");
            ok.request_focus();
            variax_workbench::ui::interaction::button_input(&ok)
        });
        if let Some(input) = modal.inner {
            diagnostics::decision_input(Dialog::DspOverload, Decision::Acknowledge, input);
            self.snapshot.dsp_overload = false;
        }
    }

    fn starting(&self) -> bool {
        self.worker.as_ref().is_some_and(|worker| {
            worker
                .progress
                .lock()
                .is_ok_and(|progress| matches!(progress.state, ListenProgress::Starting))
        })
    }

    fn show(&mut self, ui: &mut egui::Ui, available: bool, now: Instant) {
        if self.device_key.is_none() {
            return;
        }
        let stopping = self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.stop.load(Ordering::Relaxed));
        let mut following = self.active() || self.waiting_for_verification && !self.opted_out;
        let old = following;
        ui.horizontal(|ui| {
            let enabled = following || (!stopping && available && self.can_follow());
            let toggle = ui
                .add_enabled(
                    enabled,
                    egui::Checkbox::new(&mut following, "Follow selector"),
                )
                .on_hover_text("Show the model selected on the guitar.")
                .on_disabled_hover_text("Show the model selected on the guitar.");
            if toggle.changed() {
                let trace = diagnostics::action(
                    EditorAction::Follow {
                        old,
                        new: following,
                        input: diagnostics::input(&toggle),
                    },
                    if following {
                        Disposition::Accepted
                    } else {
                        Disposition::Cancelled
                    },
                );
                self.set_following(following);
                self.intent = following.then_some(trace);
                self.resume_cause = None;
                ui.ctx().request_repaint();
            }

            if following {
                ui.add_visible(
                    self.clip_visible(ui.ctx(), now),
                    egui::Label::new(egui::RichText::new("Clip").color(egui::Color32::LIGHT_RED)),
                );
            }

            let (message, color) = if let Some(error) = &self.error {
                (
                    format!("Follow failed. {error}"),
                    Some(egui::Color32::LIGHT_RED),
                )
            } else if self.disconnected() {
                ("Follow stopped. Guitar disconnected.".into(), None)
            } else if stopping {
                ("Stopping Follow…".into(), None)
            } else if following && self.waiting_for_verification {
                ("Follow waiting for guitar verification…".into(), None)
            } else if following {
                let paused_since = if !available && !self.busy() {
                    Some(*self.paused_since.get_or_insert(now))
                } else {
                    self.paused_since
                };
                let pause = paused_since.is_some_and(|since| {
                    let remaining = (since + PAUSE_NOTICE_DELAY).saturating_duration_since(now);
                    if !remaining.is_zero() {
                        ui.ctx().request_repaint_after(remaining);
                    }
                    remaining.is_zero()
                });
                (self.live_status(pause, paused_since.is_some()), None)
            } else {
                return;
            };

            // Keep the toolbar at one line at every width. egui exposes
            // the full text on hover when it has to truncate the label.
            let mut label = egui::RichText::new(&message);
            if let Some(color) = color {
                label = label.color(color);
            }
            let label = egui::Label::new(label).truncate();
            if self.error.is_some() {
                let response = ui
                    .add(
                        label
                            .selectable(false)
                            .sense(egui::Sense::click())
                            .show_tooltip_when_elided(false),
                    )
                    .on_hover_text(&message)
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                diagnostics::button(&response, Command::OpenFollowError);
                egui::Popup::menu(&response).show(|ui| {
                    ui.set_max_width(420.0);
                    ui.add(egui::Label::new(&message).wrap().selectable(true));
                    if diagnostics::button(
                        &ui.button("Copy Follow error"),
                        Command::CopyFollowError,
                    ) {
                        ui.ctx().copy_text(message);
                    }
                });
            } else {
                ui.add(label);
            }
        });
    }

    fn live_status(&self, paused: bool, waiting_for_rig: bool) -> String {
        let snapshot = self.snapshot;
        let mut fields = vec![
            control_position("Observed volume", snapshot.volume),
            control_position("Observed tone", snapshot.tone.map(|(value, _)| value)),
        ];
        if let Some((preset, _)) = snapshot.program {
            fields.push(format!(
                "Guitar preset · {} {}",
                preset.bank_name(),
                preset.slot() + 1
            ));
        }
        if paused {
            fields.push("Follow paused while the rig is in use.".into());
        } else if waiting_for_rig {
            fields.push("Waiting for the rig".into());
        } else if self.starting() {
            fields.push("Starting the guitar listener…".into());
        } else if snapshot.program.is_none() {
            fields.push("Waiting for a guitar preset change".into());
        }
        if self.notice == Some(ConnectionNotice::Connected) {
            fields.push("Guitar connected via PODxt Live.".into());
        }
        fields.join("  ·  ")
    }
}

impl Drop for Follow {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            crate::editor::worker_release::defer(worker.thread);
        }
    }
}

fn control_position(label: &str, value: Option<u8>) -> String {
    match value {
        Some(value) => format!("{label} {}%", (u16::from(value) * 100 + 63) / 127),
        None => format!("{label} —"),
    }
}

impl VariaxEditor {
    #[cfg(test)]
    pub(in crate::editor) fn test_open_download_and_enable_follow(&mut self) {
        self.open_download();
        self.follow.use_held_fixture(true);
    }

    #[cfg(test)]
    pub(in crate::editor) fn test_follow_is_enabled(&self) -> bool {
        !self.follow.opted_out
    }

    #[cfg(test)]
    pub(in crate::editor) fn test_deliver_follow_midi(&mut self, bytes: Vec<u8>) -> bool {
        if self.follow.attachment.is_none() {
            return false;
        }
        let Some(update) = line6_devices::family::variax::decode_follow_event(
            &line6_devices::midi::Event::Short(bytes),
        ) else {
            return false;
        };
        self.follow
            .snapshot
            .receive(update, Instant::now() - Duration::from_secs(2));
        true
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::editor) fn use_fake_follow_for_shell_test(&mut self) {
        self.follow.test_source = Some(paired_follow_fixture::unavailable);
        self.follow.use_held_fixture(true);
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::editor) fn fake_follow_is_enabled(&self) -> bool {
        self.follow.active()
    }

    pub(super) fn follow_panel(&mut self, ui: &mut egui::Ui) {
        #[cfg(all(
            any(target_os = "linux", target_os = "macos", target_os = "windows"),
            not(test)
        ))]
        if self.follow.attachment.is_some()
            && !self
                .follow
                .worker
                .as_ref()
                .is_some_and(|worker| worker.connection.held.ready())
            && let Some(error) = &self.follow.error
        {
            ui.weak(format!(
                "Device unavailable: {}",
                error.lines().next().unwrap_or(error)
            ));
        }
        let available = self.follow_available();
        self.follow.show(ui, available, Instant::now());
    }

    fn follow_available(&self) -> bool {
        !self.device_sync.stopped_after_store()
            && !self.follow.deferred_for_podxt
            && !self.is_reading()
            && !self.blocking_editor_prompt()
            && !self.live_edit.busy()
            && !self.live_edit.selecting()
    }

    pub(super) fn observe_follow(&mut self, ctx: &egui::Context) {
        if self.device_sync.stopped_after_store() {
            self.follow.set_following(false);
        }
        self.follow.listen(ctx);
        if self.follow.disconnected() {
            self.device_sync.dismiss_prompt();
        }
    }

    pub(super) fn advance_follow(&mut self, ctx: &egui::Context) {
        let available = self.follow_available();
        self.follow.allow_retry(available);
        if available {
            self.follow.start_if_ready(ctx, Instant::now());
        }
        if self.reconnect.pending() {
            return;
        }
        if self.is_reading()
            || self.live_edit.busy()
            || self.live_edit.selecting()
            || self.blocking_editor_prompt()
            || self.name_draft.is_some()
            || self.author_draft.is_some()
            || ctx.input(|input| input.pointer.any_down())
        {
            return;
        }
        if self.has_historical_guitar_library() {
            // A retained in-process download can track the selected slot locally.
            // Its contents remain unverified and controller values are not applied.
            if matches!(
                self.library_origin,
                Some(super::LibraryOrigin::AttachedDownload(..))
            ) && self.connected_library_attachment().is_some()
                && !self.has_current_download()
                && self.follow.attachment.is_some()
                && !self.follow.opted_out
                && let Some(document) = self.document.as_ref()
                && let Some(position) =
                    self.follow
                        .take_settled_slot(document, false, Instant::now(), ctx)
                && let Err(error) = self.follow_retained_selection(position)
            {
                self.follow.error = Some(error);
            }
            self.follow.consumed_tone = self.follow.snapshot.tone;
            return;
        }
        self.follow_settled_slot(ctx, Instant::now());
        // A post-PC knob report belongs to the destination, including while
        // its unsynchronized draft is waiting to be replayed.
        if !self.live_edit.selecting()
            && !self.waiting_for_follow_save()
            && !self.follow_selection_pending()
            && let Some((value, _)) = self.follow.take_tone_position()
        {
            self.follow_tone_position(value);
        }
    }

    fn follow_tone_position(&mut self, value: u8) {
        use super::WIRING;
        let Some(document) = self.document.as_mut() else {
            return;
        };
        // L6VariaxEditor.OnParamChange accepts MIDI tone only when the
        // current model saves the knob position. This is an incoming edit.
        if document.selected_preset().is_some_and(|preset| {
            preset.is_legacy_electric()
                && preset
                    .parameter(WIRING, 0x200005)
                    .is_some_and(|p| p.value_type == 0 && p.bits == 1)
                && preset.edit_availability(WIRING, Some(0x200004)).is_ok()
                && preset
                    .parameter(WIRING, 0x200004)
                    .is_some_and(|parameter| parameter.value_type == 1)
        }) {
            let position = f32::from(value) / 127.0;
            match document.apply_with_outcome(|preset| {
                preset.set_parameter(WIRING, 0x200004, 1, position.to_bits())
            }) {
                Ok(_) => {}
                Err(error) => self.follow.error = Some(error),
            }
        }
    }

    pub(super) fn backfill_observed_tone(&mut self) {
        if let Some((value, _)) = self.follow.snapshot.tone {
            self.follow_tone_position(value);
        }
    }

    pub(super) fn parked_follow_library(&self) -> Option<&EditorDocument> {
        let library = self.parked_library.as_ref()?;
        library
            .origin
            .as_ref()?
            .belongs_to(self.connected_library_attachment())
            .then_some(&library.document)
    }

    fn follow_settled_slot(&mut self, ctx: &egui::Context, now: Instant) {
        let parked = self.parked_follow_library().is_some();
        let document = if parked {
            self.parked_library
                .as_ref()
                .map(|library| &library.document)
        } else {
            self.document.as_ref()
        };
        if let Some(document) = document
            && let Some((bank, slot)) = self.follow.take_settled_slot(
                document,
                parked && !FOLLOW_DRAFT_REPLAY_LOCKED,
                now,
                ctx,
            )
            // Workbench's OnMIDIPatchChange reaches AskSave for a verified
            // destination regardless of its sync state.
            && (!parked || !FOLLOW_DRAFT_REPLAY_LOCKED || document.slot_is_unsent(bank, slot))
            && let Err(error) = self.follow_physical_selection((bank, slot))
        {
            self.follow.error = Some(error);
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
struct ListenerLog<'a> {
    ready: &'a mut dyn FnMut(),
    listening: bool,
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
impl line6_devices::session::Log for ListenerLog<'_> {
    fn line(&mut self, line: String) {
        // The family emits this after identity, bridge enable and session on.
        // Keep the readiness marker covered by a fake family-session test.
        if line.ends_with(" Listening window open for Variax Follow.") {
            self.listening = true;
            (self.ready)();
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
fn report_session(
    result: Result<(), String>,
    listening: bool,
    packets: usize,
    started_setup: bool,
    session_cleanup_failed: bool,
    usb_release: Result<(), String>,
) -> Result<(), String> {
    let session_error = result.err().map(|error| {
        let release_only = session_cleanup_failed
            && (error.starts_with("Session off failed:")
                || error.starts_with("PODxt Variax-messages release failed:"));
        let stage = if release_only {
            "Session or relay release"
        } else if listening {
            "Listener read"
        } else if started_setup || session_cleanup_failed {
            "Listener setup"
        } else if error == "No reply to the identity request: nothing arrived from the guitar." {
            return if packets == 0 {
                format!("Identity silence: {error}")
            } else {
                format!("Identity: received {packets} packets without a valid reply. {error}")
            };
        } else {
            "Identity"
        };
        if session_cleanup_failed && !release_only {
            format!("{stage}: {error}\nSession or relay release also failed.")
        } else {
            format!("{stage}: {error}")
        }
    });
    let usb_error = usb_release
        .err()
        .map(|error| format!("USB release (interface 1): {error}"));
    match (session_error, usb_error) {
        (Some(error), Some(release)) => Err(format!("{error}\n{release}")),
        (Some(error), None) | (None, Some(error)) => Err(error),
        (None, None) => Ok(()),
    }
}

fn callbacks(
    progress: Arc<Mutex<WorkerProgress>>,
    continuous: Arc<AtomicBool>,
    ctx: egui::Context,
    trace: Operation,
    route: variax_workbench::session_log::ConnectionRoute,
) -> (
    impl FnMut() + Send + 'static,
    impl FnMut(FollowUpdate, Instant) + Send + 'static,
) {
    let ready_progress = progress.clone();
    let ready_ctx = ctx.clone();
    let ready = move || {
        trace.connection(route, ConnectionStage::Follow, ConnectionOutcome::Verified);
        if let Ok(mut state) = ready_progress.lock() {
            state.slot_program = Err(RecallFallback::StaleProof);
            state.state = ListenProgress::Listening;
            continuous.store(true, Ordering::Release);
        }
        ready_ctx.request_repaint();
    };
    let publish = move |update, at| {
        if let Ok(mut state) = progress.lock() {
            state.slot_program = match update {
                FollowUpdate::ProgramChange(preset) => Ok((preset, at)),
                FollowUpdate::Connected
                | FollowUpdate::Disconnected
                | FollowUpdate::MidiQueueOverflow => Err(RecallFallback::ListenerGap),
                _ => state.slot_program,
            };
            state.snapshot.receive(update, at);
        }
        ctx.request_repaint();
    };
    (ready, publish)
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
fn read_on_companion(
    attachment: &Attachment,
    stop: &Arc<AtomicBool>,
    continuous: Arc<AtomicBool>,
    connection: Arc<WorkerConnection>,
    trace: &Operation,
    mut ready: impl FnMut() + Send + 'static,
    mut publish: impl FnMut(FollowUpdate, Instant) + Send + 'static,
) -> Option<Result<ListenEnd, String>> {
    use crate::editor::detection::variax_companion::Operation;
    let companion = attachment.companion.as_ref()?;
    #[cfg(not(test))]
    let request = attachment.clone();
    #[cfg(test)]
    let fixture = Arc::clone(companion);
    let trace = trace.clone();
    let recovery = Arc::clone(companion);
    let key = attachment.key.clone();
    let submitted = companion.submit(
        &attachment.key.attachment,
        Some(&attachment.key),
        Operation::Follow,
        Arc::clone(stop),
        Some(trace.clone()),
        move |rig, _, cancelled| {
            trace.observe_device(|| {
                let mut checked_ready = || {
                    ready();
                    recovery.record_checked_follow(&key, &trace);
                };
                #[cfg(not(test))]
                let result = follow_on_rig(
                    rig,
                    &request,
                    cancelled,
                    &continuous,
                    &connection,
                    &mut checked_ready,
                    &mut publish,
                );
                #[cfg(test)]
                let result = paired_follow_fixture::follow(
                    rig,
                    &fixture,
                    cancelled,
                    &continuous,
                    &connection,
                    &mut checked_ready,
                    &mut publish,
                );
                result
            })
        },
    );
    match submitted {
        Ok(Some(result)) => Some(result.recv().unwrap_or(Ok(ListenEnd::Yielded))),
        #[cfg(test)]
        Ok(None) if !companion.owns(&attachment.key.attachment) => None,
        // An exact parent is expected on this attachment. Acquiring a
        // separate passive lease here could prevent it from ever arming.
        Ok(None) => Some(Ok(ListenEnd::Busy)),
        Err(error) => Some(Err(error)),
    }
}

#[cfg(all(
    not(test),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn wait_for_companion(
    _: &Attachment,
    _: &AtomicBool,
    _: &AtomicBool,
    _: &WorkerConnection,
    _: &mut dyn FnMut(),
    _: &mut dyn FnMut(FollowUpdate, Instant),
) -> Result<ListenEnd, String> {
    Ok(ListenEnd::Busy)
}

#[cfg(all(
    not(test),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn read_updates(
    attachment: &Attachment,
    stop: &AtomicBool,
    continuous: &AtomicBool,
    connection: &WorkerConnection,
    ready: &mut dyn FnMut(),
    publish: &mut dyn FnMut(FollowUpdate, Instant),
) -> Result<ListenEnd, String> {
    use line6_devices::device_lock::{FollowDeviceLock, LockError};
    use std::cell::Cell;

    let lease = match FollowDeviceLock::acquire_passive() {
        Ok(lease) => lease,
        Err(LockError::Busy | LockError::BusyHere) => return Ok(ListenEnd::Busy),
        Err(error) => return Err(format!("Rig lock: {error}")),
    };
    let yielded = Cell::new(false);
    let cancelled = || {
        if !yielded.get() && lease.yield_requested() {
            continuous.store(false, Ordering::Release);
            yielded.set(true);
        }
        yielded.get() || stop.load(Ordering::Relaxed)
    };
    let completed = follow_on_rig(
        lease.rig(),
        attachment,
        &cancelled,
        continuous,
        connection,
        ready,
        publish,
    );
    if completed.cleanup_failed && (yielded.get() || lease.yield_requested()) {
        lease.cleanup_failed();
    }
    match completed.result {
        Ok(_) if yielded.get() => Ok(ListenEnd::Yielded),
        result => result,
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos", target_os = "windows"),
    not(test)
))]
fn follow_on_rig(
    rig: &line6_devices::device_lock::DeviceLock,
    attachment: &Attachment,
    cancelled: &dyn Fn() -> bool,
    continuous: &AtomicBool,
    connection: &WorkerConnection,
    ready: &mut dyn FnMut(),
    publish: &mut dyn FnMut(FollowUpdate, Instant),
) -> crate::editor::detection::variax_companion::Completed<Result<ListenEnd, String>> {
    use crate::editor::detection::variax_companion::Completed;
    use line6_devices::{family::variax, session::Session};
    use std::cell::Cell;
    use variax_workbench::{
        device_stream::VariaxFollowPolicy,
        hardware_gates::{Gate, run_if_unlocked},
    };

    let cleanup_uncertain = Cell::new(false);
    let result = (|| {
        run_if_unlocked(Gate::OsDiscovery, || Ok(()))?;
        run_if_unlocked(Gate::IdentityRequest, || Ok(()))?;
        run_if_unlocked(Gate::CurrentSettingsRead, || {
            if cancelled() {
                return Ok(ListenEnd::Yielded);
            }
            let mut link = attachment.open_checked(rig, cancelled).map_err(|error| {
                cleanup_uncertain.set(error.cleanup_uncertain);
                if attachment.key.attachment.standalone_variax {
                    error.message
                } else {
                    format!("USB open (interface 1): {}", error.message)
                }
            })?;
            let mut log = ListenerLog {
                ready,
                listening: false,
            };
            let mut session = Session::new(
                &mut link as &mut dyn line6_devices::session::Link,
                &VariaxFollowPolicy,
                &mut log,
            );
            session.log_packets = false;
            let identity_miss = Cell::new(None);
            let detached = Cell::new(false);
            let on_update = |update| {
                if matches!(update, FollowUpdate::Disconnected) {
                    detached.set(true);
                    connection.stopping(ConnectionReason::ObservedDetach);
                    if let Some(companion) = &attachment.companion {
                        companion.observe_presence(crate::editor::detection::Notice::Disconnected);
                    }
                }
                publish(update, Instant::now());
            };
            let result = variax::with_editor_connection(
                &mut session,
                cancelled,
                || cleanup_uncertain.set(true),
                |miss| identity_miss.set(Some(miss)),
                |session| connection.held.serve(session, cancelled, on_update),
            );
            let packets = session.packets_in;
            // Any successful send after the identity exchange belongs to
            // listener setup or release. This includes a successful relay-off
            // after a failed relay-on.
            let started_setup = session
                .sent
                .iter()
                .any(|packet| packet.as_slice() != line6_devices::identity::REQUEST);
            let reason = if !attachment.current_for_companion() {
                ConnectionReason::VerificationLost
            } else if cancelled() {
                ConnectionReason::ForegroundYield
            } else {
                ConnectionReason::TransportFailed
            };
            let release = connection.finish_interface(reason, || link.finish());
            let session_cleanup_failed = cleanup_uncertain.get();
            if release.is_err() {
                cleanup_uncertain.set(true);
            }
            if let Some(reason) = identity_miss.get()
                && !cleanup_uncertain.get()
                && !cancelled()
            {
                return Ok(ListenEnd::IdentityMiss(reason));
            }
            if detached.get() && !cleanup_uncertain.get() {
                return Ok(ListenEnd::Detached);
            }
            report_session(
                result,
                log.listening,
                packets,
                started_setup,
                session_cleanup_failed,
                release,
            )?;
            Ok(if cancelled() {
                ListenEnd::Yielded
            } else {
                ListenEnd::Stopped
            })
        })
    })();
    continuous.store(false, Ordering::Release);
    Completed {
        result,
        cleanup_failed: cleanup_uncertain.get(),
        retired_diagnostic: false,
    }
}

#[cfg(test)]
mod paired_follow_fixture;

#[cfg(test)]
mod close_tests;

#[cfg(test)]
mod tests {
    use super::super::refresh::tests as refresh_tests;
    use super::*;
    use crate::editor::registry::DEVICE_PROFILES;
    use crate::editor::tests::app;
    use variax_workbench::{bundle::BundleFile, edit::WIRING};

    #[test]
    fn fake_family_session_distinguishes_identity_silence_setup_and_listener_read() {
        use line6_devices::{
            family::variax::{VariaxRequest, follow_window},
            gate::{GatePolicy, Operation},
            session::{Link, Path, Request, Session},
        };

        struct ReadPolicy;
        impl GatePolicy for ReadPolicy {
            fn allows(&self, operation: Operation) -> bool {
                matches!(operation, Operation::VariaxIdentity | Operation::VariaxRead)
            }
        }

        enum Scenario {
            Silent,
            UnrelatedPacket,
            SetupError,
            ReadError,
        }

        struct FakeLink {
            scenario: Scenario,
            elapsed: Duration,
            writes: Vec<Vec<u8>>,
            reads: usize,
        }

        impl Link for FakeLink {
            fn path(&self) -> Path {
                Path::VariaxViaPodxt
            }

            fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
                self.writes.push(bytes.to_vec());
                if matches!(self.scenario, Scenario::SetupError)
                    && bytes == VariaxRequest::SessionOn.bytes()
                {
                    return Err("fake session-on failure".into());
                }
                Ok(())
            }

            fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
                self.elapsed += wait;
                self.reads += 1;
                match (&self.scenario, self.reads) {
                    (Scenario::Silent, _) => Ok(None),
                    (Scenario::UnrelatedPacket, 1) => Ok(Some(vec![0xb0, 7, 10])),
                    (Scenario::UnrelatedPacket, _) => Ok(None),
                    (_, 1) => Ok(Some(vec![
                        0xf0, 0x7e, 0x7f, 0x06, 0x02, 0, 1, 0x0c, 7, 0, 4, 0, b'0', b'3', b'1',
                        b'0', 0xf7,
                    ])),
                    (Scenario::ReadError, _) => Err("fake interrupt transfer failure".into()),
                    (Scenario::SetupError, _) => panic!("setup failed before listening"),
                }
            }

            fn elapsed(&self) -> Duration {
                self.elapsed
            }

            fn pause(&mut self, duration: Duration) {
                self.elapsed += duration;
            }
        }

        for (scenario, expected, expected_writes, ready_expected) in [
            (Scenario::Silent, "Identity silence:", 1, false),
            (Scenario::UnrelatedPacket, "Identity:", 1, false),
            (
                Scenario::SetupError,
                "Listener setup: fake session-on failure",
                5,
                false,
            ),
            (
                Scenario::ReadError,
                "Listener read: fake interrupt transfer failure",
                5,
                true,
            ),
        ] {
            let mut ready = false;
            let mut mark_ready = || ready = true;
            let mut log = ListenerLog {
                ready: &mut mark_ready,
                listening: false,
            };
            let link = FakeLink {
                scenario,
                elapsed: Duration::ZERO,
                writes: Vec::new(),
                reads: 0,
            };
            let mut session = Session::new(link, &ReadPolicy, &mut log);
            session.log_packets = false;
            let result = follow_window(
                &mut session,
                Duration::from_secs(1),
                false,
                || false,
                |_| {
                    panic!("no Follow updates expected");
                },
            );
            let packets = session.packets_in;
            let started_setup = session
                .sent
                .iter()
                .any(|packet| packet.as_slice() != line6_devices::identity::REQUEST);
            assert_eq!(session.link.writes.len(), expected_writes);
            let error =
                report_session(result, log.listening, packets, started_setup, false, Ok(()))
                    .unwrap_err();
            assert!(error.starts_with(expected), "{error}");
            assert_eq!(ready, ready_expected);
        }
    }

    #[test]
    fn follow_keeps_listener_and_cleanup_errors_in_the_same_diagnostic() {
        let error = report_session(
            Err("interrupt read failed. Session off also failed: I/O".into()),
            true,
            1,
            true,
            true,
            Err("release interface: busy. reattach kernel driver: I/O".into()),
        )
        .unwrap_err();
        assert!(error.starts_with("Listener read: interrupt read failed."));
        assert!(error.contains("Session off also failed: I/O"));
        assert!(error.contains(
            "USB release (interface 1): release interface: busy. reattach kernel driver: I/O"
        ));
        assert_eq!(
            report_session(
                Err("Session off failed: I/O".into()),
                true,
                1,
                true,
                true,
                Ok(())
            ),
            Err("Session or relay release: Session off failed: I/O".into()),
        );
        assert_eq!(
            report_session(
                Ok(()),
                true,
                1,
                true,
                false,
                Err("reattach kernel driver: I/O".into())
            ),
            Err("USB release (interface 1): reattach kernel driver: I/O".into()),
        );
    }

    fn fake_source(
        attachment: &Attachment,
        stop: &AtomicBool,
        _: &AtomicBool,
        _: &WorkerConnection,
        ready: &mut dyn FnMut(),
        publish: &mut dyn FnMut(FollowUpdate, Instant),
    ) -> Result<ListenEnd, String> {
        assert_eq!(
            (attachment.path.as_str(), attachment.address),
            ("8-2.1", 10)
        );
        ready();
        let now = Instant::now();
        let changed = now - Duration::from_secs(2);
        let preset = Preset::new(4, 2).unwrap();
        publish(FollowUpdate::Connected, changed);
        publish(FollowUpdate::ProgramChange(preset), changed);
        publish(
            FollowUpdate::Volume(1),
            changed + Duration::from_millis(249),
        );
        publish(FollowUpdate::TonePosition(2), changed + CONTROLLER_SETTLE);
        publish(
            FollowUpdate::Volume(64),
            changed + Duration::from_millis(251),
        );
        publish(FollowUpdate::TonePosition(127), now);
        publish(FollowUpdate::Clip, now);
        publish(FollowUpdate::DspOverload, now);
        publish(FollowUpdate::MidiQueueOverflow, now);
        while !stop.load(Ordering::Relaxed) && now.elapsed() < Duration::from_secs(2) {
            std::thread::yield_now();
        }
        Ok(ListenEnd::Stopped)
    }

    fn poll_follow(editor: &mut VariaxEditor, ctx: &egui::Context) {
        editor.observe_follow(ctx);
        editor.advance_follow(ctx);
    }

    fn poll_until(
        editor: &mut VariaxEditor,
        ctx: &egui::Context,
        predicate: impl Fn(&Follow) -> bool,
    ) {
        let started = Instant::now();
        while !predicate(&editor.follow) {
            poll_follow(editor, ctx);
            assert!(started.elapsed() < Duration::from_secs(1));
            std::thread::yield_now();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn follow_updates_while_the_wayland_viewport_is_hidden() {
        use variax_workbench::ui::native::HiddenWaylandViewport;

        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        editor.follow.test_source = Some(fake_source);
        let tab = refresh_tests::verified_tab();
        editor.observe_device(Some(&tab));

        let viewport = HiddenWaylandViewport::new();
        viewport.redraw(&ctx, |ctx| poll_follow(editor, ctx));
        let timeout = Instant::now() + Duration::from_secs(2);
        let worker = editor.follow.worker.as_ref().unwrap();
        while worker.progress.lock().unwrap().snapshot.volume != Some(64) {
            assert!(
                Instant::now() < timeout,
                "Follow stalled without a rendered frame"
            );
            std::thread::yield_now();
        }
        assert_eq!(editor.follow.snapshot.volume, None);
        viewport.redraw(&ctx, |ctx| poll_follow(editor, ctx));
        assert_eq!(editor.follow.snapshot.volume, Some(64));

        editor.observe_device(None);
        poll_until(editor, &ctx, |follow| !follow.busy());
    }

    #[test]
    fn follow_starts_only_after_verification_and_checkbox_preserves_opt_out() {
        use crate::editor::detection::DeviceSupport;

        fn checkbox_center(shape: &egui::Shape) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == "Follow selector" => {
                    Some(text.pos + text.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(checkbox_center),
                _ => None,
            }
        }

        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        editor.follow.test_source = Some(fake_source);
        poll_follow(editor, &ctx);
        assert!(!editor.follow.busy());

        let mut tab = super::super::refresh::tests::verified_tab();
        let verified = std::mem::replace(&mut tab.device.support, DeviceSupport::IdentityPending);
        editor.observe_device(Some(&tab));
        poll_follow(editor, &ctx);
        assert!(!editor.follow.busy());

        tab.device.support = verified;
        editor.observe_device(Some(&tab));
        poll_until(editor, &ctx, |follow| follow.snapshot.volume == Some(64));

        let frame = |editor: &mut VariaxEditor, events| {
            ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| editor.follow_panel(ui));
                },
            )
        };
        let center = frame(editor, vec![])
            .shapes
            .iter()
            .find_map(|item| checkbox_center(&item.shape))
            .unwrap();
        let click = |editor: &mut VariaxEditor| {
            let _ = frame(editor, vec![egui::Event::PointerMoved(center)]);
            for pressed in [true, false] {
                let _ = frame(
                    editor,
                    vec![egui::Event::PointerButton {
                        pos: center,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
        };

        let capture = diagnostics::TestCapture::open();
        let test_log = capture.activate();
        click(editor);
        poll_until(editor, &ctx, |follow| !follow.busy());
        assert!(!editor.follow.wants_follow());
        editor.observe_device(None);
        editor.observe_device(Some(&tab));
        poll_follow(editor, &ctx);
        assert!(!editor.follow.busy());

        click(editor);
        poll_until(editor, &ctx, |follow| follow.snapshot.volume == Some(64));
        editor.observe_device(None);
        poll_until(editor, &ctx, |follow| !follow.busy());
        editor.observe_device(Some(&tab));
        poll_until(editor, &ctx, |follow| follow.snapshot.volume == Some(64));
        drop(test_log);
        let (_, records) = capture.finish();
        let toggle: Vec<_> = records
            .iter()
            .filter(|row| row["action"]["id"] == "follow")
            .collect();
        assert_eq!(toggle.len(), 2);
        for (row, (old, new, outcome)) in toggle
            .into_iter()
            .zip([(true, false, "cancelled"), (false, true, "accepted")])
        {
            assert_eq!(row["action"]["old"], old);
            assert_eq!(row["action"]["new"], new);
            assert_eq!(row["action"]["input"], "pointer");
            assert_eq!(row["disposition"], outcome);
        }
    }

    #[test]
    fn observed_tone_is_gated_and_backfilled_only_when_available() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        refresh_tests::attach(editor);
        refresh_tests::download(editor, &ctx);
        editor.change(|p| {
            p.set_parameter(WIRING, 0x200005, 0, 1)?;
            p.set_parameter(WIRING, 0x200004, 1, 0.25_f32.to_bits())?;
            p.set_parameter(WIRING, 0x200005, 0, 0)
        });
        let position = |editor: &super::super::VariaxEditor| {
            editor
                .document
                .as_ref()
                .unwrap()
                .preset()
                .parameter(WIRING, 0x200004)
                .unwrap()
                .bits
        };
        editor
            .follow
            .snapshot
            .receive(FollowUpdate::TonePosition(64), Instant::now());
        editor.follow_tone_position(64);
        assert_eq!(editor.follow.snapshot.tone.unwrap().0, 64);
        assert_eq!(position(editor), 0.25_f32.to_bits());
        editor.change(|p| p.set_parameter(WIRING, 0x200005, 0, 1));
        editor.backfill_observed_tone();
        assert_eq!(position(editor), (64.0_f32 / 127.0).to_bits());
        editor.follow_tone_position(127);
        assert_eq!(position(editor), 1.0_f32.to_bits());
        editor.follow.snapshot.tone = None;
        editor.backfill_observed_tone();
        assert_eq!(position(editor), 1.0_f32.to_bits());
    }

    #[test]
    fn verified_follow_updates_saved_tone_after_the_selector_settles() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        assert!(editor.follow.start(fake_source, &ctx).is_err());
        refresh_tests::attach(editor);
        refresh_tests::download(editor, &ctx);

        let document = editor.document.as_mut().unwrap();
        document.select(4, 2).unwrap();
        document
            .apply(|preset| {
                preset.set_parameter(WIRING, 0x200005, 0, 1)?;
                preset.set_parameter(WIRING, 0x200004, 1, 0.25_f32.to_bits())
            })
            .unwrap();
        let before = document.as_bytes().to_vec();
        document.select(0, 0).unwrap();
        editor.follow.start(fake_source, &ctx).unwrap();
        poll_until(editor, &ctx, |follow| follow.snapshot.queue_overflow);
        let snapshot = editor.follow.snapshot;
        assert_eq!(editor.follow.notice, Some(ConnectionNotice::Connected));
        assert!(editor.follow.busy());
        assert_eq!(snapshot.program.unwrap().0, Preset::new(4, 2).unwrap());
        assert_eq!(snapshot.volume, Some(64));
        assert_eq!(snapshot.tone.map(|(value, _)| value), Some(127));
        assert!(snapshot.clip_until.is_some() && snapshot.dsp_overload);
        assert_eq!(
            control_position("Observed tone", snapshot.tone.map(|(value, _)| value)),
            "Observed tone 100%"
        );
        let document = editor.document.as_ref().unwrap();
        assert_eq!(document.selection(), Some((4, 2)));
        assert_eq!(
            document.preset().parameter(WIRING, 0x200005).unwrap().bits,
            1
        );
        assert_ne!(document.as_bytes(), before);
        assert_eq!(
            document.preset().parameter(WIRING, 0x200004).unwrap().bits,
            1.0_f32.to_bits()
        );
        assert!(document.can_undo());

        editor.follow.stop();
        poll_until(editor, &ctx, |follow| !follow.busy());
        assert!(editor.follow.snapshot.program.is_none());

        editor.follow.start(fake_source, &ctx).unwrap();
        editor.observe_device(None);
        poll_until(editor, &ctx, |follow| !follow.busy());
        assert!(editor.follow.attachment.is_none());
        super::super::refresh::tests::attach(editor);
        assert!(editor.follow.attachment.is_some());
        assert!(!editor.follow.busy());
    }

    #[test]
    fn yielded_fake_listener_retains_latest_of_three_fast_selector_events() {
        let temp = tempfile::tempdir().unwrap();
        let (ctx, mut app) = app();
        app.defaults.preferences = Some(temp.path().join("preferences"));
        let editor = app.variax_mut();
        refresh_tests::attach(editor);
        refresh_tests::download(editor, &ctx);
        editor.document.as_mut().unwrap().select(2, 4).unwrap();
        let source: Source = |_, _, _, _, ready, publish| {
            ready();
            let first = Instant::now() - Duration::from_secs(2);
            for (slot, offset) in [(3, 0), (2, 60), (1, 120)] {
                publish(
                    FollowUpdate::ProgramChange(Preset::new(2, slot).unwrap()),
                    first + Duration::from_millis(offset),
                );
            }
            Ok(ListenEnd::Yielded)
        };
        editor.follow.start(source, &ctx).unwrap();
        let limit = Instant::now() + Duration::from_secs(2);
        while !editor.follow.worker.as_ref().unwrap().thread.is_finished() {
            assert!(Instant::now() < limit);
            std::thread::yield_now();
        }
        editor.follow.listen(&ctx);
        assert_eq!(
            editor.follow.snapshot.program.unwrap().0,
            Preset::new(2, 1).unwrap()
        );
        editor.follow_settled_slot(&ctx, Instant::now());
        assert_eq!(editor.document.as_ref().unwrap().selection(), Some((2, 1)));
        assert_eq!(
            editor.follow.consumed_program,
            editor.follow.snapshot.program
        );
    }

    #[test]
    fn fast_and_slow_selector_sequences_paint_the_last_selected_model() {
        fn paint(ctx: &egui::Context, app: &mut crate::editor::Workbench) -> egui::FullOutput {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1120.0, 760.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.guitar_workspace(ui));
                },
            )
        }
        fn check(ctx: &egui::Context, app: &mut crate::editor::Workbench, slot: usize, name: &str) {
            let _ = paint(ctx, app);
            let output = paint(ctx, app);
            let editor = app.variax();
            assert_eq!(
                editor.document.as_ref().unwrap().selection(),
                Some((2, slot))
            );
            assert_eq!(editor.document.as_ref().unwrap().preset().name(), name);
            let text: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect();
            assert!(
                text.iter().any(|text| text == name),
                "model name missing: {text:?}"
            );
            assert!(
                text.iter()
                    .any(|text| text == "Body type" || text == "Pickups"),
                "panel missing: {text:?}"
            );
            let body_name = editor.model_name(super::super::BODY);
            assert!(
                text.iter().any(|text| text == &body_name),
                "selected model's body panel missing: {text:?}"
            );
            let rect = editor.bank_slots[&slot];
            assert!(
                output.shapes.iter().any(|shape| match &shape.shape {
                    egui::Shape::Rect(shape) =>
                        shape.rect == rect && shape.fill == egui::Color32::from_rgb(60, 39, 18),
                    _ => false,
                }),
                "selected slot was not highlighted"
            );
            let body_rect = editor.body_art_rect.expect("body art was not laid out");
            let body = editor.model_id(super::super::BODY).unwrap();
            let image = &editor
                .catalog
                .iter()
                .find(|art| art.id == body)
                .unwrap()
                .image;
            let expected_texture = editor.textures[image].handle.id();
            fn paints_body(
                shape: &egui::Shape,
                rect: egui::Rect,
                texture: egui::TextureId,
            ) -> bool {
                match shape {
                    egui::Shape::Mesh(mesh) => {
                        mesh.texture_id == texture && mesh.calc_bounds().intersects(rect)
                    }
                    egui::Shape::Vec(shapes) => {
                        shapes.iter().any(|shape| paints_body(shape, rect, texture))
                    }
                    _ => false,
                }
            }
            assert!(
                output.shapes.iter().any(|shape| paints_body(
                    &shape.shape,
                    body_rect,
                    expected_texture
                )),
                "the selected model's body art was not painted"
            );
        }
        let temp = tempfile::tempdir().unwrap();
        let (ctx, mut app) = app();
        app.defaults.preferences = Some(temp.path().join("preferences"));
        let editor = app.variax_mut();
        refresh_tests::attach(editor);
        refresh_tests::download(editor, &ctx);
        let doc = editor.document.as_mut().unwrap();
        let mut names = Vec::new();
        for slot in [3, 2, 1] {
            doc.select(2, slot).unwrap();
            names.push(doc.preset().name().to_owned());
        }
        doc.select(2, 4).unwrap();
        // Supply synthetic images for each selected model so the test can
        // verify the actual body texture, not only its allocated rectangle.
        for slot in [1, 2, 3, 4] {
            editor.document.as_mut().unwrap().select(2, slot).unwrap();
            let body = editor.model_id(super::super::BODY).unwrap();
            let name = editor
                .catalog
                .iter()
                .find(|art| art.id == body)
                .unwrap()
                .image
                .clone();
            editor.textures.entry(name.clone()).or_insert_with(|| {
                let pixels = image::RgbaImage::from_pixel(
                    128,
                    128,
                    image::Rgba([slot as u8 * 40, 20, 200, 255]),
                );
                super::super::body_scene::ArtworkTexture::new(&ctx, &name, pixels, false)
            });
        }
        editor.document.as_mut().unwrap().select(2, 4).unwrap();
        let source: Source = |_, _, _, _, ready, publish| {
            ready();
            let start = Instant::now() - Duration::from_secs(3);
            for (slot, elapsed) in [(3, 0), (2, 60), (1, 120)] {
                publish(
                    FollowUpdate::ProgramChange(Preset::new(2, slot).unwrap()),
                    start + Duration::from_millis(elapsed),
                );
            }
            Ok(ListenEnd::Yielded)
        };
        editor.follow.start(source, &ctx).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !editor.follow.worker.as_ref().unwrap().thread.is_finished() {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        editor.follow.listen(&ctx);
        editor.follow_settled_slot(&ctx, Instant::now());
        let first = Instant::now() - Duration::from_secs(2);
        check(&ctx, &mut app, 1, &names[2]);
        // Slow moves are individually applied and painted, preserving their order.
        for (index, slot) in [3, 2, 1].into_iter().enumerate() {
            let at = first + Duration::from_secs(4 + index as u64);
            app.variax_mut()
                .follow
                .test_program(Preset::new(2, slot).unwrap(), at);
            app.variax_mut().follow_settled_slot(&ctx, at + SLOT_SETTLE);
            check(&ctx, &mut app, usize::from(slot), &names[index]);
        }
    }

    #[test]
    fn follow_keeps_the_selection_in_a_historical_library() {
        use super::super::LibraryOrigin;
        use std::time::SystemTime;

        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        let tab = super::super::refresh::tests::verified_tab();
        editor.observe_device(Some(&tab));
        editor
            .adopt_startup_library(
                BundleFile::new_default_bundle().unwrap(),
                LibraryOrigin::Download(SystemTime::UNIX_EPOCH),
            )
            .unwrap();
        editor.follow.snapshot.receive(
            FollowUpdate::ProgramChange(Preset::new(4, 2).unwrap()),
            Instant::now() - SLOT_SETTLE,
        );
        let selected = editor.document.as_ref().unwrap().selection();
        assert_ne!(selected, Some((4, 2)));
        poll_follow(editor, &ctx);
        assert_eq!(editor.document.as_ref().unwrap().selection(), selected);

        editor.library_origin = Some(LibraryOrigin::AttachedDownload(
            SystemTime::UNIX_EPOCH,
            tab.device.key,
        ));
        poll_follow(editor, &ctx);
        assert_eq!(editor.document.as_ref().unwrap().selection(), Some((4, 2)));
    }

    #[test]
    fn reverified_refresh_discards_queued_follow_updates_then_follows_the_current_library() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        let mut rig = refresh_tests::verified_rig();
        let first = refresh_tests::verified_tab_for(&mut rig);
        editor.observe_device(Some(&first));
        refresh_tests::download(editor, &ctx);
        editor.change(|preset| preset.rename("Keep this edit"));
        let document = editor.document.as_ref().unwrap();
        let selected = document.selection();
        let before = document.as_bytes().to_vec();
        assert_ne!(selected, Some((4, 2)));
        assert_ne!(selected, Some((5, 1)));

        let old_source: Source = |_, _, _, _, _, publish| {
            let now = Instant::now();
            publish(
                FollowUpdate::ProgramChange(Preset::new(5, 1).unwrap()),
                now - Duration::from_secs(2),
            );
            publish(FollowUpdate::TonePosition(12), now);
            publish(FollowUpdate::Disconnected, now);
            Ok(ListenEnd::Stopped)
        };
        editor.follow.start(old_source, &ctx).unwrap();
        // Leave the old snapshot queued until after the shell has reverified.
        let started = Instant::now();
        while !editor.follow.worker.as_ref().unwrap().thread.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(1));
            std::thread::yield_now();
        }

        rig.report_guitar_disconnect(&first.device.key, DEVICE_PROFILES)
            .unwrap();
        editor.observe_device(None);
        assert!(rig.queue_guitar_refresh(&first.device.key.attachment, false));
        let second = refresh_tests::verified_tab_for(&mut rig);
        assert_eq!(first.device.key.attachment, second.device.key.attachment);
        assert_eq!(first.device.support, second.device.support);
        assert_ne!(first.device.key, second.device.key);
        editor.observe_device(Some(&second));
        // The old snapshot and the new attachment's completed Refresh reach
        // the editor in the same poll.
        refresh_tests::download_and_keep(editor, &ctx);
        assert!(!editor.follow.busy());
        assert!(!editor.follow.disconnected());
        assert!(editor.take_device_event().is_none());
        assert!(editor.follow.snapshot.program.is_none());
        assert!(editor.follow.snapshot.tone.is_none());
        assert_eq!(editor.document.as_ref().unwrap().selection(), selected);

        assert!(editor.has_historical_guitar_library());
        assert!(matches!(
            editor.library_origin.as_ref(),
            Some(super::super::LibraryOrigin::AttachedDownload(_, key)) if *key == first.device.key
        ));
        editor.follow.test_source = Some(fake_source);
        let started = Instant::now();
        while !editor.follow.snapshot.queue_overflow {
            editor.poll(&ctx);
            assert!(started.elapsed() < Duration::from_secs(2));
            std::thread::yield_now();
        }
        assert_eq!(
            editor.follow.worker.as_ref().unwrap().attachment.key,
            second.device.key
        );
        assert_eq!(
            editor.follow.snapshot.program.unwrap().0,
            Preset::new(4, 2).unwrap()
        );
        assert_eq!(
            editor.follow.snapshot.tone.map(|(value, _)| value),
            Some(127)
        );
        let document = editor.document.as_ref().unwrap();
        assert_eq!(document.selection(), selected);
        assert_eq!(document.as_bytes(), before);
        assert!(document.is_dirty() && document.can_undo());

        // The retained download is available for explicit opening. Undo the
        // edit first so opening uses the clean-document path.
        editor.undo();
        assert!(!editor.dirty());
        editor.open_download();
        assert!(editor.has_current_guitar_library());
        assert!(matches!(
            editor.library_origin.as_ref(),
            Some(super::super::LibraryOrigin::AttachedDownload(_, key)) if *key == second.device.key
        ));
        assert_eq!(editor.document.as_ref().unwrap().selection(), Some((3, 2)));
        editor.change(|preset| preset.rename("New rig edit"));
        let edited = editor.document.as_ref().unwrap().as_bytes().to_vec();

        editor.poll(&ctx);

        let document = editor.document.as_ref().unwrap();
        assert_eq!(document.selection(), Some((4, 2)));
        assert_eq!(document.as_bytes(), edited);
        assert!(document.slot_is_dirty(3, 2) && document.can_undo());
        assert_eq!(
            editor.follow.snapshot.tone.map(|(value, _)| value),
            Some(127)
        );
        assert!(editor.take_device_event().is_none());
    }

    #[test]
    fn the_follow_panel_reopens_the_same_attachment_after_foreground_work() {
        use std::sync::atomic::AtomicUsize;

        static OPEN_COUNT: AtomicUsize = AtomicUsize::new(0);
        static ACQUIRE_ATTEMPTS: AtomicUsize = AtomicUsize::new(0);
        static DEVICE_CHECK_HOLDS_RIG: AtomicBool = AtomicBool::new(false);

        fn yielding_source(
            attachment: &Attachment,
            stop: &AtomicBool,
            _: &AtomicBool,
            _: &WorkerConnection,
            ready: &mut dyn FnMut(),
            publish: &mut dyn FnMut(FollowUpdate, Instant),
        ) -> Result<ListenEnd, String> {
            assert_eq!(
                (attachment.path.as_str(), attachment.address),
                ("8-2.1", 10)
            );
            ACQUIRE_ATTEMPTS.fetch_add(1, Ordering::SeqCst);
            if DEVICE_CHECK_HOLDS_RIG.load(Ordering::SeqCst) {
                return Ok(ListenEnd::Busy);
            }
            let now = Instant::now();
            if OPEN_COUNT.fetch_add(1, Ordering::SeqCst) == 0 {
                ready();
                publish(
                    FollowUpdate::ProgramChange(Preset::new(3, 2).unwrap()),
                    now - SLOT_SETTLE,
                );
                publish(FollowUpdate::Volume(35), now);
                publish(FollowUpdate::TonePosition(44), now);
                return Ok(ListenEnd::Yielded);
            }
            ready();
            publish(
                FollowUpdate::ProgramChange(Preset::new(4, 2).unwrap()),
                now - SLOT_SETTLE,
            );
            publish(FollowUpdate::Volume(64), now);
            publish(FollowUpdate::TonePosition(105), now);
            while !stop.load(Ordering::Relaxed) && now.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(ListenEnd::Stopped)
        }

        fn shows_pause(ctx: &egui::Context, follow: &mut Follow) -> bool {
            const PAUSE: &str = "Follow paused while the rig is in use.";
            fn contains(shape: &egui::Shape) -> bool {
                match shape {
                    egui::Shape::Text(text) => text.galley.text().contains(PAUSE),
                    egui::Shape::Vec(shapes) => shapes.iter().any(contains),
                    _ => false,
                }
            }
            ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    follow.show(ui, true, Instant::now() + PAUSE_NOTICE_DELAY)
                });
            })
            .shapes
            .iter()
            .any(|item| contains(&item.shape))
        }

        enum Foreground {
            DeviceCheck,
            LiveEdit,
            Store {
                error: Option<&'static str>,
                unknown: bool,
            },
        }
        for operation in [
            Foreground::DeviceCheck,
            Foreground::LiveEdit,
            Foreground::Store {
                error: None,
                unknown: false,
            },
            Foreground::Store {
                error: Some("Injected pre-commit failure"),
                unknown: false,
            },
            Foreground::Store {
                error: Some("Store outcome unknown"),
                unknown: true,
            },
        ] {
            OPEN_COUNT.store(0, Ordering::SeqCst);
            ACQUIRE_ATTEMPTS.store(0, Ordering::SeqCst);
            let (ctx, mut app) = app();
            let editor = app.variax_mut();
            refresh_tests::attach(editor);
            refresh_tests::download(editor, &ctx);
            let document = editor.document.as_ref().unwrap();
            let selected = document.selection();
            let original = document.as_bytes().to_vec();
            editor.follow.test_source = Some(yielding_source);
            poll_follow(editor, &ctx);
            assert!(editor.follow.busy());
            let started = Instant::now();
            while editor.follow.resume.is_none() {
                editor.follow.listen(&ctx);
                assert!(started.elapsed() < Duration::from_secs(1));
                std::thread::yield_now();
            }
            assert!(shows_pause(&ctx, &mut editor.follow));
            let ready = editor.follow.resume.unwrap();
            editor.follow.start_if_ready(&ctx, ready - RESUME_DELAY);
            assert_eq!(OPEN_COUNT.load(Ordering::SeqCst), 1);

            let (expected_error, unknown, opens_after_resume) = match operation {
                Foreground::DeviceCheck => {
                    use variax_workbench::device_probe::{
                        Consent, ProbeSession, Scenario, SimulatedRig, Stage, StageStatus,
                    };
                    // The fake source refuses the lease until Device Check releases it.
                    DEVICE_CHECK_HOLDS_RIG.store(true, Ordering::SeqCst);
                    editor.follow.resume = Some(Instant::now());
                    poll_follow(editor, &ctx);
                    poll_until(editor, &ctx, |follow| {
                        follow.worker.as_ref().is_some_and(|worker| {
                            matches!(
                                worker.progress.lock().unwrap().state,
                                ListenProgress::Waiting(_)
                            )
                        })
                    });
                    assert!(shows_pause(&ctx, &mut editor.follow));
                    assert_eq!(editor.follow.snapshot.volume, Some(35));
                    assert_eq!(
                        editor.follow.snapshot.tone.map(|(value, _)| value),
                        Some(44)
                    );
                    assert_eq!(editor.document.as_ref().unwrap().selection(), selected);
                    assert_eq!(OPEN_COUNT.load(Ordering::SeqCst), 1);
                    let waiter = editor
                        .follow
                        .worker
                        .as_ref()
                        .unwrap()
                        .thread
                        .thread()
                        .clone();
                    waiter.unpark();
                    let attempts = ACQUIRE_ATTEMPTS.load(Ordering::SeqCst);
                    poll_until(editor, &ctx, |_| {
                        ACQUIRE_ATTEMPTS.load(Ordering::SeqCst) > attempts
                    });
                    assert_eq!(OPEN_COUNT.load(Ordering::SeqCst), 1);
                    assert_eq!(
                        editor.follow.worker.as_ref().unwrap().thread.thread().id(),
                        waiter.id()
                    );
                    assert!(shows_pause(&ctx, &mut editor.follow));

                    let mut check = ProbeSession::new(SimulatedRig::new(Scenario::Connected));
                    check.answer(Consent::Yes);
                    assert_eq!(check.status(Stage::UsbRecognition), StageStatus::Passed);
                    DEVICE_CHECK_HOLDS_RIG.store(false, Ordering::SeqCst);
                    waiter.unpark();
                    poll_until(editor, &ctx, |follow| follow.snapshot.volume == Some(64));
                    assert_eq!(
                        editor.follow.worker.as_ref().unwrap().thread.thread().id(),
                        waiter.id()
                    );
                    (None, false, 2)
                }
                Foreground::LiveEdit => {
                    let finish = editor.hold_fake_edit();
                    editor.follow.resume = Some(Instant::now());
                    poll_follow(editor, &ctx);
                    assert!(shows_pause(&ctx, &mut editor.follow));
                    let status = editor.follow.live_status(true, true);
                    assert!(status.contains("Observed volume 28%"));
                    assert!(status.contains("Observed tone 35%"));
                    assert_eq!(OPEN_COUNT.load(Ordering::SeqCst), 1);
                    finish.send(()).unwrap();
                    let started = Instant::now();
                    while editor.live_edit.busy() {
                        editor.poll_edit_buffer(&ctx);
                        assert!(started.elapsed() < Duration::from_secs(1));
                        std::thread::yield_now();
                    }
                    (None, false, 2)
                }
                Foreground::Store { error, unknown } => {
                    let finish = editor.hold_fake_store(super::super::device_sync::Report {
                        error: error.map(str::to_owned),
                        store_unknown: unknown,
                        ..Default::default()
                    });
                    editor.follow.resume = Some(Instant::now());
                    poll_follow(editor, &ctx);
                    assert!(shows_pause(&ctx, &mut editor.follow));
                    assert_eq!(OPEN_COUNT.load(Ordering::SeqCst), 1);
                    finish.send(()).unwrap();
                    let started = Instant::now();
                    while editor.device_sync.busy() {
                        editor.poll_device_sync(&ctx);
                        assert!(started.elapsed() < Duration::from_secs(1));
                        std::thread::yield_now();
                    }
                    (error, unknown, 2)
                }
            };
            if unknown {
                poll_follow(editor, &ctx);
                assert!(editor.follow.resume.is_none() && !editor.follow.busy());
                assert_eq!(OPEN_COUNT.load(Ordering::SeqCst), 1);
            } else {
                poll_until(editor, &ctx, |follow| {
                    follow.snapshot.tone.is_some_and(|(value, _)| value == 105)
                });
                assert_eq!(editor.follow.snapshot.volume, Some(64));
                assert!(editor.follow.paused_since.is_none());
                assert_eq!(editor.document.as_ref().unwrap().selection(), Some((4, 2)));
                assert_eq!(OPEN_COUNT.load(Ordering::SeqCst), opens_after_resume);
            }
            assert_eq!(editor.document.as_ref().unwrap().as_bytes(), original);
            assert_eq!(editor.error.as_deref(), expected_error);
        }
    }

    #[test]
    fn follow_status_changes_keep_the_real_editor_workspace_in_place() {
        fn text_center(output: &egui::FullOutput, expected: &str) -> Option<egui::Pos2> {
            fn find(shape: &egui::Shape, expected: &str) -> Option<egui::Pos2> {
                match shape {
                    egui::Shape::Text(text) if text.galley.text().contains(expected) => {
                        Some(text.pos + text.galley.rect.center().to_vec2())
                    }
                    egui::Shape::Vec(shapes) => {
                        shapes.iter().find_map(|shape| find(shape, expected))
                    }
                    _ => None,
                }
            }
            output
                .shapes
                .iter()
                .find_map(|item| find(&item.shape, expected))
        }

        let has_text =
            |output: &egui::FullOutput, expected| text_center(output, expected).is_some();

        for (width, density) in [(960.0, 1.0), (1120.0, 2.0)] {
            let (ctx, mut app) = app();
            ctx.style_mut(|style| style.animation_time = 0.0);
            app.clear_window_controls = true;
            let index = app.tabs.index(app.tabs.active.unwrap()).unwrap();
            app.tabs.entries[index].device = Some(refresh_tests::verified_tab());
            let editor = app.variax_mut();
            refresh_tests::attach(editor);
            refresh_tests::download(editor, &ctx);
            editor.follow.test_source = Some(fake_source);

            let now = Instant::now();
            editor.follow.resume = Some(now + Duration::from_secs(10));
            let frame_with_events = |app: &mut crate::editor::Workbench, events| {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 760.0),
                    )),
                    events,
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(density);
                ctx.run(input, |ctx| app.render(ctx))
            };
            let frame = |app: &mut crate::editor::Workbench| frame_with_events(app, vec![]);
            let click = |app: &mut crate::editor::Workbench, pos| {
                let _ = frame_with_events(app, vec![egui::Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    let output = frame_with_events(
                        app,
                        vec![egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        }],
                    );
                    if !pressed {
                        return output;
                    }
                }
                unreachable!()
            };
            let layout = |app: &crate::editor::Workbench| {
                let editor = app.variax();
                (
                    editor.workspace_cards.unwrap(),
                    editor.workspace_tuning.unwrap(),
                )
            };

            let _ = frame(&mut app);
            let waiting = frame(&mut app);
            assert!(has_text(&waiting, "Waiting for a guitar preset change"));
            let original = layout(&app);
            let tuning_widgets = app.variax().tuning_widgets.clone();

            for (time_paused, should_show_pause) in [
                (Some(Duration::ZERO), false),
                (Some(PAUSE_NOTICE_DELAY), true),
                (None, false),
            ] {
                let follow = &mut app.variax_mut().follow;
                follow.paused_since = time_paused.map(|elapsed| Instant::now() - elapsed);
                follow.snapshot.volume = Some(35);
                follow.snapshot.tone = Some((44, now));
                follow.snapshot.program = Some((Preset::new(3, 2).unwrap(), now - SLOT_SETTLE));
                follow.snapshot.clip_until = Some(now + Duration::from_secs(10));
                follow.snapshot.tuning_override = Some(should_show_pause);
                let output = frame(&mut app);
                assert!(has_text(&output, "Observed volume 28%"));
                assert!(has_text(&output, "Observed tone 35%"));
                assert!(has_text(&output, "Guitar preset"));
                assert!(has_text(
                    &output,
                    if should_show_pause {
                        "Guitar: alternate tuning on"
                    } else {
                        "Guitar: alternate tuning off"
                    }
                ));
                assert_eq!(
                    has_text(&output, "Waiting for the rig"),
                    time_paused == Some(Duration::ZERO),
                );
                assert_eq!(
                    has_text(&output, "Follow paused while the rig is in use."),
                    should_show_pause,
                );
                assert_eq!(layout(&app), original);
                assert_eq!(app.variax().tuning_widgets, tuning_widgets);
            }

            let error = format!(
                "USB open (interface 1): {}\nComplete driver error.",
                "Injected transport failure ".repeat(20)
            );
            app.variax_mut().follow.error = Some(error.clone());
            let failed = frame(&mut app);
            let status = text_center(&failed, "Follow failed. USB open").unwrap();
            let _ = click(&mut app, status);
            let details = frame(&mut app);
            assert!(has_text(&details, "Complete driver error."));
            let copy = text_center(&details, "Copy Follow error").unwrap();
            let copied = click(&mut app, copy);
            assert!(
                copied
                    .platform_output
                    .commands
                    .contains(&egui::OutputCommand::CopyText(format!(
                        "Follow failed. {error}"
                    )))
            );
            assert_eq!(layout(&app), original);
        }
    }

    #[test]
    fn completed_worker_delivers_disconnect_before_its_snapshot_is_cleared() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        super::super::refresh::tests::attach(editor);
        editor.change(|preset| preset.rename("Keep this edit"));
        let before = editor.document.as_ref().unwrap().as_bytes().to_vec();
        let source: Source = |_, _, _, _, _, publish| {
            publish(FollowUpdate::Connected, Instant::now());
            publish(FollowUpdate::Disconnected, Instant::now());
            publish(FollowUpdate::Connected, Instant::now());
            Ok(ListenEnd::Stopped)
        };

        editor.follow.start(source, &ctx).unwrap();
        let started = Instant::now();
        while !editor.follow.worker.as_ref().unwrap().thread.is_finished() {
            assert!(started.elapsed() < Duration::from_secs(1));
            std::thread::yield_now();
        }
        poll_follow(editor, &ctx);
        assert!(!editor.follow.busy());
        assert!(editor.follow.disconnected());
        let key = editor.follow.attachment.as_ref().unwrap().key.clone();
        assert!(matches!(
            editor.take_device_event(),
            Some(DeviceEvent::GuitarDisconnected(notice_key)) if notice_key == key
        ));
        assert!(editor.take_device_event().is_none());
        assert!(editor.follow.start(source, &ctx).is_err());
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), before);

        editor.observe_device(None);
        assert!(editor.follow.disconnected());
        super::super::refresh::tests::attach(editor);
        assert!(!editor.follow.disconnected());
        assert!(!editor.follow.busy());
        assert_eq!(editor.document.as_ref().unwrap().as_bytes(), before);
    }

    #[test]
    fn failed_follow_records_a_typed_reason_without_private_error_text() {
        use variax_workbench::session_log::{SessionLog, Severity};
        let folder = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(folder.path().to_owned()), Severity::Trace);
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        refresh_tests::attach(editor);
        diagnostics::with_log(&log, || {
            editor
                .follow
                .start(
                    |_, _, _, _, _, _| Err("private follow failure".into()),
                    &ctx,
                )
                .unwrap();
            poll_until(editor, &ctx, |follow| !follow.busy());
        });
        drop(guard);
        let text = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
        let rows: Vec<serde_json::Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(rows.iter().any(|row| row["stage"] == "follow"
            && row["outcome"] == "failed"
            && row["reason"] == "listener_failed"
            && row["severity"] == "ERROR"));
        assert!(!text.contains("private follow failure"));
    }

    #[test]
    fn release_error_survives_invalidation_of_the_disconnected_attachment() {
        use crate::editor::detection::DeviceSupport;

        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        let mut tab = refresh_tests::verified_tab();
        editor.observe_device(Some(&tab));
        editor
            .follow
            .start(
                |_, stop, _, _, ready, publish| {
                    ready();
                    publish(FollowUpdate::Disconnected, Instant::now());
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::yield_now();
                    }
                    Err("USB release (interface 1): driver return failed".into())
                },
                &ctx,
            )
            .unwrap();
        poll_until(editor, &ctx, Follow::disconnected);
        assert!(editor.follow.busy());
        let verified = std::mem::replace(&mut tab.device.support, DeviceSupport::UsbOnly);
        editor.observe_device(Some(&tab));
        poll_until(editor, &ctx, |follow| !follow.busy());
        assert_eq!(
            editor.follow.error.as_deref(),
            Some("USB release (interface 1): driver return failed"),
        );
        tab.device.support = verified;
        editor.observe_device(Some(&tab));
        assert!(editor.follow.error.is_none());
    }

    #[test]
    fn yielded_listener_keeps_the_display_and_expires_slot_evidence() {
        static YIELD: AtomicBool = AtomicBool::new(false);

        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        refresh_tests::attach(editor);
        let follow = &mut editor.follow;
        follow
            .start(
                |_, stop, _, _, ready, publish| {
                    ready();
                    let now = Instant::now();
                    publish(FollowUpdate::Volume(64), now);
                    publish(FollowUpdate::ProgramChange(Preset::new(0, 0).unwrap()), now);
                    publish(
                        FollowUpdate::TonePosition(63),
                        now + CONTROLLER_SETTLE + Duration::from_millis(1),
                    );
                    while !stop.load(Ordering::Relaxed)
                        && !YIELD.load(Ordering::Relaxed)
                        && now.elapsed() < Duration::from_secs(2)
                    {
                        std::thread::yield_now();
                    }
                    Ok(ListenEnd::Yielded)
                },
                &ctx,
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let attachment = follow.attachment.clone().unwrap();
        let observation = loop {
            if let Ok(observation) = follow.observed_slot(&attachment) {
                break observation;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };

        YIELD.store(true, Ordering::Relaxed);
        while !follow.worker.as_ref().unwrap().thread.is_finished() {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        follow.listen(&ctx);
        assert_eq!(follow.snapshot.volume, Some(64));
        assert!(follow.snapshot.program.is_some());
        assert_eq!(follow.consumed_program, None);
        assert!(follow.snapshot.tone.is_some());
        assert_eq!(follow.take_tone_position(), None);
        assert_eq!(observation.validate(), Err(RecallFallback::ListenerGap));
        assert!(matches!(
            follow.observed_slot(&attachment),
            Err(RecallFallback::ListenerGap)
        ));
    }

    #[test]
    fn latest_program_uses_workbench_settling_for_the_destination_slot() {
        let ctx = egui::Context::default();
        let mut follow = Follow::default();
        let mut document = EditorDocument::from_bundle(
            BundleFile::new_default_bundle().unwrap(),
            "test.vwb".into(),
        )
        .unwrap();
        let now = Instant::now();
        let preset = Preset::new(1, 4).unwrap();
        follow
            .snapshot
            .receive(FollowUpdate::ProgramChange(preset), now);
        follow
            .snapshot
            .receive(FollowUpdate::TonePosition(12), now + CONTROLLER_SETTLE);
        assert_eq!(follow.snapshot.tone, None);
        follow.snapshot.receive(
            FollowUpdate::TonePosition(42),
            now + CONTROLLER_SETTLE + Duration::from_millis(1),
        );
        assert_eq!(follow.snapshot.tone.map(|(value, _)| value), Some(42));

        assert_eq!(
            follow.take_settled_slot(&document, false, now + Duration::from_millis(299), &ctx),
            None
        );
        assert_eq!(
            follow.take_settled_slot(&document, false, now + SLOT_SETTLE, &ctx),
            Some((1, 4))
        );
        assert_eq!(
            follow.take_settled_slot(&document, false, now + SLOT_SETTLE, &ctx),
            None
        );

        // The slot displayed before opening a standalone file is still
        // a physical destination when that file is the active document.
        document.select(1, 4).unwrap();
        let repeat = now + Duration::from_secs(1);
        follow.test_program(preset, repeat);
        assert!(!follow.pending_selection(&document, false));
        assert!(follow.pending_selection(&document, true));
        assert_eq!(
            follow.take_settled_slot(&document, true, repeat + SLOT_SETTLE, &ctx),
            Some((1, 4))
        );

        document.select(2, 2).unwrap();
        document
            .apply(|preset| preset.rename("Edited target"))
            .unwrap();
        document.select(0, 0).unwrap();
        let folder = tempfile::tempdir().unwrap();
        document
            .save_copy(&folder.path().join("edited.vwb"))
            .unwrap();
        assert!(!document.slot_is_dirty(2, 2));
        assert!(document.slot_is_unsent(2, 2));
        let next = now + Duration::from_secs(2);
        follow.snapshot.receive(
            FollowUpdate::ProgramChange(Preset::new(2, 2).unwrap()),
            next,
        );
        assert_eq!(
            follow.take_settled_slot(&document, false, next + Duration::from_millis(999), &ctx),
            None
        );
        assert_eq!(
            follow.take_settled_slot(&document, false, next + EDITED_SLOT_SETTLE, &ctx),
            Some((2, 2))
        );
    }

    #[test]
    fn clip_retriggers_for_200_ms_and_dsp_alert_is_acknowledged_once() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        refresh_tests::attach(editor);
        editor.follow.start(fake_source, &ctx).unwrap();
        poll_until(editor, &ctx, |follow| follow.dsp_overload_pending());
        let follow = &mut editor.follow;

        let now = Instant::now();
        follow.snapshot.receive(FollowUpdate::Clip, now);
        assert!(follow.clip_visible(&ctx, now + Duration::from_millis(199)));
        assert!(!follow.clip_visible(&ctx, now + CLIP_PULSE));
        let retrigger = now + Duration::from_millis(150);
        follow.snapshot.receive(FollowUpdate::Clip, retrigger);
        assert!(follow.clip_visible(&ctx, now + CLIP_PULSE));
        assert!(!follow.clip_visible(&ctx, retrigger + CLIP_PULSE));
        assert!(
            !follow
                .live_status(false, false)
                .contains("MIDI queue overflow")
        );

        let frame = |follow: &mut Follow, events| {
            ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    follow.dsp_overload_dialog(ctx);
                },
            )
        };
        let capture = diagnostics::TestCapture::open();
        let guard = capture.activate();
        let _ = frame(follow, vec![]);
        let open = frame(follow, vec![]);
        assert!(open.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Text(text) if text.galley.text() == "DSP Overload!"
        )));
        let _ = frame(
            follow,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(!follow.dsp_overload_pending());
        follow.listen(&ctx);
        assert!(!follow.dsp_overload_pending());
        drop(guard);
        let (_, records) = capture.finish();
        assert_eq!(
            records
                .iter()
                .filter(|row| {
                    row["action"]["dialog"] == "dsp_overload"
                        && row["action"]["decision"] == "acknowledge"
                })
                .count(),
            1
        );
    }

    #[test]
    fn tuning_override_renders_both_states_without_changing_the_saved_tuning() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        let document = editor.document.as_ref().unwrap();
        let before = document.as_bytes().to_vec();
        let undo = document.can_undo();

        fn count(shape: &egui::Shape, label: &str) -> usize {
            match shape {
                egui::Shape::Text(text) => usize::from(text.galley.text() == label),
                egui::Shape::Vec(shapes) => shapes.iter().map(|shape| count(shape, label)).sum(),
                _ => 0,
            }
        }

        for (enabled, expected) in [
            (true, "Guitar: alternate tuning on"),
            (false, "Guitar: alternate tuning off"),
        ] {
            editor
                .follow
                .snapshot
                .receive(FollowUpdate::TuningOverride(enabled), Instant::now());
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| editor.test_fretboard(ui, true));
            });
            assert_eq!(
                output
                    .shapes
                    .iter()
                    .map(|item| count(&item.shape, expected))
                    .sum::<usize>(),
                1,
            );
            let document = editor.document.as_ref().unwrap();
            assert_eq!(document.as_bytes(), before);
            assert_eq!(document.can_undo(), undo);
        }

        editor.follow.stop();
        assert_eq!(editor.follow.tuning_label(), None);
    }
}
