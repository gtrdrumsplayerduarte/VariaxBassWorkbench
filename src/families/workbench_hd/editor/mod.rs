use super::{
    EditorDefaults, EditorServices, FamilyInfo, FamilyTab, PickRequest, ProductFamily, TabSource,
    egui,
};
use crate::editor::{
    shell::{ShellInvocation, toolbar_command},
    tabs::{CloseRelease, CloseResult},
};
use std::path::{Path, PathBuf};
use variax_workbench::{
    HistoryAction,
    session_log::{
        Control, Disposition, Endpoint, Operation, ShellAction, ShellInput, UiAction, WidgetInput,
    },
    ui::{
        chrome,
        interaction::{ValueOutput, button_input},
    },
    workbench_hd_bank_bundle::PRESETS_PER_BANK,
    workbench_hd_device_info::Observation,
    workbench_hd_editor::{
        Action, Drafts, LibrarianAction, ParameterKey, ParameterValue, VerifiedGuitar,
    },
    workbench_hd_file::Document,
    workbench_hd_preview::{FILE_BYTES_CEILING, FileKind},
};

mod dialogs;
mod layout;
#[cfg(test)]
pub(super) mod tests;

pub(super) struct Family;

pub(super) const FAMILY: Family = Family;

impl ProductFamily for Family {
    fn info(&self) -> FamilyInfo {
        FamilyInfo {
            id: "workbench-hd",
            title: "Workbench HD",
            new_label: "Workbench HD",
            ceiling: FILE_BYTES_CEILING,
            extensions: &["whd", "bnk", "bun"],
        }
    }

    fn claims(&self, bytes: &[u8]) -> bool {
        FileKind::identify(bytes).is_some()
    }

    fn open(
        &self,
        _defaults: &EditorDefaults,
        source: TabSource,
    ) -> Result<Box<dyn FamilyTab>, String> {
        let (file, drafts) = match source {
            TabSource::New => (None, Drafts::default()),
            TabSource::File(path, bytes) => {
                let drafts = Drafts::parse(&bytes)?;
                let file = Document::parse(path, bytes, None)?;
                (Some(file), drafts)
            }
        };
        Ok(Box::new(WorkbenchHdTab::new(file, drafts)))
    }
}

impl WorkbenchHdTab {
    pub(in crate::editor) fn set_user_tuning_collection(
        &mut self,
        user: std::sync::Arc<
            std::sync::Mutex<variax_workbench::workbench_hd_tuning::UserTuningCollection>,
        >,
    ) {
        self.user_tuning_collection = Some(user);
    }

    fn new(file: Option<Document>, drafts: Drafts) -> Self {
        Self {
            drafts,
            file,
            factory_names: Vec::new(),
            gesture: None,
            error: None,
            device_info: Observation::default(),
            device_info_open: false,
            rescan_requested: false,
            strings_visible: false,
            dialog: None,
            fake_pitch_fx: None,
            #[cfg(test)]
            pitch_rects: Default::default(),
            fake_levels: None,
            fake_level_link: None,
            close_release: None,
            upload: None,
            upload_factory: None,
            download: None,
            download_factory: None,
            user_tuning_collection: None,
            fake_tuning_link: None,
            fake_tunings: None,
            tuning_rename: None,
            tuning_error: None,
            #[cfg(test)]
            volume_rect: None,
            #[cfg(test)]
            level_rects: Default::default(),
            #[cfg(test)]
            tuning_rects: Default::default(),
        }
    }
}

pub(super) struct WorkbenchHdTab {
    drafts: Drafts,
    file: Option<Document>,
    factory_names: Vec<String>,
    gesture: Option<ParameterKey>,
    error: Option<String>,
    device_info: Observation,
    device_info_open: bool,
    rescan_requested: bool,
    strings_visible: bool,
    dialog: Option<dialogs::Dialog>,
    fake_pitch_fx: Option<variax_workbench::workbench_hd_pitch_fx::PitchFx>,
    #[cfg(test)]
    pitch_rects: std::collections::HashMap<String, egui::Rect>,
    fake_levels: Option<variax_workbench::workbench_hd_dialogs::FakeLevelDialog>,
    fake_level_link: Option<variax_workbench::workbench_hd_dialogs::FakeLevelLink>,
    close_release: Option<Result<(), String>>,
    upload: Option<variax_workbench::workbench_hd_upload::Upload>,
    upload_factory: Option<
        Box<
            dyn FnOnce(
                    variax_workbench::workbench_hd_upload::Kind,
                )
                    -> line6_devices::family::workbench_hd::upload_worker::UploadWorker
                + Send,
        >,
    >,
    download: Option<variax_workbench::workbench_hd_download::Download>,
    download_factory: Option<
        Box<dyn FnOnce() -> line6_devices::family::workbench_hd::worker::DownloadWorker + Send>,
    >,
    user_tuning_collection: Option<
        std::sync::Arc<
            std::sync::Mutex<variax_workbench::workbench_hd_tuning::UserTuningCollection>,
        >,
    >,
    fake_tuning_link: Option<(
        variax_workbench::workbench_hd_tuning::FakeTuningLink,
        Vec<variax_workbench::workbench_hd_tuning::OwnedTuning>,
    )>,
    fake_tunings: Option<variax_workbench::workbench_hd_tuning::FakeTuningSession>,
    tuning_rename: Option<String>,
    tuning_error: Option<String>,
    #[cfg(test)]
    volume_rect: Option<egui::Rect>,
    #[cfg(test)]
    level_rects: std::collections::HashMap<&'static str, egui::Rect>,
    #[cfg(test)]
    tuning_rects: std::collections::HashMap<String, egui::Rect>,
}

