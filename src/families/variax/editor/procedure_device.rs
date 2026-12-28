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
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(test)]
use variax_workbench::variax_device_sync::{Report, Target, sync_on};
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
use {
    line6_devices::family::variax::procedures,
    variax_workbench::variax_device_sync::{electric_model_from_metadata, electric_product},
};
#[cfg(any(target_os = "linux", windows, test))]
use {line6_devices::session::Session, variax_workbench::variax_device_sync::Rows};

#[cfg(test)]
fn get_on<L: line6_devices::session::Link>(
    session: &mut Session<L>,
    cancel: &AtomicBool,
) -> Result<PresetFile, String> {
    let metadata = procedures::read_editor_buffer(session, || cancel.load(Ordering::Relaxed))?;
    electric_model_from_metadata(metadata, electric_product(session.variax_500_identified()))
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
        #[cfg(all(windows, not(test)))]
        if attachment.route_class() == line6_devices::session::RouteClass::WindowsVariaxViaPodxtUsb
        {
            return read_winusb_buffer(attachment, cancel);
        }
        Self::held(attachment)?.exchange(
            variax_workbench::device_stream::VariaxFollowPolicy,
            cancel,
            attachment.command_trace.clone(),
            |session, stopping| {
                if !session.link.route_class().working_buffer_read() {
                    return Err(procedures::WORKING_BUFFER_READ_UNAVAILABLE.into());
                }
                let metadata = procedures::read_editor_patch(session, None, stopping)?;
                electric_model_from_metadata(
                    metadata,
                    electric_product(session.variax_500_identified()),
                )
            },
        )
    }
}

#[cfg(all(windows, not(test)))]
fn read_winusb_buffer(attachment: &Attachment, cancel: &AtomicBool) -> Result<PresetFile, String> {
    use line6_devices::{device_lock::DeviceLock, session::Session};
    use std::time::Instant;
    use variax_workbench::{
        device_stream::VariaxFollowPolicy,
        hardware_gates::{Gate, run_if_unlocked},
        session_log::Endpoint,
    };

    let stopping = || cancel.load(Ordering::Relaxed) || !attachment.current_for_companion();
    run_if_unlocked(Gate::CurrentSettingsRead, || {
        check_cancel(cancel)?;
        let rig = DeviceLock::acquire().map_err(|error| error.to_string())?;
        let link = attachment
            .open_direct_checked(&rig, &stopping)
            .map_err(|error| error.message)?;
        let mut log = attachment
            .command_trace
            .clone()
            .unwrap_or_else(|| Operation::begin(Endpoint::Variax));
        let mut session = Session::new(link, &VariaxFollowPolicy, &mut log);
        session.log_packets = false;
        let result = procedures::identify(&mut session)
            .and_then(|_| procedures::read_editor_buffer(&mut session, stopping))
            .and_then(variax_workbench::variax_device_sync::model_from_metadata);
        let release_start = Instant::now();
        let release = session.link.finish();
        log.checked_release(release.is_ok(), release_start.elapsed());
        match (result, release) {
            (Ok(model), Ok(())) if !stopping() => Ok(model),
            (Ok(_), Ok(())) => {
                Err("The Variax attachment changed or the read was cancelled.".into())
            }
            (Ok(_), Err(error)) | (Err(error), Ok(())) => Err(error),
            (Err(error), Err(cleanup)) => Err(format!("{error}. {cleanup}")),
        }
    })
}

#[cfg(any(target_os = "linux", windows, test))]
fn run_scoped_sync_session<L: line6_devices::session::Link, T>(
    link: L,
    cancel: &AtomicBool,
    policy: variax_workbench::variax_device_sync::Action,
    variax_500: bool,
    rows: Rows,
    execute: impl FnOnce(&mut Session<'_, L>) -> Result<T, String>,
    finish: impl FnOnce(L) -> Result<(), String>,
) -> Result<T, String> {
    let mut log = line6_devices::session::Quiet;
    let mut session = Session::new(link, &policy, &mut log);
    session.log_packets = false;
    let result = check_cancel(cancel)
        .and_then(|()| {
            procedures::identify_checked(&mut session, |identity| {
                policy.check_identity(identity, Some(variax_500), rows)
            })
        })
        .and_then(|_| check_cancel(cancel))
        .and_then(|()| execute(&mut session));
    match (result, finish(session.link)) {
        (Ok(value), Ok(())) => Ok(value),
        (Ok(_), Err(error)) | (Err(error), Ok(())) => Err(error),
        (Err(error), Err(cleanup)) => Err(format!("{error}. {cleanup}")),
    }
}

#[cfg(all(any(target_os = "linux", windows), not(test)))]
mod scoped {
    use super::*;
    use crate::editor::variax_panel::device_sync::{Action, Report};
    use line6_devices::{device_lock::DeviceLock, transport::usb::UsbInterfaceLink};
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
        rows: Rows,
        execute: impl FnOnce(&mut Session<'_, UsbInterfaceLink<&DeviceLock>>) -> Result<T, String>,
    ) -> Result<T, String> {
        let rig = lock(cancel, policy)?;
        session_on(&rig, attachment, cancel, policy, rows, execute)
    }

    fn session_on<T>(
        rig: &DeviceLock,
        attachment: &Attachment,
        cancel: &AtomicBool,
        policy: Action,
        rows: Rows,
        execute: impl FnOnce(&mut Session<'_, UsbInterfaceLink<&DeviceLock>>) -> Result<T, String>,
    ) -> Result<T, String> {
        check_cancel(cancel)?;
        let link = attachment.open_scoped_sync(rig, &|| cancel.load(Ordering::Relaxed))?;
        run_scoped_sync_session(
            link,
            cancel,
            policy,
            attachment.variax_500,
            rows,
            execute,
            |mut link| link.finish(),
        )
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
            let rows = Rows::of(batch.models, batch.banks);
            session(attachment, cancel, action, rows, |session| {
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

#[cfg(all(any(target_os = "linux", windows), not(test)))]
pub(super) use scoped::sync;

#[cfg(test)]
pub(super) mod tests;
