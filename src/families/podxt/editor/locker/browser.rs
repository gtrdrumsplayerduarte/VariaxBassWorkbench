use super::{selected_export::SelectedExport, *};
use diagnostics::CommandLog;
use pod_preset::{PodBundleLibrary, PodxtBundleHistory, ToneError};
use std::{collections::BTreeSet, path::Path};
use variax_workbench::HistoryAction;

type Item = (usize, Option<usize>);

#[derive(Clone)]
pub(in super::super) struct TreeDrag {
    pub(in super::super) browser: usize,
    pub(in super::super) items: Vec<Item>,
    pub(in super::super) library: PodBundleLibrary,
}

#[cfg(feature = "usb")]
impl TreeDrag {
    pub(in super::super) fn tones(&self) -> Result<Vec<PodTone>, String> {
        self.items
            .iter()
            .map(|&(bank, slot)| {
                let slot = slot.ok_or("Drop banks on a bank heading.")?;
                self.library
                    .tone(bank, slot)
                    .map_err(|error| error.detail())
            })
            .collect()
    }

    pub(in super::super) fn banks(&self) -> Result<Vec<usize>, String> {
        self.items
            .iter()
            .map(|&(bank, slot)| slot.map_or(Ok(bank), |_| Err("Drop tones on a tone row.".into())))
            .collect()
    }
}

#[derive(Clone, Copy)]
pub(in super::super) enum DropPosition {
    Before,
    On,
    After,
}

impl DropPosition {
    pub(in super::super) fn of(response: &egui::Response) -> Self {
        let Some(pointer) = response.ctx.pointer_latest_pos() else {
            return Self::On;
        };
        let fraction = (pointer.y - response.rect.top()) / response.rect.height();
        if fraction < 0.25 {
            Self::Before
        } else if fraction > 0.75 {
            Self::After
        } else {
            Self::On
        }
    }

