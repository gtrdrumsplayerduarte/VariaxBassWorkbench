//! Serialize interface 1 work under the exact ordered receiver's rig lease.
use super::{AttachmentKey, DeviceKey, notice::Notice};
use line6_devices::device_lock::DeviceLock;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};
use variax_workbench::session_log::{
    ConnectionOutcome, ConnectionReason, ConnectionRoute, ConnectionStage, Endpoint,
    Operation as TraceOperation, RouteResource, RouteUse, TimedCheckOutcome, TimedCheckPurpose,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::editor) enum Operation {
    Identity,
    TimedCheck(TimedCheckPurpose),
    Follow,
    Sweep,
    Foreground,
}

impl Operation {
    fn is_identity(self) -> bool {
        matches!(self, Self::Identity | Self::TimedCheck(_))
    }

    fn record_skip(self, trace: &TraceOperation, route: ConnectionRoute, reason: ConnectionReason) {
        if let Self::TimedCheck(purpose) = self {
            trace.timed_check(route, purpose, TimedCheckOutcome::Skipped { reason }, None);
        }
    }
}

/// An operation reports checked-release failure separately from its result.
pub(in crate::editor) struct Completed<T> {
    pub result: T,
    pub cleanup_failed: bool,
    pub retired_diagnostic: bool,
}

struct Publication {
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    cleanup_failed: bool,
    retired_diagnostic: bool,
    send: Box<dyn FnOnce()>,
}

type Run = Box<dyn FnOnce(&DeviceLock, &AtomicBool, &dyn Fn() -> bool) -> Publication + Send>;

struct Job {
    operation: Operation,
    trace: Option<TraceOperation>,
    queued_at: Instant,
    guitar: Option<DeviceKey>,
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    stop: Arc<AtomicBool>,
    run: Run,
}

impl Job {
    fn cancel_wait(&self, route: ConnectionRoute, reason: ConnectionReason) {
        if let Some(trace) = &self.trace {
            trace.route_use(
                route,
                RouteResource::NativeLink,
                RouteUse::not_acquired(reason, self.queued_at.elapsed()),
                None,
            );
            self.operation.record_skip(trace, route, reason);
        }
    }
}

struct Active {
    operation: Operation,
    trace: Option<TraceOperation>,
    guitar: Option<DeviceKey>,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
    parent: Option<AttachmentKey>,
    last_parent: Option<AttachmentKey>,
    parent_released: bool,
    guitar: Option<DeviceKey>,
    watch_guitar: Option<DeviceKey>,
    monitor_active: bool,
    monitor_waiting_identity: bool,
    monitor_notices: VecDeque<Notice>,
    invalidated: Option<DeviceKey>,
    waiting_for_identity: Option<DeviceKey>,
    stopping: bool,
    failed: bool,
    active: Option<Active>,
    interrupted_follow: Option<(DeviceKey, TraceOperation)>,
    last_guitar_release: Option<Instant>,
    last_foreground_release: Option<Instant>,
    queue: VecDeque<Job>,
}

impl State {
    fn sweep_pending(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|job| job.operation == Operation::Sweep)
            || self
                .queue
                .iter()
                .any(|job| job.operation == Operation::Sweep)
    }
}

#[derive(Debug, Default)]
pub(in crate::editor) struct Dispatch {
    state: Mutex<State>,
    changed: Condvar,
    presence_gate: Mutex<Option<Arc<RwLock<()>>>>,
    #[cfg(test)]
    fixture_input: Mutex<VecDeque<Vec<u8>>>,
    #[cfg(test)]
    fixture_output: Mutex<Vec<Vec<u8>>>,
    #[cfg(all(test, feature = "usb", target_os = "linux"))]
    fixture_edit_pause: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    #[cfg(test)]
    fixture_sweep_misses: Mutex<usize>,
    #[cfg(test)]
    fixture_sweeps: Mutex<Vec<(usize, usize, usize)>>,
    #[cfg(test)]
    fixture_follow_partial: AtomicBool,
    #[cfg(test)]
    fixture_drop_next_follow_reply: AtomicBool,
    #[cfg(test)]
    fixture_follow_silent: AtomicBool,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VariaxCompanion")
            .field("parent", &self.parent)
            .field("guitar", &self.guitar)
            .field("failed", &self.failed)
            .finish_non_exhaustive()
    }
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
impl Dispatch {
    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    fn record_monitor_notice(state: &mut State, notice: Notice) {
        if notice == Notice::Connected {
            state.monitor_waiting_identity = true;
            if state.guitar.is_some() {
                state.waiting_for_identity = state.guitar.clone();
                Self::replace_guitar(state, None);
            }
        } else if notice == Notice::Disconnected {
            Self::invalidate_guitar(state);
            Self::cancel_identity_inner(state);
        }
        state.monitor_notices.push_back(notice);
    }

    fn bind_watch_to_parent(state: &mut State, parent: &AttachmentKey) {
        if state
            .watch_guitar
            .as_ref()
            .is_some_and(|key| key.attachment != *parent)
        {
            state.watch_guitar = None;
        }
        if state.watch_guitar.is_none() {
            state.watch_guitar = state
                .guitar
                .as_ref()
                .filter(|key| key.attachment == *parent)
                .cloned();
        }
    }
    pub(super) fn set_presence_gate(&self, gate: Arc<RwLock<()>>) {
        *self.presence_gate.lock().expect("Variax presence gate") = Some(gate);
    }

    pub(in crate::editor) fn presence_edit_quiet(&self) -> bool {
        self.state
            .lock()
            .expect("Variax companion")
            .last_foreground_release
            .is_some_and(|at| {
                at.elapsed() < line6_devices::family::variax::FOLLOW_EDIT_QUIET_INTERVAL
            })
    }

    pub(in crate::editor) fn presence_gate(&self) -> Option<Arc<RwLock<()>>> {
        self.presence_gate
            .lock()
            .expect("Variax presence gate")
            .clone()
    }
    /// Register only the detector's current, verified linked generation.
    pub(super) fn register(&self, guitar: Option<DeviceKey>) {
        let mut state = self.state.lock().expect("Variax companion");
        if state.guitar == guitar
            || guitar.is_some()
                && (state.invalidated == guitar || state.waiting_for_identity == guitar)
        {
            return;
        }
        if let Some(key) = &guitar {
            state.watch_guitar = Some(key.clone());
            state.monitor_waiting_identity = false;
        }
        Self::replace_guitar(&mut state, guitar);
        self.changed.notify_all();
    }

