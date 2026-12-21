//! One retained PODxt session on the shared ordered receiver.

use super::{Failure, State, Trace};
use crate::{
    attachment_key::AttachmentKey,
    hardware_gates::{Gate, PodxtEditorWrite, run_if_unlocked},
    podxt_ordered::{
        AfterExchange, ChannelGeneration, RetainedCompletion, RetainedLifecycle, StandaloneIngress,
    },
};
use line6_devices::{
    family::podxt::EditorBuffer,
    session::{Link, Session},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

/// Release the retained route before one-shot work, then verify a new route.
pub(in crate::cli_device) fn handoff<C, R, T, E>(
    context: &mut C,
    release: impl FnOnce() -> Result<(), E>,
    operation: impl FnOnce(&mut C) -> R,
    reattach: impl FnOnce(&mut C) -> Result<T, E>,
) -> Result<(R, Result<T, E>), E> {
    release()?;
    let result = operation(context);
    let next = reattach(context);
    Ok((result, next))
}

/// The current playing buffer and the sole ordered route for one Live session.
#[derive(Clone)]
pub(in crate::cli_device) struct LiveHandle {
    pub initial: EditorBuffer,
    pub generation: Option<ChannelGeneration>,
    ingress: Arc<StandaloneIngress>,
    attachment: AttachmentKey,
    trace: Trace,
}

pub(in crate::cli_device) enum FollowUpdate {
    Read(line6_devices::family::podxt::ReadUpdate),
    Saved(Option<crate::podxt_save_state::FreshSavedSlot<StandaloneIngress>>),
}

pub(in crate::cli_device) struct FollowTicket {
    ticket: RetainedCompletion<FollowUpdate>,
    notices: Arc<
        std::sync::Mutex<
            std::collections::VecDeque<(
                std::time::Instant,
                line6_devices::family::podxt::FollowNotice,
            )>,
        >,
    >,
}

impl FollowTicket {
    pub fn try_result(&self) -> Result<Option<Result<FollowUpdate, String>>, mpsc::TryRecvError> {
        self.ticket.try_result()
    }
    pub fn take_notices(
        &self,
    ) -> std::collections::VecDeque<(
        std::time::Instant,
        line6_devices::family::podxt::FollowNotice,
    )> {
        std::mem::take(&mut *self.notices.lock().expect("PODxt Follow notices"))
    }
}

impl LiveHandle {
    /// Use the same gated notification read and save-window proof as GUI Follow.
    pub fn start_follow(
        &self,
        request: line6_devices::family::podxt::FollowRead,
        trace: Trace,
        stop: Arc<AtomicBool>,
    ) -> Result<FollowTicket, Failure> {
        use crate::{
            device_stream::PodxtEditorReadPolicy,
            podxt_live_actions::{NOTIFICATION_READS_APPROVED, notification_request},
            podxt_save_state::FreshSavedSlot,
        };
        use line6_devices::family::podxt::{FollowNotice, FollowRead, ReadCommand, ReadUpdate};
        let ingress = Arc::clone(&self.ingress);
        let notices = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
        let captured = Arc::clone(&notices);
        let ticket = self
            .ingress
            .ordered
            .submit_retained_nonblocking(
                &self.attachment,
                PodxtEditorReadPolicy(ReadCommand::Follow),
                Some(trace),
                move |session, saves| {
                    let refresh = match request {
                        FollowRead::Saved(slot) => {
                            Some(saves.begin_saved_slot_refresh(slot).ok_or(
                                "The PODxt save receiver lost coverage before the slot read.",
                            )?)
                        }
                        FollowRead::MergeCurrent => None,
                    };
                    let update = notification_request(
                        NOTIFICATION_READS_APPROVED,
                        session,
                        request,
                        &stop,
                        &ingress.pending_reply,
                        |notice| {
                            if !matches!(notice, FollowNotice::Save(_)) {
                                captured
                                    .lock()
                                    .expect("PODxt Follow notices")
                                    .push_back((std::time::Instant::now(), notice));
                            }
                        },
                    )?;
                    Ok(match (refresh, update) {
                        (Some(refresh), ReadUpdate::Stored(stored)) => {
                            let saved = FreshSavedSlot::reconcile(&*ingress, refresh, stored);
                            AfterExchange::RetainLibrary(FollowUpdate::Saved(saved))
                        }
                        (_, update) => AfterExchange::Retain(FollowUpdate::Read(update)),
                    })
                },
            )
            .ok_or_else(|| Failure::refused("The PODxt Follow receiver became unavailable."))?;
        Ok(FollowTicket { ticket, notices })
    }

    pub fn current_saved(
        &self,
        saved: crate::podxt_save_state::FreshSavedSlot<StandaloneIngress>,
    ) -> Option<line6_devices::family::podxt::StoredTone> {
        saved.into_current(&self.ingress)
    }

    pub fn take_follow(
        &self,
    ) -> std::collections::VecDeque<(
        std::time::Instant,
        line6_devices::family::podxt::FollowNotice,
    )> {
        self.ingress.take_follow()
    }

    pub fn follows_stream(&self) -> bool {
        self.ingress.follows_stream()
    }

    pub fn with_trace(&self, trace: Trace) -> Self {
        let mut handle = self.clone();
        handle.trace = trace;
        handle
    }

    pub fn binding(&self) -> Option<ChannelGeneration> {
        self.generation
            .as_ref()
            .filter(|generation| {
                self.ingress
                    .ordered
                    .channel_generation(&self.attachment)
                    .as_ref()
                    == Some(*generation)
            })
            .cloned()
    }

    pub fn current_generation(&self) -> Option<ChannelGeneration> {
        self.ingress.ordered.channel_generation(&self.attachment)
    }

    pub fn mark_pending_reply(&self) {
        self.ingress.pending_reply.store(true, Ordering::Release);
    }
    /// Start an edit without blocking the input loop while the receiver sends it.
    pub fn start<T: Send + 'static>(
        &self,
        generation: ChannelGeneration,
        run: impl FnOnce(&mut Session<'_, &mut dyn Link>) -> Result<T, String> + Send + 'static,
    ) -> Result<LiveTicket<T>, Failure> {
        PodxtEditorWrite::run(|| {
            let ingress = Arc::clone(&self.ingress);
            let ticket = self
                .ingress
                .ordered
                .submit_guarded_retained(
                    generation.clone(),
                    PodxtEditorWrite,
                    Some(self.trace.clone()),
                    move |session, _| {
                        run_if_unlocked(Gate::OsDiscovery, || {
                            run_if_unlocked(Gate::CurrentSettingsRead, || {
                                if ingress.pending_reply.load(Ordering::Acquire) {
                                    return Err("An earlier PODxt reply may still be pending. Reconnect the PODxt Live.".into());
                                }
                                run(session).map(AfterExchange::Retain)
                            })
                        })
                    },
                )
                .ok_or_else(|| "The retained PODxt receiver is unavailable.".to_string())?;
            Ok(LiveTicket {
                ticket,
                generation,
                ingress: Arc::clone(&self.ingress),
                attachment: self.attachment.clone(),
            })
        })
        .map_err(|detail| Failure {
            state: State::Incomplete,
            detail,
        })
    }

    /// Submit a direct edit only against the generation of its observed buffer.
    #[cfg(test)]
    pub fn submit<T: Send + 'static>(
        &self,
        generation: ChannelGeneration,
        run: impl FnOnce(&mut Session<'_, &mut dyn Link>) -> Result<T, String> + Send + 'static,
    ) -> Result<T, Failure> {
        let ticket = self.start(generation, run)?;
        loop {
            if let Some(result) = ticket.poll() {
                return result;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Run an owned request on the retained receiver under its operation policy.
    pub fn submit_owned<T: Send + 'static>(
        &self,
        policy: impl line6_devices::gate::GatePolicy + Send + 'static,
        run: impl FnOnce(&mut Session<'_, &mut dyn Link>, &AtomicBool) -> Result<T, String>
        + Send
        + 'static,
    ) -> Result<T, Failure> {
        let ingress = Arc::clone(&self.ingress);
        let ticket = self.ingress.ordered.submit_retained_nonblocking(
            &self.attachment, policy, Some(self.trace.clone()), move |session, _| {
                run_if_unlocked(Gate::OsDiscovery, || {
                    run_if_unlocked(Gate::CurrentSettingsRead, || {
                        if ingress.pending_reply.load(Ordering::Acquire) {
                            return Err("An earlier PODxt reply may still be pending. Reconnect the PODxt Live.".into());
                        }
                        run(session, &ingress.pending_reply).map(AfterExchange::Retain)
                    })
                })
            },
        ).ok_or_else(|| Failure::refused("The retained PODxt receiver is unavailable."))?;
        loop {
            match ticket.try_result() {
                Err(mpsc::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(10)),
                Err(mpsc::TryRecvError::Disconnected) | Ok(None) => {
                    return Err(Failure {
                        state: State::Incomplete,
                        detail: "The retained PODxt receiver stopped before completion.".into(),
                    });
                }
                Ok(Some(result)) => {
                    return result.map_err(|detail| Failure {
                        state: State::Incomplete,
                        detail,
                    });
                }
            }
        }
    }

    /// The GUI's synchronous path when the initial buffer has stale provenance.
    pub fn submit_synchronous<T: Send + 'static>(
        &self,
        run: impl FnOnce(&mut Session<'_, &mut dyn Link>) -> Result<T, String> + Send + 'static,
    ) -> Result<T, Failure> {
        PodxtEditorWrite::run(|| {
            let ingress = Arc::clone(&self.ingress);
            let ticket = self.ingress
                .ordered
                .submit_retained_nonblocking(
                    &self.attachment,
                    PodxtEditorWrite,
                    Some(self.trace.clone()),
                    move |session, _| {
                        run_if_unlocked(Gate::OsDiscovery, || {
                            run_if_unlocked(Gate::CurrentSettingsRead, || {
                                if ingress.pending_reply.load(Ordering::Acquire) {
                                    return Err("An earlier PODxt reply may still be pending. Reconnect the PODxt Live.".into());
                                }
                                run(session).map(AfterExchange::Retain)
                            })
                        })
                    },
                )
                .ok_or_else(|| "The retained PODxt receiver is unavailable.".to_string())?;
            loop {
                match ticket.try_result() {
                    Err(mpsc::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(10)),
                    Err(mpsc::TryRecvError::Disconnected) | Ok(None) => return Err("The retained PODxt receiver stopped before completion.".into()),
                    Ok(Some(result)) => return result,
                }
            }
        })
        .map_err(|detail| Failure {
            state: State::Incomplete,
            detail,
        })
    }
}

pub(in crate::cli_device) struct LiveTicket<T> {
    ticket: RetainedCompletion<T>,
    generation: ChannelGeneration,
    ingress: Arc<StandaloneIngress>,
    attachment: AttachmentKey,
}

impl<T> LiveTicket<T> {
    pub fn poll(&self) -> Option<Result<T, Failure>> {
        let result = match self.ticket.try_result() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) | Ok(None) => {
                Err("The retained PODxt receiver stopped before completion.".to_string())
            }
            Ok(Some(result)) => result.and_then(|value| {
                if self
                    .ingress
                    .ordered
                    .channel_generation(&self.attachment)
                    .as_ref()
                    == Some(&self.generation)
                {
                    Ok(value)
                } else {
                    Err("The PODxt channel or attachment changed before completion.".into())
                }
            }),
        };
        Some(result.map_err(|detail| Failure {
            state: State::Incomplete,
            detail,
        }))
    }
}

/// Own the lease and receiver on a worker until the CLI leaves Live mode.
#[cfg(not(test))]
pub(in crate::cli_device) struct NativeLiveManager {
    pub handle: LiveHandle,
    pub location: super::Location,
    stop: mpsc::Sender<()>,
    worker: Option<std::thread::JoinHandle<Result<(), Failure>>>,
}

#[cfg(not(test))]
impl NativeLiveManager {
    pub fn open(unit: Option<&str>, trace: &Trace) -> Result<Self, Failure> {
        let unit = unit.map(str::to_owned);
        let trace = trace.clone();
        let (ready, receive) = mpsc::sync_channel(1);
        let (stop, stopped) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            super::podxt_session::with_live_session(
                unit.as_deref(),
                &trace,
                crate::cli_device::system_inventory,
                &crate::cli_device::native::Native,
                |handle, location| {
                    ready
                        .send((handle.clone(), location))
                        .map_err(|_| Failure::refused("The Live caller stopped."))?;
                    let _ = stopped.recv();
                    Ok(())
                },
            )
        });
        match receive.recv() {
            Ok((handle, location)) => Ok(Self {
                handle,
                location,
                stop,
                worker: Some(worker),
            }),
            Err(_) => match worker.join() {
                Ok(Err(error)) => Err(error),
                _ => Err(Failure::refused(
                    "The retained PODxt session could not start.",
                )),
            },
        }
    }

    pub fn close(mut self) -> Result<(), Failure> {
        let _ = self.stop.send(());
        self.worker
            .take()
            .expect("Live worker exists")
            .join()
            .unwrap_or_else(|_| {
                Err(Failure {
                    state: State::Incomplete,
                    detail: "The retained PODxt session worker panicked.".into(),
                })
            })
    }
}

