use super::*;

impl VariaxEditor {
    pub(in crate::editor) fn show_librarian(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        enabled: bool,
    ) {
        if std::mem::take(&mut self.librarian.browsers.focus_editor) {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        }
        if !self.librarian_visible && self.librarian.browsers.documents.is_empty() {
            return;
        }
        let available = enabled && !self.is_reading() && !self.blocking_prompt();
        #[cfg(feature = "usb")]
        let available = available && !self.live_edit.selecting();
        if self.librarian_visible {
            self.initialize_library_directory();
            let focus = std::mem::take(&mut self.librarian_focus);
            let mut open = true;
            let viewport = egui::ViewportId(egui::Id::new(("variax-tone-locker", services.tab)));
            show_library_window(
                ctx,
                viewport,
                "Variax Tone Locker",
                [650.0, 520.0],
                focus,
                &mut open,
                |ui| {
                    crate::editor::shell::librarian_window_controls(ui, "variax");
                    ui.add_enabled_ui(available, |ui| {
                        self.library_file_commands(ui, services);
                        ui.columns(2, |columns| {
                            if let Some(id) = self.librarian.browsers.attached {
                                self.browser_controls(&mut columns[0], id, services);
                            } else {
                                self.library_files(&mut columns[0]);
                            }
                            self.library_main_tree(&mut columns[1], services);
                        });
                    });
                },
            );
            if !open {
                self.librarian_visible = false;
                diagnostics::command_result(Command::CloseLibrarian, Disposition::Applied);
            }
        }
        let detached: Vec<_> = self
            .librarian
            .browsers
            .documents
            .keys()
            .copied()
            .filter(|id| Some(*id) != self.librarian.browsers.attached)
            .collect();
        for id in detached {
            let browser = &mut self
                .librarian
                .browsers
                .documents
                .get_mut(&id)
                .expect("open browser");
            let focus = std::mem::take(&mut browser.focus);
            let mut open = true;
            let title = self.browser_title(id);
            let viewport =
                egui::ViewportId(egui::Id::new(("variax-file-browser", services.tab, id)));
            show_library_window(
                ctx,
                viewport,
                &title,
                [440.0, 530.0],
                focus,
                &mut open,
                |ui| {
                    ui.add_enabled_ui(available, |ui| self.browser_controls(ui, id, services));
                },
            );
            if !open && available {
                self.close_library_browser(id);
            }
        }
    }

    fn library_file_commands(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        ui.horizontal(|ui| {
            if library_button(ui, "Open…", Command::OpenLibraryBrowser, true).is_some() {
                diagnostics::request_picker(
                    services,
                    ui.ctx(),
                    PickRequest::OpenWorkbenchFile(
                        self.librarian
                            .browsers
                            .directory
                            .as_ref()
                            .map(|directory| directory.current().to_owned()),
                    ),
                    Command::OpenLibraryBrowser,
                    |editor, path, _| {
                        let Some(path) = path else {
                            return Disposition::Cancelled;
                        };
                        editor.open_library_file(&path, true, diagnostics::begin())
                    },
                );
            }
            for (label, fixed) in [("New Bundle", true), ("New Collection", false)] {
                if let Some(trace) = library_button(ui, label, Command::NewLibraryBrowser, true) {
                    let bundle = if fixed {
                        BundleFile::new_default_bundle()
                    } else {
                        BundleFile::new_collection()
                    };
                    match bundle
                        .and_then(|bundle| EditorDocument::from_bundle(bundle, PathBuf::new()))
                    {
                        Ok(document) => {
                            self.add_library_browser(document, None);
                            self.library_result(&trace, Command::NewLibraryBrowser, Ok(()));
                        }
                        Err(error) => {
                            self.library_result(&trace, Command::NewLibraryBrowser, Err(error))
                        }
                    }
                    return;
                }
            }
        });
    }