impl WorkbenchHdTab {
    pub(in crate::editor) fn set_device_info(&mut self, info: Observation) {
        self.device_info = info;
    }

    fn log_device_info(
        log: Option<&variax_workbench::session_log::SessionLog>,
        action: ShellAction,
    ) {
        let operation = log.map_or_else(
            || Operation::begin(Endpoint::WorkbenchHd),
            |log| Operation::with_log(log, Endpoint::WorkbenchHd),
        );
        operation.ui(
            Control::ShellCommand,
            UiAction::ShellCommand {
                id: action,
                input: ShellInput::Button,
            },
            Disposition::Applied,
        );
    }

    fn show_device_info(
        &mut self,
        ctx: &egui::Context,
        log: Option<&variax_workbench::session_log::SessionLog>,
    ) {
        if !self.device_info_open {
            return;
        }
        let mut close = false;
        egui::Window::new("Device Info")
            .collapsible(false)
            .resizable(false)
            .default_size(egui::vec2(400.0, 150.0))
            .show(ctx, |ui| {
                let info = &self.device_info;
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(80.0, 90.0), egui::Sense::hover());
                    if let Some(art) = info.interface.and_then(|interface| interface.artwork()) {
                        let image = crate::editor::shell::shell_image(ctx, art);
                        variax_workbench::ui::assets::paint(ui, &image, rect);
                    } else {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "Unavailable",
                            egui::FontId::default(),
                            ui.visuals().text_color(),
                        );
                    }
                    ui.vertical(|ui| {
                        ui.label(format!(
                            "Device: {}",
                            info.device_label().as_deref().unwrap_or("Unavailable")
                        ));
                        ui.label(format!(
                            "Version: {}",
                            info.firmware.as_deref().unwrap_or("Unavailable")
                        ));
                        ui.label(format!(
                            "Interface: {}",
                            info.interface
                                .map_or("Unavailable", |interface| interface.label())
                        ));
                    });
                });
                ui.horizontal(|ui| {
                    if button_input(&toolbar_command(ui, "Rescan", true)).is_some() {
                        self.rescan_requested = true;
                    }
                    if button_input(&toolbar_command(ui, "Close", true)).is_some() {
                        close = true;
                    }
                });
            });
        if close {
            self.device_info_open = false;
            Self::log_device_info(log, ShellAction::CloseWb2DeviceInfo);
        }
    }
    pub(super) fn preview_factory(&mut self, names: &[String]) {
        self.factory_names = names.to_vec();
    }

    fn factory_name(&self, bank: usize, slot: usize) -> Option<&str> {
        self.factory_names
            .get(bank * PRESETS_PER_BANK + slot)
            .map(String::as_str)
    }

    pub(super) fn file_kind(&self) -> Option<FileKind> {
        self.file.as_ref().map(Document::kind)
    }

    fn finish_save_as(&mut self, destination: PathBuf, replace: bool) -> Disposition {
        let file = self.file.as_mut().expect("the open Workbench HD file");
        let result = self.drafts.save_as_with_replace(file, destination, replace);
        let outcome = if result.is_ok() {
            Disposition::Applied
        } else {
            Disposition::Failed
        };
        self.error = result.err();
        outcome
    }

    pub(super) fn request_save_as(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        invocation: Option<ShellInvocation>,
    ) {
        self.finish_gesture();
        let closing = services.close_discards.is_some();
        let Some(file) = &self.file else {
            if let Some(invocation) = invocation {
                invocation.record(Disposition::Blocked);
            }
            if closing {
                services.close_save(Disposition::Blocked);
            }
            return;
        };
        let kind = file.kind();
        let name = file
            .source()
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(kind.label())
            .to_owned();
        let request = PickRequest::SaveWorkbenchFile {
            name,
            extension: kind.extension().into(),
        };
        let request = if kind == FileKind::Preset {
            request.editor_save(false)
        } else {
            request
        };
        let completion = invocation.clone();
        let discarded = invocation.clone();
        let started = services.request_picker_with_discard(
            ctx,
            request,
            move |editor: &mut Self, path, services| {
                let outcome = path.map_or(Disposition::Cancelled, |path| {
                    let path = if path.extension().is_none() {
                        path.with_extension(kind.extension())
                    } else {
                        path
                    };
                    editor.finish_save_as(path, services.replace_selected_file)
                });
                if let Some(invocation) = completion {
                    invocation.record_file_result(outcome);
                }
                if closing {
                    services.close_save(outcome);
                    services.finish_close_if(outcome == Disposition::Applied && !editor.dirty());
                }
            },
            move || {
                if let Some(invocation) = discarded {
                    invocation.record_file_result(Disposition::Cancelled);
                }
            },
        );
        let admission = if started {
            Disposition::Queued
        } else {
            Disposition::Blocked
        };
        if let Some(invocation) = invocation {
            invocation.record(admission);
        }
        if closing {
            services.close_save(admission);
        }
    }

    fn finish_gesture(&mut self) {
        if self.gesture.take().is_some()
            && let Some(document) = self.drafts.active_mut()
        {
            document.end_gesture();
        }
    }

    fn librarian(
        &mut self,
        action: LibrarianAction,
        input: WidgetInput,
        guitar: Option<&mut VerifiedGuitar<'_, '_, '_>>,
    ) {
        self.finish_gesture();
        self.error = self
            .drafts
            .librarian_with_guitar(
                action,
                input,
                &Operation::begin(Endpoint::WorkbenchHd),
                guitar,
            )
            .err();
    }

    fn apply(&mut self, action: Action, input: WidgetInput, operation: &Operation) {
        if let Some(document) = self.drafts.active_mut() {
            self.error = document.apply(action, input, operation).err();
        }
    }

    fn local_history(&mut self, action: HistoryAction, input: WidgetInput, operation: &Operation) {
        self.finish_gesture();
        self.apply(Action::History(action), input, operation);
    }

    fn control<T>(
        &mut self,
        key: ParameterKey,
        output: ValueOutput<T>,
        value: impl FnOnce(T) -> ParameterValue,
    ) {
        let held = output.response.is_pointer_button_down_on();
        if let Some(change) = output.change {
            if self.gesture != Some(key) {
                self.finish_gesture();
                if held
                    && change.input == WidgetInput::Pointer
                    && let Some(document) = self.drafts.active_mut()
                {
                    document.begin_gesture();
                    self.gesture = Some(key);
                }
            }
            self.apply(
                Action::SetParameter {
                    key,
                    value: value(change.new),
                },
                change.input,
                &Operation::begin(Endpoint::WorkbenchHd),
            );
        }
        if self.gesture == Some(key) && (output.response.drag_stopped() || !held) {
            self.finish_gesture();
        }
    }
}

