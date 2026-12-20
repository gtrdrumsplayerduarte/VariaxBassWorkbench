//! Reconciliation policy after a verified Variax return.

use super::{EditorDocument, VariaxEditor, diagnostics, egui};
use crate::editor::detection::DeviceKey;
use crate::editor::tabs::ReconnectProgress;
use line6_devices::family::variax::Preset;
use line6_devices::family::variax::editor_library::StartupSelection;
use std::sync::atomic::Ordering;
use std::sync::{Arc, atomic::AtomicBool};
use std::thread::JoinHandle;

struct Snapshot {
    attachment: DeviceKey,
    previous: Option<Preset>,
    editor: Option<(usize, usize)>,
    bytes: Option<Vec<u8>>,
    returned: Option<std::time::Instant>,
}

pub(super) struct Probe {
    key: DeviceKey,
    stop: Arc<AtomicBool>,
    worker: JoinHandle<Result<StartupSelection, String>>,
}

#[cfg_attr(
    not(any(test, target_os = "linux", target_os = "macos", target_os = "windows")),
    allow(dead_code)
)]
struct PendingSend {
    key: DeviceKey,
    dirty: bool,
    outcome: Option<Result<(), String>>,
}

#[derive(Default)]
pub(super) struct State {
    key: Option<DeviceKey>,
    known: Option<Preset>,
    snapshot: Option<Snapshot>,
    probe: Option<Probe>,
    send: Option<PendingSend>,
}

impl State {
    pub(super) fn remember_program(&mut self, program: Option<Preset>) {
        self.known = program;
    }

    pub(super) fn observe(
        &mut self,
        key: Option<DeviceKey>,
        document: Option<&EditorDocument>,
        has_library: bool,
    ) {
        if has_library
            && let Some(previous_key) = self.key.as_ref()
            && self.key != key
            && self.snapshot.is_none()
        {
            self.snapshot = Some(Snapshot {
                attachment: previous_key.clone(),
                previous: self.known,
                editor: document.and_then(EditorDocument::selection),
                bytes: document
                    .and_then(EditorDocument::selected_preset)
                    .map(|model| model.as_bytes().to_vec()),
                returned: None,
            });
        }
        if self.key != key
            && key.is_some()
            && let Some(snapshot) = &mut self.snapshot
        {
            snapshot.returned = Some(std::time::Instant::now());
        }
        if self.key != key
            && let Some(probe) = &self.probe
        {
            probe.stop.store(true, std::sync::atomic::Ordering::Release);
        }
        if self.key != key {
            self.send = None;
        }
        self.key = key;
    }

    pub(super) fn pending(&self) -> bool {
        self.snapshot.is_some() && self.key.is_some()
    }

    pub(super) fn cancel(&mut self) {
        if let Some(probe) = &self.probe {
            probe.stop.store(true, Ordering::Release);
        }
        self.snapshot = None;
        self.send = None;
    }

    pub(super) fn finish_send(&mut self, result: Result<(), String>) {
        if let Some(send) = &mut self.send {
            send.outcome = Some(result);
        }
    }

    #[cfg(test)]
    pub(super) fn inject_result(&mut self, selection: StartupSelection) {
        let key = self.key.clone().expect("verified test attachment");
        self.probe = Some(Probe {
            key,
            stop: Arc::new(AtomicBool::new(false)),
            worker: std::thread::spawn(move || Ok(selection)),
        });
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some(probe) = self.probe.take() {
            probe.stop.store(true, Ordering::Release);
            crate::editor::worker_release::defer(probe.worker);
        }
    }
}

impl VariaxEditor {
    pub(super) fn reconnect_pending(&self) -> bool {
        self.reconnect.pending()
    }

    pub(super) fn reject_guitar_reconnect(&mut self, trace: &diagnostics::Operation) {
        self.reconnect.cancel();
        trace.variax_reconnect(
            variax_workbench::session_log::VariaxReconnectCase::DifferentOrUnconfirmed,
        );
    }

    pub(super) fn fail_guitar_reconnect(&mut self, trace: &diagnostics::Operation) {
        self.reconnect.cancel();
        trace.variax_reconnect(variax_workbench::session_log::VariaxReconnectCase::ProgramUnknown);
    }

