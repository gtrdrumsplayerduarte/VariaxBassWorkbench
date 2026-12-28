use super::diagnostics::{
    self, Command, Decision, Dialog, Disposition, EditorAction, Operation, WidgetInput,
};
use super::{FamilyTab, VariaxEditor, egui, live_attachment::Attachment};
use line6_devices::{family::variax::Preset, session::LibrarySyncMode};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread::JoinHandle,
    time::Duration,
};
use variax_workbench::ui::interaction::button_input;
#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
use variax_workbench::variax_device_sync::TaskPlayback;
pub(super) use variax_workbench::variax_device_sync::{Action, Report};
use variax_workbench::variax_device_sync::{
    BankTarget, Batch, Rows, Target, bank_name_store_refusal,
};
#[cfg(not(any(test, target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(super) struct TaskPlayback;

type Position = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Bank(usize),
    Model(Position),
}

impl Row {
    fn address(self) -> (usize, Option<usize>) {
        match self {
            Self::Bank(bank) => (bank, None),
            Self::Model((bank, slot)) => (bank, Some(slot)),
        }
    }
}

enum Prompt {
    Choose(Vec<(Row, bool)>),
    Confirm(Action, Vec<Row>),
}

struct Worker {
    action: Action,
    trace: Operation,
    attachment: Option<Attachment>,
    cancel: Arc<AtomicBool>,
    status: Receiver<String>,
    thread: JoinHandle<Report>,
}

#[cfg(test)]
pub(super) type SyncFixture = fn(Action, Batch<'_>, &AtomicBool) -> Report;

#[derive(Default)]
pub(super) struct DeviceSync {
    attachment: Option<Attachment>,
    prompt: Option<Prompt>,
    prompt_trace: Option<Operation>,
    queued_sync: Option<Operation>,
    worker: Option<Worker>,
    unsafe_store: bool,
    #[cfg(test)]
    fixture: Option<SyncFixture>,
    #[cfg(feature = "test-support")]
    electric_preview: Option<line6_devices::family::variax::electric_read::ReadResult>,
}

#[cfg(feature = "test-support")]
impl DeviceSync {
    fn show_electric_preview(&self, ctx: &egui::Context) {
        use line6_devices::family::variax::electric_read::ReadResult;
        let Some(result) = &self.electric_preview else {
            return;
        };
        egui::Window::new("Electric Variax read").show(ctx, |ui| match result {
            ReadResult::Factory(words) => {
                ui.label("Partial factory preview · words 0–872");
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for (index, word) in words.iter().enumerate() {
                            ui.monospace(format!("{index:04}  {word:06X}"));
                        }
                    });
            }
            ReadResult::Editable(_) => {
                ui.label("Complete editable read · checksum verified");
            }
        });
    }
}