    fn replace_guitar(state: &mut State, guitar: Option<DeviceKey>) {
        let route = state.parent.as_ref().map(Self::route);
        if let Some(key) = &guitar
            && state
                .interrupted_follow
                .as_ref()
                .is_some_and(|(previous, _)| previous != key)
        {
            state.interrupted_follow = None;
        }
        state.guitar = guitar.clone();
        state.queue.retain(|job| {
            let current = job.guitar.is_none() || job.guitar == guitar;
            if !current && let Some(route) = route {
                job.cancel_wait(route, ConnectionReason::VerificationLost);
            }
            current
        });
        if let Some(active) = &state.active
            && active.guitar.is_some()
            && active.guitar != guitar
        {
            active.stop.store(true, Ordering::Release);
        }
    }

    /// A missing reply temporarily closes this generation. Inventory
    /// snapshots cannot reopen it before checked identity succeeds.
    pub(super) fn withhold_guitar_verification(&self) {
        let mut state = self.state.lock().expect("Variax companion");
        if state.guitar.is_some() {
            state.waiting_for_identity = state.guitar.clone();
            Self::replace_guitar(&mut state, None);
            self.changed.notify_all();
        }
    }

    pub(super) fn accept_guitar_revalidation(&self) {
        self.state
            .lock()
            .expect("Variax companion")
            .waiting_for_identity = None;
    }

    fn invalidate_guitar(state: &mut State) {
        if let Some(key) = state
            .guitar
            .clone()
            .or_else(|| state.waiting_for_identity.take())
        {
            state.invalidated = Some(key);
            Self::replace_guitar(state, None);
        }
    }

    /// Revoke the interface-1 generation before the GUI sees the notice.
    pub(in crate::editor) fn observe_presence(&self, notice: Notice) {
        let mut state = self.state.lock().expect("Variax companion");
        match notice {
            Notice::Disconnected => {
                Self::invalidate_guitar(&mut state);
                Self::cancel_identity_inner(&mut state);
            }
            Notice::Connected if state.guitar.is_none() => Self::cancel_identity_inner(&mut state),
            _ => {}
        }
        self.changed.notify_all();
    }

    pub(super) fn retire_guitar_after_identity(&self) {
        let mut state = self.state.lock().expect("Variax companion");
        Self::invalidate_guitar(&mut state);
    }

    pub(in crate::editor) fn is_current(&self, guitar: &DeviceKey) -> bool {
        let state = self.state.lock().expect("Variax companion");
        !state.failed && state.guitar.as_ref() == Some(guitar)
    }

    pub(super) fn cancel_identity(&self) {
        let mut state = self.state.lock().expect("Variax companion");
        Self::cancel_identity_inner(&mut state);
    }

    fn cancel_identity_inner(state: &mut State) {
        let route = state.parent.as_ref().map(Self::route);
        state.queue.retain(|job| {
            if job.operation.is_identity() {
                if let Some(route) = route {
                    job.cancel_wait(route, ConnectionReason::VerificationLost);
                }
                false
            } else {
                true
            }
        });
        if let Some(active) = &state.active
            && active.operation.is_identity()
        {
            active.stop.store(true, Ordering::Release);
        }
    }

    pub(in crate::editor) fn stop(&self) {
        let mut state = self.state.lock().expect("Variax companion");
        state.stopping = true;
        state.queue.clear();
        if let Some(active) = &state.active {
            active.stop.store(true, Ordering::Release);
        }
        self.changed.notify_all();
    }

    pub(in crate::editor) fn owns(&self, parent: &AttachmentKey) -> bool {
        self.state.lock().expect("Variax companion").parent.as_ref() == Some(parent)
    }

    pub(in crate::editor) fn accepting(&self, guitar: &DeviceKey) -> bool {
        let state = self.state.lock().expect("Variax companion");
        !state.failed
            && !state.stopping
            && state.parent.as_ref() == Some(&guitar.attachment)
            && state.guitar.as_ref() == Some(guitar)
    }

    /// A vacant slot is safe only before ownership starts or after the exact
    /// parent receiver and companion have both completed checked release.
    pub(in crate::editor) fn direct_fallback_safe(&self, guitar: &DeviceKey) -> bool {
        let state = self.state.lock().expect("Variax companion");
        !state.failed
            && state.parent.is_none()
            && state.guitar.as_ref() == Some(guitar)
            && match &state.last_parent {
                None => !state.stopping,
                Some(parent) => parent == &guitar.attachment && state.parent_released,
            }
    }

    pub(super) fn checked_parent_release(
        &self,
        parent: &AttachmentKey,
        result: &Result<(), String>,
    ) {
        let mut state = self.state.lock().expect("Variax companion");
        if state.last_parent.as_ref() == Some(parent) && state.parent.is_none() {
            state.failed |= result.is_err();
            state.parent_released = result.is_ok() && !state.failed;
        }
    }

    pub(super) fn defer_timed_identity(&self) -> bool {
        let state = self.state.lock().expect("Variax companion");
        state.monitor_active
            || state.sweep_pending()
            || state
                .active
                .as_ref()
                .is_some_and(|job| job.operation == Operation::Follow)
    }

    pub(super) fn take_monitor_notices(&self) -> Vec<Notice> {
        self.state
            .lock()
            .expect("Variax companion")
            .monitor_notices
            .drain(..)
            .collect()
    }

