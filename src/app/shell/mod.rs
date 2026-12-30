//! Application navigation, tab lifecycle, and shared commands.
use super::variax_panel::VariaxEditor;
use super::*;
use variax_workbench::{
    ui::{assets, chrome, connections, interaction::button_input, theme},
    workbench_hd_quit::{Decision as Wb2QuitDecision, FileOutcome as Wb2QuitOutcome, SessionFiles},
};

mod bass_reads;
pub(super) use bass_reads::{BassReadJob, BassReadResult, BassStoreConfirmation};
mod connection_inventory;
mod detect;
mod device_check_stage;
mod editor_chrome;
mod events;
#[cfg(feature = "usb")]
#[allow(
    dead_code,
    reason = "Internal fake admission is not wired to native discovery or a public command"
)]
pub(crate) mod fixture_admission;
#[cfg(feature = "usb")]
#[allow(
    dead_code,
    reason = "Internal fixture coordinator is not wired to native discovery or a public command"
)]
pub(crate) mod fixture_group;
pub(super) use editor_chrome::{EditorChrome, LibrarianClicks, librarian_window_controls};
mod session_log_panel;
pub(in crate::editor) mod sync_presentation;
pub(super) use connection_inventory::ConnectionInventory;
pub(super) use device_check_stage::DeviceCheckStage;
pub(super) use events::ShellInvocation;
use events::{Disposition, ShellAction, ShellInput};
pub(super) use session_log_panel::SessionLogPanel;
pub(super) use session_log_panel::open_folder_async;
#[cfg(test)]
mod detection_tests;
pub(super) use detect::DetectConfirmation;

const SUPPORTED_LIVE_DEVICES: &[(&str, &str)] = &[
    ("podxt", "PODxt Live"),
    ("variax", "Variax 300/600"),
    (
        "variax-usb-interface",
        "Variax USB Interface · hardware untested",
    ),
];

pub(super) enum CloseRequest {
    Tab(TabId),
    ConfirmRead {
        id: TabId,
    },
    StoppingRead {
        id: TabId,
    },
    Quit {
        approved: Vec<TabId>,
    },
    ReleaseTab {
        id: TabId,
    },
    ReleaseQuit,
    ConfirmWb2Quit {
        release: Disposition,
    },
    Wb2QuitResults {
        outcomes: [Wb2QuitOutcome; 2],
        release: Disposition,
    },
}

fn show_close_summary(ui: &mut egui::Ui, selected: TabId, tabs: &[tabs::PendingTab]) {
    egui::ScrollArea::vertical()
        .id_salt("pending-tab-changes")
        .max_height(200.0)
        .show(ui, |ui| {
            if let Some((index, current)) =
                tabs.iter().enumerate().find(|(_, tab)| tab.id == selected)
            {
                ui.strong(format!(
                    "Now resolving ({} of {}): {}",
                    index + 1,
                    tabs.len(),
                    current.title
                ));
                for item in &current.items {
                    ui.label(format!("• {item}"));
                }
            }
            for (index, tab) in tabs.iter().enumerate() {
                if tab.id == selected {
                    continue;
                }
                ui.label(format!(
                    "Also unsaved ({} of {}): {}",
                    index + 1,
                    tabs.len(),
                    tab.title
                ));
                for item in &tab.items {
                    ui.label(format!("• {item}"));
                }
            }
        });
    ui.separator();
}

impl Workbench {
    pub(super) fn new(ctx: &egui::Context, defaults: EditorDefaults) -> Self {
        theme::apply(ctx);
        // Family editors are still laid out for the previous spacing. The
        // Variax pickup drag is calibrated to that scale. #219 restyles the
        // editors. Shell controls ask for the 32px target themselves.
        ctx.style_mut(|style| {
            style.spacing.item_spacing = egui::vec2(10.0, 10.0);
            style.spacing.button_padding = egui::vec2(12.0, 7.0);
            style.spacing.interact_size = egui::vec2(40.0, 18.0);
        });
        let detection = DetectionService::platform();
        let physical_usb = detection.as_ref().and_then(|_| {
            use line6_devices::transport::physical_usb::Monitor;
            use variax_workbench::hardware_gates::{Gate, run_if_unlocked};

            run_if_unlocked(Gate::OsDiscovery, || {
                Monitor::subscribe().map_err(|error| error.to_string())
            })
            .ok()
        });
        Self {
            #[cfg(not(test))]
            dialogs: Box::new(NativeDialogs),
            #[cfg(test)]
            dialogs: Box::new(FakeDialogs::default()),
            picker: Picker::default(),
            shell_picker: None,
            bass_read_job: None,
            bass_read_result: None,
            bass_store_confirmation: None,
            help: false,
            editor_chrome: EditorChrome::default(),
            session_log_panel: SessionLogPanel::new(),
            permit_close: false,
            theme_polled: Instant::now() - Duration::from_secs(2),
            theme_text: String::new(),
            screenshot: None,
            window_preferences: None,
            frame_count: 0,
            device_check_open: false,
            device_check_notice: String::new(),
            backup_choice: None,
            backup_root: if cfg!(test) {
                None
            } else {
                variax_workbench::output_paths::backup()
            },
            startup_backup_decisions: Default::default(),
            startup_backup: Vec::new(),
            startup_backup_run: None,
            backup_active: None,
            backup_progress: String::new(),
            backup_saved: None,
            backup_results: Vec::new(),
            backup_reveal: None,
            startup_backup_enabled: false,
            backup_rx: None,
            backup_cancel: None,
            tone_choice: None,
            tone_channel: "1A".into(),
            tone_rx: None,
            device_check_step_two_saved: false,
            device_check: Some(Self::new_device_check()),
            device_check_stage: None,
            #[cfg(test)]
            device_check_backup_fixture: None,
            #[cfg(test)]
            device_check_tone_fixture: None,
            #[cfg(test)]
            device_check_before_stage: None,
            device_check_focus: None,
            last_stage_yes_click: None,
            #[cfg(test)]
            pending_buttons: HashMap::new(),
            #[cfg(test)]
            tools_menu_buttons: HashMap::new(),
            #[cfg(test)]
            #[cfg(test)]
            device_check_buttons: HashMap::new(),
            #[cfg(test)]
            device_check_button_ids: HashMap::new(),
            #[cfg(test)]
            device_check_visible: String::new(),
            defaults,
            tabs: Tabs::default(),
            connections: connections::Connections::default(),
            #[cfg(target_os = "windows")]
            windows_driver_status: None,
            startup_connection: false,
            connection_inventory: ConnectionInventory::default(),
            detection,
            physical_usb,
            detect_confirmation: None,
            inventory_refresh: Default::default(),
            next_detection: Instant::now(),
            detection_status: None,
            #[cfg(test)]
            detection_buttons: HashMap::new(),
            shell_error: None,
            shell_status: String::new(),
            close_request: None,
            close_invocation: None,
            queued_quit: None,
            close_release_failed: false,
            quit_release_warning_until: None,
            waiting_for_hardware: false,
            closing_tab: None,
            close_discards: Vec::new(),
            wb2_factory_names: None,
            wb2_quit_files: None,
            #[cfg(test)]
            tab_buttons: HashMap::new(),
            #[cfg(test)]
            clear_window_controls: cfg!(target_os = "macos"),
        }
    }

    pub(super) fn from_options(ctx: &egui::Context, options: GuiOptions) -> Self {
        let data_root = options
            .preferences
            .parent()
            .expect("editor preferences have a parent");
        let wb2_factory_path = variax_workbench::workbench_hd_factory::path(data_root);
        let wb2_quit_files = SessionFiles::load(data_root, data_root);
        let mut app = Self::new(
            ctx,
            EditorDefaults {
                artwork: options.artwork,
                preferences: Some(options.preferences),
                startup_panel: options.tab,
            },
        );
        app.wb2_quit_files = Some(wb2_quit_files);
        if let Some(path) = options.preset {
            app.shell_error = app.open_file(path).err();
        } else if options.tab.is_some() || options.screenshot.is_some() {
            app.new_tab(registry::LEGACY_STARTUP);
        }
        // Screenshot runs target the requested editor view.
        app.startup_connection = options.screenshot.is_none();
        app.startup_backup_enabled = app.startup_connection;
        app.screenshot = options.screenshot;
        // Apply the startup view only while opening the startup file or example.
        app.defaults.startup_panel = None;
        let operation = Operation::begin(variax_workbench::session_log::Endpoint::Workbench);
        match variax_workbench::workbench_hd_factory::load(
            &wb2_factory_path,
            &operation,
            ShellInput::Window,
        ) {
            Ok(names) => app.wb2_factory_names = names,
            Err(error) => app.shell_error = Some(error),
        }
        app
    }

    fn open_file(&mut self, path: PathBuf) -> Result<TabId, String> {
        self.open_file_kind(path, None)
    }

    fn open_file_kind(
        &mut self,
        path: PathBuf,
        expected: Option<variax_workbench::workbench_hd_preview::FileKind>,
    ) -> Result<TabId, String> {
        use variax_workbench::workbench_hd_preview::FileKind;
        let ceiling = registry::FAMILIES
            .iter()
            .map(|family| family.info().ceiling)
            .max()
            .unwrap_or(0);
        let bytes = tabs::open_candidate(&path, ceiling)?;
        if let Some(expected) = expected
            && FileKind::identify(&bytes) != Some(expected)
        {
            return Err(format!(
                "Expected a {} (FORM/{}).",
                expected.label(),
                expected.tag()
            ));
        }
        let mut matches = registry::FAMILIES
            .iter()
            .copied()
            .filter(|family| bytes.len() as u64 <= family.info().ceiling && family.claims(&bytes));
        let family = matches
            .next()
            .ok_or("No editor recognizes this preset, bank, or collection.")?;
        if matches.next().is_some() {
            return Err("More than one editor recognizes this file.".into());
        }
        let id = self
            .tabs
            .open(family, &self.defaults, TabSource::File(path, bytes))?;
        self.attach_hd_user_collection(id);
        Ok(id)
    }

    pub(super) fn request_open_file(&mut self, ctx: &egui::Context) -> bool {
        let filters = registry::FAMILIES
            .iter()
            .map(|family| {
                let info = family.info();
                FileFilter {
                    name: info.title,
                    extensions: info.extensions,
                }
            })
            .collect();
        self.request_picker(
            ctx,
            PickRequest::OpenEditorFile(filters),
            PickerAction::OpenFile,
        )
    }

    #[cfg(all(test, feature = "usb"))]
    pub(super) fn test_shell_shortcuts(&mut self, ctx: &egui::Context) {
        self.shell_shortcuts(ctx);
    }

    // Existing editor-lane tests still use their immediate fake dialogs.
    #[cfg(test)]
    pub(super) fn open_file_dialog(&mut self) {
        let context = egui::Context::default();
        self.request_open_file(&context);
        self.poll_picker(&context);
    }

