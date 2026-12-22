use super::super::{
    CloseResult, EditorDocument, EditorServices, FamilyTab, GuitarPending, OpenDestination,
    ParkedLibrary, PickRequest, VariaxEditor,
};
use super::{
    button_input,
    diagnostics::{self, Command, Decision, Dialog, Disposition, EditorAction, Operation},
    egui,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use variax_workbench::{
    bundle::{BundleFile, LibraryDrop, LibraryRow},
    document::{CollectionEdit, LibraryDirectory},
};

#[cfg(feature = "usb")]
use variax_workbench::variax_live_buffer::{LibrarianRestoreState, librarian_restore_target};

mod ui;

type BrowserId = u64;

struct Selection<T> {
    rows: BTreeSet<T>,
    anchor: Option<T>,
}

impl<T> Default for Selection<T> {
    fn default() -> Self {
        Self {
            rows: BTreeSet::new(),
            anchor: None,
        }
    }
}

impl<T: Ord + Clone> Selection<T> {
    fn single(&self) -> Option<&T> {
        (self.rows.len() == 1).then(|| self.rows.first().expect("one selected row"))
    }

    fn click(&mut self, row: T, rows: &[T], modifiers: egui::Modifiers) {
        if modifiers.shift
            && let Some(anchor) = &self.anchor
            && let Some(first) = rows.iter().position(|row| row == anchor)
            && let Some(last) = rows.iter().position(|candidate| candidate == &row)
        {
            self.rows = rows[first.min(last)..=first.max(last)]
                .iter()
                .cloned()
                .collect();
            return;
        }
        if !modifiers.command {
            self.rows.clear();
        }
        if !self.rows.insert(row.clone()) {
            self.rows.remove(&row);
        }
        self.anchor = Some(row);
    }
}

struct Browser {
    // The editor holds this document while editing one of its models.
    document: Option<EditorDocument>,
    selection: Selection<LibraryRow>,
    path: Option<PathBuf>,
    converted_from: Option<PathBuf>,
    name: String,
    close: bool,
    focus: bool,
    pending: Option<BrowserDecision>,
}

#[derive(Clone, Copy)]
enum BrowserDecision {
    Unlock,
    Delete,
}

#[derive(Clone)]
struct DragGroup {
    tab: u64,
    browser: Option<BrowserId>,
    rows: Vec<LibraryRow>,
}

pub(super) struct BrowserLoad {
    source: LoadSource,
    focus: bool,
    trace: Operation,
}

enum LoadSource {
    File(Box<EditorDocument>),
    Browser(BrowserId, LibraryRow),
    Main(LibraryRow, diagnostics::WidgetInput),
}

enum BrowserAction {
    Load(LibraryRow, bool, diagnostics::WidgetInput, Operation),
    Drop(DragGroup, LibraryDrop, bool, Operation),
    Detach(Operation),
    AddFolder(Operation),
    Rename(LibraryRow, Operation),
    Decision(BrowserDecision, Operation),
    Save { as_copy: bool, trace: Operation },
    Close,
    Resolve(Decision, diagnostics::WidgetInput),
}

#[derive(Default)]
pub(super) struct Browsers {
    directory: Option<LibraryDirectory>,
    file_selection: Selection<PathBuf>,
    delete_files: Option<(Vec<PathBuf>, bool)>,
    folder_name: String,
    main_selection: Selection<LibraryRow>,
    documents: BTreeMap<BrowserId, Browser>,
    attached: Option<BrowserId>,
    editing: Option<BrowserId>,
    next_id: BrowserId,
    load: Option<BrowserLoad>,
    focus_editor: bool,
}

impl Browsers {
    pub(super) fn reset_selection(&mut self) {
        self.main_selection = Selection::default();
    }
}

impl VariaxEditor {
    pub(in crate::editor) fn update_library_home(&mut self, home: PathBuf) {
        if let Some(directory) = &mut self.librarian.browsers.directory {
            directory.set_home(home);
        }
    }

    fn initialize_library_directory(&mut self) {
        if self.librarian.browsers.directory.is_some() {
            return;
        }
        use variax_workbench::variax_preferences::{EditorFamily, load, settings_path};
        let settings = self
            .preferences_path
            .as_deref()
            .and_then(|path| load(&settings_path(path)).ok())
            .unwrap_or_default();
        let home = EditorFamily::Variax.library_home(&settings);
        let location = self
            .source_path
            .as_deref()
            .and_then(Path::parent)
            .filter(|path| path.is_dir())
            .map(Path::to_owned)
            .or_else(|| home.clone().filter(|path| path.is_dir()))
            .or_else(|| std::env::current_dir().ok());
        if let Some(location) = location {
            let mut directory = LibraryDirectory::new(home.unwrap_or_else(|| location.clone()));
            let _ = directory.go_to(location);
            self.librarian.browsers.directory = Some(directory);
        }
    }

    fn browser_title(&self, id: BrowserId) -> String {
        let browser = &self.librarian.browsers.documents[&id];
        browser
            .path
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| {
                if self.browser_document(id).extension() == "l6c" {
                    "New Collection".into()
                } else {
                    "New Bundle".into()
                }
            })
    }

    fn browser_document(&self, id: BrowserId) -> &EditorDocument {
        if self.librarian.browsers.editing == Some(id) {
            self.document.as_ref().expect("active browser document")
        } else {
            self.librarian.browsers.documents[&id]
                .document
                .as_ref()
                .expect("open browser document")
        }
    }

    fn browser_document_mut(&mut self, id: BrowserId) -> &mut EditorDocument {
        if self.librarian.browsers.editing == Some(id) {
            self.document.as_mut().expect("active browser document")
        } else {
            self.librarian
                .browsers
                .documents
                .get_mut(&id)
                .and_then(|browser| browser.document.as_mut())
                .expect("open browser document")
        }
    }

    fn add_library_browser(&mut self, document: EditorDocument, path: Option<PathBuf>) {
        if let Some(path) = &path
            && let Some((_, browser)) = self
                .librarian
                .browsers
                .documents
                .iter_mut()
                .find(|(_, browser)| browser.path.as_ref() == Some(path))
        {
            browser.focus = true;
            return;
        }
        self.librarian.browsers.next_id += 1;
        let id = self.librarian.browsers.next_id;
        if self.librarian.browsers.attached.is_none() {
            self.librarian.browsers.attached = Some(id);
        }
        self.librarian.browsers.documents.insert(
            id,
            Browser {
                document: Some(document),
                selection: Selection::default(),
                path,
                converted_from: None,
                name: String::new(),
                close: false,
                focus: true,
                pending: None,
            },
        );
    }

    pub(in crate::editor) fn park_browser_editor(&mut self) {
        if let Some(id) = self.librarian.browsers.editing.take()
            && let Some(browser) = self.librarian.browsers.documents.get_mut(&id)
        {
            browser.document = self.document.take();
            browser.path = self.source_path.take();
        }
    }

    pub(in crate::editor) fn open_library_file(
        &mut self,
        path: &Path,
        focus: bool,
        trace: Operation,
    ) -> Disposition {
        self.error = None;
        if let (Ok(path), Some(source)) = (path.canonicalize(), self.source_path.as_ref())
            && source == &path
            && self
                .document
                .as_ref()
                .is_some_and(|doc| doc.bundle().is_none())
        {
            self.librarian.browsers.focus_editor |= focus;
            BrowserLoad::record_command(&trace, focus, Disposition::NoOp);
            return Disposition::NoOp;
        }
        let result = path
            .canonicalize()
            .map_err(|error| error.to_string())
            .and_then(|path| EditorDocument::open(&path).map(|doc| (path, doc)));
        match result {
            Ok((path, document)) if document.bundle().is_some() => {
                self.add_library_browser(document, Some(path));
                self.library_result(&trace, Command::OpenLibraryBrowser, Ok(()));
                Disposition::Applied
            }
            Ok((_, document)) => self.request_browser_load(BrowserLoad {
                source: LoadSource::File(Box::new(document)),
                focus,
                trace,
            }),
            Err(error) => {
                self.library_result(&trace, Command::OpenLibraryBrowser, Err(error));
                Disposition::Failed
            }
        }
    }

    fn apply_browser_action(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        id: BrowserId,
        action: BrowserAction,
    ) {
        match action {
            BrowserAction::Load(row, focus, _, trace) => {
                self.request_browser_load(BrowserLoad {
                    source: LoadSource::Browser(id, row),
                    focus,
                    trace,
                });
            }
            BrowserAction::Drop(source, target, copy, trace) => {
                self.drop_browser_rows(Some(id), source, target, copy, &trace)
            }
            BrowserAction::Detach(trace) => {
                self.librarian.browsers.attached = None;
                self.librarian
                    .browsers
                    .documents
                    .get_mut(&id)
                    .expect("open browser")
                    .focus = true;
                self.library_result(&trace, Command::DetachLibraryBrowser, Ok(()));
            }
            BrowserAction::Save { as_copy, trace } => {
                self.save_library_browser(ctx, services, id, as_copy, false, &trace)
            }
            BrowserAction::Close => self.close_library_browser(id),
            BrowserAction::Resolve(decision, input) => {
                diagnostics::action(
                    EditorAction::Decision {
                        dialog: Dialog::LibraryClose,
                        decision,
                        input,
                    },
                    if matches!(decision, Decision::Cancel) {
                        Disposition::Cancelled
                    } else {
                        Disposition::Accepted
                    },
                );
                match decision {
                    Decision::Save => self.save_library_browser(
                        ctx,
                        services,
                        id,
                        false,
                        true,
                        &diagnostics::begin(),
                    ),
                    Decision::Discard => self.remove_library_browser(id),
                    _ => {
                        self.librarian
                            .browsers
                            .documents
                            .get_mut(&id)
                            .expect("open browser")
                            .close = false
                    }
                }
            }
            BrowserAction::AddFolder(trace) => {
                let name = std::mem::take(
                    &mut self
                        .librarian
                        .browsers
                        .documents
                        .get_mut(&id)
                        .expect("open browser")
                        .name,
                );
                let name = if name.trim().is_empty() {
                    "New Folder"
                } else {
                    name.trim()
                };
                let result = self
                    .browser_document_mut(id)
                    .edit_collection(CollectionEdit::AddFolder(name));
                self.library_result(&trace, Command::AddCollectionFolder, result);
            }
            BrowserAction::Rename(row, trace) => {
                let name = std::mem::take(
                    &mut self
                        .librarian
                        .browsers
                        .documents
                        .get_mut(&id)
                        .expect("open browser")
                        .name,
                );
                let result = self
                    .browser_document_mut(id)
                    .rename_library_row(row, name.trim());
                self.library_result(&trace, Command::RenameLibraryRow, result);
            }
            BrowserAction::Decision(decision, trace) => {
                let browser = self
                    .librarian
                    .browsers
                    .documents
                    .get_mut(&id)
                    .expect("open browser");
                if browser.pending.take().is_none() {
                    browser.pending = Some(decision);
                    return;
                }
                let (command, result) = match decision {
                    BrowserDecision::Unlock => {
                        let result = self.browser_document_mut(id).unlock_library();
                        if result.is_ok() {
                            let browser = self
                                .librarian
                                .browsers
                                .documents
                                .get_mut(&id)
                                .expect("open browser");
                            browser.converted_from = browser.path.take();
                            if self.librarian.browsers.editing == Some(id) {
                                self.source_path = None;
                            }
                        }
                        (Command::ConvertLibrary, result)
                    }
                    BrowserDecision::Delete => {
                        let rows: Vec<_> = browser.selection.rows.iter().copied().collect();
                        browser.selection = Selection::default();
                        (
                            Command::DeleteCollectionItem,
                            self.browser_document_mut(id).delete_library_rows(&rows),
                        )
                    }
                };
                self.library_result(&trace, command, result);
            }
        }
    }

    fn drop_browser_rows(
        &mut self,
        destination: Option<BrowserId>,
        source: DragGroup,
        target: LibraryDrop,
        copy: bool,
        trace: &Operation,
    ) {
        if source
            .browser
            .is_some_and(|id| !self.librarian.browsers.documents.contains_key(&id))
        {
            self.library_result(
                trace,
                Command::DropLibraryRows,
                Err("The source browser closed during the drag.".into()),
            );
            return;
        }
        let main_parked = self.librarian.browsers.editing.is_some()
            || self
                .document
                .as_ref()
                .is_some_and(|doc| doc.bundle().is_none());
        let origin = if source.browser == destination {
            None
        } else if let Some(id) = source.browser {
            Some(self.browser_document(id))
        } else if main_parked {
            self.parked_library
                .as_ref()
                .map(|library| &library.document)
        } else {
            self.document.as_ref()
        };
        let origin = origin.and_then(EditorDocument::bundle).cloned();
        if source.browser != destination && origin.is_none() {
            self.library_result(
                trace,
                Command::DropLibraryRows,
                Err("The source library is no longer open.".into()),
            );
            return;
        }
        let result = if let Some(id) = destination {
            self.librarian
                .browsers
                .documents
                .get_mut(&id)
                .expect("open browser")
                .selection = Selection::default();
            self.browser_document_mut(id).drop_library_rows(
                origin.as_ref(),
                &source.rows,
                target,
                copy,
            )
        } else {
            self.librarian.browsers.main_selection = Selection::default();
            let document = if main_parked {
                self.parked_library
                    .as_mut()
                    .map(|library| &mut library.document)
            } else {
                self.document.as_mut()
            };
            document
                .ok_or("Open a device or file library first.".to_owned())
                .and_then(|doc| doc.drop_library_rows(origin.as_ref(), &source.rows, target, copy))
        };
        if result.is_ok()
            && ((destination.is_none() && !main_parked)
                || (destination.is_some() && destination == self.librarian.browsers.editing))
        {
            self.export_selection.clear();
            self.clear_text_drafts();
            #[cfg(feature = "usb")]
            self.live_paste_completed();
        }
        self.library_result(trace, Command::DropLibraryRows, result);
    }

    fn save_library_browser(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        id: BrowserId,
        as_copy: bool,
        close: bool,
        trace: &Operation,
    ) {
        let browser = &self.librarian.browsers.documents[&id];
        if !as_copy && let Some(path) = browser.path.clone() {
            let result = self.browser_document_mut(id).save_open_file(&path);
            let saved = result.is_ok();
            self.library_result(trace, Command::SaveLibraryBrowser, result);
            if saved && close {
                self.remove_library_browser(id);
            }
            return;
        }
        if !as_copy && let Some(source) = browser.converted_from.clone() {
            let result = self.save_converted_browser(id, &source);
            let saved = result.is_ok();
            self.library_result(trace, Command::SaveLibraryBrowser, result);
            if saved && close {
                self.remove_library_browser(id);
            }
            return;
        }
        let document = self.browser_document(id);
        let extension = document.extension();
        let name = document
            .source
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or(if extension == "l6c" {
                "New Collection"
            } else {
                "New Bundle"
            });
        Self::with_operation(trace, || {
            diagnostics::request_picker(
                services,
                ctx,
                PickRequest::SaveWorkbenchFile {
                    name: format!("{name}.{extension}"),
                    extension: extension.into(),
                }
                .editor_save(true),
                Command::SaveLibraryBrowserAs,
                move |editor, path, services| {
                    let Some(path) = path else {
                        return Disposition::Cancelled;
                    };
                    if !editor.librarian.browsers.documents.contains_key(&id) {
                        return Disposition::Cancelled;
                    }
                    match editor
                        .browser_document_mut(id)
                        .save_as_with_replace(&path, services.replace_selected_file)
                    {
                        Ok(()) => {
                            editor.accept_browser_source(id);
                            editor.error = None;
                            if close {
                                editor.remove_library_browser(id);
                            }
                            Disposition::Applied
                        }
                        Err(error) => {
                            editor.error = Some(error);
                            Disposition::Failed
                        }
                    }
                },
            );
        });
    }

    fn save_converted_browser(&mut self, id: BrowserId, source: &Path) -> Result<(), String> {
        let destination = source.with_extension("l6c");
        let stem = destination
            .file_stem()
            .ok_or("Choose Save As for this collection.")?;
        let mut path = destination.clone();
        for suffix in 1.. {
            if !path.try_exists().map_err(|error| error.to_string())? {
                break;
            }
            let mut name = stem.to_owned();
            name.push(format!(" ({suffix}).l6c"));
            path.set_file_name(name);
        }
        self.browser_document_mut(id).save_as(&path)?;
        self.accept_browser_source(id);
        Ok(())
    }

    fn accept_browser_source(&mut self, id: BrowserId) {
        let path = self.browser_document(id).source.clone();
        let browser = self
            .librarian
            .browsers
            .documents
            .get_mut(&id)
            .expect("open browser");
        browser.path = Some(path.clone());
        browser.converted_from = None;
        if self.librarian.browsers.editing == Some(id) {
            self.source_path = Some(path);
        }
    }

    pub(in crate::editor) fn update_active_browser_source(&mut self) {
        if let Some(id) = self.librarian.browsers.editing {
            self.accept_browser_source(id);
        }
    }

    fn close_library_browser(&mut self, id: BrowserId) {
        if self.browser_document(id).is_dirty() {
            self.librarian
                .browsers
                .documents
                .get_mut(&id)
                .expect("open browser")
                .close = true;
            diagnostics::command_result(Command::CloseLibraryBrowser, Disposition::Queued);
        } else {
            self.remove_library_browser(id);
        }
    }

    fn remove_library_browser(&mut self, id: BrowserId) {
        if self.librarian.browsers.attached == Some(id) {
            self.librarian.browsers.attached = None;
        }
        if self.librarian.browsers.editing == Some(id) {
            self.librarian.browsers.editing = None;
            if self.parked_library.is_some() {
                self.restore_parked_library();
            } else {
                self.document = None;
                self.source_path = None;
            }
        }
        self.librarian.browsers.documents.remove(&id);
        diagnostics::command_result(Command::CloseLibraryBrowser, Disposition::Applied);
    }

    pub(in crate::editor) fn editing_library_browser(&self) -> bool {
        self.librarian.browsers.editing.is_some()
    }

    pub(in crate::editor) fn has_browser_close_context(&self) -> bool {
        !self.librarian.browsers.documents.is_empty() || self.parked_library.is_some()
    }

    pub(in crate::editor) fn browser_changes(&self) -> Vec<String> {
        self.librarian
            .browsers
            .documents
            .keys()
            .copied()
            .filter(|id| self.browser_document(*id).is_dirty())
            .map(|id| self.browser_title(id))
            .collect()
    }

    fn request_browser_load(&mut self, load: BrowserLoad) -> Disposition {
        if let LoadSource::Browser(id, row) = &load.source
            && self.librarian.browsers.editing == Some(*id)
            && row.slot.is_some_and(|slot| {
                self.browser_document(*id).selection() == Some((row.bank, slot))
            })
        {
            self.librarian.browsers.focus_editor |= load.focus;
            load.record(Disposition::NoOp);
            return Disposition::NoOp;
        }
        if self.librarian.browsers.editing.is_none()
            && self.dirty()
            && (!matches!(load.source, LoadSource::Main(..)) || self.parked_library.is_some())
        {
            self.librarian.browsers.load = Some(load);
            self.pend(GuitarPending::Open(OpenDestination::Browser));
            Disposition::Queued
        } else {
            self.dispatch_browser_load(load)
        }
    }

    pub(in crate::editor) fn continue_browser_load(&mut self) {
        if let Some(load) = self.librarian.browsers.load.take() {
            if self.librarian.browsers.editing.is_none()
                && self.dirty()
                && let Some(document) = self.document.as_mut()
            {
                document.discard_changes();
            }
            self.dispatch_browser_load(load);
        }
    }

    #[cfg(feature = "usb")]
    pub(in crate::editor) fn cancel_browser_load(&mut self) {
        if let Some(load) = self.librarian.browsers.load.take() {
            load.record(Disposition::Cancelled);
        }
    }

    pub(in crate::editor) fn decline_browser_load(&mut self) {
        if let Some(load) = self.librarian.browsers.load.take() {
            load.record(Disposition::Cancelled);
            // L6Editor.SetCurrentPatch resends the retained buffer when AskSave
            // declines a file load. The destination never reaches the device.
            #[cfg(feature = "usb")]
            {
                let current = self
                    .document
                    .as_ref()
                    .and_then(EditorDocument::selected_preset);
                let retained =
                    librarian_restore_target(LibrarianRestoreState::Pending, current, |preset| {
                        preset.is_legacy_electric()
                    });
                self.try_librarian_audition(retained.cloned(), &load.trace, true);
            }
        }
    }

    fn dispatch_browser_load(&mut self, load: BrowserLoad) -> Disposition {
        #[cfg(feature = "usb")]
        if let Some(outcome) = self.try_librarian_audition(load.model(self), &load.trace, false) {
            if outcome == Disposition::Queued {
                self.librarian.browsers.load = Some(load);
            } else {
                load.record(outcome);
            }
            return outcome;
        }
        self.apply_browser_load(load)
    }

    #[cfg(feature = "usb")]
    pub(in crate::editor) fn finish_browser_audition(&mut self, applied: bool) {
        if let Some(load) = self.librarian.browsers.load.take() {
            if applied {
                self.apply_browser_load(load);
            } else {
                load.record(Disposition::Failed);
            }
        }
    }

    fn apply_browser_load(&mut self, load: BrowserLoad) -> Disposition {
        self.librarian.browsers.focus_editor |= load.focus;
        let result = match load.source {
            LoadSource::File(document) => {
                let path = document.source.clone();
                self.park_browser_editor();
                self.adopt_opened_document(*document, Some(&path));
                Disposition::Applied
            }
            LoadSource::Browser(id, row) => {
                if self.librarian.browsers.editing != Some(id) {
                    let parked = if self.librarian.browsers.editing.is_some() {
                        self.park_browser_editor();
                        self.parked_library.take()
                    } else if self
                        .document
                        .as_ref()
                        .is_some_and(|doc| doc.bundle().is_some())
                    {
                        self.document.take().map(|document| ParkedLibrary {
                            document,
                            path: self.source_path.take(),
                            origin: self.library_origin.take(),
                        })
                    } else {
                        self.parked_library.take()
                    };
                    let browser = self
                        .librarian
                        .browsers
                        .documents
                        .get_mut(&id)
                        .expect("open browser");
                    let document = browser.document.take().expect("open browser document");
                    let path = browser.path.clone();
                    self.adopt_document(document, path.as_deref());
                    self.parked_library = parked;
                    self.librarian.browsers.editing = Some(id);
                }
                if let Some(slot) = row.slot {
                    self.select_library_position(
                        self.document.as_ref().and_then(EditorDocument::selection),
                        Some((row.bank, slot)),
                        Some(diagnostics::WidgetInput::Other),
                        "",
                        false,
                        &load.trace,
                    )
                } else {
                    Disposition::NoOp
                }
            }
            LoadSource::Main(row, input) => {
                if self.parked_library.is_some() {
                    self.park_browser_editor();
                    self.restore_parked_library();
                }
                if let Some(slot) = row.slot {
                    self.select_library_position(
                        self.document.as_ref().and_then(EditorDocument::selection),
                        Some((row.bank, slot)),
                        Some(input),
                        "",
                        true,
                        &load.trace,
                    )
                } else {
                    Disposition::NoOp
                }
            }
        };
        BrowserLoad::record_command(&load.trace, load.focus, result);
        result
    }

    fn library_result(&mut self, trace: &Operation, command: Command, result: Result<(), String>) {
        trace.variax_editor(
            EditorAction::CommandResult { command },
            diagnostics::applied_or_failed(result.is_ok()),
        );
        self.error = result.err();
    }
}