    #[cfg(all(
        not(test),
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    fn listen_passively(
        &self,
        parent: &AttachmentKey,
        rig: &DeviceLock,
        cancelled: &dyn Fn() -> bool,
        verified: bool,
        trace: &TraceOperation,
    ) -> Result<Option<Notice>, String> {
        use line6_devices::session::{Link, Quiet, Session};
        use variax_workbench::{
            device_stream::VariaxFollowPolicy,
            hardware_gates::{Gate, run_if_unlocked},
        };
        let Some((path, address)) = parent.usb_location() else {
            return Ok(None);
        };
        let stopping = || {
            let state = self.state.lock().expect("Variax companion");
            cancelled()
                || state.stopping
                || state.parent.as_ref() != Some(parent)
                || !state.queue.is_empty()
        };
        let open = || {
            line6_devices::transport::usb::variax_editor::open_checked(
                rig,
                path,
                address,
                parent.usb_registry_id(),
                || {
                    if stopping() {
                        Err("Passive Variax listener cancelled.".into())
                    } else {
                        Ok(())
                    }
                },
            )
        };
        let opened = run_if_unlocked(Gate::OsDiscovery, || {
            run_if_unlocked(Gate::IdentityRequest, || {
                run_if_unlocked(Gate::CurrentSettingsRead, || Ok(open()))
            })
        });
        let mut link = match opened {
            Ok(Ok(link)) => link,
            Ok(Err(error)) if !error.cleanup_uncertain => {
                std::thread::sleep(Duration::from_millis(250));
                return Ok(None);
            }
            Ok(Err(error)) => return Err(error.message),
            _ => {
                std::thread::sleep(Duration::from_millis(250));
                return Ok(None);
            }
        };
        let result = (|| {
            link.arm_passive_variax_input()?;
            let mut quiet = Quiet;
            let mut session =
                Session::new(&mut link as &mut dyn Link, &VariaxFollowPolicy, &mut quiet);
            session.log_packets = false;
            self.pump_passive(&mut session, &stopping, verified, trace)
        })();
        let release = link.finish();
        match (result, release) {
            (Ok(notice), Ok(())) => Ok(notice),
            (Err(_), Ok(())) if stopping() => Ok(None),
            (Err(_), Ok(())) => {
                std::thread::sleep(Duration::from_millis(250));
                Ok(Some(Notice::Disconnected))
            }
            (Ok(_), Err(error)) => Err(error),
            (Err(error), Err(release)) => Err(format!("{error} {release}")),
        }
    }

    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    fn pump_passive<L: line6_devices::session::Link>(
        &self,
        session: &mut line6_devices::session::Session<L>,
        stopping: &dyn Fn() -> bool,
        mut verified: bool,
        trace: &TraceOperation,
    ) -> Result<Option<Notice>, String> {
        use line6_devices::family::variax::{self, FollowUpdate};
        let mut next = session.link.elapsed() + variax::FOLLOW_PRESENCE_INTERVAL;
        let mut reported = false;
        let mut presence_log = variax_workbench::session_log::PresenceLogger::default();
        while !stopping() {
            if verified && session.link.elapsed() >= next {
                let gate = self.presence_gate();
                let guard = gate.as_ref().map(|gate| gate.try_read());
                if !matches!(guard, Some(Err(_))) && !self.presence_edit_quiet() {
                    let mut disconnected = false;
                    let mut reconnected = false;
                    let now = session.link.elapsed();
                    let route = session.link.route_class().into();
                    let present = presence_log.check(trace, route, now, stopping, || {
                        variax::check_follow_presence(
                            session,
                            stopping,
                            |update| {
                                disconnected |= update == FollowUpdate::Disconnected;
                                reconnected |= update == FollowUpdate::Connected;
                            },
                            &mut reported,
                        )
                    })?;
                    if reconnected && !stopping() {
                        return Ok(Some(Notice::Connected));
                    }
                    if !present && !stopping() && disconnected {
                        verified = false;
                        Self::record_monitor_notice(
                            &mut self.state.lock().expect("Variax companion"),
                            Notice::Disconnected,
                        );
                    }
                }
                next = session.link.elapsed() + variax::FOLLOW_PRESENCE_INTERVAL;
            }
            for event in session
                .poll(Duration::from_millis(8))?
                .into_iter()
                .flatten()
            {
                if matches!(
                    variax::decode_follow_event(&event),
                    Some(FollowUpdate::Disconnected)
                ) {
                    if verified {
                        verified = false;
                        Self::record_monitor_notice(
                            &mut self.state.lock().expect("Variax companion"),
                            Notice::Disconnected,
                        );
                    }
                } else if variax::reconnect_presence_hint(&event) {
                    return Ok(Some(Notice::Connected));
                }
            }
        }
        Ok(None)
    }

    fn route(parent: &AttachmentKey) -> ConnectionRoute {
        super::diagnostics::route(parent, Endpoint::Variax)
    }

    pub(in crate::editor) fn record_checked_follow(&self, key: &DeviceKey, trace: &TraceOperation) {
        let mut state = self.state.lock().expect("Variax companion");
        if state.guitar.as_ref() == Some(key)
            && state
                .interrupted_follow
                .as_ref()
                .is_some_and(|(previous, _)| previous == key)
        {
            let (_, interrupted) = state
                .interrupted_follow
                .take()
                .expect("matching interruption");
            trace.connection_recovered(
                Self::route(&key.attachment),
                ConnectionStage::Follow,
                &interrupted,
            );
        }
    }

