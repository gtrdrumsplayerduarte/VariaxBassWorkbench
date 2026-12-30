use super::{PickerAction, Workbench, connection_inventory::bass_notice};
use crate::editor::{FileFilter, PickRequest};
use eframe::egui;
use line6_devices::family::variax::bass::{BassBlock, Read};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};
use variax_workbench::{
    attachment_key::AttachmentKey,
    cli_device::bass::{self, Write},
    session_log::{Disposition, Operation, ShellInput},
    ui::connections::{
        BassAction, BassProgress, BassReads, bass_read_controls, bass_read_progress,
    },
};

pub(in crate::editor) struct BassReadJob {
    stop: Arc<AtomicBool>,
    invocation: super::ShellInvocation,
    attachment: AttachmentKey,
    writing: bool,
    handle: JoinHandle<Result<String, String>>,
}

/// A chosen sound that waits for the user before it replaces a stored slot.
pub(in crate::editor) struct BassStoreConfirmation {
    write: Write,
    block: BassBlock,
    attachment: AttachmentKey,
    invocation: super::ShellInvocation,
}

/// The last read of one attachment and what it reported.
pub(in crate::editor) type BassReadResult = (AttachmentKey, Result<String, String>);

impl BassReadJob {
    fn progress(&self) -> BassProgress {
        if self.writing {
            BassProgress::Writing
        } else {
            BassProgress::Reading {
                stopping: self.stop.load(Ordering::Relaxed),
            }
        }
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
            .map(|(row, attachment, notice)| {
                let reads = BassReads {
                    enabled,
                    writable: notice.bass_writes_available(),
                    running: self
                        .bass_read_job
                        .as_ref()
                        .filter(|job| job.attachment == *attachment)
                        .map(BassReadJob::progress),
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
                let notice = bass_notice(device)?;
                let model = notice.bass_model()?;
                let writable = notice.bass_writes_available();
                Some((device.key.attachment.clone(), model, writable))
            })
            .collect();
        for (attachment, model, writable) in targets {
            let action = ui
                .push_id(&attachment, |ui| {
                    ui.label(model);
                    bass_read_controls(ui, self.bass_read_can_start(), writable)
                })
                .inner;
            if let Some(action) = action {
                self.bass_read_action(ui.ctx(), action, &attachment);
            }
        }
        if let Some(job) = &self.bass_read_job
            && bass_read_progress(ui, job.progress()).is_some()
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

    /// One path for the Bass buttons of Home and the connection cards.
    pub(super) fn bass_read_action(
        &mut self,
        ctx: &egui::Context,
        action: BassAction,
        attachment: &AttachmentKey,
    ) {
        let read = match action {
            BassAction::Cancel => return self.cancel_bass_read(),
            BassAction::Write(write) => return self.pick_bass_capture(ctx, write, attachment),
            BassAction::Read(read) => read,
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
        self.start_bass_job(
            ctx,
            attachment,
            invocation,
            false,
            move |target, trace, stopping| {
                bass::read_to_file(read, target, &path, ShellInput::Button, trace, stopping)
                    .map(|count| format!("Saved {count} Variax Bass blocks."))
            },
        );
    }

    fn pick_bass_capture(&mut self, ctx: &egui::Context, write: Write, attachment: &AttachmentKey) {
        let invocation = self.shell_invocation(write.action(), ShellInput::Button, "variax");
        if !write.available() || !self.bass_read_can_start() {
            invocation.record(Disposition::Blocked);
            return;
        }
        let request = PickRequest::OpenEditorFile(vec![FileFilter {
            name: "Variax Bass read",
            extensions: &["json"],
        }]);
        if self.request_picker(
            ctx,
            request,
            PickerAction::BassWrite {
                write,
                attachment: attachment.clone(),
            },
        ) {
            self.observe_shell_picker(invocation);
        }
    }

    /// Check the chosen capture. A store then asks before it replaces a slot.
    pub(super) fn open_bass_capture(
        &mut self,
        ctx: &egui::Context,
        write: Write,
        attachment: AttachmentKey,
        path: &Path,
        invocation: Option<super::ShellInvocation>,
    ) {
        let invocation = invocation
            .unwrap_or_else(|| self.shell_invocation(write.action(), ShellInput::Button, "variax"));
        let block = match bass::load_block(path, write, None) {
            Ok(block) => block,
            Err(error) => {
                invocation.record(Disposition::Blocked);
                self.shell_error = Some(error.clone());
                self.bass_read_result = Some((attachment, Err(error)));
                return;
            }
        };
        match write {
            Write::Store(_) => {
                self.bass_store_confirmation = Some(BassStoreConfirmation {
                    write,
                    block,
                    attachment,
                    invocation,
                });
                ctx.request_repaint();
            }
            Write::Live(_) => self.start_bass_write(ctx, write, block, attachment, invocation),
        }
    }

    pub(super) fn bass_store_dialog(&mut self, ctx: &egui::Context) {
        let Some(BassStoreConfirmation {
            write: Write::Store(slot),
            block,
            ..
        }) = &self.bass_store_confirmation
        else {
            return;
        };
        let question = format!(
            "Store {} in {slot}? This replaces the sound in that slot. Keep the bass connected and do not touch it until the store ends.",
            bass::block_name(block)
        );
        let dialog = egui::Modal::new(egui::Id::new("confirm-bass-store")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(question);
            ui.horizontal(|ui| {
                (
                    super::command_button(ui, "Store", true).clicked(),
                    super::command_button(ui, "Cancel", true).clicked(),
                )
            })
            .inner
        });
        let (store, cancel) = dialog.inner;
        if cancel || dialog.should_close() {
            self.cancel_bass_store();
        } else if store && let Some(confirmed) = self.bass_store_confirmation.take() {
            self.start_bass_write(
                ctx,
                confirmed.write,
                confirmed.block,
                confirmed.attachment,
                confirmed.invocation,
            );
        }
    }

    pub(super) fn cancel_bass_store(&mut self) {
        if let Some(confirmation) = self.bass_store_confirmation.take() {
            confirmation.invocation.record(Disposition::Cancelled);
        }
    }

    fn start_bass_write(
        &mut self,
        ctx: &egui::Context,
        write: Write,
        block: BassBlock,
        attachment: AttachmentKey,
        invocation: super::ShellInvocation,
    ) {
        self.start_bass_job(
            ctx,
            attachment,
            invocation,
            true,
            move |target, trace, stopping| {
                bass::write_block(write, &block, target, ShellInput::Button, trace, stopping)
            },
        );
    }

    fn start_bass_job(
        &mut self,
        ctx: &egui::Context,
        attachment: AttachmentKey,
        invocation: super::ShellInvocation,
        writing: bool,
        run: impl FnOnce(bass::Target<'_>, &Operation, &dyn Fn() -> bool) -> Result<String, String>
        + Send
        + 'static,
    ) {
        let trace = invocation.operation.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let cancellation = stop.clone();
        let ctx = ctx.clone();
        let source = attachment.clone();
        self.bass_read_result = None;
        let result = std::thread::Builder::new()
            .name("variax-bass".into())
            .spawn(move || {
                let stopping = || cancellation.load(Ordering::Relaxed);
                let result = run(bass::Target::Attachment(&attachment), &trace, &stopping);
                ctx.request_repaint();
                result
            });
        match result {
            Ok(handle) => {
                let job = BassReadJob {
                    stop,
                    handle,
                    invocation,
                    writing,
                    attachment: source,
                };
                self.shell_status = job.progress().label().into();
                self.bass_read_job = Some(job);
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
            .unwrap_or_else(|_| Err("Variax Bass operation failed.".into()));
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
            writing: false,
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
            .find_map(|shape| center(&shape.shape, "Cancel bass read"))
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

    fn capture(directory: &Path, name: &str, slots: &[u8], enables: u32) -> PathBuf {
        let blocks: Vec<_> = slots
            .iter()
            .map(|slot| {
                let mut words = vec![0u32; 1275];
                words[1] = enables;
                words[1266..1272].fill(0x20_2020);
                words[1266] = 0x46_5254;
                words[1274] = words.iter().sum::<u32>() & 0xff_ffff;
                serde_json::json!({"member": 6, "slot": slot, "words": words})
            })
            .collect();
        let path = directory.join(name);
        let text = serde_json::json!({"version": 1, "blocks": blocks}).to_string();
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn a_store_asks_first_and_the_closed_build_sends_nothing() {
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
        let attachment = AttachmentKey {
            path: "8-2.1".into(),
            address: None,
            generation: 1,
            registry_id: None,
            standalone_variax: true,
            routes: Default::default(),
        };
        let directory = tempfile::tempdir().unwrap();
        let slot = line6_devices::family::variax::bass::BassSlot::stored(0x57).unwrap();
        let store = Write::Store(slot);

        // The shipped switches are closed, so not even the picker opens.
        app.bass_read_action(&ctx, BassAction::Write(store), &attachment);
        assert!(!app.picker.is_open());

        // A capture that must not be stored never reaches the question.
        let locked = capture(directory.path(), "locked.json", &[0x7f], 0x10_0000);
        app.open_bass_capture(&ctx, store, attachment.clone(), &locked, None);
        assert!(app.bass_store_confirmation.is_none());
        assert!(app.shell_error.as_ref().unwrap().contains("locks the bass"));
        app.bass_read_result = None;

        let good = capture(directory.path(), "good.json", &[0x40], 0xa0);
        let question = "Store “FRT” in U12 red? This replaces the sound in that slot. Keep the bass connected and do not touch it until the store ends.";
        for button in ["Cancel", "Store"] {
            app.open_bass_capture(&ctx, store, attachment.clone(), &good, None);
            assert!(app.has_prompt());
            assert!(app.bass_read_job.is_none(), "nothing starts before Store");
            draw(&ctx, &mut app, vec![]);
            let output = draw(&ctx, &mut app, vec![]);
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|shape| label(&shape.shape, question))
            );
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| center(&shape.shape, button))
                .unwrap();
            for pressed in [true, false] {
                draw(
                    &ctx,
                    &mut app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            assert!(app.bass_store_confirmation.is_none());
            if button == "Cancel" {
                assert!(app.bass_read_job.is_none() && app.bass_read_result.is_none());
            }
        }
        for _ in 0..1000 {
            app.poll_bass_read(&ctx);
            if app.bass_read_result.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let (source, result) = app.bass_read_result.take().unwrap();
        assert_eq!(source, attachment);
        assert!(result.unwrap_err().contains("unavailable in this build"));
    }

    fn draw(
        ctx: &egui::Context,
        app: &mut Workbench,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::Vec2::new(1200.0, 820.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| app.render(ctx))
    }

    fn center(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(value) if value.galley.text() == text => {
                Some(value.pos + value.galley.rect.center().to_vec2())
            }
            egui::Shape::Vec(children) => children.iter().find_map(|child| center(child, text)),
            _ => None,
        }
    }
}