impl FamilyTab for WorkbenchHdTab {
    fn begin_close(&mut self) {
        use variax_workbench::workbench_hd_dialogs::LevelAction;
        if let Some(upload) = &mut self.upload {
            upload.cancel(WidgetInput::Other);
        }
        if let Some(download) = &mut self.download {
            download.cancel(WidgetInput::Other);
        }
        self.close_release = self.fake_levels.as_mut().and_then(|levels| {
            if levels.values().is_some() {
                Some(levels.apply(
                    LevelAction::Cancel,
                    WidgetInput::Other,
                    &Operation::begin(Endpoint::WorkbenchHd),
                ))
            } else if levels.link().release_attempted() && !levels.link().released() {
                Some(Err(levels
                    .error()
                    .unwrap_or("Synthetic release failed.")
                    .to_owned()))
            } else {
                None
            }
        });
        let tuning_release = self.fake_tunings.as_mut().and_then(|tunings| {
            if tunings.active() {
                Some(tunings.apply(
                    variax_workbench::workbench_hd_tuning::TuningAction::Close,
                    WidgetInput::Other,
                    &Operation::begin(Endpoint::WorkbenchHd),
                ))
            } else if tunings.link().release_attempted() && !tunings.link().released() {
                Some(Err(tunings
                    .error()
                    .unwrap_or("Synthetic tuning release failed.")
                    .to_owned()))
            } else {
                None
            }
        });
        self.close_release = match (self.close_release.take(), tuning_release) {
            (Some(Err(first)), Some(Err(second))) => Some(Err(format!("{first}; {second}"))),
            (Some(Err(error)), _) | (_, Some(Err(error))) => Some(Err(error)),
            (Some(Ok(())), _) | (_, Some(Ok(()))) => Some(Ok(())),
            (None, None) => None,
        };
    }