    pub(super) fn request_picker(
        &mut self,
        ctx: &egui::Context,
        request: PickRequest,
        action: PickerAction,
    ) -> bool {
        let started = self
            .picker
            .start(action, || self.dialogs.start_picker(request));
        if started {
            ctx.request_repaint();
        }
        started
    }

    pub(super) fn poll_picker(&mut self, ctx: &egui::Context) {
        if let Some(PickerAction::Tab { discard, .. }) = self.picker.take_action_if(|action| {
            matches!(action, PickerAction::Tab { id, .. } if self.tabs.index(*id).is_none())
        }) {
            discard();
            if let Some(invocation) = self.shell_picker.take() {
                invocation.record(Disposition::Cancelled);
            }
        }
        let Some((action, path)) = self.picker.poll_with(ctx, |action, path| {
            let PickerAction::Tab {
                editor_save: Some(save),
                ..
            } = action
            else {
                return std::task::Poll::Ready(());
            };
            confirm_editor_destination(
                ctx,
                path,
                save,
                self.session_log_panel.log(),
                #[cfg(test)]
                &mut self.pending_buttons,
            )
        }) else {
            return;
        };
        let invocation = self.shell_picker.take();
        let selected = path.is_some();
        let mut disposition = if selected {
            Disposition::Accepted
        } else {
            Disposition::Cancelled
        };
        let is_wb2_open = matches!(action, PickerAction::OpenWorkbenchHd(_));
        match action {
            PickerAction::OpenFile | PickerAction::OpenWorkbenchHd(_) => {
                if let Some(path) = path {
                    let expected = match action {
                        PickerAction::OpenWorkbenchHd(kind) => Some(kind),
                        _ => None,
                    };
                    self.shell_error = self.open_file_kind(path, expected).err();
                    disposition = if self.shell_error.is_none() {
                        Disposition::Applied
                    } else {
                        Disposition::Failed
                    };
                }
            }
            PickerAction::LibraryHome => {
                if let (Some(draft), Some(path)) = (&mut self.editor_chrome.preferences, path) {
                    draft.home = Some(path);
                    draft.home_changed = true;
                    disposition = Disposition::Applied;
                }
            }
            PickerAction::BassRead { read, attachment } => {
                if let Some(path) = path {
                    self.start_bass_read(ctx, read, attachment, path, invocation);
                } else {
                    self.record_bass_picker_cancel(invocation);
                }
                return;
            }
            PickerAction::BassWrite { write, attachment } => {
                if let Some(path) = path {
                    self.open_bass_capture(ctx, write, attachment, &path, invocation);
                } else {
                    self.record_bass_picker_cancel(invocation);
                }
                return;
            }
            PickerAction::ExportSessionLog => {
                if let Some(invocation) = &invocation {
                    invocation.record(disposition);
                }
                self.session_log_panel.export_to(ctx, path, invocation);
                return;
            }
            PickerAction::Backup {
                choice,
                target,
                invocation,
            } => {
                invocation.record(DeviceCheckAuxEvent::PickerResult, disposition);
                self.start_backup_in(choice, target, path, invocation);
            }
            PickerAction::StartupBackup(choices) => {
                for selected in &choices {
                    selected
                        .invocation
                        .record(DeviceCheckAuxEvent::PickerResult, disposition);
                }
                self.start_startup_backups(choices, path);
                ctx.request_repaint();
            }
            PickerAction::SaveReport { restart, operation } => {
                let outcome = if let Some(path) = path {
                    if restart {
                        self.save_step_two_report_then_restart(&path)
                    } else {
                        self.note_sanitized_report_save(&path)
                    }
                } else {
                    if restart && self.device_check().identification_timed_out() {
                        self.device_check_notice =
                            "Report save canceled. Device Check is still stopped at step 2.".into();
                    }
                    Disposition::Cancelled
                };
                operation.device_check(DeviceCheckIntent::SaveReport { restart }, outcome);
            }
            PickerAction::Tab {
                id,
                complete,
                editor_save,
                ..
            } => {
                let result = self.with_tab(id, |entry, services| {
                    services.replace_selected_file = editor_save.is_some_and(|save| save.replace);
                    complete(entry.editor.as_mut(), path, services);
                });
                if self.closing_tab == Some(id) {
                    self.apply_tab_close_result(id, result, ctx);
                }
            }
        }
        if let Some(invocation) = invocation {
            if is_wb2_open {
                invocation.record_file_result(disposition);
            } else {
                invocation.record(disposition);
            }
        }
    }

    fn attach_hd_user_collection(&mut self, id: TabId) {
        let Some(user) = self.wb2_quit_files.as_ref().map(SessionFiles::user_tunings) else {
            return;
        };
        let Some(index) = self.tabs.index(id) else {
            return;
        };
        let editor = self.tabs.entries[index].editor.as_mut() as &mut dyn std::any::Any;
        if let Some(editor) = editor.downcast_mut::<super::workbench_hd_panel::WorkbenchHdTab>() {
            if let Some(files) = &self.wb2_quit_files {
                files.activate_hd();
            }
            editor.set_user_tuning_collection(user);
        }
    }

    pub(super) fn new_tab(&mut self, family: &'static dyn ProductFamily) {
        let result = self.tabs.open(family, &self.defaults, TabSource::New);
        if let Ok(id) = result {
            self.attach_hd_user_collection(id);
        }
        if let Ok(id) = result
            && let Some(names) = &self.wb2_factory_names
        {
            let index = self.tabs.index(id).expect("the new tab is open");
            let editor = self.tabs.entries[index].editor.as_mut() as &mut dyn std::any::Any;
            if let Some(editor) = editor.downcast_mut::<super::workbench_hd_panel::WorkbenchHdTab>()
            {
                editor.preview_factory(names);
            }
        }
        self.shell_error = result.err();
    }

