use super::{PickerAction, Workbench, connection_inventory::bass_notice};
use crate::editor::PickRequest;
use eframe::egui;
use line6_devices::family::variax::bass::Read;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};
use variax_workbench::{
    attachment_key::AttachmentKey,
    cli_device::bass,
    session_log::{Disposition, ShellInput},
    ui::connections::{
        BassReadAction, BassReads, Stopping, bass_read_controls, bass_read_progress,
    },
};

pub(in crate::editor) struct BassReadJob {
    stop: Arc<AtomicBool>,
    invocation: super::ShellInvocation,
    attachment: AttachmentKey,
    handle: JoinHandle<Result<usize, String>>,
}

/// The last read of one attachment and what it reported.
pub(in crate::editor) type BassReadResult = (AttachmentKey, Result<String, String>);

impl BassReadJob {
    fn stopping(&self) -> Stopping {
        Stopping(self.stop.load(Ordering::Relaxed))
    }

    pub(in crate::editor) fn stop_and_join(self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.handle.join();
    }
}

impl Workbench {
    /// Keep the connection cards' Variax Bass read controls current.
    pub(super) fn offer_bass_reads(&mut self) {
        let enabled = self.bass_read_can_start() && !self.has_prompt();
        let reads = self
            .connection_inventory
            .bass_rows()
            .map(|(row, attachment)| {
                let reads = BassReads {
                    enabled,
                    running: self
                        .bass_read_job
                        .as_ref()
                        .filter(|job| job.attachment == *attachment)
                        .map(BassReadJob::stopping),
                    result: self
                        .bass_read_result
                        .as_ref()
                        .filter(|(source, _)| source == attachment)
                        .map(|(_, result)| result.clone()),
                };
                (row, reads)
            })
            .collect();
        self.connections.set_bass_reads(reads);
    }

    pub(super) fn show_bass_reads(&mut self, ui: &mut egui::Ui) {
        let targets: Vec<_> = self
            .connection_inventory
            .devices()
            .filter_map(|device| {
                let model = bass_notice(device)?.bass_model()?;
                Some((device.key.attachment.clone(), model))
            })
            .collect();
        for (attachment, model) in targets {
            let action = ui
                .push_id(&attachment, |ui| {
                    ui.label(model);
                    bass_read_controls(ui, self.bass_read_can_start())
                })
                .inner;
            if let Some(action) = action {
                self.bass_read_action(ui.ctx(), action, &attachment);
            }
        }
        if let Some(job) = &self.bass_read_job
            && bass_read_progress(ui, job.stopping()).is_some()
        {
            self.cancel_bass_read();
        }
    }

    fn bass_read_can_start(&self) -> bool {
        self.bass_read_job.is_none() && !self.picker.is_open()
    }

    fn cancel_bass_read(&self) {
        if let Some(job) = &self.bass_read_job
            && !job.stop.swap(true, Ordering::Relaxed)
        {
            job.invocation.record(Disposition::Cancelled);
        }
    }

    /// One path for the read buttons of Home and the connection cards.
    pub(super) fn bass_read_action(
        &mut self,
        ctx: &egui::Context,
        action: BassReadAction,
        attachment: &AttachmentKey,
    ) {
        let read = match action {
            BassReadAction::Cancel => return self.cancel_bass_read(),
            BassReadAction::Read(read) => read,
        };
        let invocation = self.shell_invocation(bass::action(read), ShellInput::Button, "variax");
        if !bass::available(read) || !self.bass_read_can_start() {
            invocation.record(Disposition::Blocked);
            return;
        }
        let request = PickRequest::SaveWorkbenchFile {
            name: "Variax Bass read".into(),
            extension: "json".into(),
        };
        if self.request_picker(
            ctx,
            request,
            PickerAction::BassRead {
                read,
                attachment: attachment.clone(),
            },
        ) {
            self.observe_shell_picker(invocation);
        }
    }