impl BrowserLoad {
    fn record(&self, outcome: Disposition) {
        Self::record_command(&self.trace, self.focus, outcome);
    }

    fn record_command(trace: &Operation, focus: bool, outcome: Disposition) {
        let command = if focus {
            Command::EditLibraryModel
        } else {
            Command::PreviewLibraryModel
        };
        trace.variax_editor(EditorAction::CommandResult { command }, outcome);
    }

    #[cfg(feature = "usb")]
    fn model(&self, editor: &VariaxEditor) -> Option<variax_workbench::preset::PresetFile> {
        match &self.source {
            LoadSource::File(document) => document.selected_preset().cloned(),
            LoadSource::Browser(id, row) => editor
                .browser_document(*id)
                .banks()?
                .get(row.bank)?
                .presets()
                .get(row.slot?)
                .cloned(),
            LoadSource::Main(..) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tests::app;

    #[test]
    fn independent_browsers_retain_live_editor_drafts_until_their_own_close() {
        let (ctx, mut app) = app();
        let editor = app.variax_mut();
        let folder = tempfile::tempdir().unwrap();
        let first = folder.path().join("first.vwb");
        let second = folder.path().join("second.vwb");
        let bytes = BundleFile::new_default_bundle()
            .unwrap()
            .as_bytes()
            .to_vec();
        std::fs::write(&first, &bytes).unwrap();
        std::fs::write(&second, &bytes).unwrap();
        assert_eq!(
            editor.open_library_file(&first, true, diagnostics::begin()),
            Disposition::Applied
        );
        let a = editor.librarian.browsers.attached.unwrap();
        assert_eq!(
            editor.open_library_file(&second, true, diagnostics::begin()),
            Disposition::Applied
        );
        let b = *editor
            .librarian
            .browsers
            .documents
            .last_key_value()
            .unwrap()
            .0;
        assert_ne!(a, b);
        assert_eq!(editor.librarian.browsers.attached, Some(a));
        editor.open_library_file(&second, true, diagnostics::begin());
        assert_eq!(editor.librarian.browsers.documents.len(), 2);
        let row = LibraryRow {
            bank: 0,
            slot: Some(1),
        };
        editor.request_browser_load(BrowserLoad {
            source: LoadSource::Browser(a, row),
            focus: false,
            trace: diagnostics::begin(),
        });
        assert!(!editor.librarian.browsers.focus_editor);
        editor.change(|preset| preset.rename("Browser model"));
        assert_eq!(editor.browser_document(a).preset().name(), "Browser model");
        editor.request_browser_load(BrowserLoad {
            source: LoadSource::Browser(b, row),
            focus: true,
            trace: diagnostics::begin(),
        });
        assert!(editor.librarian.browsers.focus_editor);
        assert_eq!(editor.librarian.browsers.editing, Some(b));
        assert_eq!(editor.browser_document(a).preset().name(), "Browser model");

        app.test_action(|editor: &mut VariaxEditor, services| {
            editor.apply_browser_action(
                &ctx,
                services,
                a,
                BrowserAction::Detach(diagnostics::begin()),
            );
            assert!(editor.librarian.browsers.attached.is_none());
            assert_eq!(editor.librarian.browsers.documents.len(), 2);
            editor.close_library_browser(a);
            assert!(editor.librarian.browsers.documents[&a].close);
            editor.apply_browser_action(
                &ctx,
                services,
                a,
                BrowserAction::Resolve(Decision::Cancel, diagnostics::WidgetInput::Other),
            );
            assert!(!editor.librarian.browsers.documents[&a].close);
            assert!(editor.browser_document(a).is_dirty());
            assert_eq!(std::fs::read(&first).unwrap(), bytes);
            editor.close_library_browser(a);
            std::fs::write(&first, b"External replacement").unwrap();
            editor.apply_browser_action(
                &ctx,
                services,
                a,
                BrowserAction::Resolve(Decision::Save, diagnostics::WidgetInput::Other),
            );
            assert!(editor.librarian.browsers.documents[&a].close);
            assert_eq!(std::fs::read(&first).unwrap(), b"External replacement");
            std::fs::write(&first, &bytes).unwrap();
            editor.apply_browser_action(
                &ctx,
                services,
                a,
                BrowserAction::Resolve(Decision::Save, diagnostics::WidgetInput::Other),
            );
            assert_eq!(editor.librarian.browsers.documents.len(), 1);
        });
        assert_eq!(
            EditorDocument::open(&first).unwrap().banks().unwrap()[0].presets()[1].name(),
            "Browser model"
        );
        assert_eq!(std::fs::read(&second).unwrap(), bytes);
    }
}