impl DeviceSync {
    pub(super) fn observe(&mut self, attachment: Option<Attachment>) {
        if self.attachment != attachment {
            self.cancel();
            self.dismiss_prompt();
            self.dismiss_queued_sync();
            self.attachment = attachment;
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.worker.is_some()
    }

    pub(super) fn stopped_after_store(&self) -> bool {
        self.unsafe_store
    }

    pub(super) fn prompting(&self) -> bool {
        self.prompt.is_some()
    }

    pub(super) fn dismiss_prompt(&mut self) {
        self.prompt = None;
        if let Some(trace) = self.prompt_trace.take() {
            trace.variax_editor(
                EditorAction::Decision {
                    dialog: Dialog::Sync,
                    decision: Decision::Cancel,
                    input: WidgetInput::Other,
                },
                Disposition::Cancelled,
            );
        }
    }

    pub(super) fn dismiss_queued_sync(&mut self) {
        if let Some(trace) = self.queued_sync.take() {
            trace.variax_editor(
                EditorAction::Command {
                    command: Command::Sync,
                    input: WidgetInput::Other,
                },
                Disposition::Cancelled,
            );
        }
    }

    pub(super) fn cancel(&self) {
        if let Some(worker) = &self.worker {
            worker.cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for DeviceSync {
    fn drop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            crate::editor::worker_release::defer(worker.thread);
        }
    }
}

#[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
fn sync_held(
    action: Action,
    attachment: &Attachment,
    preferences: Option<&std::path::Path>,
    batch: Batch<'_>,
    playback: Option<TaskPlayback>,
    cancel: &Arc<AtomicBool>,
    status: mpsc::Sender<String>,
) -> Report {
    use variax_workbench::variax_device_sync::{prepare_editor_stores, sync_connected};

    let result = (|| {
        let stores = prepare_editor_stores(action, preferences, &batch, || {
            if cancel.load(Ordering::Relaxed) {
                return Err("Variax library operation cancelled.".into());
            }
            Ok(())
        })?;
        action.check_gates()?;
        let held = attachment
            .held
            .as_deref()
            .ok_or(super::held::RECONNECTING)?;
        let models = batch.models.to_vec();
        let banks = batch.banks.to_vec();
        held.exchange(
            action,
            cancel,
            attachment.command_trace.clone(),
            move |session, stopping| {
                Ok(sync_connected(
                    session,
                    Batch {
                        models: &models,
                        banks: &banks,
                        stores: stores.as_deref(),
                    },
                    playback.as_ref(),
                    stopping,
                    |message| {
                        let _ = status.send(message);
                    },
                ))
            },
        )
    })();
    match result {
        Ok(report) => report,
        Err(error) => Report {
            error: Some(error),
            ..Default::default()
        },
    }
}

pub(super) fn execute(
    action: Action,
    attachment: &Attachment,
    preferences: Option<&std::path::Path>,
    batch: Batch<'_>,
    playback: Option<TaskPlayback>,
    cancel: &Arc<AtomicBool>,
    status: mpsc::Sender<String>,
) -> Report {
    match attachment.route_class().capabilities().library_sync {
        #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
        Some(LibrarySyncMode::Held) => sync_held(
            action,
            attachment,
            preferences,
            batch,
            playback,
            cancel,
            status,
        ),
        #[cfg(all(any(target_os = "linux", windows), not(test)))]
        Some(LibrarySyncMode::Scoped) => super::procedure_device::sync(
            action,
            attachment,
            preferences,
            batch,
            playback.as_ref(),
            cancel,
            &status,
        ),
        _ => {
            let _ = (action, preferences, batch, playback, cancel, status);
            Report {
                error: Some("Variax library device actions are unavailable in this build.".into()),
                ..Default::default()
            }
        }
    }
}

impl VariaxEditor {
    #[cfg(test)]
    pub(super) fn use_sync_fixture(&mut self, fixture: SyncFixture) {
        self.device_sync.fixture = Some(fixture);
    }

    #[cfg(test)]
    pub(super) fn modified_guitar_positions(&self) -> Vec<Position> {
        self.modified_guitar_rows()
            .into_iter()
            .filter_map(|row| match row {
                Row::Model(position) => Some(position),
                Row::Bank(_) => None,
            })
            .collect()
    }

    pub(super) fn has_modified_guitar_rows(&self) -> bool {
        !self.modified_guitar_rows().is_empty()
    }

    fn modified_guitar_rows(&self) -> Vec<Row> {
        if !self.has_current_guitar_library() {
            return Vec::new();
        }
        let Some(document) = &self.document else {
            return Vec::new();
        };
        let Some(banks) = document.banks() else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for bank in 0..banks.len() {
            if document.bank_name_is_unsent(bank) {
                rows.push(Row::Bank(bank));
            }
            rows.extend(
                document
                    .modified_guitar_models(bank)
                    .map(|(slot, _)| Row::Model((bank, slot))),
            );
        }
        rows
    }

    pub(super) fn sync_ready(&self, action: Action) -> bool {
        self.sync_ready_for(
            action,
            Rows {
                models: true,
                banks: false,
            },
        )
    }

    fn sync_ready_for(&self, action: Action, rows: Rows) -> bool {
        self.has_current_guitar_library()
            && self.sync_permitted(action)
            && self
                .device_sync
                .attachment
                .as_ref()
                .is_some_and(|attachment| {
                    if attachment.variax_500 && !action.permits_500_rows(rows) {
                        return false;
                    }
                    match attachment.route_class().capabilities().library_sync {
                        Some(LibrarySyncMode::Scoped) => true,
                        #[cfg(any(
                            test,
                            target_os = "linux",
                            target_os = "macos",
                            target_os = "windows"
                        ))]
                        Some(LibrarySyncMode::Held) => self
                            .follow
                            .held(attachment)
                            .is_some_and(|held| held.ready()),
                        _ => false,
                    }
                })
            && !self.device_sync.unsafe_store
            && !self.follow.disconnected()
            && !self.live_edit.busy()
            && !self.is_reading()
            && !self.opening_file
    }

    fn sync_permitted(&self, action: Action) -> bool {
        #[cfg(test)]
        if self.device_sync.fixture.is_some() {
            return true;
        }
        action.permitted()
    }

    pub(super) fn sync_button(&mut self, ui: &mut egui::Ui) {
        if self.has_current_guitar_library() {
            let sync = ui.add_enabled(
                !self.is_reading() && !self.blocking_prompt(),
                egui::Button::new("Sync"),
            );
            #[cfg(test)]
            self.slot_file_buttons.insert("sync-button", sync.rect);
            if let Some(input) = button_input(&sync) {
                let waiting = self.wait_for_live_send();
                let rows = if waiting {
                    Vec::new()
                } else {
                    self.modified_guitar_rows()
                };
                let trace = diagnostics::action(
                    EditorAction::Command {
                        command: Command::Sync,
                        input,
                    },
                    if waiting {
                        Disposition::Queued
                    } else if rows.is_empty() {
                        Disposition::NoOp
                    } else {
                        Disposition::Accepted
                    },
                );
                if waiting {
                    self.device_sync.dismiss_queued_sync();
                    self.device_sync.queued_sync = Some(trace);
                } else {
                    self.show_sync_choices(rows, trace);
                }
            }
        }
    }

    pub(super) fn open_queued_sync(&mut self) {
        if !self.live_edit.busy()
            && !self.is_reading()
            && !self.opening_file
            && !self.blocking_prompt()
            && self.has_current_guitar_library()
            && let Some(trace) = self.device_sync.queued_sync.take()
        {
            self.show_sync_choices(self.modified_guitar_rows(), trace);
        }
    }

    fn show_sync_choices(&mut self, rows: Vec<Row>, trace: Operation) {
        self.device_sync.prompt_trace = Some(trace);
        self.device_sync.prompt = Some(Prompt::Choose(
            rows.into_iter().map(|row| (row, true)).collect(),
        ));
    }

    pub(super) fn confirm_position_action(
        &mut self,
        action: Action,
        position: Position,
        trace: Operation,
    ) {
        self.confirm_row_action(action, Row::Model(position), trace);
    }

    fn confirm_row_action(&mut self, action: Action, row: Row, trace: Operation) {
        if self.sync_rows_ready(action, &[row]) {
            self.device_sync.prompt = Some(Prompt::Confirm(action, vec![row]));
            self.device_sync.prompt_trace = Some(trace);
        } else {
            trace.variax_editor(
                EditorAction::Command {
                    command: action.command(),
                    input: WidgetInput::Other,
                },
                Disposition::Blocked,
            );
        }
    }

    fn sync_rows_ready(&self, action: Action, rows: &[Row]) -> bool {
        let kinds = Rows {
            models: rows.iter().any(|row| matches!(row, Row::Model(_))),
            banks: rows.iter().any(|row| matches!(row, Row::Bank(_))),
        };
        !rows.is_empty()
            && self.sync_ready_for(action, kinds)
            && !(action.writes() && bank_name_store_refusal().is_some() && kinds.banks)
    }

    pub(super) fn bank_sync_actions(&mut self, ui: &mut egui::Ui, available: bool) {
        if !self.has_current_guitar_library() {
            return;
        }
        let Some(bank) = self
            .document
            .as_ref()
            .and_then(|doc| doc.selection().map(|(bank, _)| bank))
        else {
            return;
        };
        let row = Row::Bank(bank);
        for (action, label) in [
            (Action::WriteSelected, "Write bank name to device…"),
            (Action::ReadUnmodified, "Read unmodified bank name…"),
        ] {
            let response = ui.add_enabled(
                available && self.sync_rows_ready(action, &[row]),
                egui::Button::new(label),
            );
            let response = if action.writes() {
                response.on_disabled_hover_text(
                    bank_name_store_refusal()
                        .unwrap_or("A verified guitar is required to write its bank name."),
                )
            } else {
                response
            };
            if let Some(trace) = diagnostics::command_button(&response, action.command()) {
                self.confirm_row_action(action, row, trace);
                ui.close();
            }
        }
    }

    fn sync_row_label(&self, row: Row) -> Option<String> {
        let banks = self.document.as_ref()?.banks()?;
        let (bank, slot) = row.address();
        let entry = banks.get(bank)?;
        Some(if let Some(slot) = slot {
            format!(
                "{} {} · {}",
                entry.name,
                slot + 1,
                entry.presets().get(slot)?.name()
            )
        } else {
            format!("Bank {} name: {}", bank + 1, entry.name)
        })
    }

    pub(super) fn sync_dialog(&mut self, ctx: &egui::Context) {
        #[cfg(feature = "test-support")]
        self.device_sync.show_electric_preview(ctx);
        if self.device_sync.busy() {
            egui::Modal::new(egui::Id::new("variax-sync-progress")).show(ctx, |ui| {
                ui.heading("Guitar library");
                ui.label(&self.status);
                if let Some(input) = button_input(&ui.button("Cancel remaining work")) {
                    if let Some(worker) = &self.device_sync.worker
                        && !worker.cancel.load(Ordering::Relaxed)
                    {
                        worker.trace.variax_editor(
                            EditorAction::Decision {
                                dialog: Dialog::Sync,
                                decision: Decision::Cancel,
                                input,
                            },
                            Disposition::Cancelled,
                        );
                    }
                    self.device_sync.cancel();
                }
            });
            return;
        }
        let Some(mut prompt) = self.device_sync.prompt.take() else {
            return;
        };
        let trace = self
            .device_sync
            .prompt_trace
            .take()
            .unwrap_or_else(diagnostics::begin);
        let record = |decision, input, disposition| {
            trace.variax_editor(
                EditorAction::Decision {
                    dialog: Dialog::Sync,
                    decision,
                    input,
                },
                disposition,
            )
        };
        let modal = egui::Modal::new(egui::Id::new("variax-sync")).show(ctx, |ui| {
            match &mut prompt {
                Prompt::Choose(positions) if positions.is_empty() => {
                    ui.heading("Nothing to do");
                    ui.label("There are no modified tones!");
                    button_input(&ui.button("OK")).map(|input| {
                        record(Decision::Acknowledge, input, Disposition::NoOp);
                        None
                    })
                }
                Prompt::Choose(rows) => {
                    ui.heading("Sync");
                    let bank_count = rows
                        .iter()
                        .filter(|(row, _)| matches!(row, Row::Bank(_)))
                        .count();
                    let model_count = rows.len() - bank_count;
                    ui.label(format!(
                        "Modified models: {model_count} · Modified bank names: {bank_count}"
                    ));
                    egui::ScrollArea::vertical()
                        .max_height(180.0)
                        .show(ui, |ui| {
                            for (row, selected) in rows.iter_mut() {
                                if let Some(label) = self.sync_row_label(*row) {
                                    let response = ui.checkbox(selected, label);
                                    #[cfg(test)]
                                    if *row == Row::Bank(2) {
                                        self.slot_file_buttons.insert("sync-bank-2", response.rect);
                                    }
                                    if response.changed() {
                                        let (bank, slot) = row.address();
                                        trace.variax_editor(
                                            EditorAction::SyncRow {
                                                command: Command::SelectSyncRow,
                                                bank,
                                                slot,
                                                selected: *selected,
                                                input: diagnostics::input(&response),
                                            },
                                            Disposition::Accepted,
                                        );
                                    }
                                }
                            }
                        });
                    let rows: Vec<_> = rows
                        .iter()
                        .filter_map(|(row, selected)| selected.then_some(*row))
                        .collect();
                    let bank_refusal = rows
                        .iter()
                        .any(|row| matches!(row, Row::Bank(_)))
                        .then(bank_name_store_refusal)
                        .flatten();
                    let write = ui
                        .add_enabled(
                            self.sync_rows_ready(Action::Sync, &rows),
                            egui::Button::new("Write selected to Variax"),
                        )
                        .on_disabled_hover_text(
                            bank_refusal.unwrap_or("Sync requires a verified guitar."),
                        );
                    #[cfg(test)]
                    self.slot_file_buttons.insert("sync-write", write.rect);
                    if let Some(input) = button_input(&write) {
                        record(Decision::Write, input, Disposition::Accepted);
                        return Some(Some(Prompt::Confirm(Action::Sync, rows)));
                    }
                    let read = ui.add_enabled(
                        self.sync_rows_ready(Action::ReadUnmodified, &rows),
                        egui::Button::new("Read unmodified selected from Variax"),
                    );
                    #[cfg(test)]
                    self.slot_file_buttons.insert("sync-read", read.rect);
                    button_input(&read).map(|input| {
                        record(Decision::ReadUnmodified, input, Disposition::Accepted);
                        Some(Prompt::Confirm(Action::ReadUnmodified, rows))
                    })
                }
                Prompt::Confirm(action, rows) => {
                    let (title, detail, button) = if action.writes() {
                        (
                            "Overwrite?",
                            "Replace the selected stored guitar items?",
                            "Overwrite",
                        )
                    } else {
                        (
                            "Overwrite?",
                            "Replace the selected edits with saved guitar items?",
                            "Read unmodified",
                        )
                    };
                    ui.heading(title);
                    ui.label(detail);
                    egui::ScrollArea::vertical()
                        .max_height(180.0)
                        .show(ui, |ui| {
                            for &row in rows.iter() {
                                if let Some(label) = self.sync_row_label(row) {
                                    ui.label(label);
                                }
                            }
                        });
                    ui.label("The guitar plays each position as it is read.");
                    let confirm = ui.add_enabled(
                        self.sync_rows_ready(*action, rows),
                        egui::Button::new(button),
                    );
                    #[cfg(test)]
                    self.slot_file_buttons.insert("sync-confirm", confirm.rect);
                    if let Some(input) = button_input(&confirm) {
                        record(Decision::Confirm, input, Disposition::Accepted);
                        if let Err(error) = self.start_device_sync(*action, rows, trace.clone()) {
                            trace.variax_editor(
                                EditorAction::Command {
                                    command: action.command(),
                                    input: WidgetInput::Other,
                                },
                                Disposition::Failed,
                            );
                            self.error = Some(error);
                        }
                        Some(None)
                    } else {
                        None
                    }
                }
            }
            .or_else(|| {
                button_input(&ui.button("Cancel")).map(|input| {
                    record(Decision::Cancel, input, Disposition::Cancelled);
                    None
                })
            })
        });
        if let Some(input) = diagnostics::modal_dismissal(&modal) {
            if modal.inner.is_none() {
                record(Decision::Cancel, input, Disposition::Cancelled);
            }
        } else {
            self.device_sync.prompt = modal.inner.unwrap_or(Some(prompt));
            self.device_sync.prompt_trace = self.device_sync.prompt.is_some().then_some(trace);
        }
    }

    fn start_device_sync(
        &mut self,
        action: Action,
        rows: &[Row],
        trace: Operation,
    ) -> Result<(), String> {
        #[cfg(feature = "test-support")]
        {
            self.device_sync.electric_preview = None;
        }
        if !self.sync_rows_ready(action, rows) {
            return Err("The guitar library action is unavailable.".into());
        }
        let attachment = self
            .device_sync
            .attachment
            .clone()
            .ok_or("No verified guitar.")?;
        let banks = self
            .document
            .as_ref()
            .and_then(|doc| doc.banks())
            .ok_or("Open a guitar library first.")?;
        let mut bank_targets = Vec::new();
        let mut targets = Vec::new();
        for &row in rows {
            let (bank, slot) = row.address();
            let entry = banks.get(bank).ok_or("Missing guitar library bank.")?;
            let bank = u8::try_from(bank).map_err(|_| "Invalid guitar bank.")?;
            if let Some(slot) = slot {
                let position = u8::try_from(slot)
                    .ok()
                    .and_then(|slot| Preset::new(bank, slot))
                    .ok_or("Invalid guitar position.")?;
                let model = entry
                    .presets()
                    .get(slot)
                    .ok_or("Missing guitar library position.")?
                    .clone();
                targets.push(Target { position, model });
            } else {
                bank_targets.push(BankTarget {
                    bank,
                    name: entry.name.clone(),
                });
            }
        }
        #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
        let attachment = Attachment {
            held: self.follow.held(&attachment),
            command_trace: Some(trace.clone()),
            ..attachment
        };
        let preferences = self.preferences_path.clone();
        #[cfg(any(test, target_os = "linux", target_os = "macos", target_os = "windows"))]
        let playback = if TaskPlayback::enabled() {
            let document = self
                .document
                .as_ref()
                .ok_or("Open a guitar library first.")?;
            let model = document
                .selected_preset()
                .ok_or("Select a Variax model first.")?;
            let selected = document.selection();
            let position = selected
                .and_then(|(bank, slot)| Preset::new(bank.try_into().ok()?, slot.try_into().ok()?));
            let synchronized =
                selected.is_some_and(|(bank, slot)| !document.slot_is_unsent(bank, slot));
            Some(TaskPlayback::prepare(
                preferences.as_deref(),
                model,
                position,
                synchronized,
            )?)
        } else {
            None
        };
        #[cfg(not(any(test, target_os = "linux", target_os = "macos", target_os = "windows")))]
        let playback: Option<TaskPlayback> = None;
        let (send, status) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&cancel);
        self.live_edit.stop();
        let worker_trace = trace.clone();
        #[cfg(test)]
        let fixture = self.device_sync.fixture;
        let worker_attachment = attachment.clone();
        let thread = std::thread::Builder::new()
            .name("variax-library-sync".into())
            .spawn(move || {
                worker_trace.observe_device(|| {
                    let batch = Batch {
                        models: &targets,
                        banks: &bank_targets,
                        stores: None,
                    };
                    #[cfg(test)]
                    if let Some(fixture) = fixture {
                        return fixture(action, batch, &stopping);
                    }
                    execute(
                        action,
                        &attachment,
                        preferences.as_deref(),
                        batch,
                        playback,
                        &stopping,
                        send,
                    )
                })
            })
            .map_err(|error| format!("Could not start guitar library worker: {error}"))?;
        self.error = None;
        self.status = "Checking guitar library…".into();
        self.device_sync.worker = Some(Worker {
            action,
            trace,
            attachment: Some(worker_attachment),
            cancel,
            status,
            thread,
        });
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn hold_fake_store(&mut self, report: Report) -> mpsc::Sender<()> {
        let (finish, wait) = mpsc::channel();
        let (_progress, status) = mpsc::channel();
        self.device_sync.worker = Some(Worker {
            action: Action::WriteSelected,
            trace: diagnostics::begin(),
            attachment: None,
            cancel: Arc::new(AtomicBool::new(false)),
            status,
            thread: std::thread::spawn(move || {
                let _ = wait.recv();
                report
            }),
        });
        finish
    }

    pub(super) fn poll_device_sync(&mut self, ctx: &egui::Context) {
        if self.follow.disconnected() {
            self.device_sync.cancel();
        }
        let Some(worker) = &self.device_sync.worker else {
            return;
        };
        if let Some(status) = worker.status.try_iter().last() {
            self.status = status;
        }
        if worker.thread.is_finished() {
            // A queued disconnect belongs to the finished worker's attachment.
            self.observe_follow(ctx);
            let worker = self
                .device_sync
                .worker
                .take()
                .expect("finished sync worker");
            let complete = |outcome| {
                worker.trace.variax_editor(
                    EditorAction::Command {
                        command: worker.action.command(),
                        input: WidgetInput::Other,
                    },
                    outcome,
                )
            };
            match worker.thread.join() {
                Ok(report) => {
                    let cancelled = worker.cancel.load(Ordering::Relaxed);
                    let failed =
                        report.error.is_some() || report.store_unknown || report.bank_store_unknown;
                    if worker.attachment.as_ref().is_some_and(|attachment| {
                        self.device_sync.attachment.as_ref() != Some(attachment)
                            || !attachment.current_for_companion()
                            || self.follow.disconnected()
                            || !self.has_current_guitar_library()
                    }) {
                        self.device_sync.unsafe_store |=
                            report.store_unknown || report.bank_store_unknown;
                        complete(Disposition::Cancelled);
                        return;
                    }
                    self.finish_device_sync(worker.action, report);
                    complete(if failed || self.error.is_some() {
                        Disposition::Failed
                    } else if cancelled {
                        Disposition::Cancelled
                    } else {
                        Disposition::Applied
                    });
                }
                Err(_) => {
                    complete(Disposition::Failed);
                    self.device_sync.unsafe_store |= worker.action.writes();
                    self.error = Some("The guitar library worker stopped unexpectedly.".into());
                }
            }
        } else {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
    }

    fn finish_device_sync(&mut self, action: Action, report: Report) {
        #[cfg(feature = "test-support")]
        {
            self.device_sync.electric_preview = report.electric_read;
        }
        self.device_sync.unsafe_store |= report.store_unknown || report.bank_store_unknown;
        self.update_reconnect_settings(
            &report.metadata,
            &report.bank_names,
            report.store_unknown || report.bank_store_unknown,
        );
        if action.writes()
            && let Err(error) = self.remember_sent_bank_names(&report.sent_banks)
        {
            self.error = Some(error);
            return;
        }
        let count = report.verified.len();
        let names = report.bank_names.len();
        if (count != 0 || names != 0)
            && let Some(document) = &mut self.document
        {
            if let Err(error) =
                document.accept_guitar_sync(&report.verified, &report.bank_names, !action.writes())
            {
                self.error = Some(error);
                return;
            }
            self.clear_text_drafts();
        }
        self.status = if action.writes() {
            let sent = report.sent_banks.len();
            format!("Acknowledged {count} stored model(s). Sent {sent} bank name(s).")
        } else {
            format!("Read {count} unmodified model(s) and {names} bank name(s).")
        };
        self.error = report.error;
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    use super::super::refresh::tests::{
        attach, download, download_and_keep, verified_rig, verified_tab_for,
    };
    use super::super::{LibraryOrigin, refresh::tests::verified_tab};
    use super::*;
    use crate::editor::tests::app;
    use std::time::SystemTime;
    use variax_workbench::{bundle::BundleFile, document::SlotBuffer};

    #[test]
    #[cfg(all(feature = "test-support", target_os = "linux"))]
    fn synthetic_electric_read_follows_confirmed_gui_action_and_checked_release() {
        use egui::{Event, PointerButton, Pos2, Rect};
        use line6_devices::{
            family::variax::electric_read::{ReadResult, Source},
            session::{Quiet, Session},
        };
        use variax_workbench::variax_device_sync::electric_fixture::{Fake, identity};

        fn fixture<const FACTORY: bool, const FAIL: bool>(
            action: Action,
            batch: Batch<'_>,
            _: &AtomicBool,
        ) -> Report {
            assert_eq!(action, Action::ReadUnmodified);
            assert_eq!(batch.models.len(), 1);
            assert!(batch.banks.is_empty());
            let (link, closed) = Fake::new(FACTORY, FAIL);
            let mut log = Quiet;
            let session = Session::new(link, &action, &mut log);
            let source = if FACTORY {
                Source::Factory
            } else {
                Source::Editable
            };
            let result = variax_workbench::variax_device_sync::read_electric_fake(
                action,
                session,
                &identity(),
                batch.models[0].position,
                source,
                Fake::finish,
            );
            assert!(closed.get());
            match result {
                Ok(result) => Report {
                    electric_read: Some(result),
                    ..Default::default()
                },
                Err(error) => Report {
                    error: Some(error),
                    ..Default::default()
                },
            }
        }

        for (factory, fail, fixture) in [
            (true, false, fixture::<true, false> as SyncFixture),
            (false, false, fixture::<false, false> as SyncFixture),
            (true, true, fixture::<true, true> as SyncFixture),
            (false, true, fixture::<false, true> as SyncFixture),
        ] {
            let (ctx, mut app) = app();
            ctx.style_mut(|style| style.animation_time = 0.);
            let editor = app.variax_mut();
            let preferences = tempfile::tempdir().unwrap();
            editor.preferences_path = Some(preferences.path().join("editor-preferences.txt"));
            let tab = verified_tab();
            editor.observe_device(Some(&tab));
            editor
                .adopt_startup_library(
                    BundleFile::new_default_bundle().unwrap(),
                    LibraryOrigin::AttachedDownload(SystemTime::UNIX_EPOCH, tab.device.key),
                )
                .unwrap();
            editor.document.as_mut().unwrap().select(1, 0).unwrap();
            editor.change(|model| model.rename("Preserve this edit"));
            let before = editor.document.as_ref().unwrap().as_bytes().to_vec();
            editor.device_sync.fixture = Some(fixture);
            editor.confirm_position_action(Action::ReadUnmodified, (1, 0), diagnostics::begin());
            assert!(editor.device_sync.prompting());
            let frame = |editor: &mut VariaxEditor, events| {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| editor.sync_dialog(ctx),
                );
            };
            frame(editor, vec![]);
            frame(editor, vec![]);
            let pos = editor.slot_file_buttons["sync-confirm"].center();
            let pointer = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(editor, vec![Event::PointerMoved(pos), pointer(true)]);
            frame(editor, vec![pointer(false)]);
            assert!(
                editor.device_sync.busy(),
                "prompt={} error={:?} ready={}",
                editor.device_sync.prompting(),
                editor.error,
                editor.sync_rows_ready(Action::ReadUnmodified, &[Row::Model((1, 0))])
            );
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while editor.device_sync.busy() {
                assert!(std::time::Instant::now() < deadline);
                editor.poll_device_sync(&ctx);
                std::thread::yield_now();
            }
            assert_eq!(editor.document.as_ref().unwrap().as_bytes(), before);
            if fail {
                assert!(editor.device_sync.electric_preview.is_none());
                assert!(editor.error.as_ref().unwrap().contains("release"));
            } else {
                assert!(matches!(
                    (&editor.device_sync.electric_preview, factory),
                    (Some(ReadResult::Factory(_)), true) | (Some(ReadResult::Editable(_)), false)
                ));
                let _ = ctx.run(Default::default(), |ctx| editor.sync_dialog(ctx));
                let output = ctx.run(Default::default(), |ctx| editor.sync_dialog(ctx));
                let expected = if factory {
                    "Partial factory preview · words 0–872"
                } else {
                    "Complete editable read · checksum verified"
                };
                assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == expected)));
            }
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn sync_clicked_during_live_send_waits_then_runs_the_confirmed_traffic() {
        use super::super::{diagnostics::TestCapture, procedure_device::tests::checked_sync_wire};
        use egui::{Event, PointerButton, Pos2, Rect};

        for (decision_button, decision, completed_command) in [
            ("sync-read", "read_unmodified", "read_unmodified"),
            ("sync-write", "write", "sync"),
        ] {
            let (ctx, mut app) = app();
            ctx.style_mut(|style| style.animation_time = 0.);
            let editor = app.variax_mut();
            let preferences = tempfile::tempdir().unwrap();
            editor.preferences_path = Some(preferences.path().join("editor-preferences.txt"));
            let tab = verified_tab();
            editor.observe_device(Some(&tab));
            editor
                .adopt_startup_library(
                    BundleFile::new_default_bundle().unwrap(),
                    LibraryOrigin::AttachedDownload(SystemTime::UNIX_EPOCH, tab.device.key),
                )
                .unwrap();
            editor.document.as_mut().unwrap().select(2, 1).unwrap();
            editor.change(|model| model.rename("Original"));
            editor
                .document
                .as_mut()
                .unwrap()
                .rename_selected_bank("Pending name")
                .unwrap();
            assert_eq!(
                editor.modified_guitar_rows(),
                [Row::Bank(2), Row::Model((2, 1))]
            );
            editor.device_sync.fixture = Some(checked_sync_wire);

            let capture = TestCapture::open();
            let frame = |editor: &mut VariaxEditor, events| {
                diagnostics::with_log(&capture.log, || {
                    let _ = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                Pos2::ZERO,
                                egui::vec2(800., 600.),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| editor.sync_button(ui));
                            editor.sync_dialog(ctx);
                        },
                    );
                });
            };
            let release = editor.hold_fake_live_send();
            for button in [
                "sync-button",
                "sync-bank-2",
                decision_button,
                "sync-confirm",
            ] {
                frame(editor, vec![]);
                frame(editor, vec![]);
                let pos = editor.slot_file_buttons[button].center();
                let pointer = |pressed| Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                frame(editor, vec![Event::PointerMoved(pos), pointer(true)]);
                frame(editor, vec![pointer(false)]);
                if button == "sync-button" {
                    assert!(editor.live_edit.busy());
                    assert!(!editor.device_sync.prompting());
                    assert!(!editor.device_sync.busy());
                    assert_eq!(FamilyTab::status(editor).0, "Waiting for the guitar…");
                    release.send(()).unwrap();
                    let deadline = std::time::Instant::now() + Duration::from_secs(2);
                    while editor.live_edit.busy() {
                        assert!(std::time::Instant::now() < deadline);
                        FamilyTab::poll(editor, &ctx);
                        std::thread::yield_now();
                    }
                    assert!(editor.device_sync.prompting());
                    assert!(!editor.device_sync.busy());
                }
            }
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while editor.device_sync.busy() {
                assert!(std::time::Instant::now() < deadline);
                editor.poll_device_sync(&ctx);
                std::thread::yield_now();
            }
            assert!(editor.error.is_none(), "{:?}", editor.error);
            assert_eq!(editor.modified_guitar_rows(), [Row::Bank(2)]);

            let (_, records) = capture.finish();
            let intent = records
                .iter()
                .find(|r| r["action"]["command"] == "sync" && r["disposition"] == "queued")
                .unwrap();
            let operation = &intent["operation"];
            assert_eq!(intent["action"]["input"], "pointer");
            assert!(records.iter().any(|r| &r["operation"] == operation
                && r["action"]["command"] == "select_sync_row"
                && r["action"]["bank"] == 2
                && r["action"]["slot"].is_null()
                && r["action"]["selected"] == false));
            for decision in [decision, "confirm"] {
                assert!(records.iter().any(|r| &r["operation"] == operation
                    && r["action"]["decision"] == decision
                    && r["disposition"] == "accepted"));
            }
            let wire: Vec<_> = records
                .iter()
                .filter(|r| r["category"] == "transport")
                .collect();
            assert!(!wire.is_empty() && wire.iter().all(|r| &r["operation"] == operation));
            assert!(records.iter().any(|r| &r["operation"] == operation
                && r["action"]["command"] == completed_command
                && r["disposition"] == "applied"));
        }
    }

    #[test]
    fn paste_and_verified_operations_keep_file_and_guitar_baselines_separate() {
        let mut editor = VariaxEditor::new(&super::super::EditorDefaults {
            artwork: Default::default(),
            preferences: None,
            startup_panel: None,
        });
        let mut bundle = BundleFile::new_default_bundle().unwrap();
        let model = bundle.banks()[0].presets()[0].clone();
        let mut other = model.clone();
        other.rename("Edited").unwrap();
        bundle.replace(0, 1, &other).unwrap();
        let tab = verified_tab();
        editor.observe_device(Some(&tab));
        editor
            .adopt_startup_library(
                bundle,
                LibraryOrigin::AttachedDownload(SystemTime::UNIX_EPOCH, tab.device.key),
            )
            .unwrap();
        let doc = editor.document.as_mut().unwrap();
        doc.copy_to_slot_buffer(SlotBuffer::ModelClipboard).unwrap();
        doc.paste_into_guitar_position().unwrap();
        assert!(doc.slot_is_unsent(0, 0));
        assert!(!doc.is_dirty());
        doc.undo();
        assert!(!doc.slot_is_unsent(0, 0));
        doc.redo();
        doc.select(0, 1).unwrap();
        doc.paste_into_guitar_position().unwrap();
        assert_eq!(editor.modified_guitar_positions(), [(0, 0), (0, 1)]);

        assert_eq!(editor.pending_changes().len(), 2);
        editor.finish_device_sync(
            Action::WriteSelected,
            Report {
                store_unknown: true,
                error: Some(
                    "Cancelled while waiting for the Variax store reply. Slot state is unknown."
                        .into(),
                ),
                ..Default::default()
            },
        );
        assert!(editor.device_sync.stopped_after_store());
        assert!(!editor.sync_ready(Action::WriteSelected));
        assert_eq!(editor.pending_changes().len(), 2);

        editor.finish_device_sync(
            Action::WriteSelected,
            Report {
                verified: vec![(0, 0, model)],
                ..Default::default()
            },
        );
        assert_eq!(editor.modified_guitar_positions(), [(0, 1)]);
        assert!(editor.dirty());
        assert_eq!(editor.pending_changes().len(), 1);
        let stored = editor.document.as_ref().unwrap().preset().clone();
        editor.finish_device_sync(
            Action::WriteSelected,
            Report {
                verified: vec![(0, 1, stored)],
                ..Default::default()
            },
        );
        assert!(editor.pending_changes().is_empty());
        assert!(
            editor.dirty(),
            "a verified store leaves the independent file baseline intact"
        );

        editor.finish_device_sync(
            Action::ReadUnmodified,
            Report {
                verified: vec![(0, 1, other)],
                ..Default::default()
            },
        );
        assert!(editor.modified_guitar_positions().is_empty());
        assert!(!editor.dirty());
        assert!(!editor.document.as_ref().unwrap().can_undo());
        assert!(!editor.document.as_ref().unwrap().can_redo());
        assert!(editor.modified_guitar_positions().is_empty());
    }

    #[test]
    fn bank_rows_have_independent_identity_and_read_resets_history() {
        let (_, mut app) = app();
        let editor = app.variax_mut();
        let tab = verified_tab();
        editor.observe_device(Some(&tab));
        editor
            .adopt_startup_library(
                BundleFile::new_default_bundle().unwrap(),
                LibraryOrigin::AttachedDownload(SystemTime::UNIX_EPOCH, tab.device.key),
            )
            .unwrap();
        assert!(editor.modified_guitar_rows().is_empty());

        let doc = editor.document.as_mut().unwrap();
        doc.rename_selected_bank("Same Title").unwrap();
        assert_eq!(editor.modified_guitar_rows(), [Row::Bank(0)]);
        assert_eq!(editor.pending_changes(), ["Bank 1 name: Same Title"]);

        let doc = editor.document.as_mut().unwrap();
        doc.select(1, 2).unwrap();
        doc.rename_selected_bank("Same Title").unwrap();
        editor.change(|model| model.rename("Model Edit"));
        let rows = [Row::Bank(0), Row::Bank(1), Row::Model((1, 2))];
        assert_eq!(editor.modified_guitar_rows(), rows);
        assert_ne!(
            editor.sync_row_label(rows[0]),
            editor.sync_row_label(rows[1])
        );

        #[cfg(target_os = "linux")]
        {
            editor.device_sync.fixture =
                Some(super::super::procedure_device::tests::checked_sync_wire);
        }
        for (action, selection) in [
            (Action::Sync, &rows[..]),
            (Action::WriteSelected, &rows[..1]),
        ] {
            assert_eq!(
                editor.sync_rows_ready(action, selection),
                cfg!(target_os = "linux")
            );
        }
        assert_eq!(
            editor.sync_rows_ready(Action::Sync, &rows[2..]),
            cfg!(target_os = "linux")
        );
        editor.finish_device_sync(
            Action::ReadUnmodified,
            Report {
                bank_names: vec![(1, "Saved Title".into())],
                ..Default::default()
            },
        );
        let doc = editor.document.as_ref().unwrap();
        assert_eq!(doc.banks().unwrap()[1].name, "Saved Title");
        assert_eq!(doc.preset().name(), "Model Edit");
        assert_eq!(editor.modified_guitar_rows(), [rows[0], rows[2]]);
        assert_eq!(editor.pending_changes().len(), 2);

        assert!(!doc.can_undo());
        assert!(!doc.can_redo());
        assert!(doc.can_restore(variax_workbench::HistoryAction::RevertToOriginal));
        let doc = editor.document.as_mut().unwrap();
        doc.rename_selected_bank("Saved Title ").unwrap();
        assert!(doc.bank_name_is_dirty(1));
        assert!(!doc.bank_name_is_unsent(1));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn queued_disconnect_keeps_the_pending_bank_name_when_sync_finishes() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        attach(editor);
        download(editor, &ctx);
        let doc = editor.document.as_mut().unwrap();
        doc.rename_selected_bank("Keep this name").unwrap();
        let (bank, _) = doc.selection().unwrap();

        editor.device_sync.fixture = Some(|action, batch, _| {
            assert_eq!(action, Action::ReadUnmodified);
            assert!(batch.models.is_empty());
            let [target] = batch.banks else {
                panic!("expected one bank name");
            };
            Report {
                bank_names: vec![(usize::from(target.bank), "Saved name".into())],
                ..Default::default()
            }
        });
        editor
            .start_device_sync(
                Action::ReadUnmodified,
                &[Row::Bank(bank)],
                diagnostics::begin(),
            )
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !editor
            .device_sync
            .worker
            .as_ref()
            .unwrap()
            .thread
            .is_finished()
        {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        editor.follow.queue_disconnect(&ctx);
        FamilyTab::poll(editor, &ctx);
        assert!(!editor.device_sync.busy());
        let doc = editor.document.as_ref().unwrap();
        assert_eq!(doc.banks().unwrap()[bank].name, "Keep this name");
        assert!(doc.bank_name_is_unsent(bank));
    }

    #[test]
    fn write_and_sync_admit_preset_stores() {
        for action in [Action::WriteSelected, Action::Sync, Action::ReadUnmodified] {
            assert!(action.permitted());
            action.check_gates().unwrap();
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn retained_download_does_not_admit_preset_actions_for_the_historical_library() {
        use crate::editor::registry::DEVICE_PROFILES;

        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        let mut rig = verified_rig();
        let first = verified_tab_for(&mut rig);
        editor.observe_device(Some(&first));
        download(editor, &ctx);
        editor.change(|preset| preset.rename("Keep this edit"));
        let document = editor.document.as_ref().unwrap();
        let position = document.selection().unwrap();
        let before = document.as_bytes().to_vec();
        assert_eq!(editor.modified_guitar_positions(), [position]);

        editor.confirm_position_action(Action::ReadUnmodified, position, diagnostics::begin());
        assert!(editor.device_sync.prompting());
        rig.report_guitar_disconnect(&first.device.key, DEVICE_PROFILES)
            .unwrap();
        assert!(rig.queue_guitar_refresh(&first.device.key.attachment, false));
        let replacement = verified_tab_for(&mut rig);
        assert_eq!(
            first.device.key.attachment,
            replacement.device.key.attachment
        );
        assert_ne!(first.device.key, replacement.device.key);
        editor.observe_device(Some(&replacement));
        assert!(!editor.device_sync.prompting());
        download_and_keep(editor, &ctx);

        assert!(editor.has_historical_guitar_library());
        assert!(editor.modified_guitar_positions().is_empty());
        for action in [Action::ReadUnmodified, Action::WriteSelected, Action::Sync] {
            assert!(!editor.sync_ready(action));
            editor.confirm_position_action(action, position, diagnostics::begin());
            assert!(!editor.device_sync.prompting());
            assert!(
                editor
                    .start_device_sync(action, &[Row::Model(position)], diagnostics::begin())
                    .is_err()
            );
        }
        assert!(!editor.device_sync.busy());
        let document = editor.document.as_ref().unwrap();
        assert!(document.as_bytes() == before);
        assert!(document.is_dirty() && document.can_undo());
        assert!(document.slot_is_unsent(position.0, position.1));

        editor.open_download();
        assert!(editor.has_current_guitar_library());
        assert!(editor.sync_ready(Action::ReadUnmodified));
        assert!(editor.sync_ready(Action::WriteSelected));
        assert!(editor.sync_ready(Action::Sync));
        assert!(!editor.device_sync.prompting());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn read_confirmation_cancels_on_escape_and_on_follow_disconnect() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        attach(editor);
        download(editor, &ctx);
        editor.change(|preset| preset.rename("Keep this edit"));
        let document = editor.document.as_ref().unwrap();
        let position = document.selection().unwrap();
        let before = document.as_bytes().to_vec();

        editor.confirm_position_action(Action::ReadUnmodified, position, diagnostics::begin());
        assert!(editor.device_sync.prompting());
        let _ = ctx.run(Default::default(), |ctx| editor.sync_dialog(ctx));
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| editor.sync_dialog(ctx),
        );
        assert!(!editor.device_sync.prompting());
        assert!(!editor.device_sync.busy());
        assert_eq!(editor.modified_guitar_positions(), [position]);
        assert!(editor.document.as_ref().unwrap().as_bytes() == before);

        editor.confirm_position_action(Action::ReadUnmodified, position, diagnostics::begin());
        assert!(editor.device_sync.prompting());
        editor.follow.queue_disconnect(&ctx);
        FamilyTab::poll(editor, &ctx);
        assert!(!editor.sync_ready(Action::ReadUnmodified));
        assert!(!editor.device_sync.prompting());
        assert!(!editor.blocking_prompt());
        assert!(!editor.device_sync.busy());
        let document = editor.document.as_ref().unwrap();
        assert!(document.as_bytes() == before);
        assert!(document.is_dirty() && document.can_undo());
        assert!(document.slot_is_unsent(position.0, position.1));
    }
}