    pub(in super::super) fn paint(self, ui: &egui::Ui, rect: egui::Rect) {
        let stroke = ui.visuals().selection.stroke;
        match self {
            Self::On => {
                ui.painter()
                    .rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
            }
            Self::Before => {
                ui.painter().hline(rect.x_range(), rect.top(), stroke);
            }
            Self::After => {
                ui.painter().hline(rect.x_range(), rect.bottom(), stroke);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Confirm {
    Delete,
    Unlock,
    Close,
}

struct NewFolder {
    name: String,
    focus: bool,
    error: String,
    log: CommandLog,
}

pub(in super::super) struct Browser {
    pub(in super::super) id: usize,
    pub(super) detached: bool,
    pub(super) focus: bool,
    pub(in super::super) library: PodBundleLibrary,
    pub(super) source: Option<PathBuf>,
    history: PodxtBundleHistory,
    selection: BTreeSet<Item>,
    anchor: Option<Item>,
    name: String,
    confirm: Option<(Confirm, CommandLog)>,
    new_folder: Option<NewFolder>,
    saved_and_closed: bool,
    status: String,
}

impl Browser {
    pub(super) fn new(id: usize, library: PodBundleLibrary, source: Option<PathBuf>) -> Self {
        Self {
            id,
            detached: false,
            focus: false,
            history: PodxtBundleHistory::new(&library),
            library,
            source,
            selection: BTreeSet::new(),
            anchor: None,
            name: String::new(),
            confirm: None,
            new_folder: None,
            saved_and_closed: false,
            status: String::new(),
        }
    }

    pub(in super::super) fn dirty(&self) -> bool {
        self.library.is_dirty()
    }

    pub(in super::super) fn single(&self) -> Option<Item> {
        (self.selection.len() == 1).then(|| *self.selection.first().expect("one selected item"))
    }

    fn with_library_edit<T>(
        &mut self,
        edit: impl FnOnce(&mut Self) -> Result<T, ToneError>,
    ) -> Result<T, ToneError> {
        let before = self.library.as_bytes().into();
        let result = edit(self)?;
        self.history.record(before, &self.library);
        Ok(result)
    }

    fn history_actions(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (label, action) in [
                ("Undo", HistoryAction::Undo),
                ("Redo", HistoryAction::Redo),
                ("Revert to original", HistoryAction::RevertToOriginal),
            ] {
                let enabled =
                    self.confirm.is_none() && self.history.can_restore(&self.library, action);
                if let Some(log) = ui
                    .add_enabled(enabled, egui::Button::new(label))
                    .podxt_command(PodxtAction::browser_history(action))
                {
                    let result = self.history.restore(&mut self.library, action);
                    if self.report(result, log) == Some(true) {
                        self.selection.clear();
                        self.anchor = None;
                    }
                }
            }
        });
    }

    fn report<T>(&mut self, result: Result<T, ToneError>, log: CommandLog) -> Option<T> {
        log.result(result.is_ok());
        match result {
            Ok(value) => {
                self.status.clear();
                Some(value)
            }
            Err(error) => {
                self.status = error.detail();
                None
            }
        }
    }

    fn rows(&self) -> Vec<(Item, String)> {
        let mut rows = Vec::new();
        for bank in 0..self.library.bank_count() {
            rows.push((
                (bank, None),
                self.library.bank_name(bank).unwrap_or_default().into(),
            ));
            for slot in 0..self.library.preset_count(bank).unwrap_or_default() {
                if let Some(name) = self.library.tone_name(bank, slot) {
                    rows.push(((bank, Some(slot)), name.into()));
                }
            }
        }
        rows
    }

    fn tree(&mut self, ui: &mut egui::Ui) -> Option<Document> {
        let mut document = None;
        let mut clicks =
            crate::editor::shell::LibrarianClicks::new(ui.ctx(), ui.id().with("browser-click"));
        let rows = self.rows();
        let mut drop = None;
        #[cfg(feature = "usb")]
        let mut device_drop = None;
        egui::ScrollArea::vertical()
            .max_height(240.0)
            .show(ui, |ui| {
                for (index, &(item, ref name)) in rows.iter().enumerate() {
                    let label = if item.1.is_some() {
                        format!("    {name}")
                    } else {
                        name.clone()
                    };
                    let response = ui
                        .add_sized(
                            [ui.available_width(), ui.spacing().interact_size.y],
                            egui::Button::selectable(self.selection.contains(&item), label),
                        )
                        .interact(egui::Sense::click_and_drag());
                    let keyboard = (response.has_focus()
                        && self.single() == Some(item)
                        && item.1.is_some())
                    .then(|| {
                        ui.input_mut(|input| {
                            if input.consume_key(egui::Modifiers::NONE, egui::Key::Enter) {
                                Some(PodxtAction::OpenLockerFile)
                            } else if input.consume_key(egui::Modifiers::NONE, egui::Key::Space) {
                                Some(PodxtAction::PreviewLibraryTone)
                            } else {
                                None
                            }
                        })
                    })
                    .flatten();
                    if let (Some(action), (bank, Some(slot))) = (keyboard, item) {
                        let log = CommandLog::begin(ui.ctx(), action)
                            .with_input(PodxtCommandInput::Keyboard);
                        let tone = self.library.tone(bank, slot);
                        document = self.open_tone(tone, log);
                    }
                    if keyboard.is_none()
                        && let Some(log) = response
                            .clone()
                            .podxt_command(PodxtAction::SelectLibraryItem)
                    {
                        let modifiers = ui.input(|input| input.modifiers);
                        let start = self
                            .anchor
                            .and_then(|anchor| rows.iter().position(|row| row.0 == anchor));
                        if modifiers.shift
                            && let Some(start) = start
                        {
                            self.selection = rows[start.min(index)..=start.max(index)]
                                .iter()
                                .map(|row| row.0)
                                .collect();
                        } else {
                            if !modifiers.command {
                                self.selection.clear();
                            }
                            if !self.selection.insert(item) {
                                self.selection.remove(&item);
                            }
                            self.anchor = Some(item);
                        }
                        self.name.clone_from(name);
                        let double = clicks.double_click(&response, item);
                        log.result(true);
                        if double
                            && !modifiers.command
                            && !modifiers.shift
                            && let (bank, Some(slot)) = item
                        {
                            let log = CommandLog::begin(ui.ctx(), PodxtAction::OpenLockerFile)
                                .with_input(PodxtCommandInput::Pointer);
                            let tone = self.library.tone(bank, slot);
                            document = self.open_tone(tone, log);
                        }
                    }
                    diagnostics::drag_start(&response, PodxtAction::MoveLibraryItem);
                    if response.drag_started() {
                        let items = if self.selection.contains(&item) {
                            self.selection
                                .iter()
                                .copied()
                                .filter(|row| row.1.is_some() == item.1.is_some())
                                .collect()
                        } else {
                            vec![item]
                        };
                        response.dnd_set_drag_payload(TreeDrag {
                            browser: self.id,
                            items,
                            library: self.library.clone(),
                        });
                    }
                    let hovering = response.dnd_hover_payload::<TreeDrag>().is_some();
                    #[cfg(feature = "usb")]
                    let hovering = hovering || response.dnd_hover_payload::<Drag>().is_some();
                    if hovering {
                        DropPosition::of(&response).paint(ui, response.rect);
                    }
                    if let Some(source) = release_payload::<TreeDrag>(&response) {
                        let copy = ui.input(|input| input.modifiers.command);
                        drop = Some((source, item, DropPosition::of(&response), copy));
                    }
                    #[cfg(feature = "usb")]
                    if let Some(source) = release_payload::<Drag>(&response) {
                        device_drop = Some((source, item, DropPosition::of(&response)));
                    }
                }
            });
        clicks.finish(ui.ctx());
        if let Some((from, to, position, copy)) = drop {
            let log = CommandLog::begin(ui.ctx(), PodxtAction::MoveLibraryItem)
                .with_input(PodxtCommandInput::Pointer);
            let result =
                self.with_library_edit(|browser| browser.apply_drop(&from, to, position, copy));
            if self.report(result, log).is_some() {
                self.selection.clear();
                self.anchor = None;
            }
        }
        #[cfg(feature = "usb")]
        if let Some((from, to, position)) = device_drop {
            let log = CommandLog::begin(ui.ctx(), PodxtAction::GetDeviceSelectionToBrowser)
                .with_input(PodxtCommandInput::Pointer);
            let result =
                self.with_library_edit(|browser| browser.apply_device_drop(&from, to, position));
            self.report(result, log);
        }
        document
    }

    fn open_tone(&mut self, tone: Result<PodTone, ToneError>, log: CommandLog) -> Option<Document> {
        match tone {
            Ok(tone) => Some(Document::LibraryTone(tone, log)),
            Err(error) => {
                self.report::<PodTone>(Err(error), log);
                None
            }
        }
    }

    fn tone_drop_target(
        &self,
        bank: usize,
        slot: Option<usize>,
        position: DropPosition,
    ) -> Result<(usize, usize, bool), ToneError> {
        let end = |bank| self.library.preset_count(bank).unwrap_or_default();
        match (slot, position) {
            (Some(slot), DropPosition::On) => Ok((bank, slot, true)),
            (Some(slot), edge) => Ok((
                bank,
                slot + usize::from(matches!(edge, DropPosition::After)),
                false,
            )),
            (None, DropPosition::On) => Ok((bank, end(bank), false)),
            (None, DropPosition::After) => Ok((bank, 0, false)),
            (None, DropPosition::Before) if bank > 0 => Ok((bank - 1, end(bank - 1), false)),
            _ => Err(ToneError::format("Choose a destination bank or tone.")),
        }
    }

    #[cfg(feature = "usb")]
    fn apply_device_drop(
        &mut self,
        from: &Drag,
        (bank, slot): Item,
        position: DropPosition,
    ) -> Result<(), ToneError> {
        match from {
            Drag::Device(_, tones) => {
                let (bank, start, replace) = self.tone_drop_target(bank, slot, position)?;
                self.library
                    .drop_external_tones(bank, start, replace, tones)
            }
            Drag::DeviceBank(_, source) if slot.is_none() => {
                let start = bank + usize::from(matches!(position, DropPosition::After));
                self.library.drop_external_banks(
                    start,
                    matches!(position, DropPosition::On),
                    source,
                    &[0],
                )
            }
            _ => Err(ToneError::format("Choose a matching bank or tone.")),
        }
    }

    fn apply_drop(
        &mut self,
        from: &TreeDrag,
        (bank, slot): Item,
        position: DropPosition,
        copy: bool,
    ) -> Result<(), ToneError> {
        let tones: Vec<_> = from
            .items
            .iter()
            .filter_map(|&(bank, slot)| Some((bank, slot?)))
            .collect();
        let internal = self.id == from.browser && !copy;
        if !tones.is_empty() {
            let (bank, start, replace) = self.tone_drop_target(bank, slot, position)?;
            if !internal {
                let tones = tones
                    .iter()
                    .map(|&(bank, slot)| from.library.tone(bank, slot))
                    .collect::<Result<Vec<_>, _>>()?;
                return self
                    .library
                    .drop_external_tones(bank, start, replace, &tones);
            }
            return if replace {
                self.library.swap_selected_tones(&tones, (bank, start))
            } else {
                self.library.insert_selected_tones(&tones, bank, start)
            };
        }
        let banks: Vec<_> = from.items.iter().map(|&(bank, _)| bank).collect();
        let boundary = match (slot, position) {
            (None, DropPosition::On) => {
                return if internal {
                    self.library.swap_selected_folders(&banks, bank)
                } else {
                    self.library
                        .drop_external_banks(bank, true, &from.library, &banks)
                };
            }
            (None, DropPosition::Before) => bank,
            (None, DropPosition::After) => bank + 1,
            (Some(0), DropPosition::Before) => bank + 1,
            (Some(slot), DropPosition::After)
                if self.library.preset_count(bank) == Some(slot + 1) =>
            {
                bank + 1
            }
            _ => {
                return Err(ToneError::format(
                    "Choose a bank or a boundary between banks.",
                ));
            }
        };
        if internal {
            self.library.move_selected_folders(&banks, boundary)
        } else {
            self.library
                .drop_external_banks(boundary, false, &from.library, &banks)
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
        clipboard: &mut Option<PodTone>,
        export: &mut Option<SelectedExport>,
    ) -> (bool, Option<Document>) {
        if self.saved_and_closed {
            return (true, None);
        }
        let mut document = None;
        let mut open = true;
        let mut close = false;
        let mut close_input = PodxtCommandInput::Pointer;
        let id = egui::Id::new(("podxt-library-browser", services.tab, self.id));
        let title = self.title();
        if self.detached {
            let focus = std::mem::take(&mut self.focus);
            let screen = ui.ctx().content_rect();
            let offset = (self.id % 6) as f32 * 18.0;
            let window = egui::Window::new(title)
                .id(id)
                .default_width(300.0)
                .default_pos(egui::pos2(
                    (screen.right() - 325.0 - offset).max(screen.left()),
                    screen.top() + 35.0 + offset,
                ))
                .open(&mut open)
                .enabled(ui.is_enabled());
            if let Some(response) = window.show(ui.ctx(), |ui| {
                self.content(ui, services, clipboard, export, &mut document);
            }) && focus
            {
                ui.ctx().move_to_top(response.response.layer_id);
            }
        } else {
            if std::mem::take(&mut self.focus) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            ui.push_id(id, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(title);
                    if let Some(log) = ui
                        .button("Move To Window")
                        .podxt_command(PodxtAction::DetachLibraryBrowser)
                    {
                        self.detached = true;
                        self.focus = true;
                        log.result(true);
                    }
                    if let Some(input) = diagnostics::click_input(&ui.button("Close browser")) {
                        close_input = input.into();
                        open = false;
                    }
                });
                self.content(ui, services, clipboard, export, &mut document);
            });
        }
        if !open && self.confirm.is_none() {
            let log = CommandLog::begin(ui.ctx(), PodxtAction::CloseLibraryBrowser)
                .with_input(close_input);
            if self.dirty() {
                self.confirm = Some((Confirm::Close, log));
            } else {
                log.result(true);
                close = true;
            }
        }
        if let Some((confirm, log)) = self.confirm.take() {
            close |= self.confirmation(ui.ctx(), services, confirm, log);
        }
        if let Some(folder) = self.new_folder.take() {
            self.new_folder_dialog(ui.ctx(), services, folder);
        }
        (close, document)
    }