#[cfg(not(test))]
impl Drop for NativeLiveManager {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
struct StopOnDrop<'a>(&'a AtomicBool);
impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Hold a caller-owned native link and its lease through the entire callback.
#[cfg(any(test, target_os = "linux"))]
pub(in crate::cli_device) fn with_owned_link<L, T>(
    attachment: AttachmentKey,
    link: L,
    trace: &Trace,
    stopped: impl Fn() -> bool + Sync,
    revalidate: impl Fn() -> Result<(), String> + Send,
    finish: impl FnOnce(L) -> Result<(), String> + Send,
    session: impl FnOnce(&LiveHandle) -> Result<T, Failure>,
) -> Result<T, Failure>
where
    L: Link + Send,
{
    with_link_factory(
        attachment,
        move || Ok(link),
        trace,
        stopped,
        revalidate,
        finish,
        session,
    )
}

/// Open a native link on the receiver worker, preserving non-Send transfer ownership.
#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(in crate::cli_device) fn with_link_factory<L, T>(
    attachment: AttachmentKey,
    open: impl FnOnce() -> Result<L, Failure> + Send,
    trace: &Trace,
    stopped: impl Fn() -> bool + Sync,
    revalidate: impl Fn() -> Result<(), String> + Send,
    finish: impl FnOnce(L) -> Result<(), String> + Send,
    session: impl FnOnce(&LiveHandle) -> Result<T, Failure>,
) -> Result<T, Failure>
where
    L: Link,
{
    let ingress = Arc::new(StandaloneIngress::new(trace.clone()));
    let stop = AtomicBool::new(false);
    let cleanup_failed = AtomicBool::new(false);
    let (ready, initial) = mpsc::sync_channel(1);
    std::thread::scope(|scope| {
        let worker_ingress = Arc::clone(&ingress);
        let worker_attachment = attachment.clone();
        let stop_ref = &stop;
        let cleanup_ref = &cleanup_failed;
        let stopped_ref = &stopped;
        let worker = scope.spawn(move || {
            let link = match open() {
                Ok(link) => link,
                Err(error) => {
                    cleanup_ref.store(error.state == State::CleanupFailed, Ordering::Release);
                    return Err(error.detail);
                }
            };
            worker_ingress.run_verified_live(
                &worker_attachment,
                link,
                RetainedLifecycle {
                    cancelled: || stop_ref.load(Ordering::Acquire) || stopped_ref(),
                    yield_requested: || false,
                    revalidate,
                    finish: |link| {
                        let result = finish(link);
                        cleanup_ref.store(result.is_err(), Ordering::Release);
                        result
                    },
                },
                |buffer, generation| {
                    ready
                        .send((buffer, generation))
                        .map_err(|_| "The Live caller stopped before the initial read.".to_string())
                },
            )
        });
        let stop_on_drop = StopOnDrop(&stop);
        let result = match initial.recv() {
            Ok((initial, generation)) => session(&LiveHandle {
                initial,
                generation,
                ingress: Arc::clone(&ingress),
                attachment: attachment.clone(),
                trace: trace.clone(),
            }),
            Err(_) => Err(Failure::refused(
                "The retained PODxt session could not start.",
            )),
        };
        drop(stop_on_drop);
        let outcome = worker
            .join()
            .unwrap_or_else(|_| Err("The retained PODxt worker panicked.".into()));
        match (result, outcome) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), Ok(())) => Err(error),
            (prior, Err(detail)) => Err(Failure {
                state: if cleanup_failed.load(Ordering::Acquire) {
                    State::CleanupFailed
                } else {
                    State::Incomplete
                },
                detail: match prior {
                    Ok(_) => detail,
                    Err(error) => format!("{} {detail}", error.detail),
                },
            }),
        }
    })
}