    pub(super) fn with_tab(
        &mut self,
        id: TabId,
        action: impl FnOnce(&mut TabEntry, &mut EditorServices<'_>),
    ) -> Option<CloseResult> {
        self.with_tab_prompt(id, None, action)
    }

    fn with_tab_prompt(
        &mut self,
        id: TabId,
        close_discards: Option<&mut Vec<tabs::DeferredDiscard>>,
        action: impl FnOnce(&mut TabEntry, &mut EditorServices<'_>),
    ) -> Option<CloseResult> {
        let index = self.tabs.index(id)?;
        let hd_observation = self
            .detection
            .as_ref()
            .map(DetectionService::workbench_hd_observation)
            .unwrap_or_default();
        if let Some(editor) = (self.tabs.entries[index].editor.as_mut() as &mut dyn std::any::Any)
            .downcast_mut::<super::workbench_hd_panel::WorkbenchHdTab>()
        {
            editor.set_device_info(hd_observation);
        }
        let mut services = EditorServices {
            log: self.session_log_panel.log(),
            dialogs: self.dialogs.as_mut(),
            picker: &mut self.picker,
            replace_selected_file: false,
            tab: id,
            close: CloseResult::Pending,
            close_discards,
            close_saving: None,
            operation: None,
            family_actions_enabled: true,
            requested_action: None,
            #[cfg(test)]
            prompt_buttons: &mut self.pending_buttons,
        };
        action(&mut self.tabs.entries[index], &mut services);
        let result = services.close;
        let saving = services.close_saving;
        if let Some(outcome) = saving {
            self.record_close_decision(id, ShellAction::SaveClose, outcome);
        }
        Some(result)
    }

    fn with_active(&mut self, action: impl FnOnce(&mut TabEntry, &mut EditorServices<'_>)) {
        if let Some(id) = self.tabs.active {
            self.with_tab(id, action);
        }
    }

    pub(super) fn has_prompt(&self) -> bool {
        self.close_request.is_some() || self.has_other_prompt() || self.picker.is_confirming()
    }

    fn has_other_prompt(&self) -> bool {
        self.detect_confirmation.is_some()
            || self.bass_store_confirmation.is_some()
            || self
                .tabs
                .active
                .and_then(|id| self.tabs.index(id))
                .is_some_and(|index| self.tabs.entries[index].editor.blocking_prompt())
    }

    fn close_blocks_active_editor(&self) -> bool {
        match self.close_request {
            Some(CloseRequest::ReleaseTab { id }) => {
                self.queued_quit.is_some() || self.tabs.active == Some(id)
            }
            Some(_) => true,
            None => false,
        }
    }

    pub(super) fn pending_dialog(&mut self, ctx: &egui::Context) {
        if self.picker.is_open() {
            return;
        }
        #[cfg(test)]
        self.pending_buttons.clear();
        if let Some(CloseRequest::ConfirmRead { id }) = self.close_request {
            self.close_read_dialog(ctx, id);
        } else if matches!(self.close_request, Some(CloseRequest::StoppingRead { .. })) {
            egui::Window::new("Stopping read…")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("Waiting for the connection to be released.");
                });
        } else if matches!(
            self.close_request,
            Some(CloseRequest::ConfirmWb2Quit { .. } | CloseRequest::Wb2QuitResults { .. })
        ) {
            self.wb2_quit_dialog(ctx);
        } else if let Some(id) = self.closing_tab {
            let summaries = self.close_summaries();
            let mut discards = std::mem::take(&mut self.close_discards);
            let prior_discards = discards.len();
            let mut title = "Unsaved changes";
            self.with_tab_prompt(id, Some(&mut discards), |entry, services| {
                title = entry.editor.close_prompt_title(services);
            });
            let window = egui::Window::new(title)
                .id(egui::Id::new("workbench-close-warning"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    show_close_summary(ui, id, &summaries);
                    self.with_tab_prompt(id, Some(&mut discards), |entry, services| {
                        entry.editor.close_prompt(ui, services)
                    })
                });
            if let Some(window) = &window {
                ctx.move_to_top(window.response.layer_id);
            }
            let result = window.map_or(Some(CloseResult::Pending), |response| {
                response.inner.flatten()
            });
            if discards.len() > prior_discards {
                self.record_close_decision(id, ShellAction::DiscardClose, Disposition::Accepted);
            }
            self.close_discards = discards;
            self.apply_tab_close_result(id, result, ctx);
        } else {
            self.with_active(|entry, services| {
                if !entry.closing {
                    entry.editor.local_prompt(ctx, services);
                }
            });
        }
    }

    fn close_summaries(&self) -> Vec<tabs::PendingTab> {
        self.tabs
            .entries
            .iter()
            .filter_map(|entry| {
                if matches!(self.close_request, Some(CloseRequest::Tab(id)) if id != entry.id) {
                    return None;
                }
                let items = entry.editor.pending_changes();
                (!items.is_empty()).then(|| tabs::PendingTab {
                    id: entry.id,
                    title: entry.title(),
                    items,
                })
            })
            .collect()
    }

    fn record_close_decision(&self, id: TabId, action: ShellAction, disposition: Disposition) {
        if let Some(invocation) = &self.close_invocation
            && let Some(index) = self.tabs.index(id)
        {
            let operation = invocation
                .operation
                .child(events::endpoint(self.tabs.entries[index].family.info().id));
            operation.ui(
                variax_workbench::session_log::Control::ShellCommand,
                variax_workbench::session_log::UiAction::ShellCloseTab {
                    id: action,
                    tab: id,
                },
                disposition,
            );
            if disposition == Disposition::Failed {
                operation.finished(false);
            }
        }
    }

    fn record_close_targets(&self, tab: Option<TabId>) {
        for entry in &self.tabs.entries {
            if tab.is_none_or(|id| entry.id == id) {
                self.record_close_decision(
                    entry.id,
                    ShellAction::CloseAffectedTab,
                    Disposition::Accepted,
                );
            }
        }
    }

    fn apply_tab_close_result(
        &mut self,
        id: TabId,
        result: Option<CloseResult>,
        ctx: &egui::Context,
    ) {
        match result {
            Some(CloseResult::Pending) => {}
            Some(CloseResult::Cancelled) => {
                self.record_close_decision(id, ShellAction::CancelClose, Disposition::Cancelled);
                self.cancel_close();
            }
            Some(CloseResult::Ready) | None => {
                self.closing_tab = None;
                match &mut self.close_request {
                    Some(CloseRequest::Quit { approved }) => {
                        approved.push(id);
                        self.advance_close(ctx);
                    }
                    Some(CloseRequest::Tab(_)) => {
                        self.cancel_pending_tab_sync(id, ctx);
                        self.begin_close_release(Some(id), ctx);
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn cancel_close(&mut self) {
        for discard in &self.close_discards {
            self.record_close_decision(
                discard.tab,
                ShellAction::DiscardClose,
                Disposition::Cancelled,
            );
        }
        self.finish_close(Disposition::Cancelled);
    }

    fn finish_close(&mut self, outcome: Disposition) {
        if let Some(invocation) = self.close_invocation.take() {
            invocation.record(outcome);
        }
        self.close_discards.clear();
        self.close_release_failed = false;
        self.quit_release_warning_until = None;
        self.closing_tab = None;
        self.close_request = None;
        self.waiting_for_hardware = false;
    }

    fn advance_close(&mut self, ctx: &egui::Context) {
        if matches!(self.close_request, Some(CloseRequest::Quit { .. })) {
            self.inventory_refresh.discard();
            self.cancel_full_backup();
            let identity_busy = self
                .detection
                .as_mut()
                .is_some_and(DetectionService::cancel_identity_for_quit);
            let check_busy = self.close_running_device_check();
            let was_waiting = self.waiting_for_hardware;
            self.waiting_for_hardware =
                identity_busy || self.backup_rx.is_some() || self.tone_rx.is_some() || check_busy;
            if self.waiting_for_hardware {
                self.shell_status =
                    "Waiting for the device operation to finish before quitting.".into();
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            if was_waiting
                && self.shell_status
                    == "Waiting for the device operation to finish before quitting."
            {
                self.shell_status.clear();
            }
        }
        if let Some(CloseRequest::Tab(id)) = self.close_request
            && let Some(index) = self.tabs.index(id)
        {
            let entry = &self.tabs.entries[index];
            let key = entry
                .device
                .as_ref()
                .map(|device| device.device.key.clone());
            if (entry.editor.local_sync_phase().is_none()
                && entry.editor.local_sync_cleanup_failed())
                || key
                    .as_ref()
                    .is_some_and(|key| self.connection_inventory.tab_sync_cleanup_failed(key))
            {
                self.shell_error =
                    Some("Could not close the tab: the read's connection release failed.".into());
                self.finish_close(Disposition::Failed);
                return;
            }
            let running = key
                .as_ref()
                .is_some_and(|key| self.connection_inventory.tab_sync_running(key));
            if running || entry.editor.local_sync_phase().is_some() {
                self.tabs.active = Some(id);
                self.close_request = Some(CloseRequest::ConfirmRead { id });
                return;
            }
            if !entry.editor.dirty()
                && let Some(key) = key
                && self.connection_inventory.tab_sync_pending(&key)
            {
                self.cancel_tab_connection_sync(&key, ctx);
            }
        }
        let Some(request) = &self.close_request else {
            return;
        };
        let mut target = None;
        for entry in &mut self.tabs.entries {
            let consider = match request {
                CloseRequest::Tab(id) => entry.id == *id,
                CloseRequest::Quit { approved } => !approved.contains(&entry.id),
                CloseRequest::ReleaseTab { .. }
                | CloseRequest::ReleaseQuit
                | CloseRequest::ConfirmRead { .. }
                | CloseRequest::StoppingRead { .. }
                | CloseRequest::ConfirmWb2Quit { .. }
                | CloseRequest::Wb2QuitResults { .. } => return,
            };
            if !consider {
                continue;
            }
            let startup_sync = entry.device.as_ref().is_some_and(|device| {
                self.connection_inventory
                    .startup_sync_active(&device.device.key)
            });
            if entry.editor.busy_for_close() || entry.editor.blocking_prompt() {
                if startup_sync {
                    if matches!(request, CloseRequest::Quit { .. })
                        && !entry.editor.blocking_prompt()
                    {
                        entry.editor.cancel_connection_sync();
                        continue;
                    }
                    self.tabs.active = Some(entry.id);
                    if matches!(request, CloseRequest::Tab(_)) {
                        self.shell_error =
                            Some("Finish the open dialog before closing this tab.".into());
                    }
                    self.cancel_close();
                    return;
                }
                entry.editor.cancel_operation();
                self.tabs.active = Some(entry.id);
                if matches!(request, CloseRequest::Tab(_)) {
                    self.shell_error = Some(
                        "Stopping the current operation. Close the tab again after it finishes."
                            .into(),
                    );
                }
                self.cancel_close();
                return;
            }
            if target.is_none() && entry.editor.dirty() {
                target = Some(entry.id);
            }
        }
        if let Some(id) = target {
            self.tabs.active = Some(id);
            self.closing_tab = Some(id);
        } else if let Some(CloseRequest::Tab(id)) = self.close_request {
            self.begin_close_release(Some(id), ctx);
        } else {
            self.begin_close_release(None, ctx);
        }
    }

    fn cancel_pending_tab_sync(&mut self, id: TabId, ctx: &egui::Context) {
        let key = self.tabs.index(id).and_then(|index| {
            self.tabs.entries[index]
                .device
                .as_ref()
                .map(|device| device.device.key.clone())
        });
        if let Some(key) = key
            && self.connection_inventory.tab_sync_pending(&key)
        {
            self.cancel_tab_connection_sync(&key, ctx);
        }
    }

    fn close_read_dialog(&mut self, ctx: &egui::Context, id: TabId) {
        egui::Window::new("Stop reading the library and close this tab?")
            .id(egui::Id::new("close-tab-during-read"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let stop = toolbar_command(ui, "Stop and close", true);
                    let keep = toolbar_command(ui, "Keep reading", true);
                    #[cfg(test)]
                    {
                        self.pending_buttons.insert("stop-read-close", stop.rect);
                        self.pending_buttons.insert("keep-reading", keep.rect);
                    }
                    if button_input(&stop).is_some() {
                        self.stop_read_for_close(id, ctx);
                    }
                    if button_input(&keep).is_some() {
                        self.record_close_decision(
                            id,
                            ShellAction::CancelClose,
                            Disposition::Cancelled,
                        );
                        self.cancel_close();
                    }
                });
            });
    }

    fn stop_read_for_close(&mut self, id: TabId, ctx: &egui::Context) {
        let Some(index) = self.tabs.index(id) else {
            self.cancel_close();
            return;
        };
        let key = self.tabs.entries[index]
            .device
            .as_ref()
            .map(|device| device.device.key.clone());
        let local_running = self.tabs.entries[index].editor.local_sync_phase().is_some();
        if let Some(key) = key
            .as_ref()
            .filter(|key| self.connection_inventory.tab_sync_running(key))
        {
            self.cancel_tab_connection_sync(key, ctx);
        }
        if local_running {
            self.tabs.entries[index].editor.cancel_local_sync();
            self.record_close_decision(id, ShellAction::CancelEditorRead, Disposition::Cancelled);
        }
        self.close_request = Some(CloseRequest::StoppingRead { id });
        ctx.request_repaint();
    }

    fn poll_read_for_close(&mut self, ctx: &egui::Context) {
        let Some(CloseRequest::StoppingRead { id }) = self.close_request else {
            return;
        };
        let Some(index) = self.tabs.index(id) else {
            self.cancel_close();
            return;
        };
        let entry = &self.tabs.entries[index];
        let running = entry.device.as_ref().is_some_and(|device| {
            self.connection_inventory
                .tab_sync_running(&device.device.key)
        });
        let cleanup_failed = entry.editor.local_sync_cleanup_failed()
            || entry.device.as_ref().is_some_and(|device| {
                self.connection_inventory
                    .tab_sync_cleanup_failed(&device.device.key)
            });
        if running || entry.editor.local_sync_phase().is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        if cleanup_failed {
            self.shell_error =
                Some("Could not close the tab: the read's connection release failed.".into());
            self.finish_close(Disposition::Failed);
            return;
        }
        self.close_request = Some(CloseRequest::Tab(id));
        self.advance_close(ctx);
    }

    fn begin_close_release(&mut self, tab: Option<TabId>, ctx: &egui::Context) {
        for discard in std::mem::take(&mut self.close_discards) {
            if let Some(index) = self.tabs.index(discard.tab) {
                (discard.apply)(self.tabs.entries[index].editor.as_mut());
                self.record_close_decision(
                    discard.tab,
                    ShellAction::DiscardClose,
                    Disposition::Applied,
                );
            }
        }
        self.close_request = Some(match tab {
            Some(id) => CloseRequest::ReleaseTab { id },
            None => CloseRequest::ReleaseQuit,
        });
        for entry in &mut self.tabs.entries {
            if tab.is_none_or(|id| id == entry.id) {
                entry.closing = true;
                entry.close_started = Some(Instant::now());
                if tab.is_some() {
                    entry.editor.begin_close();
                } else {
                    entry.editor.begin_quit();
                }
            }
        }
        self.poll_close_release(ctx);
    }

    fn poll_close_release(&mut self, ctx: &egui::Context) {
        use std::task::Poll;

        // Stop the paired parent after its guitar editor has requested release,
        // and keep both alive until their checked releases have returned.
        let mut pending = matches!(self.close_request, Some(CloseRequest::ReleaseQuit))
            && self
                .detection
                .as_mut()
                .is_some_and(DetectionService::cancel_for_quit);
        for entry in &mut self.tabs.entries {
            let Some(start) = entry.close_started else {
                continue;
            };
            let Poll::Ready(release) = entry.editor.poll_close() else {
                pending = true;
                continue;
            };
            entry.close_started = None;
            let outcome = match release {
                tabs::CloseRelease::Idle => true,
                tabs::CloseRelease::Checked(result) => {
                    let success = result.is_ok();
                    if let Some(invocation) = &self.close_invocation {
                        invocation
                            .operation
                            .child(events::endpoint(entry.family.info().id))
                            .checked_release(success, start.elapsed());
                    }
                    if let Err(warning) = result {
                        eprintln!("{warning}");
                        self.connections.report_diagnostic(warning);
                    }
                    success
                }
            };
            self.close_release_failed |= !outcome;
        }
        if pending {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        if matches!(self.close_request, Some(CloseRequest::ReleaseQuit))
            && self
                .detection
                .as_ref()
                .is_some_and(DetectionService::startup_release_hung)
        {
            let warning = super::detection::PODXT_RELEASE_HUNG;
            let deadline = *self.quit_release_warning_until.get_or_insert_with(|| {
                eprintln!("{warning}");
                self.connections.report_diagnostic(warning.into());
                Instant::now() + connections::COMPLETE_PAUSE
            });
            let remaining = deadline.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
                return;
            }
        }
        let outcome = if self.close_release_failed {
            Disposition::Failed
        } else {
            Disposition::Applied
        };
        match self.close_request {
            Some(CloseRequest::ReleaseTab { id }) => {
                self.tabs.close(id);
                self.finish_close(outcome);
                if let Some(invocation) = self.queued_quit.take() {
                    self.start_quit(ctx, invocation);
                }
            }
            Some(CloseRequest::ReleaseQuit) => {
                if let Some(service) = &mut self.detection {
                    service.release_hung_startup_lease_for_exit();
                }
                if self
                    .wb2_quit_files
                    .as_ref()
                    .is_some_and(SessionFiles::has_input)
                {
                    self.close_request = Some(CloseRequest::ConfirmWb2Quit { release: outcome });
                } else {
                    self.finish_quit(ctx, outcome);
                }
            }
            _ => {}
        }
    }

    fn wb2_quit_dialog(&mut self, ctx: &egui::Context) {
        egui::Modal::new(egui::Id::new("workbench-hd-quit")).show(ctx, |ui| {
            match &self.close_request {
                Some(CloseRequest::ConfirmWb2Quit { release }) => {
                    let release = *release;
                    ui.heading("Save Workbench HD session files?");
                    ui.label("Existing files will be preserved.");
                    let available = self
                        .wb2_quit_files
                        .as_ref()
                        .is_some_and(SessionFiles::has_available);
                    if !available {
                        ui.label("There are no valid session files to save.");
                    }
                    ui.horizontal(|ui| {
                        for (label, decision, enabled, test_id) in [
                            ("Save", Wb2QuitDecision::Save, available, "wb2-quit-save"),
                            (
                                "Quit without saving",
                                Wb2QuitDecision::Decline,
                                true,
                                "wb2-quit-decline",
                            ),
                        ] {
                            let button = toolbar_command(ui, label, enabled);
                            #[cfg(test)]
                            self.pending_buttons.insert(test_id, button.rect);
                            #[cfg(not(test))]
                            let _ = test_id;
                            if button_input(&button).is_some() {
                                self.resolve_wb2_quit(ctx, decision, release);
                            }
                        }
                    });
                }
                Some(CloseRequest::Wb2QuitResults { outcomes, release }) => {
                    let release = *release;
                    ui.heading("Workbench HD session files");
                    for outcome in outcomes {
                        ui.label(outcome.to_string());
                    }
                    let button = toolbar_command(ui, "Continue Quit", true);
                    #[cfg(test)]
                    self.pending_buttons
                        .insert("wb2-quit-continue", button.rect);
                    if button_input(&button).is_some() {
                        self.finish_quit(ctx, release);
                    }
                }
                _ => {}
            }
        });
    }

    fn resolve_wb2_quit(
        &mut self,
        ctx: &egui::Context,
        decision: Wb2QuitDecision,
        release: Disposition,
    ) {
        let Some(files) = self.wb2_quit_files.take() else {
            return;
        };
        let operation = self
            .close_operation()
            .expect("quit operation")
            .child(variax_workbench::session_log::Endpoint::WorkbenchHd);
        let outcomes = files.resolve(decision, &operation, ShellInput::Dialog);
        match decision {
            Wb2QuitDecision::Save => {
                self.close_request = Some(CloseRequest::Wb2QuitResults { outcomes, release })
            }
            Wb2QuitDecision::Decline => self.finish_quit(ctx, release),
        }
    }

    fn finish_quit(&mut self, ctx: &egui::Context, outcome: Disposition) {
        self.finish_close(outcome);
        for entry in &mut self.tabs.entries {
            entry.closing = false;
        }
        self.permit_close = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub(super) fn release_devices_on_exit(&mut self) {
        // An OS exit can bypass the checked window-close flow. Ask the editors
        // to release before the paired detector stops, as in a normal quit.
        if !self.permit_close {
            for entry in &mut self.tabs.entries {
                entry.editor.begin_quit();
            }
        }
        if let Some(mut detection) = self.detection.take() {
            detection.defer_release_on_exit();
        }
        drop(std::mem::take(&mut self.tabs));
    }

    pub(super) fn request_close(&mut self, ctx: &egui::Context) {
        let invocation = self.shell_invocation(ShellAction::Quit, ShellInput::Window, "");
        self.request_close_with(ctx, invocation);
    }

    fn request_close_with(&mut self, ctx: &egui::Context, invocation: ShellInvocation) {
        self.detect_confirmation = None;
        self.cancel_bass_store();
        if self.permit_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        if self.picker.is_open() {
            invocation.record(Disposition::Blocked);
            return;
        }
        if matches!(self.close_request, Some(CloseRequest::ReleaseTab { .. })) {
            if self.queued_quit.is_none() {
                invocation.record(Disposition::Queued);
                self.queued_quit = Some(invocation);
            } else {
                invocation.record(Disposition::Blocked);
            }
        } else if self.close_request.is_none() {
            invocation.record(Disposition::Accepted);
            self.start_quit(ctx, invocation);
        } else {
            invocation.record(Disposition::Blocked);
        }
    }

    fn start_quit(&mut self, ctx: &egui::Context, invocation: ShellInvocation) {
        self.close_invocation = Some(invocation);
        self.record_close_targets(None);
        self.close_request = Some(CloseRequest::Quit {
            approved: Vec::new(),
        });
        self.advance_close(ctx);
    }

    pub(super) fn close_tab(&mut self, id: TabId, ctx: &egui::Context) {
        let family = self
            .tabs
            .index(id)
            .map(|index| self.tabs.entries[index].family.info().id);
        let invocation = self.shell_invocation(
            ShellAction::CloseTab,
            ShellInput::Window,
            family.unwrap_or_default(),
        );
        if family.is_none() || self.close_request.is_some() || self.picker.is_open() {
            invocation.record(Disposition::Blocked);
            return;
        }
        invocation.record(Disposition::Accepted);
        self.close_invocation = Some(invocation);
        self.record_close_targets(Some(id));
        self.close_request = Some(CloseRequest::Tab(id));
        self.advance_close(ctx);
    }

    pub(super) fn close_operation(&self) -> Option<&Operation> {
        self.close_invocation
            .as_ref()
            .map(|invocation| &invocation.operation)
    }

    pub(super) fn render(&mut self, ctx: &egui::Context) {
        super::worker_release::collect_finished();
        self.refresh_theme(ctx);
        self.poll_detection(ctx);
        if self.waiting_for_hardware {
            self.advance_close(ctx);
        }
        if matches!(
            self.close_request,
            Some(CloseRequest::ReleaseTab { .. } | CloseRequest::ReleaseQuit)
        ) {
            self.poll_close_release(ctx);
        }
        if !self.permit_close {
            self.tabs.poll_parked(ctx);
        }
        #[cfg(feature = "usb")]
        self.defer_paired_variax_follow();
        let trace_root = self
            .inventory_refresh
            .startup(self.session_log_panel.log())
            .clone();
        let mut device_events = Vec::new();
        for entry in &mut self.tabs.entries {
            if self.permit_close || entry.closing {
                continue;
            }
            if let Some(device) = &mut entry.device {
                let trace = device
                    .trace
                    .get_or_insert_with(|| {
                        trace_root.child(events::endpoint(device.device.key.family_id))
                    })
                    .clone();
                entry
                    .editor
                    .observe_device_with_operation(Some(device), &trace);
            } else {
                entry.editor.observe_device(None);
            }
            entry.editor.poll(ctx);
            while let Some(event) = entry.editor.take_device_event() {
                device_events.push((entry.id, event));
            }
        }
        for (tab, event) in device_events {
            self.apply_device_event(tab, event);
        }
        self.poll_connection_sync(ctx);
        self.poll_read_for_close(ctx);
        #[cfg(target_os = "windows")]
        self.refresh_windows_driver_status(ctx);
        for entry in &mut self.tabs.entries {
            let pending = entry
                .device
                .as_ref()
                .and_then(|device| {
                    let labels = entry.editor.sync_labels()?;
                    self.connection_inventory.tab_sync_phase(
                        &self.connections,
                        &device.device.key,
                        labels,
                    )
                })
                .is_some();
            entry.editor.observe_sync_pending(pending);
        }
        if self.startup_connection {
            self.shell_quit_input(ctx);
            self.offer_bass_reads();
            let action = connections::show_startup(
                ctx,
                &mut self.connections,
                Instant::now(),
                SUPPORTED_LIVE_DEVICES,
                connection_artwork,
            );
            self.apply_connection_action(action, ctx);
            self.pending_dialog(ctx);
            self.bass_store_dialog(ctx);
            self.poll_picker(ctx);
            self.poll_bass_read(ctx);
            return;
        }
        self.frame_count += 1;
        if self.screenshot.is_some() && self.frame_count <= 5 {
            ctx.request_repaint();
            if self.frame_count == 5 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
        }
        for event in ctx.input(|input| input.events.clone()) {
            if let egui::Event::Screenshot { image: capture, .. } = event
                && let Some(path) = self.screenshot.take()
            {
                let pixels: Vec<u8> = capture
                    .pixels
                    .iter()
                    .flat_map(|pixel| pixel.to_array())
                    .collect();
                if let Err(error) = save_screenshot(
                    &path,
                    &pixels,
                    capture.size[0] as u32,
                    capture.size[1] as u32,
                ) {
                    self.shell_error = Some(format!("Screenshot: {error}"));
                } else {
                    self.request_close(ctx);
                }
            }
        }
        self.shell_shortcuts(ctx);
        let active_family = self.active_family();
        // The first frame needs room for wrapped commands before the panel has a saved height.
        egui::TopBottomPanel::top("header")
            .resizable(false)
            .show_separator_line(false)
            .default_height(220.0)
            .frame(shell_bar(4, self.clears_window_controls()))
            .show(ctx, |ui| {
                let editor_commands_enabled =
                    !self.close_blocks_active_editor() && !self.has_other_prompt();
                let editor_actions_enabled = !self.picker.is_open()
                    && self
                        .tabs
                        .active
                        .and_then(|id| self.tabs.index(id))
                        .is_some_and(|index| !self.tabs.entries[index].editor.menu_busy());
                // When controls are disabled, discard any popup they already opened.
                ui.push_id((editor_commands_enabled, editor_actions_enabled), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(theme::SPACE_4, theme::SPACE_4);
                        ui.spacing_mut().button_padding = egui::vec2(5.0, 2.0);
                        ui.spacing_mut().interact_size = egui::vec2(24.0, 28.0);
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.style_mut().text_styles.insert(
                            egui::TextStyle::Button,
                            egui::FontId::proportional(theme::BODY),
                        );
                        ui.set_row_height(ui.spacing().interact_size.y);
                        ui.horizontal(toolbar_title);
                        toolbar_enabled_ui(ui, editor_commands_enabled, |ui| {
                            self.editor_commands(ui, ctx);
                        });
                        self.tools_menu(ui);
                        self.editor_preferences_button(ui, active_family);
                        toolbar_enabled_ui(ui, editor_commands_enabled, |ui| {
                            self.editor_edit_menu(ui, active_family, editor_commands_enabled);
                        });
                        self.editor_window_menu(ui, active_family);
                        self.editor_help_menu(ui, active_family);
                    });
                });
            });
        egui::TopBottomPanel::top("tabs")
            .resizable(false)
            .show_separator_line(false)
            .frame(shell_bar(0, false))
            .show(ctx, |ui| {
                ui.set_min_height(40.0);
                self.tab_strip(ui, ctx);
            });
        let active_sync = self
            .tabs
            .active
            .and_then(|id| self.tabs.entries.iter().find(|entry| entry.id == id))
            .and_then(|entry| {
                let key = &entry.device.as_ref()?.device.key;
                let labels = entry.editor.sync_labels()?;
                let managed =
                    self.connection_inventory
                        .tab_sync_phase(&self.connections, key, labels);
                let phase = managed.or_else(|| entry.editor.local_sync_phase())?;
                Some((
                    key.clone(),
                    labels,
                    phase,
                    entry.editor.show_file_during_sync(),
                    managed.is_some(),
                ))
            });
        let active_sync_failure = self
            .tabs
            .active
            .and_then(|id| self.tabs.entries.iter().find(|entry| entry.id == id))
            .and_then(|entry| entry.device.as_ref())
            .and_then(|device| {
                self.connection_inventory
                    .tab_read_failure(&self.connections, &device.device.key)
            })
            .map(str::to_owned);
        egui::TopBottomPanel::bottom("status")
            .resizable(false)
            .show_separator_line(false)
            // A one-line footer is 29 points. A taller first frame would
            // shrink on the next redraw and move an editor scroll offset.
            .default_height(29.0)
            .frame(shell_bar(0, false))
            .show(ctx, |ui| {
                let active_retry = self
                    .tabs
                    .active
                    .and_then(|id| self.tabs.index(id))
                    .and_then(|index| self.tabs.entries[index].device.as_ref())
                    .is_some_and(|tab| {
                        self.connection_inventory
                            .guitar_retry_routes()
                            .any(|relay| relay.key.attachment == tab.device.key.attachment)
                    });
                if active_retry {
                    // Keep wrapped connection status from moving the editor during a retry.
                    ui.set_min_height(theme::TARGET * 2.0 + theme::SPACE_4);
                }
                // The build number stays at the bottom-right. Status text
                // wraps in the width that remains, so a device line, an
                // error, or a long filename cannot cover it. A right-to-left
                // row hides later wrapped lines, so the caption is reserved
                // and painted on its own.
                let caption_galley = ui.painter().layout_no_wrap(
                    build_caption(),
                    egui::FontId::proportional(theme::STATUS),
                    theme::MUTED,
                );
                let caption_size = caption_galley.size();
                let bounds = ui.available_rect_before_wrap();
                let status_width = (bounds.width() - caption_size.x - theme::SPACE_16).max(1.0);
                // A tall max rect makes the first wrapped row as tall as the
                // panel, so the footer grows past the window. Keep the row
                // at one control high and let the text wrap downward.
                let status = ui.allocate_ui_with_layout(
                    egui::vec2(status_width, ui.spacing().interact_size.y),
                    egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                    |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(theme::SPACE_16, theme::SPACE_4);
                        self.with_active(|entry, _| {
                            if active_sync.is_none() && entry.editor.shows_operation_progress() {
                                ui.spinner();
                                status_line(ui, "Reading model settings…", theme::TEXT);
                            }
                        });
                        if let Some(index) = self.tabs.active.and_then(|id| self.tabs.index(id)) {
                            if active_sync.is_none() {
                                let (status, error) = self.tabs.entries[index].editor.status();
                                if !status.is_empty() {
                                    status_line(ui, status, theme::MUTED);
                                }
                                if let Some(error) = error {
                                    status_line(ui, error, theme::DANGER);
                                }
                                let entry = &self.tabs.entries[index];
                                let variax = entry.family.info().id == "variax";
                                let reconnect = entry.device.as_ref().and_then(|device| {
                                    self.editor_reconnect_status(&device.device.key)
                                });
                                if let Some(phase) = reconnect {
                                    status_line(ui, phase.label(), theme::MUTED);
                                } else if let Some(editor) = (entry.editor.as_ref()
                                    as &dyn std::any::Any)
                                    .downcast_ref::<VariaxEditor>()
                                {
                                    status_line(
                                        ui,
                                        editor.guitar_connection_status(),
                                        theme::MUTED,
                                    );
                                }
                                if let Some(device) = &entry.device {
                                    if !variax && reconnect.is_none() {
                                        connection_chip(ui, &device.status());
                                    }
                                    if device.connection == tabs::Connection::Present {
                                        for notice in [
                                            device.device.pod_warning,
                                            device.device.guitar_warning,
                                        ]
                                        .into_iter()
                                        .flatten()
                                        {
                                            status_line(ui, &notice.message(), theme::AMBER);
                                        }
                                    }
                                    if !variax
                                        && device.connection == tabs::Connection::Present
                                        && let Some(status) = device.device.guitar_status.clone()
                                    {
                                        status_line(ui, &status, theme::MUTED);
                                    }
                                } else if !variax {
                                    chrome::status_chip(ui, chrome::LinkState::NoDevice);
                                }
                            }
                        } else if self
                            .connection_inventory
                            .verified_devices()
                            .next()
                            .is_none()
                        {
                            status_line(ui, "No file open", theme::MUTED);
                            chrome::status_chip(ui, chrome::LinkState::NoDevice);
                        }
                        if active_sync.is_none()
                            && let Some(notice) = variax_workbench::offline_device_notice()
                        {
                            status_line(ui, notice, theme::MUTED);
                        }
                        if active_sync.is_none()
                            && let Some(service) = &self.detection
                            && self.detection_status.is_none()
                        {
                            // Reattachment waits for verified identity. Keep passive
                            // observations visible while a previous editor stays offline.
                            for device in service.passive_pods().filter(|device| {
                                !self.tabs.entries.iter().any(|tab| {
                                    tab.device.as_ref().is_some_and(|attached| {
                                        attached.connection == tabs::Connection::Present
                                            && attached.device.key == device.key
                                    })
                                })
                            }) {
                                if let Some(status) = &device.guitar_status {
                                    status_line(ui, status, theme::MUTED);
                                }
                            }
                        }
                        if active_sync.is_none()
                            && let Some(error) = &self.detection_status
                        {
                            status_line(ui, error, theme::DANGER);
                        }
                    },
                );
                // A long filename in the wrapped row is indented from the
                // first row and can start left of the window. Keep the
                // filename and the shell error in their own rows, clear of
                // the build number.
                let mut block_bottom = status
                    .response
                    .rect
                    .bottom()
                    .max(bounds.top() + caption_size.y);
                if !self.shell_status.is_empty() {
                    let saved = ui.allocate_ui_with_layout(
                        egui::vec2(status_width, 1.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_width(status_width);
                            status_line(ui, &self.shell_status, theme::MUTED);
                        },
                    );
                    block_bottom = block_bottom.max(saved.response.rect.bottom());
                }
                if let Some(error) = &self.shell_error {
                    let error_row = ui.allocate_ui_with_layout(
                        egui::vec2(status_width, 1.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_min_width(status_width);
                            status_line(ui, error, theme::DANGER);
                        },
                    );
                    block_bottom = block_bottom.max(error_row.response.rect.bottom());
                }
                let caption_pos = egui::pos2(
                    bounds.right() - caption_size.x,
                    block_bottom - caption_size.y,
                );
                ui.painter()
                    .galley(caption_pos, caption_galley, theme::MUTED);
                ui.expand_to_include_rect(egui::Rect::from_min_size(caption_pos, caption_size));
            });
        let closing = self.close_blocks_active_editor();
        let actions_allowed = !closing && !self.has_other_prompt();
        let mut cancel_sync = None;
        let mut requested_action = None;
        egui::CentralPanel::default().show(ctx, |ui| {
            self.operation_controls(ui, active_sync.is_some());
            if self.tabs.active.is_some() {
                self.with_active(|entry, services| {
                    services.family_actions_enabled = actions_allowed
                        && !services.picker.is_open()
                        && !entry.editor.file_menu_busy()
                        && !entry.editor.blocking_prompt();
                    ui.push_id((entry.family.info().id, entry.id), |ui| {
                        ui.add_enabled_ui(!closing && !services.picker.is_open(), |ui| {
                            if let Some((key, labels, phase, show_file, managed)) = &active_sync {
                                if sync_presentation::show(ui, *labels, *phase) {
                                    cancel_sync = Some((key.clone(), *managed));
                                }
                                if *show_file {
                                    entry.editor.show(ui, services);
                                } else {
                                    ui.horizontal_wrapped(|ui| {
                                        services.show_family_actions(ui, entry.editor.as_mut());
                                    });
                                }
                            } else {
                                if entry.editor.sync_library_empty()
                                    && let Some(labels) = entry.editor.sync_labels()
                                {
                                    sync_presentation::show_empty(
                                        ui,
                                        labels,
                                        active_sync_failure.as_deref(),
                                    );
                                }
                                entry.editor.show(ui, services);
                            }
                        })
                    });
                    requested_action = services.requested_action.take();
                });
            } else {
                self.home_page(ui);
            }
        });
        self.dispatch_editor_action(ctx, requested_action);
        if let Some((key, managed)) = cancel_sync {
            if managed {
                self.cancel_tab_connection_sync(&key, ctx);
            } else {
                self.with_active(|entry, _| entry.editor.cancel_local_sync());
                self.shell_button(
                    ShellAction::CancelEditorRead,
                    key.family_id,
                    Disposition::Cancelled,
                );
            }
        }
        self.poll_librarian_help(ctx);
        if self.help {
            let mut help_visible = true;
            let mut open_diagnostics = false;
            let help = egui::Window::new(format!("Workbench Help · {}", crate::APP_VERSION))
                .open(&mut help_visible)
                .collapsible(false)
                .default_width(400.0)
                .default_height(600.0)
                .vscroll(true)
                .show(ctx, |ui| {
                    ui.label(
                        egui::RichText::new(format!("Version {}", crate::APP_VERSION))
                            .size(theme::BODY)
                            .color(theme::TEXT),
                    );
                    ui.label(
                        egui::RichText::new(build_caption())
                            .size(theme::BODY)
                            .color(theme::TEXT),
                    );
                    open_diagnostics = ui.button("Diagnostics…").clicked();
                    if open_diagnostics {
                        self.session_log_panel.open();
                    }
                    ui.separator();
                    self.editor_help_contents(ui, active_family);
                    ui.heading("Keyboard shortcuts");
                    shortcut_help(ui, active_family);
                    ui.label("Choose which device libraries to back up on first connection. For another backup, open Tools → Device check. Progress and the saved folder appear in the backup window.");
                    ui.separator();
                    for &family in registry::FAMILIES {
                        family.help(ui);
                    }
                });
            if std::mem::take(&mut self.editor_chrome.focus_help)
                && let Some(help) = help
            {
                ctx.move_to_top(help.response.layer_id);
            }
            if open_diagnostics {
                self.shell_button(ShellAction::Diagnostics, "", Disposition::Applied);
            }
            self.help = help_visible;
            if !self.help {
                self.shell_invocation(ShellAction::Help, ShellInput::Window, "")
                    .record(Disposition::Applied);
            }
        }
        self.editor_chrome_dialogs(ctx);
        self.show_session_log_panel(ctx);
        self.pending_dialog(ctx);
        self.device_check_window(ctx);
        self.detect_dialog(ctx);
        self.bass_store_dialog(ctx);
        self.connection_window(ctx);
        self.startup_backup_dialog(ctx);
        // Window closes discard their actions before any late picker result runs.
        self.poll_picker(ctx);
        self.poll_bass_read(ctx);
    }

    fn operation_controls(&mut self, ui: &mut egui::Ui, sync_active: bool) {
        if self.connections.progress_hidden()
            && command_button(ui, "Show sync progress", true).clicked()
        {
            self.shell_button(ShellAction::ShowSyncProgress, "", Disposition::Applied);
            self.connections.show_progress();
        }
        let startup_sync = self
            .tabs
            .active
            .and_then(|id| self.tabs.index(id))
            .and_then(|index| self.tabs.entries[index].device.as_ref())
            .is_some_and(|device| {
                self.connection_inventory
                    .startup_sync_active(&device.device.key)
            });
        let mut cancelled = None;
        self.with_active(|entry, _| {
            if !sync_active
                && !startup_sync
                && entry.editor.shows_operation_progress()
                && command_button(ui, "Cancel read", true).clicked()
            {
                entry.editor.cancel_operation();
                cancelled = Some(entry.family.info().id);
            }
        });
        if let Some(family) = cancelled {
            self.shell_button(
                ShellAction::CancelEditorRead,
                family,
                Disposition::Cancelled,
            );
        }
        if !sync_active {
            let mut details = Vec::new();
            if let Some(device) = self
                .tabs
                .active
                .and_then(|id| self.tabs.index(id))
                .filter(|index| self.tabs.entries[*index].family.info().id != "variax")
                .and_then(|index| self.tabs.entries[index].device.as_ref())
                .filter(|device| {
                    device.connection == tabs::Connection::Present
                        && device.device.guitar_status.is_some()
                })
                && let Some(text) = &device.device.mac_identity_details
            {
                details.push((device.device.key.attachment.path.clone(), text.clone()));
            }
            if self.detection_status.is_none()
                && let Some(service) = &self.detection
            {
                details.extend(
                    service
                        .passive_pods()
                        .filter(|device| {
                            !self.tabs.entries.iter().any(|tab| {
                                tab.device.as_ref().is_some_and(|attached| {
                                    attached.connection == tabs::Connection::Present
                                        && attached.device.key == device.key
                                })
                            })
                        })
                        .filter_map(|device| {
                            device
                                .mac_identity_details
                                .as_ref()
                                .map(|text| (device.key.attachment.path.clone(), text.clone()))
                        }),
                );
            }
            for (key, detail) in details {
                ui.push_id(key, |ui| self.usb_details(ui, &detail));
            }
        }
    }

    fn usb_details(&self, ui: &mut egui::Ui, details: &str) {
        let panel = ui.collapsing("USB details", |ui| {
            status_line(ui, details, theme::MUTED);
        });
        if panel.header_response.clicked() {
            self.shell_button(ShellAction::ToggleUsbDetails, "", Disposition::Applied);
        }
    }

    fn editor_commands(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let open_enabled = !self.picker.is_open()
            && self
                .tabs
                .active
                .and_then(|id| self.tabs.index(id))
                .is_none_or(|index| {
                    let editor = &self.tabs.entries[index].editor;
                    !editor.menu_busy() && !editor.blocking_prompt()
                });
        if toolbar_command(ui, "Open…", open_enabled)
            .on_hover_text("Open a file")
            .clicked()
        {
            self.request_editor_open(ctx, ShellInput::Button);
        }
        if toolbar_command(ui, "Open in new tab…", !self.picker.is_open()).clicked() {
            self.open_file_command(ctx, ShellInput::Button);
        }
        self.open_commands(ui, false);
    }

    fn dispatch_editor_action(&mut self, ctx: &egui::Context, action: Option<ShellAction>) {
        use variax_workbench::workbench_hd_preview::FileKind::{Bank, Bundle, Preset};
        match action {
            Some(ShellAction::RescanWb2DeviceInfo) => {
                self.shell_button(
                    ShellAction::RescanWb2DeviceInfo,
                    "workbench-hd",
                    Disposition::Accepted,
                );
                self.retry_detection(ctx);
            }
            Some(ShellAction::OpenWb2Preset) => {
                self.request_wb2_open(ctx, Preset, ShellInput::Button)
            }
            Some(ShellAction::OpenWb2Bank) => self.request_wb2_open(ctx, Bank, ShellInput::Button),
            Some(ShellAction::OpenWb2Bundle) => {
                self.request_wb2_open(ctx, Bundle, ShellInput::Button)
            }
            Some(action) => self.request_editor_save(ctx, action, ShellInput::Button, true),
            None => {}
        }
    }

    fn tools_menu(&mut self, ui: &mut egui::Ui) {
        let tools = ui.menu_button("Tools", |ui| {
            if self.tool_commands(ui) {
                ui.close();
            }
        });
        #[cfg(test)]
        self.tools_menu_buttons
            .insert("tools-menu", tools.response.rect);
        if tools.response.clicked() {
            self.shell_button(ShellAction::ToolsMenu, "", Disposition::Accepted);
        }
    }

    fn tool_commands(&mut self, ui: &mut egui::Ui) -> bool {
        let response = toolbar_command(ui, "Device check…", true);
        #[cfg(test)]
        self.device_check_buttons.insert("open", response.rect);
        let device_check = response.clicked();
        if device_check {
            self.shell_button(ShellAction::OpenDeviceCheck, "", Disposition::Applied);
            self.device_check_open = true;
        }
        device_check
    }

    fn open_commands(&mut self, ui: &mut egui::Ui, start_panel: bool) {
        let menu = ui.menu_button(
            egui::RichText::new("New offline tab").size(theme::BODY),
            |ui| {
                for &family in registry::FAMILIES {
                    if command_button(ui, family.info().new_label, true).clicked() {
                        self.new_offline_command(family, ShellAction::NewOfflineTab);
                        ui.close();
                    }
                }
            },
        );
        if menu.response.clicked() {
            self.shell_button(ShellAction::OfflineMenu, "", Disposition::Accepted);
        }
        self.detect_button(ui, start_panel);
    }

    #[cfg(target_os = "windows")]
    fn refresh_windows_driver_status(&mut self, ctx: &egui::Context) {
        use variax_workbench::{
            hardware_gates::WINDOWS_DRIVER_STATUS_LOCKED, windows_driver_status,
        };
        if WINDOWS_DRIVER_STATUS_LOCKED
            || !(self.startup_connection || self.connections.progress_visible())
        {
            self.windows_driver_status = None;
            return;
        }
        let now = Instant::now();
        let interval = std::time::Duration::from_secs(2);
        if let Some((checked, _)) = &self.windows_driver_status {
            let elapsed = now.duration_since(*checked);
            if elapsed < interval {
                ctx.request_repaint_after(interval - elapsed);
                return;
            }
        }
        let result = windows_driver_status::read();
        if self
            .windows_driver_status
            .as_ref()
            .map(|(_, result)| result)
            != Some(&result)
        {
            let rows = match &result {
                Ok(bindings) => {
                    let operation =
                        Operation::begin(variax_workbench::session_log::Endpoint::Workbench);
                    windows_driver_status::record(&operation, bindings);
                    self.connections
                        .set_windows_driver_setup(driver_setup(&operation, bindings));
                    bindings
                        .iter()
                        .map(windows_driver_status::describe)
                        .collect()
                }
                Err(message) => vec![message.clone()],
            };
            self.connections.set_windows_driver_status(rows);
        }
        self.windows_driver_status = Some((now, result));
        ctx.request_repaint_after(interval);
    }

    fn open_zadig(&mut self) {
        use variax_workbench::windows_driver_setup;
        let invocation = self.shell_invocation(ShellAction::OpenZadig, ShellInput::Button, "");
        let result = windows_driver_setup::open_zadig();
        windows_driver_setup::record_launch(
            &Operation::begin(variax_workbench::session_log::Endpoint::Workbench),
            &result,
        );
        invocation.record(if result.is_ok() {
            Disposition::Applied
        } else {
            Disposition::Failed
        });
        self.connections
            .set_windows_driver_setup_message(match result {
                Ok(()) => "Zadig is open. Follow the steps above, then close it.".into(),
                Err(message) => message,
            });
    }

    fn connection_window(&mut self, ctx: &egui::Context) {
        let guitar_offers: Vec<_> = self.guitar_editor_offers().map(|(row, _)| row).collect();
        self.connections.set_guitar_editor_offers(&guitar_offers);
        self.offer_bass_reads();
        let was_hidden = self.connections.progress_hidden();
        let mut closed = false;
        let action = connections::show_observing_close(
            ctx,
            &mut self.connections,
            Instant::now(),
            connection_artwork,
            || closed = true,
        );
        if closed {
            self.shell_button(ShellAction::CloseSyncProgress, "", Disposition::Applied);
        }
        // Only the Hide progress button can set this flag. Automatic
        // completion and dismissals clear it and produce no UI event.
        if !was_hidden && self.connections.progress_hidden() {
            self.shell_button(ShellAction::HideSyncProgress, "", Disposition::Applied);
        }
        self.apply_connection_action(action, ctx);
    }

    pub(in crate::editor) fn apply_connection_action(
        &mut self,
        action: Option<connections::Action>,
        ctx: &egui::Context,
    ) {
        use connections::Action;
        let Some(action) = action else { return };
        if self.startup_connection
            && matches!(
                action,
                Action::EnterWorkbench | Action::EditOffline | Action::OpenOfflineEditor(_)
            )
        {
            self.startup_connection = false;
            if action == Action::EnterWorkbench {
                self.connections.dismiss();
            } else {
                self.connections.continue_in_background();
                use variax_workbench::session_log::{
                    ConnectionOutcome, ConnectionRoute, ConnectionStage,
                };
                let command = match action {
                    Action::EditOffline => ShellAction::EditOffline,
                    Action::OpenOfflineEditor(_) => ShellAction::OpenOfflineEditor,
                    _ => unreachable!(),
                };
                self.shell_invocation(command, ShellInput::Button, "")
                    .connection(
                        ConnectionRoute::Unspecified,
                        ConnectionStage::OpenEditor,
                        if self.connections.progress_hidden() {
                            ConnectionOutcome::Background
                        } else {
                            ConnectionOutcome::Dismissed
                        },
                    );
            }
            ctx.request_repaint();
        }
        match action {
            Action::OpenEditor(attachment) => {
                use variax_workbench::session_log::{ConnectionOutcome, ConnectionStage};

                let invocation = self.shell_invocation(
                    ShellAction::OpenConnectedEditor,
                    ShellInput::Button,
                    self.connection_family(attachment),
                );
                let route = self.connection_route(attachment);
                if !self.startup_connection && !self.has_prompt() && !self.permit_close {
                    let key = self.connection_key(attachment);
                    if let Some(key) = key {
                        self.open_connected_editor_action(&key, ctx);
                    } else {
                        invocation.record(Disposition::Blocked);
                    }
                } else if self.startup_connection
                    && !self.connections.startup_sync_pending()
                    && !self.has_prompt()
                    && !self.permit_close
                    && let Some(tab) = self.completed_connection_tab(attachment)
                {
                    self.tabs.active = Some(tab);
                    self.startup_connection = false;
                    self.connections.continue_in_background();
                    ctx.request_repaint();
                    invocation.record(Disposition::Applied);
                    invocation.connection(
                        route,
                        ConnectionStage::OpenEditor,
                        if self.connections.progress_hidden() {
                            ConnectionOutcome::Background
                        } else {
                            ConnectionOutcome::Dismissed
                        },
                    );
                } else {
                    invocation.record(Disposition::Blocked);
                }
            }
            Action::EnterWorkbench => {}
            Action::RetryDetection => self.retry_detection(ctx),
            Action::OpenZadig => self.open_zadig(),
            Action::BassRead(attachment, action) => {
                if let Some(key) = self.connection_key(attachment) {
                    self.bass_read_action(ctx, action, &key.attachment);
                }
            }
            Action::ShowDriverRestore => {
                self.shell_invocation(ShellAction::ShowDriverRestore, ShellInput::Button, "")
                    .record(Disposition::Applied);
                variax_workbench::windows_driver_setup::record_restore_guide(&Operation::begin(
                    variax_workbench::session_log::Endpoint::Workbench,
                ));
            }
            Action::EditOffline => {
                self.tabs.active = None;
                self.shell_button(ShellAction::EditOffline, "", Disposition::Applied);
            }
            Action::OpenOfflineEditor(editor) => {
                if let Some(family) = registry::FAMILIES
                    .iter()
                    .find(|family| family.info().id == editor)
                {
                    if let Some(existing) = self
                        .tabs
                        .entries
                        .iter()
                        .find(|entry| entry.device.is_none() && entry.family.info().id == editor)
                        .map(|entry| entry.id)
                    {
                        self.tabs.active = Some(existing);
                        self.shell_button(
                            ShellAction::OpenOfflineEditor,
                            editor,
                            Disposition::Applied,
                        );
                    } else {
                        self.new_offline_command(*family, ShellAction::OpenOfflineEditor);
                    }
                } else {
                    self.shell_button(ShellAction::OpenOfflineEditor, "", Disposition::Blocked);
                }
            }
            Action::RetryGuitar(attachment) => {
                if let Some(key) = self.connection_key(attachment) {
                    self.refresh_guitar(ctx, &key.attachment);
                } else {
                    self.shell_button(ShellAction::RetryGuitar, "variax", Disposition::Blocked);
                }
            }
            action => self.connection_sync_action(action, ctx),
        }
    }

    fn home_page(&mut self, ui: &mut egui::Ui) {
        let enabled = !self.has_prompt();
        egui::ScrollArea::vertical()
            .id_salt("home-page")
            .show(ui, |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    if command_button(ui, "Open file…", true).clicked() {
                        self.open_file_command(ui.ctx(), ShellInput::Button);
                    }
                    let recovery = self.home_guitar_recovery();
                    let families = home_families();
                    let action = connections::show_home(
                        ui,
                        &self.connections,
                        &recovery,
                        &families,
                        connection_artwork,
                    );
                    self.apply_connection_action(action, ui.ctx());
                    self.show_bass_reads(ui);
                });
            });
    }

    fn tab_strip(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut close = None;
        let log = self.session_log_panel.log();
        let navigating_during_release =
            matches!(self.close_request, Some(CloseRequest::ReleaseTab { .. }))
                && self.queued_quit.is_none()
                && !self.has_other_prompt();
        ui.add_enabled_ui(!self.has_prompt() || navigating_during_release, |ui| {
            // Home stays in view while the document tabs scroll.
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_4;
                let home = ui.add(
                    egui::Button::selectable(self.tabs.active.is_none(), "Home")
                        .min_size(egui::vec2(82.0, 40.0)),
                );
                #[cfg(test)]
                self.tab_buttons.insert("home", home.rect);
                if home.clicked() {
                    ShellInvocation::new(
                        log,
                        events::endpoint(""),
                        ShellAction::Home,
                        ShellInput::Button,
                    )
                    .record(Disposition::Applied);
                    self.tabs.active = None;
                }
                egui::ScrollArea::horizontal()
                    .id_salt("editor-tabs")
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            for entry in &self.tabs.entries {
                                let title = entry.title();
                                let family_id = entry.family.info().id;
                                let tab_id = entry.id;
                                ui.push_id((family_id, tab_id), |ui| {
                                    let output = chrome::DocumentTab {
                                        title: &title,
                                        family: chrome_family(family_id),
                                        active: self.tabs.active == Some(tab_id),
                                        unsaved: entry.editor.dirty(),
                                    }
                                    .show(ui);
                                    #[cfg(test)]
                                    {
                                        self.tab_buttons.insert(family_id, output.response.rect);
                                        ctx.data_mut(|data| {
                                            data.insert_temp(
                                                egui::Id::new(("test-close-tab", tab_id)),
                                                output.close.rect,
                                            );
                                        });
                                    }
                                    if output.response.clicked() {
                                        ShellInvocation::new(
                                            log,
                                            events::endpoint(family_id),
                                            ShellAction::SelectTab,
                                            ShellInput::Button,
                                        )
                                        .record(Disposition::Applied);
                                        self.tabs.active = Some(tab_id);
                                    }
                                    if output.close.clicked() {
                                        close = Some(tab_id);
                                    }
                                });
                            }
                        });
                    });
            });
        });
        if let Some(id) = close {
            self.close_tab(id, ctx);
        }
    }
}