    fn library_files(&mut self, ui: &mut egui::Ui) {
        let state = &mut self.librarian.browsers;
        let Some(directory) = &mut state.directory else {
            return;
        };
        ui.label(directory.current().display().to_string());
        let mut open_file = None;
        ui.add_enabled_ui(state.delete_files.is_none(), |ui| {
            ui.horizontal(|ui| {
                for (label, path) in [
                    ("Home", None),
                    ("Up", directory.current().parent().map(Path::to_owned)),
                ] {
                    if label == "Up" && path.is_none() {
                        continue;
                    }
                    if let Some(trace) =
                        library_button(ui, label, Command::BrowseLibraryDirectory, true)
                    {
                        let result = if let Some(path) = path {
                            directory.go_to(path)
                        } else {
                            directory.go_home()
                        };
                        state.file_selection = Selection::default();
                        self.error = file_result(&trace, Command::BrowseLibraryDirectory, result);
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.text_edit_singleline(&mut state.folder_name)
                    .on_hover_text("Name for a folder or file");
                if let Some(trace) =
                    library_button(ui, "New Folder", Command::AddCollectionFolder, true)
                {
                    let result = directory.create_folder(state.folder_name.trim());
                    state.folder_name.clear();
                    self.error = file_result(&trace, Command::AddCollectionFolder, result);
                }
                if let Some(path) = state.file_selection.single()
                    && let Some(trace) = library_button(
                        ui,
                        "Rename",
                        Command::RenameLibraryFile,
                        !state.folder_name.trim().is_empty(),
                    )
                {
                    let result = if self.source_path.as_ref() == Some(path)
                        || state
                            .documents
                            .values()
                            .any(|browser| browser.path.as_ref() == Some(path))
                    {
                        Err("Close the open file before renaming it.".into())
                    } else {
                        directory.rename(path, state.folder_name.trim())
                    };
                    let result = result.map(|destination| {
                        state.file_selection = Selection {
                            rows: BTreeSet::from([destination.clone()]),
                            anchor: Some(destination),
                        };
                        state.folder_name.clear();
                    });
                    self.error = file_result(&trace, Command::RenameLibraryFile, result);
                }
            });
            match directory.entries() {
                Ok(entries) => {
                    let order: Vec<_> = entries.iter().map(|entry| entry.path.clone()).collect();
                    state
                        .file_selection
                        .rows
                        .retain(|path| order.contains(path));
                    egui::ScrollArea::vertical()
                        .id_salt("variax-library-files")
                        .max_height(320.0)
                        .show(ui, |ui| {
                            for entry in entries {
                                let label = entry
                                    .path
                                    .file_name()
                                    .expect("library entry")
                                    .to_string_lossy();
                                let row = ui.selectable_label(
                                    state.file_selection.rows.contains(&entry.path),
                                    if entry.directory {
                                        format!("{label}/")
                                    } else {
                                        label.into_owned()
                                    },
                                );
                                if let Some(input) = button_input(&row) {
                                    state.file_selection.click(
                                        entry.path.clone(),
                                        &order,
                                        ui.input(|i| i.modifiers),
                                    );
                                    let trace = diagnostics::action(
                                        EditorAction::Command {
                                            command: Command::BrowseLibraryDirectory,
                                            input,
                                        },
                                        Disposition::Applied,
                                    );
                                    if state.file_selection.single().is_some()
                                        && (row.double_clicked()
                                            || input == diagnostics::WidgetInput::Keyboard)
                                    {
                                        open_file = Some((
                                            entry.path,
                                            self.double_click_opens_editor
                                                || input == diagnostics::WidgetInput::Keyboard,
                                            trace,
                                        ));
                                    }
                                }
                            }
                        });
                }
                Err(error) => {
                    ui.label(error);
                }
            }
            ui.horizontal(|ui| {
                if let Some(path) = state.file_selection.single() {
                    for (label, focus, command) in [
                        ("Edit", true, Command::EditLibraryModel),
                        ("Preview", false, Command::PreviewLibraryModel),
                    ] {
                        if let Some(trace) =
                            library_button(ui, label, command, focus || !path.is_dir())
                        {
                            open_file = Some((path.clone(), focus, trace));
                        }
                    }
                }
                if !state.file_selection.rows.is_empty()
                    && library_button(ui, "Delete…", Command::DeleteLibraryFile, true).is_some()
                {
                    state.delete_files =
                        Some((state.file_selection.rows.iter().cloned().collect(), false));
                }
            });
        });
        if let Some((paths, folders_confirmed)) = state.delete_files.clone() {
            ui.label(if folders_confirmed {
                "Move these folders and all their contents to the Trash?"
            } else {
                "Move the selected items to the Trash?"
            });
            ui.horizontal(|ui| {
                if diagnostics::decision(
                    &ui.button("Cancel"),
                    Dialog::CollectionEdit,
                    Decision::Cancel,
                ) {
                    state.delete_files = None;
                } else if diagnostics::decision(
                    &ui.button("Yes"),
                    Dialog::CollectionEdit,
                    Decision::Confirm,
                ) {
                    if !folders_confirmed && paths.iter().any(|path| path.is_dir()) {
                        state.delete_files = Some((paths, true));
                        return;
                    }
                    let open = |path: &PathBuf| {
                        std::iter::once(&self.source_path)
                            .chain(state.documents.values().map(|browser| &browser.path))
                            .flatten()
                            .any(|source| source.starts_with(path))
                    };
                    let result = if paths.iter().any(open) {
                        Err("Close the open files before moving them to the Trash.".into())
                    } else {
                        directory.delete(&paths)
                    };
                    self.error =
                        file_result(&diagnostics::begin(), Command::DeleteLibraryFile, result);
                    state.delete_files = None;
                    state.file_selection = Selection::default();
                }
            });
        }
        if let Some((path, focus, trace)) = open_file {
            if path.is_dir() {
                let result = directory.go_to(path);
                state.file_selection = Selection::default();
                self.library_result(&trace, Command::BrowseLibraryDirectory, result);
            } else {
                self.open_library_file(&path, focus, trace);
            }
        }
        if let Some(error) = &self.error {
            ui.label(error);
        }
    }

    fn library_main_tree(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        let parked = self.librarian.browsers.editing.is_some()
            || self
                .document
                .as_ref()
                .is_some_and(|doc| doc.bundle().is_none());
        let document = if parked {
            self.parked_library
                .as_ref()
                .map(|library| &library.document)
        } else {
            self.document.as_ref()
        };
        let Some(bundle) = document.and_then(EditorDocument::bundle) else {
            return;
        };
        let mut action = library_tree(
            ui,
            bundle,
            &mut self.librarian.browsers.main_selection,
            services.tab,
            None,
            self.double_click_opens_editor,
        );
        if let Some(row) = self.librarian.browsers.main_selection.single().copied()
            && row.slot.is_some()
        {
            ui.horizontal(|ui| {
                if let Some(load) = model_load_buttons(ui, row) {
                    action = Some(load);
                }
            });
        }
        match action {
            Some(BrowserAction::Load(row, focus, input, trace)) => {
                self.request_browser_load(BrowserLoad {
                    source: LoadSource::Main(row, input),
                    focus,
                    trace,
                });
            }
            Some(BrowserAction::Drop(source, target, copy, trace)) => {
                self.drop_browser_rows(None, source, target, copy, &trace);
            }
            _ => {}
        }
    }

    fn browser_controls(
        &mut self,
        ui: &mut egui::Ui,
        id: BrowserId,
        services: &mut EditorServices<'_>,
    ) {
        ui.strong(self.browser_title(id));
        let active = self.librarian.browsers.editing == Some(id);
        let browser = self
            .librarian
            .browsers
            .documents
            .get_mut(&id)
            .expect("open browser");
        let document = if active {
            self.document.as_ref().expect("active browser document")
        } else {
            browser.document.as_ref().expect("open browser document")
        };
        let bundle = document.bundle().expect("bundle browser");
        let mut action = ui
            .add_enabled_ui(!browser.close && browser.pending.is_none(), |ui| {
                let mut action = library_tree(
                    ui,
                    bundle,
                    &mut browser.selection,
                    services.tab,
                    Some(id),
                    self.double_click_opens_editor,
                );
                let single = browser.selection.single().copied();
                ui.horizontal(|ui| {
                    if let Some(row) = single.filter(|row| row.slot.is_some())
                        && let Some(load) = model_load_buttons(ui, row)
                    {
                        action = Some(load);
                    }
                    if let Some(trace) = library_button(
                        ui,
                        "Save",
                        Command::SaveLibraryBrowser,
                        document.is_dirty() || browser.path.is_none(),
                    ) {
                        action = Some(BrowserAction::Save {
                            as_copy: false,
                            trace,
                        });
                    }
                    if let Some(trace) =
                        library_button(ui, "Save As…", Command::SaveLibraryBrowserAs, true)
                    {
                        action = Some(BrowserAction::Save {
                            as_copy: true,
                            trace,
                        });
                    }
                });
                ui.horizontal(|ui| {
                    if (bundle.fixed || bundle.banks().iter().any(|bank| bank.fixed))
                        && let Some(trace) = library_button(
                            ui,
                            "Convert to Collection…",
                            Command::ConvertLibrary,
                            true,
                        )
                    {
                        action = Some(BrowserAction::Decision(BrowserDecision::Unlock, trace));
                    }
                    if !bundle.fixed {
                        if let Some(trace) =
                            library_button(ui, "New Folder", Command::AddCollectionFolder, true)
                        {
                            action = Some(BrowserAction::AddFolder(trace));
                        }
                        if let Some(trace) = library_button(
                            ui,
                            "Delete…",
                            Command::DeleteCollectionItem,
                            !browser.selection.rows.is_empty()
                                && browser
                                    .selection
                                    .rows
                                    .iter()
                                    .all(|row| !bundle.banks()[row.bank].fixed),
                        ) {
                            action = Some(BrowserAction::Decision(BrowserDecision::Delete, trace));
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut browser.name)
                        .on_hover_text("Name for a new folder or selected item");
                    if let Some(row) = single
                        && let Some(trace) = library_button(
                            ui,
                            "Rename",
                            Command::RenameLibraryRow,
                            !browser.name.trim().is_empty(),
                        )
                    {
                        action = Some(BrowserAction::Rename(row, trace));
                    }
                });
                ui.horizontal(|ui| {
                    if self.librarian.browsers.attached == Some(id)
                        && let Some(trace) = library_button(
                            ui,
                            "Move To Window",
                            Command::DetachLibraryBrowser,
                            true,
                        )
                    {
                        action = Some(BrowserAction::Detach(trace));
                    }
                    if library_button(ui, "Close", Command::CloseLibraryBrowser, true).is_some() {
                        action = Some(BrowserAction::Close);
                    }
                });
                action
            })
            .inner;
        if let Some(decision) = browser.pending {
            ui.label(match decision {
                BrowserDecision::Unlock => "Convert this bundle to a collection? It can no longer be sent as a device bundle.",
                BrowserDecision::Delete => "Delete the selected items?",
            });
            ui.horizontal(|ui| {
                if diagnostics::decision(
                    &ui.button("Cancel"),
                    Dialog::CollectionEdit,
                    Decision::Cancel,
                ) {
                    browser.pending = None;
                }
                if diagnostics::decision(
                    &ui.button("Yes"),
                    Dialog::CollectionEdit,
                    Decision::Confirm,
                ) {
                    action = Some(BrowserAction::Decision(decision, diagnostics::begin()));
                }
            });
        }
        if browser.close {
            ui.label("Save changes to this library before closing?");
            ui.horizontal(|ui| {
                for (label, decision) in [
                    ("Save", Decision::Save),
                    ("Discard", Decision::Discard),
                    ("Cancel", Decision::Cancel),
                ] {
                    if let Some(input) = button_input(&ui.button(label)) {
                        action = Some(BrowserAction::Resolve(decision, input));
                    }
                }
            });
        }
        if let Some(action) = action {
            self.apply_browser_action(ui.ctx(), services, id, action);
        }
        if let Some(error) = &self.error {
            ui.label(error);
        }
    }

    pub(in crate::editor) fn browser_quit_prompt(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
    ) -> bool {
        let item = |id| egui::Id::new(("variax-browser-quit", id));
        let Some(id) = self
            .librarian
            .browsers
            .documents
            .keys()
            .copied()
            .find(|id| {
                !services.discard_approved(item(*id)) && self.browser_document(*id).is_dirty()
            })
        else {
            return self.parked_library_quit_prompt(ui, services);
        };
        ui.label(format!("Save changes to {}?", self.browser_title(id)));
        let buttons = variax_workbench::ui::chrome::close_buttons(ui, None);
        if diagnostics::decision(&buttons.save, Dialog::LibraryClose, Decision::Save) {
            self.save_library_browser(ui.ctx(), services, id, false, false, &diagnostics::begin());
        }
        if diagnostics::decision(&buttons.discard, Dialog::LibraryClose, Decision::Discard) {
            services
                .defer_discard::<Self>(item(id), move |editor| editor.remove_library_browser(id));
        }
        if diagnostics::decision(
            &buttons.keep_editing,
            Dialog::LibraryClose,
            Decision::Cancel,
        ) {
            services.close = CloseResult::Cancelled;
        }
        true
    }
    fn parked_library_quit_prompt(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
    ) -> bool {
        let key = egui::Id::new("variax-parked-library-quit");
        if services.discard_approved(key) {
            return false;
        }
        let Some(parked) = self
            .parked_library
            .as_mut()
            .filter(|parked| !parked.document.pending_changes().is_empty())
        else {
            return false;
        };
        ui.label("Save the changes to the library before closing?");
        if let Some(error) = &self.error {
            ui.label(error);
        }
        let buttons = variax_workbench::ui::chrome::close_buttons(ui, None);
        if diagnostics::decision(&buttons.save, Dialog::LibraryClose, Decision::Save) {
            if let Some(path) = &parked.path {
                let result = parked.document.save_open_file(path);
                self.error =
                    file_result(&diagnostics::begin(), Command::SaveLibraryBrowser, result);
            } else {
                let extension = parked.document.extension();
                diagnostics::request_picker(
                    services,
                    ui.ctx(),
                    PickRequest::SaveWorkbenchFile {
                        name: format!("Variax Library.{extension}"),
                        extension: extension.into(),
                    }
                    .editor_save(true),
                    Command::SaveLibraryBrowserAs,
                    |editor, path, services| {
                        let Some(path) = path else {
                            return Disposition::Cancelled;
                        };
                        let Some(parked) = editor.parked_library.as_mut() else {
                            return Disposition::Cancelled;
                        };
                        let result = parked
                            .document
                            .save_as_with_replace(&path, services.replace_selected_file);
                        if result.is_ok() {
                            parked.path = Some(parked.document.source.clone());
                        }
                        let outcome = diagnostics::applied_or_failed(result.is_ok());
                        editor.error = result.err();
                        outcome
                    },
                );
            }
        }
        if diagnostics::decision(&buttons.discard, Dialog::LibraryClose, Decision::Discard) {
            services.defer_discard::<Self>(key, |editor| {
                editor.parked_library = None;
            });
        }
        if diagnostics::decision(
            &buttons.keep_editing,
            Dialog::LibraryClose,
            Decision::Cancel,
        ) {
            services.close = CloseResult::Cancelled;
        }
        true
    }
}

fn file_result(trace: &Operation, command: Command, result: Result<(), String>) -> Option<String> {
    trace.variax_editor(
        EditorAction::CommandResult { command },
        diagnostics::applied_or_failed(result.is_ok()),
    );
    result.err()
}

fn show_library_window(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    title: &str,
    size: [f32; 2],
    focus: bool,
    open: &mut bool,
    mut content: impl FnMut(&mut egui::Ui),
) {
    ctx.show_viewport_immediate(
        viewport,
        egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(size),
        |ctx, class| {
            if class == egui::ViewportClass::Embedded {
                let window = egui::Window::new(title)
                    .id(viewport.0)
                    .open(open)
                    .show(ctx, &mut content);
                if focus && let Some(window) = window {
                    ctx.move_to_top(window.response.layer_id);
                }
            } else {
                if ctx.input(|input| input.viewport().close_requested()) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    *open = false;
                }
                if focus {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                egui::CentralPanel::default().show(ctx, &mut content);
            }
        },
    );
}

fn library_button(
    ui: &mut egui::Ui,
    label: &str,
    command: Command,
    available: bool,
) -> Option<Operation> {
    diagnostics::command_button(
        &ui.add_enabled(available, egui::Button::new(label)),
        command,
    )
}

fn model_load_buttons(ui: &mut egui::Ui, row: LibraryRow) -> Option<BrowserAction> {
    let mut action = None;
    for (label, focus, command) in [
        ("Edit", true, Command::EditLibraryModel),
        ("Preview", false, Command::PreviewLibraryModel),
    ] {
        let response = ui.button(label);
        if let Some(trace) = diagnostics::command_button(&response, command) {
            action = Some(BrowserAction::Load(
                row,
                focus,
                diagnostics::input(&response),
                trace,
            ));
        }
    }
    action
}

fn library_tree(
    ui: &mut egui::Ui,
    bundle: &BundleFile,
    selection: &mut Selection<LibraryRow>,
    tab: u64,
    browser: Option<BrowserId>,
    double_click_opens_editor: bool,
) -> Option<BrowserAction> {
    let rows: Vec<_> = bundle
        .banks()
        .iter()
        .enumerate()
        .flat_map(|(bank, entry)| {
            std::iter::once(LibraryRow { bank, slot: None }).chain((0..entry.presets().len()).map(
                move |slot| LibraryRow {
                    bank,
                    slot: Some(slot),
                },
            ))
        })
        .collect();
    selection.rows.retain(|row| rows.binary_search(row).is_ok());
    let mut clicks = crate::editor::shell::LibrarianClicks::new(
        ui.ctx(),
        ui.id().with(("library-click", browser)),
    );
    let mut action = None;
    egui::ScrollArea::vertical()
        .id_salt(("library-rows", browser))
        .max_height(300.0)
        .show(ui, |ui| {
            for &row in &rows {
                let bank = &bundle.banks()[row.bank];
                let selected = selection.rows.contains(&row);
                let label = if let Some(slot) = row.slot {
                    format!("    {} · {}", slot + 1, bank.presets()[slot].name())
                } else {
                    bank.name.clone()
                };
                let payload = DragGroup {
                    tab,
                    browser,
                    rows: if selected {
                        selection.rows.iter().copied().collect()
                    } else {
                        vec![row]
                    },
                };
                let response = ui.add(
                    egui::Button::selectable(selected, label).sense(egui::Sense::click_and_drag()),
                );
                response.dnd_set_drag_payload(payload);
                if browser.is_some()
                    && !bundle.fixed
                    && response.has_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Delete))
                    && !selection.rows.is_empty()
                    && selection
                        .rows
                        .iter()
                        .all(|row| !bundle.banks()[row.bank].fixed)
                {
                    let trace = diagnostics::action(
                        EditorAction::Command {
                            command: Command::DeleteCollectionItem,
                            input: diagnostics::WidgetInput::Keyboard,
                        },
                        Disposition::Accepted,
                    );
                    action = Some(BrowserAction::Decision(BrowserDecision::Delete, trace));
                }
                if let Some(input) = button_input(&response) {
                    selection.click(row, &rows, ui.input(|input| input.modifiers));
                    let trace = if let Some(slot) = row.slot {
                        diagnostics::action(
                            EditorAction::SlotCommand {
                                command: Command::SelectLibrarianModel,
                                position: (row.bank, slot).into(),
                                previous: None,
                                input,
                            },
                            Disposition::Applied,
                        )
                    } else {
                        diagnostics::action(
                            EditorAction::Command {
                                command: Command::SelectCollectionFolder,
                                input,
                            },
                            Disposition::Applied,
                        )
                    };
                    if row.slot.is_some()
                        && (clicks
                            .double_click(&response, (row.bank, row.slot.expect("model row")))
                            || input == diagnostics::WidgetInput::Keyboard)
                    {
                        action = Some(BrowserAction::Load(
                            row,
                            if input == diagnostics::WidgetInput::Keyboard {
                                !ui.input(|keys| keys.key_pressed(egui::Key::Space))
                            } else {
                                double_click_opens_editor
                            },
                            input,
                            trace,
                        ));
                    }
                }
                if let Some(source) = response.dnd_release_payload::<DragGroup>()
                    && source.tab == tab
                    && let Some(pointer) = ui.input(|input| input.pointer.interact_pos())
                {
                    let fraction = (pointer.y - response.rect.top()) / response.rect.height();
                    let target = if fraction < 0.25 {
                        LibraryDrop::Before(row)
                    } else if fraction > 0.75 {
                        LibraryDrop::After(row)
                    } else {
                        LibraryDrop::On(row)
                    };
                    let copy = ui.input(|input| input.modifiers.ctrl);
                    let trace = diagnostics::action(
                        EditorAction::Command {
                            command: Command::DropLibraryRows,
                            input: diagnostics::WidgetInput::Pointer,
                        },
                        Disposition::Accepted,
                    );
                    action = Some(BrowserAction::Drop((*source).clone(), target, copy, trace));
                }
            }
        });
    clicks.finish(ui.ctx());
    action
}
