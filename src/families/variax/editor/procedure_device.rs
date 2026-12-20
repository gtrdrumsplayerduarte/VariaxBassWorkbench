//! Attachment-scoped adapter for the shared Workbench procedures.
use super::PresetFile;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
use super::{
    diagnostics::{Disposition, Operation},
    held::{Held, RECONNECTING},
    live_attachment::Attachment,
    live_edit::{EditBaseline, EditBufferDevice, ProgramSend, submit_event},
};
use line6_devices::family::variax::{Preset, procedures::Image};
#[cfg(any(target_os = "linux", test))]
use line6_devices::session::Session;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(test)]
use variax_workbench::variax_device_sync::{Report, Target, sync_on};
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
use {
    line6_devices::family::variax::procedures,
    variax_workbench::variax_device_sync::model_from_metadata,
};

#[cfg(test)]
fn get_on<L: line6_devices::session::Link>(
    session: &mut Session<L>,
    cancel: &AtomicBool,
) -> Result<PresetFile, String> {
    let metadata = procedures::read_editor_buffer(session, || cancel.load(Ordering::Relaxed))?;
    model_from_metadata(metadata)
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
use {
    line6_devices::family::variax,
    std::{
        path::{Path, PathBuf},
        sync::Arc,
    },
    variax_workbench::{
        session_log::LiveSubmitEvent,
        variax_live_buffer::{
            BufferWrite, LIVE_MATH_REQUIRED, LIVE_PREFERENCES_REQUIRED, prepare_recalled_send,
            prepare_send, send_tone_connected,
        },
    },
};

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Variax edit-buffer operation cancelled.".into());
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
pub(super) struct EditorDevice {
    preferences: Option<PathBuf>,
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
impl EditorDevice {
    pub(super) fn new(preferences: Option<&Path>) -> Self {
        Self {
            preferences: preferences.map(Path::to_owned),
        }
    }

    fn held(attachment: &Attachment) -> Result<&Held, String> {
        attachment.held.as_deref().ok_or_else(|| {
            if let Some(trace) = &attachment.command_trace {
                submit_event(trace, LiveSubmitEvent::NoHolder, Disposition::Blocked);
            }
            RECONNECTING.into()
        })
    }

    fn prepare<T>(trace: Option<&Operation>, result: Result<T, String>) -> Result<T, String> {
        result.inspect_err(|error| {
            if let Some(trace) = trace {
                let reason = match error.as_str() {
                    LIVE_MATH_REQUIRED => LiveSubmitEvent::CoefficientProfile,
                    LIVE_PREFERENCES_REQUIRED => LiveSubmitEvent::MissingPreferences,
                    _ => LiveSubmitEvent::PreparationFailed,
                };
                submit_event(trace, reason, Disposition::Failed);
            }
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
impl EditBufferDevice for EditorDevice {
    fn supports_get(&self, attachment: &Attachment) -> bool {
        attachment.route_class().working_buffer_read()
    }

    fn send(
        &self,
        attachment: &Attachment,
        model: &PresetFile,
        baseline: Option<&EditBaseline>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Image, String> {
        check_cancel(cancel)?;
        let held = Self::held(attachment)?;
        let preferences = self.preferences.as_deref();
        let prepared = match baseline {
            Some(EditBaseline::Recalled(recalled)) => {
                prepare_recalled_send(preferences, model, recalled)
                    .map(|(program, previous)| (program, Some(previous)))
            }
            Some(EditBaseline::Sent(previous)) => prepare_send(preferences, model, Some(previous))
                .map(|program| (program, Some(previous.clone()))),
            None => prepare_send(preferences, model, None).map(|program| (program, None)),
        };
        let (program, previous) = Self::prepare(attachment.command_trace.as_ref(), prepared)?;
        let trace = attachment.command_trace.clone();
        held.exchange(
            BufferWrite,
            cancel,
            trace.clone(),
            move |session, stopping| {
                program.send_connected(session, previous.as_ref(), trace.as_ref(), stopping)
            },
        )
    }

    fn tone(
        &self,
        attachment: &Attachment,
        position: f32,
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        check_cancel(cancel)?;
        let held = Self::held(attachment)?;
        held.exchange(
            BufferWrite,
            cancel,
            attachment.command_trace.clone(),
            move |session, stopping| send_tone_connected(session, position, stopping),
        )
    }

    fn program(
        &self,
        attachment: &Attachment,
        preset: Preset,
        cancel: &Arc<AtomicBool>,
    ) -> Result<ProgramSend, String> {
        use variax_workbench::hardware_gates::{
            VariaxPresetSelectPolicy, run_variax_preset_select,
        };
        run_variax_preset_select(|| {
            Self::held(attachment)?.exchange(
                VariaxPresetSelectPolicy,
                cancel,
                attachment.command_trace.clone(),
                move |session, _| variax::select_preset(session, preset),
            )?;
            Ok(ProgramSend {
                send: Ok(()),
                release: Ok(()),
            })
        })
    }

    fn get(&self, attachment: &Attachment, cancel: &Arc<AtomicBool>) -> Result<PresetFile, String> {
        Self::held(attachment)?.exchange(
            variax_workbench::device_stream::VariaxFollowPolicy,
            cancel,
            attachment.command_trace.clone(),
            |session, stopping| {
                if !session.link.route_class().working_buffer_read() {
                    return Err(procedures::WORKING_BUFFER_READ_UNAVAILABLE.into());
                }
                model_from_metadata(procedures::read_editor_patch(session, None, stopping)?)
            },
        )
    }
}

#[cfg(all(target_os = "linux", not(test)))]
mod linux {
    use super::*;
    use crate::editor::variax_panel::device_sync::{Action, Report};
    use line6_devices::{
        device_lock::DeviceLock, session::Quiet, transport::usb::UsbInterfaceLink,
    };
    use std::{path::Path, sync::mpsc::Sender};
    use variax_workbench::{
        hardware_gates::{Gate, run_if_unlocked},
        variax_device_sync::{Batch, TaskPlayback, prepare_editor_stores, sync_with_playback},
    };

    fn lock(cancel: &AtomicBool, policy: Action) -> Result<DeviceLock, String> {
        for gate in [
            Gate::OsDiscovery,
            Gate::IdentityRequest,
            Gate::CurrentSettingsRead,
        ] {
            run_if_unlocked(gate, || Ok(()))?;
        }
        policy.check_gates()?;
        check_cancel(cancel)?;
        DeviceLock::acquire().map_err(|error| error.to_string())
    }

    fn session<T>(
        attachment: &Attachment,
        cancel: &AtomicBool,
        policy: Action,
        execute: impl FnOnce(&mut Session<'_, UsbInterfaceLink<&DeviceLock>>) -> Result<T, String>,
    ) -> Result<T, String> {
        let rig = lock(cancel, policy)?;
        session_on(&rig, attachment, cancel, policy, execute)
    }

    fn session_on<T>(
        rig: &DeviceLock,
        attachment: &Attachment,
        cancel: &AtomicBool,
        policy: Action,
        execute: impl FnOnce(&mut Session<'_, UsbInterfaceLink<&DeviceLock>>) -> Result<T, String>,
    ) -> Result<T, String> {
        check_cancel(cancel)?;
        let location = (&*attachment.path, attachment.address);
        let link = if attachment.key.attachment.standalone_variax {
            variax_workbench::usb::check_variax_interface(rig, location, None, || {
                cancel.load(Ordering::Relaxed)
            })?
        } else {
            variax_workbench::usb::open_variax_bridge_borrowed(rig, location)?
        };
        let mut log = Quiet;
        let mut session = Session::new(link, &policy, &mut log);
        session.log_packets = false;
        let result = check_cancel(cancel)
            .and_then(|()| procedures::identify(&mut session))
            .and_then(|_| check_cancel(cancel))
            .and_then(|()| execute(&mut session));
        match (result, session.link.finish()) {
            (Ok(value), Ok(())) => Ok(value),
            (Ok(_), Err(error)) | (Err(error), Ok(())) => Err(error),
            (Err(error), Err(cleanup)) => Err(format!("{error}. {cleanup}")),
        }
    }

    pub(in crate::editor::variax_panel) fn sync(
        action: Action,
        attachment: &Attachment,
        preferences: Option<&Path>,
        batch: Batch<'_>,
        playback: Option<&TaskPlayback>,
        cancel: &AtomicBool,
        status: &Sender<String>,
    ) -> Report {
        let mut report = Report::default();
        let result = (|| {
            let images =
                prepare_editor_stores(action, preferences, &batch, || check_cancel(cancel))?;
            session(attachment, cancel, action, |session| {
                report = sync_with_playback(
                    session,
                    Batch {
                        stores: images.as_deref(),
                        ..batch
                    },
                    playback,
                    || cancel.load(Ordering::Relaxed),
                    |message| {
                        let _ = status.send(message);
                    },
                );
                Ok(())
            })
        })();
        if let Err(error) = result {
            report.error = Some(match report.error.take() {
                Some(prior) => format!("{prior} {error}"),
                None => error,
            });
        }
        report
    }
}

#[cfg(all(target_os = "linux", not(test)))]
pub(super) use linux::sync;

#[cfg(test)]
pub(super) mod tests;