/// Points kept clear of the macOS traffic lights. The margin is in points,
/// so a Retina scale does not shrink the title or the commands.
const MAC_TRAFFIC_INSET: i8 = 78;

fn shell_bar(vertical: i8, clear_window_controls: bool) -> egui::Frame {
    let left = if clear_window_controls {
        MAC_TRAFFIC_INSET
    } else {
        16
    };
    egui::Frame::new()
        .fill(theme::BAR)
        .inner_margin(egui::Margin {
            left,
            right: 16,
            top: vertical,
            bottom: vertical,
        })
}

impl Workbench {
    fn clears_window_controls(&self) -> bool {
        #[cfg(test)]
        {
            self.clear_window_controls
        }
        #[cfg(not(test))]
        {
            cfg!(target_os = "macos")
        }
    }
}

fn toolbar_enabled_ui(ui: &mut egui::Ui, enabled: bool, contents: impl FnOnce(&mut egui::Ui)) {
    // Keeping the controls in the parent Ui lets wrapping continue from the last control.
    ui.add_enabled(enabled, |ui: &mut egui::Ui| {
        contents(ui);
        ui.response()
    });
}

fn toolbar_title(ui: &mut egui::Ui) {
    paint_product_mark(ui);
    ui.add(
        egui::Label::new(
            egui::RichText::new("Variax Workbench")
                .size(theme::SECTION)
                .strong()
                .color(theme::TEXT),
        )
        .extend(),
    );
}