    pub(super) fn start_bass_read(
        &mut self,
        ctx: &egui::Context,
        read: Read,
        attachment: AttachmentKey,
        path: PathBuf,
        invocation: Option<super::ShellInvocation>,
    ) {
        let invocation = invocation.unwrap_or_else(|| {
            self.shell_invocation(bass::action(read), ShellInput::Button, "variax")
        });
        let trace = invocation.operation.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let cancellation = stop.clone();
        let ctx = ctx.clone();
        let source = attachment.clone();
        self.bass_read_result = None;
        let result = std::thread::Builder::new()
            .name("variax-bass-read".into())
            .spawn(move || {
                let result = bass::read_to_file(
                    read,
                    bass::Target::Attachment(&attachment),
                    &path,
                    ShellInput::Button,
                    &trace,
                    || cancellation.load(Ordering::Relaxed),
                );
                ctx.request_repaint();
                result
            });
        match result {
            Ok(handle) => {
                self.bass_read_job = Some(BassReadJob {
                    stop,
                    handle,
                    invocation,
                    attachment: source,
                });
                self.shell_status = "Reading Variax Bass…".into();
                self.shell_error = None;
            }
            Err(error) => self.shell_error = Some(error.to_string()),
        }
    }

    pub(super) fn poll_bass_read(&mut self, ctx: &egui::Context) {
        if self.bass_read_job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if !self
            .bass_read_job
            .as_ref()
            .is_some_and(|job| job.handle.is_finished())
        {
            return;
        }
        let job = self.bass_read_job.take().unwrap();
        let result = job
            .handle
            .join()
            .unwrap_or_else(|_| Err("Variax Bass read failed.".into()))
            .map(|count| format!("Saved {count} Variax Bass blocks."));
        match &result {
            Ok(message) => self.shell_status.clone_from(message),
            Err(error) => {
                self.shell_status.clear();
                self.shell_error = Some(error.clone());
            }
        }
        self.bass_read_result = Some((job.attachment, result));
    }

    pub(super) fn record_bass_picker_cancel(&self, invocation: Option<super::ShellInvocation>) {
        if let Some(invocation) = invocation {
            invocation.record(Disposition::Cancelled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::EditorDefaults;
    use std::time::Duration;

    fn label(shape: &egui::Shape, text: &str) -> bool {
        match shape {
            egui::Shape::Text(value) => value.galley.text() == text,
            egui::Shape::Vec(children) => children.iter().any(|child| label(child, text)),
            _ => false,
        }
    }

    #[test]
    fn active_read_shows_progress_and_cancel_stops_the_worker() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(
            &ctx,
            EditorDefaults {
                artwork: PathBuf::new(),
                preferences: None,
                startup_panel: None,
            },
        );
        app.startup_connection = false;
        app.connections.dismiss();
        app.tabs.active = None;

        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let handle = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !worker_stop.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err("Variax Bass read cancelled.".into())
        });
        let invocation =
            app.shell_invocation(bass::action(Read::AllSlots), ShellInput::Button, "variax");
        app.bass_read_job = Some(BassReadJob {
            stop: stop.clone(),
            invocation,
            attachment: AttachmentKey {
                path: "8-2.1".into(),
                address: None,
                generation: 1,
                registry_id: None,
                standalone_variax: true,
                routes: Default::default(),
            },
            handle,
        });
        app.shell_status = "Reading Variax Bass…".into();

        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(1200.0, 820.0),
                )),
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
        assert_eq!(app.shell_status, "Reading Variax Bass…");
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| label(&shape.shape, "Reading Variax Bass…"))
        );
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| label(&shape.shape, "Cancel bass read"))
        );

        let cancel = output
            .shapes
            .iter()
            .find_map(|shape| {
                fn position(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
                    match shape {
                        egui::Shape::Text(value) if value.galley.text() == text => {
                            Some(value.pos + value.galley.rect.center().to_vec2())
                        }
                        egui::Shape::Vec(children) => {
                            children.iter().find_map(|child| position(child, text))
                        }
                        _ => None,
                    }
                }
                position(&shape.shape, "Cancel bass read")
            })
            .unwrap();
        let pointer = |pressed| egui::Event::PointerButton {
            pos: cancel,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![egui::Event::PointerMoved(cancel), pointer(true)],
            vec![pointer(false)],
        ] {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::Vec2::new(1200.0, 820.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            );
        }
        assert!(stop.load(Ordering::Relaxed));
        for _ in 0..100 {
            if app
                .bass_read_job
                .as_ref()
                .is_some_and(|job| job.handle.is_finished())
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        app.poll_bass_read(&ctx);
        assert!(app.bass_read_job.is_none());
        assert_eq!(
            app.shell_error.as_deref(),
            Some("Variax Bass read cancelled.")
        );
    }
}