    /// None means no operation was accepted. A disconnected reply means an
    /// accepted request was revoked before starting and must not be replayed.
    pub(in crate::editor) fn submit<T: Send + 'static>(
        &self,
        parent: &AttachmentKey,
        guitar: Option<&DeviceKey>,
        operation: Operation,
        stop: Arc<AtomicBool>,
        trace: Option<TraceOperation>,
        run: impl FnOnce(&DeviceLock, &AtomicBool, &dyn Fn() -> bool) -> Completed<T> + Send + 'static,
    ) -> Result<Option<Receiver<T>>, String> {
        let mut state = self.state.lock().expect("Variax companion");
        let route = Self::route(parent);
        if state.failed {
            return Err("Variax interface release failed. Reconnect PODxt Live USB.".into());
        }
        if state.parent.as_ref() != Some(parent) || state.stopping {
            return Ok(None);
        }
        if let Some(guitar) = guitar
            && (state.guitar.as_ref() != Some(guitar) || &guitar.attachment != parent)
        {
            return Err("The verified guitar attachment changed.".into());
        }
        // Follow checks presence itself. A sweep needs the link until checked release.
        let active = state.active.as_ref();
        if matches!(operation, Operation::TimedCheck(_))
            && (state.sweep_pending()
                || active.is_some_and(|job| job.operation == Operation::Follow))
        {
            return Ok(None);
        }
        // Leave the existing polling interval after a sweep releases so
        // the next Follow admission does not race a due check.
        let holder = active.and_then(|job| job.trace.as_ref());
        let busy = active.is_some() || !state.queue.is_empty();
        let edit_quiet = state.last_foreground_release.is_some_and(|released| {
            released.elapsed() < line6_devices::family::variax::FOLLOW_EDIT_QUIET_INTERVAL
        });
        let unavailable = edit_quiet
            && matches!(
                operation,
                Operation::Follow | Operation::Identity | Operation::TimedCheck(_)
            )
            || matches!(
                operation,
                Operation::Follow | Operation::Identity | Operation::TimedCheck(_)
            ) && (active.is_some_and(|job| job.operation == Operation::Foreground)
                || state
                    .queue
                    .iter()
                    .any(|job| job.operation == Operation::Foreground))
            || matches!(operation, Operation::TimedCheck(_))
                && (busy
                    || state.last_guitar_release.is_some_and(|released| {
                        released.elapsed() < super::LINUX_GUITAR_ABSENT_INTERVAL
                    }))
            || operation == Operation::Identity
                && (active.is_some_and(|job| job.operation != Operation::Follow)
                    || !state.queue.is_empty())
            || active.is_some_and(|job| job.operation == operation)
            || state.queue.iter().any(|job| job.operation == operation);
        if let Some(trace) = &trace {
            if busy || unavailable {
                trace.route_use(
                    route,
                    RouteResource::NativeLink,
                    RouteUse::Waiting {
                        reason: ConnectionReason::RouteBusy,
                    },
                    holder,
                );
            }
            if unavailable {
                trace.route_use(
                    route,
                    RouteResource::NativeLink,
                    RouteUse::not_acquired(ConnectionReason::RouteBusy, Duration::ZERO),
                    holder,
                );
                operation.record_skip(trace, route, ConnectionReason::RouteBusy);
            }
        }
        if unavailable {
            return Ok(None);
        }
        if matches!(
            operation,
            Operation::Follow | Operation::Sweep | Operation::Foreground
        ) {
            // Drop an idle check that has not opened the route. An active
            // check keeps the link until it has finished checked release.
            state.queue.retain(|job| {
                if matches!(job.operation, Operation::TimedCheck(_)) {
                    job.cancel_wait(route, ConnectionReason::RouteBusy);
                    false
                } else {
                    true
                }
            });
        }
        if matches!(operation, Operation::Sweep | Operation::Identity)
            && let Some(active) = &state.active
            && active.operation == Operation::Follow
            && !active.stop.swap(true, Ordering::AcqRel)
            && let (Some(follow), Some(cause), Some(key)) = (&active.trace, &trace, &active.guitar)
        {
            let reason = if operation == Operation::Sweep {
                ConnectionReason::SupersededByDownload
            } else {
                ConnectionReason::SupersededByVerification
            };
            follow.route_use(
                route,
                RouteResource::NativeLink,
                RouteUse::Yielded { reason },
                None,
            );
            follow.connection_caused_by(
                route,
                ConnectionStage::Follow,
                ConnectionOutcome::Interrupted,
                reason,
                cause,
            );
            state.interrupted_follow = Some((key.clone(), follow.clone()));
        }
        let (send, receive) = mpsc::channel();
        let job = Job {
            operation,
            trace,
            queued_at: Instant::now(),
            guitar: guitar.cloned(),
            stop,
            run: Box::new(move |rig, stop, cancelled| {
                let completed = run(rig, stop, cancelled);
                Publication {
                    cleanup_failed: completed.cleanup_failed,
                    retired_diagnostic: completed.retired_diagnostic,
                    send: Box::new(move || {
                        let _ = send.send(completed.result);
                    }),
                }
            }),
        };
        if operation == Operation::Sweep {
            state.queue.push_front(job);
        } else {
            state.queue.push_back(job);
        }
        self.changed.notify_all();
        Ok(Some(receive))
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::editor) fn fixture_has_queued_sweep(&self) -> bool {
        self.state
            .lock()
            .unwrap()
            .queue
            .iter()
            .any(|job| job.operation == Operation::Sweep)
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::editor) fn fixture_miss_sweeps(&self, count: usize) {
        *self.fixture_sweep_misses.lock().unwrap() = count;
    }

    #[cfg(test)]
    pub(in crate::editor) fn fixture_take_sweep_miss(&self) -> bool {
        let mut pending = self.fixture_sweep_misses.lock().unwrap();
        let miss = *pending > 0;
        *pending = pending.saturating_sub(1);
        miss
    }

    #[cfg(test)]
    pub(in crate::editor) fn fixture_finish_sweep(
        &self,
        identities: usize,
        selects: usize,
        banks: usize,
    ) {
        self.fixture_sweeps
            .lock()
            .unwrap()
            .push((identities, selects, banks));
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::editor) fn fixture_sweeps(&self) -> Vec<(usize, usize, usize)> {
        self.fixture_sweeps.lock().unwrap().clone()
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::editor) fn fixture_partial_follow(&self) {
        self.fixture_follow_partial.store(true, Ordering::Release);
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::editor) fn fixture_set_follow_silent(&self, silent: bool) {
        self.fixture_follow_silent.store(silent, Ordering::Release);
    }

    #[cfg(test)]
    pub(in crate::editor) fn fixture_follow_silent(&self) -> bool {
        self.fixture_follow_silent.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(in crate::editor) fn fixture_drop_next_follow_reply(&self) {
        self.fixture_drop_next_follow_reply
            .store(true, Ordering::Release);
    }

    #[cfg(test)]
    pub(in crate::editor) fn fixture_take_dropped_follow_reply(&self) -> bool {
        self.fixture_drop_next_follow_reply
            .swap(false, Ordering::AcqRel)
    }

    #[cfg(test)]
    pub(in crate::editor) fn fixture_take_partial_follow(&self) -> bool {
        self.fixture_follow_partial.swap(false, Ordering::AcqRel)
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::editor) fn fixture_packet(&self, packet: Vec<u8>) {
        self.fixture_input.lock().unwrap().push_back(packet);
    }

    #[cfg(test)]
    pub(in crate::editor) fn fixture_read(&self) -> Option<Vec<u8>> {
        self.fixture_input.lock().unwrap().pop_front()
    }

    #[cfg(test)]
    pub(in crate::editor) fn fixture_write(&self, packet: &[u8]) {
        self.fixture_output.lock().unwrap().push(packet.to_vec());
        #[cfg(all(feature = "usb", target_os = "linux"))]
        if packet.starts_with(&[0xb0, 79])
            && let Some((entered, release)) = self.fixture_edit_pause.lock().unwrap().take()
        {
            entered.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }

    #[cfg(all(test, feature = "usb", target_os = "linux"))]
    pub(in crate::editor) fn fixture_pause_edit(
        &self,
        entered: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
    ) {
        *self.fixture_edit_pause.lock().unwrap() = Some((entered, release));
    }

    #[cfg(test)]
    pub(in crate::editor) fn fixture_writes(&self) -> Vec<Vec<u8>> {
        self.fixture_output.lock().unwrap().clone()
    }

    pub(in crate::editor) fn serve(
        &self,
        parent: &AttachmentKey,
        rig: &DeviceLock,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let mut state = self.state.lock().expect("Variax companion");
        if cancelled() {
            return Ok(());
        }
        if state.failed || state.parent.is_some() {
            return Err("Variax companion is unavailable on this attachment.".into());
        }
        let route = Self::route(parent);
        state.parent = Some(parent.clone());
        state.last_parent = Some(parent.clone());
        Self::bind_watch_to_parent(&mut state, parent);
        state.parent_released = false;
        state.stopping = false;
        self.changed.notify_all();
        while !state.stopping && !cancelled() {
            let Some(job) = state.queue.pop_front() else {
                #[cfg(all(
                    not(test),
                    any(target_os = "linux", target_os = "macos", target_os = "windows")
                ))]
                if state.watch_guitar.is_some() && !state.monitor_waiting_identity {
                    let verified = state.guitar.is_some();
                    state.monitor_active = true;
                    drop(state);
                    let trace = TraceOperation::begin(Endpoint::Variax);
                    let result = trace.observe_device(|| {
                        self.listen_passively(parent, rig, cancelled, verified, &trace)
                    });
                    state = self.state.lock().expect("Variax companion");
                    state.monitor_active = false;
                    match result {
                        Ok(Some(notice)) => Self::record_monitor_notice(&mut state, notice),
                        Ok(None) => {}
                        Err(error) => {
                            state.failed = true;
                            eprintln!("Variax passive listener: {error}");
                            break;
                        }
                    }
                    continue;
                }
                state = self
                    .changed
                    .wait_timeout(state, Duration::from_millis(20))
                    .expect("Variax companion")
                    .0;
                continue;
            };
            if job.stop.load(Ordering::Acquire)
                || job
                    .guitar
                    .as_ref()
                    .is_some_and(|key| state.guitar.as_ref() != Some(key))
            {
                let reason = if job
                    .guitar
                    .as_ref()
                    .is_some_and(|key| state.guitar.as_ref() != Some(key))
                {
                    ConnectionReason::StaleAttempt
                } else {
                    ConnectionReason::NoOffer
                };
                if job.operation.is_identity() {
                    state.monitor_waiting_identity = false;
                }
                job.cancel_wait(route, reason);
                continue;
            }
            state.active = Some(Active {
                operation: job.operation,
                trace: job.trace.clone(),
                guitar: job.guitar.clone(),
                stop: Arc::clone(&job.stop),
            });
            drop(state);
            let should_stop = || job.stop.load(Ordering::Acquire) || cancelled();
            if let Some(trace) = &job.trace {
                trace.route_use(
                    route,
                    RouteResource::NativeLink,
                    RouteUse::acquired(job.queued_at.elapsed()),
                    None,
                );
            }
            let publication = (job.run)(rig, &job.stop, &should_stop);
            if let Some(trace) = &job.trace {
                let release = if publication.cleanup_failed {
                    RouteUse::ReleaseUnverified
                } else {
                    RouteUse::Released
                };
                trace.route_use(route, RouteResource::NativeLink, release, None);
            }
            state = self.state.lock().expect("Variax companion");
            state.active = None;
            if job.operation.is_identity() {
                state.monitor_waiting_identity = false;
            }
            if matches!(
                job.operation,
                Operation::Follow | Operation::Sweep | Operation::Foreground
            ) {
                state.last_guitar_release = Some(Instant::now());
            }
            if job.operation == Operation::Foreground {
                state.last_foreground_release = Some(Instant::now());
            }
            state.failed |= publication.cleanup_failed;

            let still_current = job
                .guitar
                .as_ref()
                .is_none_or(|key| state.guitar.as_ref() == Some(key));
            let current_result = still_current
                && (job.operation == Operation::Follow || !state.stopping && !should_stop());
            if current_result || publication.cleanup_failed || publication.retired_diagnostic {
                // A waiter can submit again only after the previous mode has
                // been retired and any failed cleanup has been latched.
                (publication.send)();
            }
            if state.failed {
                break;
            }
        }
        for job in state.queue.drain(..) {
            job.cancel_wait(route, ConnectionReason::LeaseLost);
        }
        state.parent = None;
        state.monitor_notices.clear();
        state.stopping = true;
        if state.failed {
            Err("Variax interface checked release failed.".into())
        } else {
            Ok(())
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use line6_devices::device_lock::FollowDeviceLock;

    #[test]
    fn passive_listener_detects_loss_then_replug_without_closing_the_link() {
        use line6_devices::{
            gate::{GatePolicy, Operation as GateOperation},
            session::{Link, Path, Quiet, RouteClass, Session},
        };
        struct ReadOnly;
        impl GatePolicy for ReadOnly {
            fn allows(&self, operation: GateOperation) -> bool {
                operation == GateOperation::VariaxIdentity
            }
        }
        struct Wire {
            route: RouteClass,
            elapsed: Duration,
            requests: Vec<Duration>,
            burst: bool,
            reply_first: bool,
            reply: Option<Vec<u8>>,
            burst_at: Duration,
        }
        impl Link for Wire {
            fn path(&self) -> Path {
                Path::VariaxViaPodxt
            }
            fn route_class(&self) -> RouteClass {
                self.route
            }
            fn elapsed(&self) -> Duration {
                self.elapsed
            }
            fn pause(&mut self, duration: Duration) {
                self.elapsed += duration;
            }
            fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
                assert_eq!(bytes, line6_devices::identity::REQUEST);
                self.requests.push(self.elapsed);
                if self.reply_first && self.requests.len() == 1 {
                    self.reply = Some(variax_workbench::identity_stage::guitar_reply());
                }
                Ok(())
            }
            fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
                self.elapsed += wait;
                if let Some(reply) = self.reply.take() {
                    return Ok(Some(reply));
                }
                if self.elapsed >= self.burst_at && !self.burst {
                    self.burst = true;
                    return Ok(Some(vec![0xf0, 0, 1, 12, 7, 4, 0x69, 0xf7]));
                }
                Ok(None)
            }
        }
        for route in [
            RouteClass::LinuxVariaxViaPodxtUsb,
            RouteClass::MacVariaxViaPodxtUsb,
        ] {
            let dispatch = Dispatch::default();
            let mut wire = Wire {
                route,
                elapsed: Duration::ZERO,
                requests: Vec::new(),
                burst: false,
                reply_first: false,
                reply: None,
                burst_at: Duration::from_millis(1800),
            };
            let mut quiet = Quiet;
            let mut session = Session::new(&mut wire, &ReadOnly, &mut quiet);
            assert_eq!(
                dispatch
                    .pump_passive(
                        &mut session,
                        &|| false,
                        true,
                        &TraceOperation::begin(Endpoint::Variax)
                    )
                    .unwrap(),
                Some(Notice::Connected)
            );
            assert_eq!(dispatch.take_monitor_notices(), [Notice::Disconnected]);
            assert_eq!(wire.requests.len(), 2);
            assert!(wire.requests[0] <= Duration::from_millis(508));
            assert!(wire.requests[1] - wire.requests[0] <= Duration::from_millis(508));
            assert!(wire.elapsed <= Duration::from_millis(1810));

            let dispatch = Dispatch::default();
            let mut wire = Wire {
                route,
                elapsed: Duration::ZERO,
                requests: Vec::new(),
                burst: false,
                reply_first: true,
                reply: None,
                burst_at: Duration::from_millis(2500),
            };
            let mut quiet = Quiet;
            let mut session = Session::new(&mut wire, &ReadOnly, &mut quiet);
            assert_eq!(
                dispatch
                    .pump_passive(
                        &mut session,
                        &|| false,
                        true,
                        &TraceOperation::begin(Endpoint::Variax)
                    )
                    .unwrap(),
                Some(Notice::Connected)
            );
            assert_eq!(dispatch.take_monitor_notices(), [Notice::Disconnected]);
            assert_eq!(
                wire.requests.len(),
                3,
                "one answered, then two silent requests"
            );
            assert!(wire.requests[2] - wire.requests[1] <= Duration::from_millis(508));

            let dispatch = Dispatch::default();
            let gate = Arc::new(RwLock::new(()));
            dispatch.set_presence_gate(Arc::clone(&gate));
            let _host_read = gate.write().unwrap();
            let mut wire = Wire {
                route,
                elapsed: Duration::ZERO,
                requests: Vec::new(),
                burst: false,
                reply_first: false,
                reply: None,
                burst_at: Duration::from_millis(1800),
            };
            let mut quiet = Quiet;
            let mut session = Session::new(&mut wire, &ReadOnly, &mut quiet);
            assert_eq!(
                dispatch
                    .pump_passive(
                        &mut session,
                        &|| false,
                        true,
                        &TraceOperation::begin(Endpoint::Variax)
                    )
                    .unwrap(),
                Some(Notice::Connected)
            );
            assert!(wire.requests.is_empty(), "no timed check during host read");
            assert!(dispatch.take_monitor_notices().is_empty());
        }
    }

    struct StopOnDrop<'a>(&'a Dispatch);

    impl Drop for StopOnDrop<'_> {
        fn drop(&mut self) {
            self.0.stop();
        }
    }

    #[test]
    fn disconnected_watch_survives_parent_handoff_but_not_host_replacement() {
        let parent = AttachmentKey {
            path: "fake-port".into(),
            address: Some(10),
            generation: 1,
            standalone_variax: false,
            registry_id: None,
        };
        let key = DeviceKey {
            attachment: parent.clone(),
            family_id: "variax",
            linked_generation: Some(2),
        };
        let mut state = State {
            guitar: Some(key.clone()),
            ..State::default()
        };
        Dispatch::bind_watch_to_parent(&mut state, &parent);
        state.guitar = None;
        Dispatch::bind_watch_to_parent(&mut state, &parent);
        assert_eq!(state.watch_guitar, Some(key));
        let mut replacement = parent;
        replacement.generation += 1;
        Dispatch::bind_watch_to_parent(&mut state, &replacement);
        assert!(state.watch_guitar.is_none());
    }

    #[test]
    fn replug_hint_immediately_withholds_the_prior_guitar_generation() {
        let key = DeviceKey {
            attachment: AttachmentKey {
                path: "fake-port".into(),
                address: Some(10),
                generation: 1,
                standalone_variax: false,
                registry_id: None,
            },
            family_id: "variax",
            linked_generation: Some(2),
        };
        let mut state = State {
            guitar: Some(key.clone()),
            ..State::default()
        };
        Dispatch::record_monitor_notice(&mut state, Notice::Connected);
        assert!(state.guitar.is_none());
        assert_eq!(state.waiting_for_identity, Some(key));
        assert!(state.monitor_waiting_identity);
        assert_eq!(state.monitor_notices.pop_front(), Some(Notice::Connected));
    }

    #[test]
    fn passive_disconnect_immediately_revokes_the_old_guitar_generation() {
        let key = DeviceKey {
            attachment: AttachmentKey {
                path: "fake-port".into(),
                address: Some(10),
                generation: 1,
                standalone_variax: false,
                registry_id: None,
            },
            family_id: "variax",
            linked_generation: Some(2),
        };
        let mut state = State {
            guitar: Some(key.clone()),
            watch_guitar: Some(key.clone()),
            ..State::default()
        };
        Dispatch::record_monitor_notice(&mut state, Notice::Disconnected);
        assert!(state.guitar.is_none());
        assert_eq!(state.invalidated, Some(key.clone()));
        assert_eq!(state.watch_guitar, Some(key));
        assert_eq!(
            state.monitor_notices.pop_front(),
            Some(Notice::Disconnected)
        );
    }

    #[test]
    fn direct_fallback_requires_current_attachment_and_checked_parent_release() {
        let guitar = DeviceKey {
            attachment: AttachmentKey {
                path: "fake-port".into(),
                address: Some(10),
                generation: 1,
                standalone_variax: false,
                registry_id: None,
            },
            family_id: "variax",
            linked_generation: Some(2),
        };
        let companion = Dispatch::default();
        companion.register(Some(guitar.clone()));
        assert!(companion.direct_fallback_safe(&guitar));
        {
            let mut state = companion.state.lock().unwrap();
            state.last_parent = Some(guitar.attachment.clone());
            state.parent = Some(guitar.attachment.clone());
        }
        assert!(!companion.direct_fallback_safe(&guitar));
        companion.stop();
        companion.state.lock().unwrap().parent = None;
        assert!(!companion.direct_fallback_safe(&guitar));
        companion.checked_parent_release(&guitar.attachment, &Ok(()));
        assert!(companion.direct_fallback_safe(&guitar));
        let mut other = guitar.clone();
        other.attachment.generation += 1;
        assert!(!companion.direct_fallback_safe(&other));
        companion.checked_parent_release(&guitar.attachment, &Err("failed".into()));
        companion.checked_parent_release(&guitar.attachment, &Ok(()));
        assert!(!companion.direct_fallback_safe(&guitar));
        companion.observe_presence(Notice::Disconnected);
        assert!(!companion.direct_fallback_safe(&guitar));
    }

    #[test]
    fn inventory_cannot_reopen_a_suspended_key_and_detach_retires_it_permanently() {
        let guitar = DeviceKey {
            attachment: AttachmentKey {
                path: "fake-port".into(),
                address: Some(10),
                generation: 1,
                standalone_variax: false,
                registry_id: None,
            },
            family_id: "variax",
            linked_generation: Some(2),
        };
        let companion = Dispatch::default();
        companion.register(Some(guitar.clone()));
        companion.withhold_guitar_verification();
        companion.register(Some(guitar.clone()));
        assert!(!companion.is_current(&guitar));
        companion.accept_guitar_revalidation();
        companion.register(Some(guitar.clone()));
        assert!(companion.is_current(&guitar));
        companion.withhold_guitar_verification();
        companion.observe_presence(Notice::Disconnected);
        companion.accept_guitar_revalidation();
        companion.register(Some(guitar.clone()));
        assert!(!companion.is_current(&guitar));
    }

    #[test]
    fn companion_serializes_modes_and_rejects_revoked_generations_and_failed_release() {
        const CHILD: &str = "VARIAX_TEST_COMPANION_CHILD";
        const WAIT: Duration = Duration::from_secs(5);
        if std::env::var_os(CHILD).is_none() {
            let runtime = tempfile::tempdir().unwrap();
            let (_, module) = module_path!().split_once("::").unwrap();
            let exact = format!(
                "{module}::companion_serializes_modes_and_rejects_revoked_generations_and_failed_release"
            );
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &exact])
                .env(CHILD, runtime.path())
                .env("XDG_RUNTIME_DIR", runtime.path())
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
            return;
        }
        assert_eq!(std::env::var_os(CHILD), std::env::var_os("XDG_RUNTIME_DIR"));

        use variax_workbench::session_log::{SessionLog, Severity};

        let dir = tempfile::tempdir().unwrap();
        let (log, guard) =
            SessionLog::open_lossless_for_test(Some(dir.path().into()), Severity::Trace);
        let follow_trace = TraceOperation::with_log(&log, Endpoint::Variax);
        let identity_trace = TraceOperation::with_log(&log, Endpoint::Variax);
        let recovered_trace = TraceOperation::with_log(&log, Endpoint::Variax);
        let sweep_poll_trace = TraceOperation::with_log(&log, Endpoint::Variax);
        let timed_trace = TraceOperation::with_log(&log, Endpoint::Variax);
        let lease = FollowDeviceLock::acquire_passive().unwrap();
        let parent = AttachmentKey {
            path: "fake-port".into(),
            address: Some(10),
            generation: 1,
            standalone_variax: false,
            registry_id: None,
        };
        let guitar = DeviceKey {
            attachment: parent.clone(),
            family_id: "variax",
            linked_generation: Some(2),
        };
        let companion = Dispatch::default();
        companion.register(Some(guitar.clone()));
        std::thread::scope(|scope| {
            let _stop = StopOnDrop(&companion);
            let runner = scope.spawn(|| companion.serve(&parent, lease.rig(), &|| false));
            let deadline = std::time::Instant::now() + WAIT;
            while !companion.owns(&parent) {
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            let (ready, started) = mpsc::channel();
            let follow_released = Arc::new(AtomicBool::new(false));
            let mark_released = Arc::clone(&follow_released);
            let follow = companion
                .submit(
                    &parent,
                    Some(&guitar),
                    Operation::Follow,
                    Arc::default(),
                    Some(follow_trace.clone()),
                    move |_, _, stop| {
                        ready.send(()).unwrap();
                        while !stop() {
                            std::thread::yield_now();
                        }
                        mark_released.store(true, Ordering::Release);
                        Completed {
                            result: (),
                            cleanup_failed: false,
                            retired_diagnostic: false,
                        }
                    },
                )
                .unwrap()
                .unwrap();
            started.recv_timeout(WAIT).unwrap();

            let defer_timed = || {
                assert!(
                    companion
                        .submit::<()>(
                            &parent,
                            None,
                            Operation::TimedCheck(TimedCheckPurpose::VariaxIdentity),
                            Arc::default(),
                            Some(timed_trace.clone()),
                            |_, _, _| panic!("busy route must not run timed identity"),
                        )
                        .unwrap()
                        .is_none()
                );
            };
            defer_timed();
            assert!(!follow_released.load(Ordering::Acquire));

            let identity_released = Arc::clone(&follow_released);
            let identity = companion
                .submit(
                    &parent,
                    None,
                    Operation::Identity,
                    Arc::default(),
                    Some(identity_trace.clone()),
                    move |_, _, _| {
                        assert!(identity_released.load(Ordering::Acquire));
                        Completed {
                            result: (),
                            cleanup_failed: false,
                            retired_diagnostic: false,
                        }
                    },
                )
                .unwrap()
                .unwrap();
            follow.recv_timeout(WAIT).unwrap();
            identity.recv_timeout(WAIT).unwrap();

            let (opened, started) = mpsc::channel();
            let (finish, finish_requested) = mpsc::channel();
            let sweep = companion
                .submit(
                    &parent,
                    Some(&guitar),
                    Operation::Sweep,
                    Arc::default(),
                    None,
                    move |_, _, _| {
                        assert!(follow_released.load(Ordering::Acquire));
                        opened.send(()).unwrap();
                        finish_requested.recv_timeout(WAIT).unwrap();
                        Completed {
                            result: (),
                            cleanup_failed: false,
                            retired_diagnostic: false,
                        }
                    },
                )
                .unwrap()
                .unwrap();
            started.recv_timeout(WAIT).unwrap();
            assert!(companion.defer_timed_identity());
            // A sweep can start between the scheduler's check and submission.
            assert!(
                companion
                    .submit::<()>(
                        &parent,
                        None,
                        Operation::TimedCheck(TimedCheckPurpose::VariaxIdentity),
                        Arc::default(),
                        Some(sweep_poll_trace.clone()),
                        |_, _, _| panic!("timed identity must wait for the sweep"),
                    )
                    .unwrap()
                    .is_none()
            );
            finish.send(()).unwrap();
            sweep.recv_timeout(WAIT).unwrap();
            defer_timed(); // The sweep just returned the interface.

            let (opened, started) = mpsc::channel();
            let (finish, finish_requested) = mpsc::channel();
            let foreground = companion
                .submit(
                    &parent,
                    Some(&guitar),
                    Operation::Foreground,
                    Arc::default(),
                    None,
                    move |_, _, _| {
                        opened.send(()).unwrap();
                        finish_requested.recv_timeout(WAIT).unwrap();
                        Completed {
                            result: (),
                            cleanup_failed: false,
                            retired_diagnostic: false,
                        }
                    },
                )
                .unwrap()
                .unwrap();
            started.recv_timeout(WAIT).unwrap();
            assert!(
                companion
                    .submit::<()>(
                        &parent,
                        Some(&guitar),
                        Operation::Follow,
                        Arc::default(),
                        None,
                        |_, _, _| panic!("Follow must not queue during a foreground edit"),
                    )
                    .unwrap()
                    .is_none()
            );
            finish.send(()).unwrap();
            foreground.recv_timeout(WAIT).unwrap();
            assert!(companion.presence_edit_quiet());
            assert!(
                companion
                    .submit::<()>(
                        &parent,
                        Some(&guitar),
                        Operation::Follow,
                        Arc::default(),
                        None,
                        |_, _, _| panic!("presence must wait after the foreground edit"),
                    )
                    .unwrap()
                    .is_none()
            );
            companion.state.lock().unwrap().last_foreground_release =
                Some(Instant::now() - line6_devices::family::variax::FOLLOW_EDIT_QUIET_INTERVAL);
            assert!(!companion.presence_edit_quiet());

            companion.record_checked_follow(&guitar, &recovered_trace);

            let (ready, started) = mpsc::channel();
            let retiring = companion
                .submit(
                    &parent,
                    Some(&guitar),
                    Operation::Sweep,
                    Arc::default(),
                    None,
                    move |_, _, stop| {
                        ready.send(()).unwrap();
                        while !stop() {
                            std::thread::yield_now();
                        }
                        Completed {
                            result: "restore diagnostic",
                            cleanup_failed: false,
                            retired_diagnostic: true,
                        }
                    },
                )
                .unwrap()
                .unwrap();
            started.recv_timeout(WAIT).unwrap();
            defer_timed(); // The next sweep has opened but not released it.

            companion.observe_presence(Notice::Disconnected);
            companion.register(Some(guitar.clone()));
            assert_eq!(retiring.recv_timeout(WAIT).unwrap(), "restore diagnostic");
            assert!(!companion.is_current(&guitar));
            assert!(
                companion
                    .submit(
                        &parent,
                        Some(&guitar),
                        Operation::Follow,
                        Arc::default(),
                        None,
                        |_, _, _| -> Completed<()> { panic!("revoked key is inadmissible") }
                    )
                    .is_err()
            );

            let returning = DeviceKey {
                linked_generation: Some(3),
                ..guitar
            };
            companion.register(Some(returning.clone()));
            let failure = companion
                .submit(
                    &parent,
                    Some(&returning),
                    Operation::Sweep,
                    Arc::default(),
                    None,
                    |_, _, _| Completed {
                        result: (),
                        cleanup_failed: true,
                        retired_diagnostic: false,
                    },
                )
                .unwrap()
                .unwrap();
            failure.recv_timeout(WAIT).unwrap();
            assert!(
                companion
                    .submit(
                        &parent,
                        Some(&returning),
                        Operation::Follow,
                        Arc::default(),
                        None,
                        |_, _, _| -> Completed<()> {
                            panic!("failed cleanup quarantines this attachment")
                        }
                    )
                    .is_err()
            );
            assert!(runner.join().unwrap().is_err());
        });

        drop(guard);
        let records: Vec<serde_json::Value> = std::fs::read_to_string(log.status().path.unwrap())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let operation = |trace: &TraceOperation| serde_json::to_value(trace.id()).unwrap();
        assert!(!records.iter().any(|r| {
            r["operation"] == operation(&sweep_poll_trace) && r["reason"] == "route_busy"
        }));
        assert!(records.iter().any(|r| r["category"] == "route_use"
            && r["operation"] == operation(&timed_trace)
            && r["state"] == "not_acquired"));
        assert!(!records.iter().any(|r| r["category"] == "route_use"
            && r["operation"] == operation(&timed_trace)
            && r["holder_operation"] == operation(&follow_trace)));
        assert!(records.iter().any(|r| r["category"] == "timed_check"
            && r["operation"] == operation(&timed_trace)
            && r["outcome"] == "skipped"));
        let interrupted = records
            .iter()
            .position(|r| {
                r["operation"] == operation(&follow_trace)
                    && r["outcome"] == "interrupted"
                    && r["reason"] == "superseded_by_verification"
                    && r["caused_by"] == operation(&identity_trace)
            })
            .unwrap();
        let recovered = records
            .iter()
            .position(|r| {
                r["operation"] == operation(&recovered_trace)
                    && r["outcome"] == "recovered"
                    && r["caused_by"] == operation(&follow_trace)
            })
            .unwrap();
        assert!(interrupted < recovered);
    }
}