pub(super) fn toolbar_command(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(egui::RichText::new(label).size(theme::BODY))
            .min_size(egui::vec2(24.0, 24.0)),
    )
}

fn command_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(egui::RichText::new(label).size(theme::BODY))
            .min_size(egui::vec2(theme::TARGET, theme::TARGET)),
    )
}

fn build_caption() -> String {
    format!("Build {}", crate::BUILD_NUMBER)
}

fn status_line(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    ui.add(
        egui::Label::new(egui::RichText::new(text).size(theme::STATUS).color(color))
            .wrap_mode(egui::TextWrapMode::Wrap),
    );
}

fn connection_artwork(ui: &egui::Ui, path: &'static str, rect: egui::Rect) -> bool {
    let image = shell_image(ui.ctx(), path);
    if image.missing {
        return false;
    }
    assets::paint(ui, &image, rect);
    true
}

fn connection_chip(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(theme::BAR)
        .stroke(egui::Stroke::new(1.0_f32, theme::LINE))
        .corner_radius(theme::RADIUS_CONTROL)
        .inner_margin(egui::Margin::symmetric(12, 4))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(theme::STATUS)
                    .color(theme::MUTED),
            );
        });
}

fn paint_product_mark(ui: &mut egui::Ui) {
    let mark = shell_image(ui.ctx(), "shell/workbench-mark.png");
    let (rect, _) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
    paint_shell_icon(ui, &mark, rect, "WB");
}