    #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
    pub(super) fn poll_same_guitar_reconnect(
        &mut self,
        ctx: &egui::Context,
        trace: &diagnostics::Operation,
    ) -> ReconnectProgress {
        use line6_devices::family::variax::editor_library::identify_reconnected;
        use variax_workbench::session_log::VariaxReconnectCase;
        let Some((previous, current)) = self
            .reconnect
            .snapshot
            .as_ref()
            .zip(self.reconnect.key.as_ref())
        else {
            return ReconnectProgress::Complete;
        };
        // A verified return through a replacement USB attachment restores the
        // current library. The unchanged buffer policy adds no guitar reads;
        // Follow still establishes the returned route's own live proof.
        if previous.attachment.attachment != current.attachment {
            let current = current.clone();
            self.accept_reconnected_library(&current);
            self.reconnect.snapshot = None;
            trace.variax_reconnect(VariaxReconnectCase::Unchanged);
            return ReconnectProgress::Complete;
        }
        if let Some(send) = self.reconnect.send.as_mut() {
            let Some(outcome) = send.outcome.take() else {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return ReconnectProgress::Waiting;
            };
            let key = send.key.clone();
            let dirty = send.dirty;
            self.reconnect.send = None;
            if self.reconnect.key.as_ref() != Some(&key) {
                return ReconnectProgress::Failed(
                    "Guitar disconnected during reconnect send.".into(),
                );
            }
            if let Err(error) = outcome {
                return ReconnectProgress::Failed(error);
            }
            self.accept_reconnected_library(&key);
            trace.variax_reconnect(if dirty {
                VariaxReconnectCase::AppChangedDirty
            } else {
                VariaxReconnectCase::AppChangedClean
            });
            self.reconnect.snapshot = None;
            return ReconnectProgress::Complete;
        }
        if self
            .reconnect
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.returned)
            .is_some_and(|returned| returned.elapsed() >= std::time::Duration::from_secs(60))
        {
            return ReconnectProgress::Failed(
                "Guitar reconnect timed out while waiting for its verified session.".into(),
            );
        }
        if let Some(probe) = &self.reconnect.probe {
            if !probe.worker.is_finished() {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return ReconnectProgress::Waiting;
            }
        } else {
            let Some((attachment, library)) = self.reconnect_source() else {
                let key = self
                    .reconnect
                    .key
                    .clone()
                    .expect("pending reconnect has a key");
                self.accept_reconnected_library(&key);
                self.reconnect.snapshot = None;
                trace.variax_reconnect(VariaxReconnectCase::ProgramUnknown);
                return ReconnectProgress::Complete;
            };
            let Some(held) = self.follow.held(&attachment).filter(|held| held.ready()) else {
                ctx.request_repaint_after(std::time::Duration::from_millis(80));
                return ReconnectProgress::Waiting;
            };
            let stop = Arc::new(AtomicBool::new(false));
            let cancel = Arc::clone(&stop);
            let operation = trace.clone();
            let key = attachment.key.clone();
            let worker = match std::thread::Builder::new()
                .name("variax-reconnect".into())
                .spawn(move || {
                    held.exchange(
                        variax_workbench::variax_editor_library::Action::Refresh,
                        &cancel,
                        Some(operation),
                        move |session, cancelled| {
                            identify_reconnected(session, &library, &cancelled)
                        },
                    )
                }) {
                Ok(worker) => worker,
                Err(error) => {
                    return ReconnectProgress::Failed(format!(
                        "Could not start guitar identification: {error}"
                    ));
                }
            };
            self.reconnect.probe = Some(Probe { key, stop, worker });
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return ReconnectProgress::Waiting;
        }
        let probe = self
            .reconnect
            .probe
            .take()
            .expect("completed reconnect probe");
        if self.reconnect.key.as_ref() != Some(&probe.key) || probe.stop.load(Ordering::Acquire) {
            let _ = probe.worker.join();
            return ReconnectProgress::Waiting;
        }
        let selection = match probe.worker.join() {
            Ok(Ok(selection)) => selection,
            Ok(Err(error))
                if error == super::held::RECONNECTING || error.contains("command pending") =>
            {
                return ReconnectProgress::Waiting;
            }
            Ok(Err(error)) if error == "Timed out waiting for Variax patch metadata." => {
                StartupSelection::Unknown
            }
            Ok(Err(error)) => return ReconnectProgress::Failed(error),
            Err(_) => {
                return ReconnectProgress::Failed(
                    "The guitar identification worker stopped unexpectedly.".into(),
                );
            }
        };
        let current = match selection {
            StartupSelection::Bank { slot, .. } => slot,
            _ => None,
        };
        let snapshot = self
            .reconnect
            .snapshot
            .as_ref()
            .expect("pending reconnect snapshot");
        let document = self.document.as_ref();
        let editor = document.and_then(EditorDocument::selection);
        let bytes = document
            .and_then(EditorDocument::selected_preset)
            .map(|model| model.as_bytes());
        let changed = editor != snapshot.editor || bytes != snapshot.bytes.as_deref();
        let editor_program = editor.and_then(|(bank, slot)| Preset::new(bank as u8, slot as u8));
        let dirty = editor.is_some_and(|(bank, slot)| {
            document.is_some_and(|document| document.slot_is_unsent(bank, slot))
        });
        let decision = decide(
            true,
            snapshot.previous,
            current,
            editor_program,
            changed,
            dirty,
        );
        if let Decision::AppChanged { position, dirty } = decision {
            if let Err(error) = self.start_reconnect_selection(position, dirty, trace.clone()) {
                return ReconnectProgress::Failed(error);
            }
            self.reconnect.send = Some(PendingSend {
                key: probe.key,
                dirty,
                outcome: None,
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return ReconnectProgress::Waiting;
        }
        self.accept_reconnected_library(&probe.key);
        let case = match decision {
            Decision::DifferentGuitar => VariaxReconnectCase::DifferentOrUnconfirmed,
            Decision::ProgramUnknown => VariaxReconnectCase::ProgramUnknown,
            Decision::Unchanged => VariaxReconnectCase::Unchanged,
            Decision::GuitarChanged(program) | Decision::BothChanged(program) => {
                let position = (usize::from(program.bank()), usize::from(program.slot()));
                if let Err(error) = self.follow_retained_selection(position) {
                    return ReconnectProgress::Failed(error);
                }
                self.reconnect.remember_program(Some(program));
                if matches!(decision, Decision::BothChanged(_)) {
                    VariaxReconnectCase::BothChanged
                } else {
                    VariaxReconnectCase::GuitarChanged
                }
            }
            Decision::AppChanged { .. } => unreachable!("send handled above"),
        };
        trace.variax_reconnect(case);
        self.reconnect.snapshot = None;
        ReconnectProgress::Complete
    }

    #[cfg(not(any(test, target_os = "linux", target_os = "macos", target_os = "windows")))]
    pub(super) fn poll_same_guitar_reconnect(
        &mut self,
        _ctx: &egui::Context,
        _trace: &diagnostics::Operation,
    ) -> ReconnectProgress {
        ReconnectProgress::Failed("This route cannot read the guitar's current settings.".into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Decision {
    DifferentGuitar,
    ProgramUnknown,
    Unchanged,
    GuitarChanged(Preset),
    AppChanged { position: Preset, dirty: bool },
    BothChanged(Preset),
}

/// No action is admitted without both the previous and current guitar slot.
pub(super) fn decide(
    same_guitar: bool,
    previous: Option<Preset>,
    current: Option<Preset>,
    editor: Option<Preset>,
    app_changed: bool,
    editor_dirty: bool,
) -> Decision {
    if !same_guitar {
        return Decision::DifferentGuitar;
    }
    let (Some(previous), Some(current)) = (previous, current) else {
        return Decision::ProgramUnknown;
    };
    let guitar_changed = previous != current;
    match (guitar_changed, app_changed) {
        (false, false) => Decision::Unchanged,
        (true, false) => Decision::GuitarChanged(current),
        (true, true) => Decision::BothChanged(current),
        (false, true) => editor.map_or(Decision::ProgramUnknown, |position| Decision::AppChanged {
            position,
            dirty: editor_dirty,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconciliation_requires_a_known_slot_and_respects_both_changes() {
        let old = Preset::new(2, 0).unwrap();
        let guitar = Preset::new(2, 1).unwrap();
        let app = Preset::new(2, 2).unwrap();
        assert_eq!(
            decide(true, Some(old), Some(old), Some(old), false, false),
            Decision::Unchanged
        );
        assert_eq!(
            decide(true, Some(old), Some(guitar), Some(old), false, false),
            Decision::GuitarChanged(guitar)
        );
        for dirty in [false, true] {
            assert_eq!(
                decide(true, Some(old), Some(old), Some(app), true, dirty),
                Decision::AppChanged {
                    position: app,
                    dirty
                }
            );
            assert_eq!(
                decide(true, Some(old), Some(guitar), Some(app), true, dirty),
                Decision::BothChanged(guitar)
            );
        }
        assert_eq!(
            decide(true, Some(old), None, Some(app), true, true),
            Decision::ProgramUnknown
        );
        assert_eq!(
            decide(true, None, Some(old), Some(app), true, true),
            Decision::ProgramUnknown
        );
        assert_eq!(
            decide(true, Some(old), Some(old), None, true, true),
            Decision::ProgramUnknown
        );
        assert_eq!(
            decide(false, Some(old), Some(old), Some(app), true, true),
            Decision::DifferentGuitar
        );
    }
}