    pub(in super::super) fn title(&self) -> String {
        self.source
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(
                || {
                    if self.library.is_collection() {
                        "Collection browser".into()
                    } else {
                        "Bundle browser".into()
                    }
                },
                |name| name.to_string_lossy().into_owned(),
            )
    }

    fn content(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
        clipboard: &mut Option<PodTone>,
        export: &mut Option<SelectedExport>,
        document: &mut Option<Document>,
    ) {
        *document = self.tree(ui);
        self.actions(ui, services, clipboard, export, document);
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
    }

    fn actions(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
        clipboard: &mut Option<PodTone>,
        export: &mut Option<SelectedExport>,
        document: &mut Option<Document>,
    ) {
        self.history_actions(ui);
        let single = self.single();
        let only_tone = single.and_then(|(bank, slot)| Some((bank, slot?)));
        let selected = only_tone.and_then(|(bank, slot)| self.library.tone(bank, slot).ok());
        ui.horizontal_wrapped(|ui| {
            if let Some(tone) = &selected {
                for (label, action) in [
                    ("Preview", PodxtAction::PreviewLibraryTone),
                    ("Edit copy", PodxtAction::OpenLockerFile),
                ] {
                    if let Some(log) = ui.button(label).podxt_command(action) {
                        *document = Some(Document::LibraryTone(tone.clone(), log));
                    }
                }
                if let Some(log) = ui
                    .button("Copy tone")
                    .podxt_command(PodxtAction::CopyLibraryTone)
                {
                    *clipboard = Some(tone.clone());
                    log.result(true);
                }
            }
            if let (Some(tone), Some((bank, slot))) = (clipboard.as_ref(), single)
                && (slot.is_some() || self.library.membership_editable(bank))
                && let Some(log) = ui
                    .button("Paste tone")
                    .podxt_command(PodxtAction::PasteLibraryTone)
            {
                let result = self.with_library_edit(|browser| {
                    if let Some(slot) = slot {
                        browser.library.copy_tone_to(bank, slot, tone)
                    } else {
                        browser.library.insert_tone(
                            bank,
                            browser.library.preset_count(bank).unwrap_or_default(),
                            tone,
                        )
                    }
                });
                self.report(result, log);
            }
            if let Some(log) = ui
                .add_enabled(self.dirty(), egui::Button::new("Save"))
                .podxt_command(PodxtAction::SaveLibrary)
            {
                self.save_current(ui.ctx(), services, log);
            }
            if let Some(log) = ui
                .button("Save As…")
                .podxt_command(PodxtAction::SaveLibraryCopy)
            {
                self.save(ui.ctx(), services, log, false);
            }
            if let Some(log) = ui
                .button("Export HTML…")
                .podxt_command(PodxtAction::ExportFileToneList)
            {
                let library = self.library.clone();
                let id = self.id;
                diagnostics::pick_with_log(
                    services,
                    ui.ctx(),
                    log,
                    PickRequest::SaveWorkbenchFile {
                        name: "PODxt library.html".into(),
                        extension: "html".into(),
                    },
                    move |editor, path, _, log| {
                        let result = library.save_html(&path);
                        log.result(result.is_ok());
                        if let (Err(error), Some(browser)) =
                            (result, editor.locker.files.browser_mut(id))
                        {
                            browser.status = error.detail();
                        }
                    },
                );
            }
            let mut tones = self
                .selection
                .iter()
                .filter_map(|&(bank, slot)| self.library.tone(bank, slot?).ok())
                .peekable();
            if export.is_none()
                && tones.peek().is_some()
                && let Some(log) = ui
                    .button("Save selected tones…")
                    .podxt_command(PodxtAction::SaveSelectedLockerTones)
            {
                *export = Some(SelectedExport::new(tones.collect(), log));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if (self.library.is_collection()
                || single.is_some_and(|(_, slot)| {
                    slot.is_some()
                        && selected
                            .as_ref()
                            .is_some_and(|tone| tone.container() != ContainerKind::L6as)
                }))
                && ui.text_edit_singleline(&mut self.name).changed()
            {
                diagnostics::record(
                    ui.ctx(),
                    PodxtAction::RenameLibraryItem,
                    Disposition::Accepted,
                );
            }
            if self.library.is_collection()
                && let Some(log) = ui
                    .button("New folder")
                    .podxt_command(PodxtAction::AddLibraryFolder)
            {
                self.new_folder = Some(NewFolder {
                    name: "New Folder".into(),
                    focus: true,
                    error: String::new(),
                    log,
                });
            }
            if let Some((bank, slot)) = single
                && slot.map_or(self.library.membership_editable(bank), |_| {
                    selected
                        .as_ref()
                        .is_some_and(|tone| tone.container() != ContainerKind::L6as)
                })
                && let Some(log) = ui
                    .button("Rename")
                    .podxt_command(PodxtAction::RenameLibraryItem)
            {
                let result = self.with_library_edit(|browser| {
                    if let Some(slot) = slot {
                        browser
                            .library
                            .rename_library_tone(bank, slot, &browser.name)
                    } else {
                        browser.library.rename_folder(bank, &browser.name)
                    }
                });
                self.report(result, log);
            }
            if !self.selection.is_empty()
                && self.library.is_collection()
                && let Some(log) = ui
                    .button("Delete selected…")
                    .podxt_command(PodxtAction::DeleteLibraryItems)
            {
                self.confirm = Some((Confirm::Delete, log));
            }
            if !self.library.is_collection()
                && let Some(log) = ui
                    .button("Unlock…")
                    .podxt_command(PodxtAction::UnlockLibrary)
            {
                self.confirm = Some((Confirm::Unlock, log));
            }
        });
    }

    fn new_folder_dialog(
        &mut self,
        ctx: &egui::Context,
        services: &EditorServices<'_>,
        mut folder: NewFolder,
    ) {
        let modal = egui::Modal::new(egui::Id::new(("podxt-new-folder", services.tab, self.id)))
            .show(ctx, |ui| {
                ui.heading("New Folder");
                ui.label("Enter a name for the new folder:");
                let mut edit = egui::TextEdit::singleline(&mut folder.name).show(ui);
                if folder.focus {
                    edit.response.request_focus();
                    let end = egui::text::CCursor::new(folder.name.chars().count());
                    edit.state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            end,
                        )));
                    edit.state.store(ui.ctx(), edit.response.id);
                    folder.focus = false;
                }
                if folder.name.encode_utf16().count() > 32 {
                    let mut units = 0;
                    folder.name = folder
                        .name
                        .chars()
                        .take_while(|c| {
                            units += c.len_utf16();
                            units <= 32
                        })
                        .collect();
                }
                if !folder.error.is_empty() {
                    ui.label(&folder.error);
                }
                ui.horizontal(|ui| {
                    let cancel = diagnostics::click_input(&ui.button("Cancel")).is_some();
                    let ok = diagnostics::click_input(&ui.button("OK")).is_some()
                        || (edit.response.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter)));
                    (cancel, ok)
                })
                .inner
            });
        let (cancel, ok) = modal.inner;
        if cancel || modal.should_close() {
            folder.log.record(Disposition::Cancelled);
        } else if ok {
            if folder.name.is_empty() {
                folder.error = "You must enter a name!".into();
                self.new_folder = Some(folder);
            } else {
                let result =
                    self.with_library_edit(|browser| browser.library.add_folder(&folder.name));
                self.report(result, folder.log);
            }
        } else {
            self.new_folder = Some(folder);
        }
    }

    fn confirmation(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        confirm: Confirm,
        log: CommandLog,
    ) -> bool {
        let close_text =
            variax_workbench::document::bundle_close_message(self.library.is_collection());
        let (text, yes) = match confirm {
            Confirm::Delete => ("Are you sure you want to delete the selected items?", "Yes"),
            Confirm::Unlock => (
                "Convert this bundle to a collection? A collection cannot be sent as a device bundle.",
                "Convert",
            ),
            Confirm::Close => (close_text.as_str(), "Yes"),
        };
        let modal = egui::Modal::new(egui::Id::new((
            "podxt-library-confirm",
            services.tab,
            self.id,
        )))
        .show(ctx, |ui| {
            if matches!(confirm, Confirm::Close) {
                ui.heading("Are you sure?");
            } else if matches!(confirm, Confirm::Delete) {
                ui.heading("Delete");
            }
            ui.label(text);
            ui.horizontal(|ui| {
                if matches!(confirm, Confirm::Close) {
                    let cancel = diagnostics::click_input(&ui.button("Cancel")).is_some();
                    let discard = diagnostics::click_input(&ui.button("No")).is_some();
                    let yes = diagnostics::click_input(&ui.button(yes)).is_some();
                    (yes, discard, cancel)
                } else {
                    let yes = diagnostics::click_input(&ui.button(yes)).is_some();
                    let cancel = diagnostics::click_input(&ui.button("Cancel")).is_some();
                    (yes, false, cancel)
                }
            })
            .inner
        });
        let (yes, discard, cancel) = modal.inner;
        if discard {
            log.result(true);
            return true;
        }
        if cancel || modal.should_close() {
            log.record(Disposition::Cancelled);
            if matches!(confirm, Confirm::Close) {
                diagnostics::record(ctx, PodxtAction::CancelLibraryClose, Disposition::Applied);
            }
        } else if yes {
            match confirm {
                Confirm::Delete => {
                    let selection = self.selection.clone();
                    let result = self.with_library_edit(|browser| {
                        browser.library.delete_library_items(selection)
                    });
                    if let Some(locked) = self.report(result, log) {
                        self.selection.clear();
                        self.anchor = None;
                        if locked > 0 {
                            self.status = format!("{locked} locked items were kept.");
                        }
                    }
                }
                Confirm::Unlock => {
                    let result = self.with_library_edit(|browser| browser.library.unlock());
                    self.report(result, log);
                }
                Confirm::Close => self.save(ctx, services, log, true),
            }
        } else {
            self.confirm = Some((confirm, log));
        }
        false
    }

    fn save_current(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        log: CommandLog,
    ) {
        if let Some(path) = self.source.as_deref() {
            let result = pod_preset::save_open_podxt_bundle(&mut self.library, path);
            self.report(result, log);
        } else {
            self.save(ctx, services, log, false);
        }
    }

    pub(in super::super) fn save(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        log: CommandLog,
        close: bool,
    ) {
        if close && let Some(path) = self.source.as_deref() {
            let result = pod_preset::save_open_podxt_bundle(&mut self.library, path);
            match result {
                Ok(()) => {
                    log.result(true);
                    self.saved_and_closed = true;
                }
                Err(error) => {
                    log.result(false);
                    self.status = variax_workbench::document::ask_save_write_error(&error.detail());
                    if services.close_discards.is_some() {
                        services.close_save(Disposition::Failed);
                        services.close = crate::editor::tabs::CloseResult::Cancelled;
                    }
                }
            }
            return;
        }
        let library = self.library.clone();
        let id = self.id;
        let ext = if library.is_collection() {
            "l6c"
        } else {
            "l6b"
        };
        let name = self
            .source
            .as_deref()
            .and_then(Path::file_stem)
            .map_or_else(|| "PODxt Library".into(), |name| name.to_string_lossy());
        let name = format!("{name}.{ext}");
        diagnostics::pick_with_log(
            services,
            ctx,
            log,
            PickRequest::SaveWorkbenchFile {
                name,
                extension: ext.into(),
            }
            .editor_save(false),
            move |editor, path, services, log| {
                if let Some(browser) = editor.locker.files.browser_mut(id) {
                    let result = variax_workbench::document::save_editor_copy(
                        &path,
                        library.as_bytes(),
                        services.replace_selected_file,
                    )
                    .map_err(pod_preset::ToneError::format);
                    if browser.report(result, log.clone()).is_some() {
                        if browser.library.as_bytes() == library.as_bytes() {
                            browser.source = Some(path);
                            browser.library.note_saved();
                            browser.saved_and_closed = close;
                        }
                    } else if close {
                        browser.status =
                            variax_workbench::document::ask_save_write_error(&browser.status);
                        services.close_save(Disposition::Failed);
                        services.close = crate::editor::tabs::CloseResult::Cancelled;
                    }
                }
            },
        );
    }
}