/// Draw shell art inside `rect`, keeping its aspect. A missing file draws
/// `fallback` inside the slot. The asset path is not painted.
pub(super) fn paint_shell_icon(
    ui: &egui::Ui,
    image: &assets::UiImage,
    rect: egui::Rect,
    fallback: &str,
) {
    if image.missing || image.texture.is_none() {
        paint_mark(ui, rect, fallback);
    } else {
        assets::paint(ui, image, rect);
    }
}

fn paint_mark(ui: &egui::Ui, rect: egui::Rect, label: &str) {
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        theme::RADIUS_CONTROL,
        egui::Color32::from_rgb(0x2a, 0x31, 0x38),
    );
    painter.rect_stroke(
        rect,
        theme::RADIUS_CONTROL,
        egui::Stroke::new(1.0_f32, theme::LINE),
        egui::StrokeKind::Inside,
    );
    let max_width = (rect.width() - 8.0).max(1.0);
    let mut size = (rect.height() * 0.42).clamp(9.0, theme::TITLE);
    let galley = loop {
        let galley = painter.layout_no_wrap(
            label.to_owned(),
            egui::FontId::proportional(size),
            theme::TEXT,
        );
        if galley.size().x <= max_width || size <= 9.0 {
            break galley;
        }
        size -= 1.0;
    };
    painter.galley(rect.center() - galley.size() * 0.5, galley, theme::TEXT);
}