    fn poll_close(&mut self) -> std::task::Poll<CloseRelease> {
        if let Some(upload) = &mut self.upload {
            upload.poll();
            if upload.running() {
                return std::task::Poll::Pending;
            }
            if let Some(Err(error)) = upload.outcome()
                && !error.starts_with("Upload cancelled;")
            {
                return std::task::Poll::Ready(CloseRelease::Checked(Err(error.clone())));
            }
        }
        if let Some(download) = &mut self.download {
            download.poll();
            if download.running() {
                return std::task::Poll::Pending;
            }
            if let Some(Err(error)) = download.outcome()
                && !error.starts_with("Download cancelled;")
            {
                return std::task::Poll::Ready(CloseRelease::Checked(Err(error.clone())));
            }
        }
        std::task::Poll::Ready(match self.close_release.take() {
            Some(result) => CloseRelease::Checked(result),
            None => CloseRelease::Idle,
        })
    }

    fn show(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        ui.horizontal_wrapped(|ui| services.show_family_actions(ui, self));
        layout::show(ui, self, None);
        self.show_device_info(ui.ctx(), services.log);
        dialogs::show(ui.ctx(), self);
        if self.gesture.is_some()
            && !ui.input(|input| input.focused && input.pointer.primary_down())
        {
            self.finish_gesture();
        }
    }

    fn pending_changes(&self) -> Vec<String> {
        self.drafts.dirty_entries().map(str::to_owned).collect()
    }

    fn close_prompt(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        let buttons = chrome::close_buttons(
            ui,
            (!self.can_save()).then_some("Workbench HD file saving is unavailable."),
        );
        #[cfg(test)]
        {
            services.prompt_buttons.insert("save", buttons.save.rect);
            services
                .prompt_buttons
                .insert("cancel", buttons.keep_editing.rect);
            services
                .prompt_buttons
                .insert("discard", buttons.discard.rect);
        }
        if button_input(&buttons.keep_editing).is_some() {
            services.close = CloseResult::Cancelled;
        } else if button_input(&buttons.discard).is_some() {
            // The shell applies this approval only after all quit prompts
            // succeed. This tab is then removed along with its draft.
            services.defer_discard::<Self>(egui::Id::new("workbench-hd-draft"), |_| {});
            services.finish_close_if(true);
        } else if button_input(&buttons.save).is_some() {
            self.save_copy(ui.ctx(), services);
        }
    }

    fn status(&self) -> (&str, Option<&str>) {
        let status = if !self.factory_names.is_empty() {
            "Read-only Workbench HD factory preview"
        } else if self.drafts.active().is_none() {
            "Open a Workbench HD preset, bank, or bundle"
        } else if self.drafts.dirty_entries().next().is_some() {
            "Workbench HD offline draft · Unsaved"
        } else {
            "Workbench HD offline editor"
        };
        (status, self.error.as_deref())
    }

    fn source_path(&self) -> Option<&Path> {
        self.file.as_ref().map(Document::source)
    }

    fn can_save(&self) -> bool {
        self.file.is_some()
    }

    fn save_copy(&mut self, ctx: &egui::Context, services: &mut EditorServices<'_>) {
        self.request_save_as(ctx, services, None);
    }

    fn actions(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
    ) -> Option<ShellAction> {
        if std::mem::take(&mut self.rescan_requested) {
            return Some(ShellAction::RescanWb2DeviceInfo);
        }
        if button_input(&toolbar_command(ui, "Device Info…", true)).is_some() {
            self.device_info_open = true;
            Self::log_device_info(services.log, ShellAction::OpenWb2DeviceInfo);
        }
        for (kind, label) in [
            (FileKind::Preset, "Open Preset…"),
            (FileKind::Bank, "Open Bank…"),
            (FileKind::Bundle, "Open Bundle…"),
        ] {
            if toolbar_command(ui, label, true).clicked() {
                return Some(kind.open_action());
            }
        }

        let kind = self.file_kind()?;
        let label = match kind {
            FileKind::Preset => "Save As…",
            FileKind::Bank => "Save Bank As…",
            FileKind::Bundle => "Save Bundle As…",
        };
        toolbar_command(ui, label, true)
            .clicked()
            .then_some(kind.save_action())
    }

    fn history_available(&self, action: HistoryAction) -> bool {
        self.drafts
            .active()
            .is_some_and(|document| document.can_restore(action))
    }

    fn run_history(&mut self, action: HistoryAction, trace: &Operation) {
        self.local_history(
            action,
            WidgetInput::Other,
            &trace.child(Endpoint::WorkbenchHd),
        );
    }
}