fn chrome_family(id: &str) -> chrome::Family {
    match id {
        "variax" => chrome::Family::Variax,
        "podxt" => chrome::Family::Podxt,
        _ => chrome::Family::Hd,
    }
}

fn shortcut_help(ui: &mut egui::Ui, family: Option<&str>) {
    let command = if ui.ctx().os().is_mac() {
        "Cmd"
    } else {
        "Ctrl"
    };
    let open = match family {
        Some("variax") => "Open a file in the active Variax editor",
        Some("podxt") => "Open a tone or bank in the active PODxt editor",
        _ => "Open a file in a new tab",
    };
    let mut rows = vec![(format!("{command}+O"), open)];
    match family {
        Some("variax") => rows.extend([
            (format!("{command}+S"), "Save the active Variax file"),
            (
                format!("{command}+Shift+S"),
                "Save the active Variax file as a new copy",
            ),
        ]),
        Some("podxt") => rows.push((
            format!("{command}+S or {command}+Shift+S"),
            "Save a new copy of the PODxt file selection",
        )),
        Some(_) => rows.push((
            format!("{command}+S or {command}+Shift+S"),
            "Save a new copy of the active file",
        )),
        None => {}
    }
    if family.is_some() {
        let (undo, redo) = if family == Some("podxt") {
            ("Undo a PODxt file edit", "Redo a PODxt file edit")
        } else {
            ("Undo an editor change", "Redo an editor change")
        };
        rows.extend([
            (format!("{command}+Z"), undo),
            (format!("{command}+Shift+Z"), redo),
        ]);
    }
    rows.extend([
        ("Ctrl+Q".into(), "Quit"),
        ("?".into(), "Toggle Help when no control has keyboard focus"),
    ]);
    for (key, action) in rows {
        ui.horizontal_wrapped(|ui| {
            ui.monospace(key);
            ui.label(action);
        });
    }
}

fn card_icon(id: &str) -> Option<&'static str> {
    match id {
        "variax" => Some("shell/variax.png"),
        "podxt" => Some("shell/podxt-live.png"),
        "workbench-hd" => Some("workbench-hd/james-tyler-variax.png"),
        _ => None,
    }
}

pub(super) fn home_families() -> Vec<connections::HomeFamily> {
    let mut cards = Vec::new();
    for &(id, name) in SUPPORTED_LIVE_DEVICES {
        let editor = if id == "variax-usb-interface" {
            "variax"
        } else {
            id
        };
        if registry::FAMILIES
            .iter()
            .any(|family| family.info().id == editor)
        {
            cards.push(connections::HomeFamily {
                id,
                name: name.strip_suffix(" · hardware untested").unwrap_or(name),
                editor,
                artwork: card_icon(id),
                untested: id == "variax-usb-interface",
            });
        }
    }
    for family in registry::FAMILIES {
        let info = family.info();
        if !cards.iter().any(|card| card.id == info.id) {
            cards.push(connections::HomeFamily {
                id: info.id,
                name: info.new_label,
                editor: info.id,
                artwork: card_icon(info.id),
                untested: false,
            });
        }
    }
    cards
}

pub(in crate::editor) fn shell_image(
    ctx: &egui::Context,
    relative: &'static str,
) -> assets::UiImage {
    #[cfg(test)]
    if ctx.data(|data| data.get_temp::<bool>(egui::Id::new("shell-art-force-missing")))
        == Some(true)
    {
        return assets::UiImage::missing(relative);
    }
    #[derive(Clone)]
    struct Cached {
        name: String,
        pixels: [usize; 2],
        texture: Option<egui::TextureHandle>,
        missing: bool,
    }
    let id = egui::Id::new(("shell-art", relative));
    if let Some(cached) = ctx.data(|data| data.get_temp::<Cached>(id)) {
        return assets::UiImage {
            name: cached.name,
            pixels: cached.pixels,
            texture: cached.texture,
            missing: cached.missing,
        };
    }
    let loaded = assets::load(ctx, &assets::workspace_root(), relative);
    ctx.data_mut(|data| {
        data.insert_temp(
            id,
            Cached {
                name: loaded.name.clone(),
                pixels: loaded.pixels,
                texture: loaded.texture.clone(),
                missing: loaded.missing,
            },
        );
    });
    loaded
}

#[cfg(test)]
pub(super) fn force_missing_shell_art(ctx: &egui::Context, missing: bool) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("shell-art-force-missing"), missing));
}

fn confirm_editor_destination(
    ctx: &egui::Context,
    selection: &mut Option<std::path::PathBuf>,
    save: &mut super::EditorSaveSelection,
    log: Option<&variax_workbench::session_log::SessionLog>,
    #[cfg(test)] buttons: &mut std::collections::HashMap<&'static str, egui::Rect>,
) -> std::task::Poll<()> {
    use std::task::Poll;
    use variax_workbench::{
        session_log::{Endpoint, Operation, SaveReplacement},
        ui::interaction::button_input,
    };

    let record_cancelled = || {
        if let Some(log) = log {
            Operation::with_log(log, Endpoint::Workbench)
                .save_replacement(SaveReplacement::Cancelled);
        }
    };
    let Some(path) = selection else {
        record_cancelled();
        return Poll::Ready(());
    };
    if !save.prompt_open {
        // A native picker can only confirm the path it returns. If the
        // editor adds a suffix, ask about the actual destination here.
        let destination = match save.extension.as_deref() {
            Some(extension) if save.match_extension => {
                variax_workbench::document::with_file_extension(path.clone(), extension)
            }
            Some(extension) if path.extension().is_none() => path.with_extension(extension),
            _ => path.clone(),
        };
        let native_confirmation =
            cfg!(all(not(test), any(target_os = "macos", windows))) && destination == *path;
        *path = destination;
        if path.symlink_metadata().is_err() {
            return Poll::Ready(());
        }
        if native_confirmation {
            save.replace = true;
            return Poll::Ready(());
        }
        save.prompt_open = true;
    }

    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let modal = egui::Modal::new(egui::Id::new("editor-save-replacement")).show(ctx, |ui| {
        ui.heading(format!("{name} already exists. Replace it?"));
        ui.horizontal(|ui| {
            let replace = ui.button("Replace");
            let cancel = ui.button("Cancel");
            #[cfg(test)]
            {
                buttons.insert("replace-existing-file", replace.rect);
                buttons.insert("cancel-file-replacement", cancel.rect);
            }
            (
                button_input(&replace).is_some(),
                button_input(&cancel).is_some(),
            )
        })
        .inner
    });
    if modal.inner.1 || modal.should_close() {
        *selection = None;
        record_cancelled();
    } else if modal.inner.0 {
        save.replace = true;
    } else {
        return Poll::Pending;
    }
    Poll::Ready(())
}

/// The setup section for the current driver bindings, or none while the
/// setup switch is closed (#646).
#[cfg(target_os = "windows")]
fn driver_setup(
    operation: &Operation,
    bindings: &[variax_workbench::windows_driver_status::DriverBinding],
) -> Option<connections::DriverSetup> {
    variax_workbench::windows_driver_setup::setup_available().ok()?;
    driver_setup_view(operation, bindings)
}

/// The post-setup check and the Zadig steps; none when no device is present.
#[cfg(any(test, target_os = "windows"))]
fn driver_setup_view(
    operation: &Operation,
    bindings: &[variax_workbench::windows_driver_status::DriverBinding],
) -> Option<connections::DriverSetup> {
    use variax_workbench::windows_driver_setup as setup;
    let check = setup::Check::new(bindings);
    if !check.present() {
        return None;
    }
    setup::record_check(operation, bindings);
    Some(connections::DriverSetup {
        summary: check.summary(),
        steps: check.steps(),
        zadig: check.can_open_zadig(),
        restore: setup::restore_status(bindings),
        message: None,
    })
}

#[cfg(test)]
mod driver_setup_tests {
    use super::*;
    use line6_devices::transport::windows_inventory::{DriverBinding, DriverNode, DriverService};

    #[test]
    fn setup_section_lists_steps_until_every_connection_has_winusb() {
        let operation = Operation::begin(variax_workbench::session_log::Endpoint::Workbench);
        assert_eq!(driver_setup_view(&operation, &[]), None);
        let mut binding = DriverBinding {
            node: DriverNode::VariaxUsbInterface,
            service: DriverService::Line6PodxtLive,
        };
        let needed = driver_setup_view(&operation, &[binding]).unwrap();
        assert_eq!(
            needed.summary,
            "WinUSB is still needed for: Variax USB Interface."
        );
        assert!(needed.zadig);
        assert!(needed.steps.iter().any(|step| step.contains("0E41 534D")));
        let parent = DriverBinding {
            node: DriverNode::PodxtLive,
            service: DriverService::Line6PodxtLive,
        };
        let whole = driver_setup_view(&operation, &[parent]).unwrap();
        assert!(!whole.zadig && whole.steps[0].starts_with("Open Device Manager"));

        let mut connections = connections::Connections::default();
        connections.set_windows_driver_setup(Some(needed));
        connections.set_windows_driver_setup_message("Zadig is open.".into());

        binding.service = DriverService::WinUsb;
        let ready = driver_setup_view(&operation, &[binding]).unwrap();
        assert!(ready.steps.is_empty() && !ready.zadig);
        assert_eq!(
            ready.summary,
            "Every connection the app uses has the WinUSB driver: Variax USB Interface."
        );
    }
}
