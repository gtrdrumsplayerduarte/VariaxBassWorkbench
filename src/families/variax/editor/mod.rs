use super::*;
use variax_workbench::HistoryAction;
use variax_workbench::document::{
    CurrentPatchAction, CurrentPatchBuffers, ask_save_message, ask_save_write_error,
    bundle_close_message, continue_after_failed_named_ask_save, patch_filename,
    unsynced_quit_message,
};
use variax_workbench::ui::chrome;
use variax_workbench::variax_models::{ModelArt, load_catalog};

mod body_scene;
mod connection;
mod diagnostics;
use diagnostics::{
    Command, Decision, Dialog, Disposition, EditorAction, Inspector, NumericGesture, TextField,
    WidgetInput,
};
#[cfg(feature = "usb")]
mod device_sync;
mod factory_selector;
#[cfg(feature = "usb")]
mod follow;
mod guitar;
#[cfg(all(
    feature = "usb",
    any(test, target_os = "linux", target_os = "macos", target_os = "windows")
))]
mod held;
mod html_export;
mod knobs;
#[cfg(feature = "usb")]
mod live_attachment;
#[cfg(feature = "usb")]
mod live_edit;
mod new_files;
#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows", test)
))]
mod procedure_device;
#[cfg(feature = "usb")]
mod reconnect;
#[cfg(feature = "usb")]
mod refresh;
use new_files::{BankRename, NewFile};
mod librarian;
mod slot_files;
mod slot_transfers;
mod startup_library;
#[cfg(all(
    feature = "usb",
    any(target_os = "linux", target_os = "macos", target_os = "windows", test)
))]
mod string_volume;
use slot_files::SlotReplacement;
use slot_transfers::{DirectTransfer, SlotTransfer};
use startup_library::{LibraryImport, LibraryOrigin};
mod pickup_positions;
mod preferences;
mod tuning_presets;
mod twelve_string;
use tuning_presets::TuningDialog;
mod value_format;
use value_format::ValueFormat;

#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod tests;

pub(super) const PICKUP1: u32 = 0x02010001;
const PICKUP2: u32 = 0x02010002;
const BODY: u32 = 0x02010003;
const WIRING: u32 = 0x02010004;
const TUNING: u32 = 0x02010005;
const SYSTEM: u32 = variax_workbench::edit::SYSTEM;
const GUITAR_SURFACE: Color32 = Color32::from_rgb(31, 31, 34);
const GUITAR_EDGE: Color32 = Color32::from_rgb(62, 60, 59);
pub(super) const FRET_MARKER: Color32 = Color32::from_rgb(247, 189, 108);

fn guitar_panel() -> egui::Frame {
    egui::Frame::new()
        .inner_margin(12)
        .corner_radius(8)
        .fill(GUITAR_SURFACE)
        .stroke(egui::Stroke::new(1.0_f32, GUITAR_EDGE))
}

#[derive(Clone, Copy, Debug, Hash, PartialEq)]
pub(super) enum Tab {
    Body,
    Pickups,
    Controls,
}

impl From<Tab> for Inspector {
    fn from(tab: Tab) -> Self {
        match tab {
            Tab::Body => Self::Body,
            Tab::Pickups => Self::Pickups,
            Tab::Controls => Self::Controls,
        }
    }
}

fn model_filename_stem(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Original preference key `variax_editor.auto_select_control_values`.
/// A missing file stays on. `1` is on and `0` is off.
fn load_auto_select(path: &Path) -> bool {
    !matches!(std::fs::read_to_string(path), Ok(text) if text.trim() == "0")
}

fn save_auto_select(path: &Path, enabled: bool) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    temporary
        .write_all(if enabled { b"1\n" } else { b"0\n" })
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    temporary
        .persist(path)
        .map_err(|error| error.error.to_string())?;
    Ok(())
}

struct ParkedLibrary {
    document: EditorDocument,
    path: Option<PathBuf>,
    origin: Option<LibraryOrigin>,
}

pub(super) struct VariaxEditor {
    pub(super) document: Option<EditorDocument>,
    source_path: Option<PathBuf>,
    opening_file: bool,
    shared_sync_pending: bool,
    opened_candidate: Option<EditorDocument>,
    #[cfg(feature = "usb")]
    auditioned_open: Option<EditorDocument>,
    current_patch_buffers: CurrentPatchBuffers,
    save_name_prompt: Option<(bool, diagnostics::Operation)>,
    parked_library: Option<ParkedLibrary>,
    library_origin: Option<LibraryOrigin>,
    #[cfg(feature = "usb")]
    startup_fallback: bool,
    library_import: Option<LibraryImport>,
    factory_selector: factory_selector::FactorySelector,
    connection_status: Option<String>,
    firmware_notice: Option<variax_workbench::firmware_notice::FirmwareNotice>,
    #[cfg(feature = "usb")]
    refresh: refresh::Refresh,
    #[cfg(feature = "usb")]
    reconnect: reconnect::State,
    #[cfg(feature = "usb")]
    follow: follow::Follow,
    #[cfg(feature = "usb")]
    live_edit: live_edit::LiveEdit,
    #[cfg(feature = "usb")]
    device_sync: device_sync::DeviceSync,
    #[cfg(all(
        feature = "usb",
        any(target_os = "linux", target_os = "macos", target_os = "windows", test)
    ))]
    string_volume: string_volume::Setup,
    catalog: Vec<ModelArt>,
    artwork: PathBuf,
    pub(super) textures: HashMap<String, body_scene::ArtworkTexture>,
    missing_textures: HashSet<String>,
    pub(super) error: Option<String>,
    pub(super) status: String,
    pub(super) tab: Tab,
    drag_origin: Option<u32>,
    body_edit_trace: Option<diagnostics::Operation>,
    neck_edit_trace: Option<diagnostics::Operation>,
    parameter_gesture: Option<(u32, u32, diagnostics::Operation)>,
    /// Which pickup is painted last. Pickup 1 starts in front, matching the
    /// original panel's first child. This is view state, not a file field.
    pickup_front: u32,
    /// Unsaved model-name typing. It is not a file field and not an undo step.
    name_draft: Option<String>,
    /// Unsaved author typing. It is not a file field and not an undo step.
    author_draft: Option<String>,
    /// Original `variax_editor.auto_select_control_values`. Default on.
    /// This is an editor preference, not a field in the preset file.
    auto_select_controls: bool,
    librarian_visible: bool,
    librarian_focus: bool,
    double_click_opens_editor: bool,
    /// Where the preference is remembered. Tests leave this empty.
    preferences_path: Option<PathBuf>,
    body_definitions: Option<PathBuf>,
    pickup_position_dialog: Option<pickup_positions::PickupPositionDialog>,
    default_author: String,
    author_preference: Option<preferences::AuthorPreference>,
    link_tuning_mix: bool,
    tuning_dialog: Option<TuningDialog>,
    slot_replacement: Option<SlotReplacement>,
    slot_transfer: Option<SlotTransfer>,
    direct_transfer: Option<DirectTransfer>,
    librarian: librarian::Librarian,
    export_selection: std::collections::BTreeSet<(usize, usize)>,
    new_file: Option<NewFile>,
    bank_rename: Option<BankRename>,
    #[cfg(test)]
    bank_slots: HashMap<usize, Rect>,
    #[cfg(test)]
    bank_options: HashMap<usize, Rect>,
    #[cfg(test)]
    bank_dropdown: Option<Rect>,
    #[cfg(test)]
    pickup_slider: Option<Rect>,
    #[cfg(test)]
    pickup_centers: HashMap<u32, Pos2>,
    #[cfg(test)]
    tuning_toggle: Option<Rect>,
    #[cfg(test)]
    workspace_cards: Option<(Rect, Rect)>,
    #[cfg(test)]
    workspace_tuning: Option<Rect>,
    #[cfg(test)]
    body_art_rect: Option<Rect>,
    #[cfg(test)]
    pickup_controls: HashMap<(u32, &'static str), Rect>,
    #[cfg(test)]
    name_notice: String,
    #[cfg(test)]
    auto_select_checkbox: Option<Rect>,
    #[cfg(test)]
    tuning_widgets: HashMap<&'static str, Rect>,
    #[cfg(test)]
    slot_file_buttons: HashMap<&'static str, Rect>,
    #[cfg(test)]
    slot_transfer_buttons: HashMap<String, Rect>,
    #[cfg(test)]
    new_file_buttons: HashMap<&'static str, Rect>,
    #[cfg(test)]
    html_export_button: Option<Rect>,
    #[cfg(test)]
    tuning_preset_rows: HashMap<String, Rect>,
    #[cfg(test)]
    read_receiver: Option<
        std::sync::mpsc::Receiver<Result<variax_workbench::read_session::CurrentPreset, String>>,
    >,
    #[cfg(test)]
    pub(super) read_worker: Option<(
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        std::thread::JoinHandle<()>,
    )>,
    pub(super) pending: Option<GuitarPending>,
    pending_trace: Option<diagnostics::Operation>,
}

impl VariaxEditor {
    #[cfg(all(test, feature = "usb"))]
    pub(in crate::editor) fn test_reset_held_startup() {
        refresh::tests::reset_frame_read();
    }

    #[cfg(all(test, feature = "usb"))]
    pub(in crate::editor) fn test_release_held_startup() {
        refresh::tests::release_frame_read();
    }

    #[cfg(all(test, feature = "usb"))]
    pub(in crate::editor) fn test_bank_slot_rects(&self) -> Vec<(usize, Rect)> {
        self.bank_slots
            .iter()
            .map(|(slot, rect)| (*slot, *rect))
            .collect()
    }

    #[cfg(all(test, feature = "usb"))]
    pub(in crate::editor) fn test_empty_device_editor(&mut self) {
        self.document = None;
        self.source_path = None;
        self.library_origin = None;
    }
    #[cfg(all(test, feature = "usb", target_os = "linux"))]
    pub(in crate::editor) fn fixture_selection(&self) -> Option<(usize, usize)> {
        self.document.as_ref()?.selection()
    }

    fn new(defaults: &EditorDefaults) -> Self {
        let (artwork, error) = preferences::startup_artwork(defaults);
        Self {
            document: None,
            source_path: None,
            opening_file: false,
            shared_sync_pending: false,
            opened_candidate: None,
            #[cfg(feature = "usb")]
            auditioned_open: None,
            current_patch_buffers: CurrentPatchBuffers::default(),
            save_name_prompt: None,
            parked_library: None,
            library_origin: None,
            #[cfg(feature = "usb")]
            startup_fallback: false,
            library_import: None,
            factory_selector: Default::default(),
            connection_status: None,
            firmware_notice: None,
            #[cfg(feature = "usb")]
            refresh: refresh::Refresh::default(),
            #[cfg(feature = "usb")]
            reconnect: reconnect::State::default(),
            #[cfg(feature = "usb")]
            follow: follow::Follow::default(),
            #[cfg(feature = "usb")]
            live_edit: live_edit::LiveEdit::new(defaults.preferences.as_deref()),
            #[cfg(feature = "usb")]
            device_sync: Default::default(),
            #[cfg(all(
                feature = "usb",
                any(target_os = "linux", target_os = "macos", target_os = "windows", test)
            ))]
            string_volume: Default::default(),
            catalog: load_catalog(),
            artwork,
            textures: HashMap::new(),
            missing_textures: HashSet::new(),
            error,
            status: "Edit preset files offline. Your guitar is unchanged.".into(),
            tab: Tab::Body,
            drag_origin: None,
            body_edit_trace: None,
            neck_edit_trace: None,
            parameter_gesture: None,
            pickup_front: PICKUP1,
            name_draft: None,
            author_draft: None,
            auto_select_controls: defaults.preferences.as_deref().is_none_or(load_auto_select),
            librarian_visible: false,
            librarian_focus: false,
            double_click_opens_editor: defaults.preferences.as_deref().is_none_or(|path| {
                use variax_workbench::variax_preferences::{load, settings_path};
                load(&settings_path(path))
                    .map_or(true, |settings| settings.double_click_opens_editor)
            }),
            preferences_path: defaults.preferences.clone(),
            body_definitions: preferences::startup_body_definitions(defaults),
            pickup_position_dialog: None,
            default_author: String::new(),
            author_preference: None,
            link_tuning_mix: false,
            tuning_dialog: None,
            slot_replacement: None,
            slot_transfer: None,
            direct_transfer: None,
            librarian: Default::default(),
            export_selection: Default::default(),
            new_file: None,
            bank_rename: None,
            #[cfg(test)]
            bank_slots: HashMap::new(),
            #[cfg(test)]
            bank_options: HashMap::new(),
            #[cfg(test)]
            bank_dropdown: None,
            #[cfg(test)]
            pickup_slider: None,
            #[cfg(test)]
            pickup_centers: HashMap::new(),
            #[cfg(test)]
            tuning_toggle: None,
            #[cfg(test)]
            workspace_cards: None,
            #[cfg(test)]
            workspace_tuning: None,
            #[cfg(test)]
            body_art_rect: None,
            #[cfg(test)]
            pickup_controls: HashMap::new(),
            #[cfg(test)]
            name_notice: String::new(),
            #[cfg(test)]
            auto_select_checkbox: None,
            #[cfg(test)]
            tuning_widgets: HashMap::new(),
            #[cfg(test)]
            slot_file_buttons: HashMap::new(),
            #[cfg(test)]
            slot_transfer_buttons: HashMap::new(),
            #[cfg(test)]
            new_file_buttons: HashMap::new(),
            #[cfg(test)]
            html_export_button: None,
            #[cfg(test)]
            tuning_preset_rows: HashMap::new(),
            #[cfg(test)]
            read_receiver: None,
            #[cfg(test)]
            read_worker: None,
            pending: None,
            pending_trace: None,
        }
    }

    #[cfg(test)]
    pub(super) fn load(&mut self, path: &Path) {
        self.load_picked_file(path);
    }

    #[cfg(test)]
    pub(super) fn set_file_copy_mode_for_layout_test(
        &mut self,
        file: EditorDocument,
        library: EditorDocument,
    ) {
        self.document = Some(library);
        let path = file.source.clone();
        self.adopt_opened_document(file, Some(&path));
    }

    #[cfg(test)]
    fn load_picked_file(&mut self, path: &Path) -> Disposition {
        if self.is_reading() {
            return Disposition::Blocked;
        }
        match EditorDocument::open(path) {
            Ok(document) => {
                self.adopt_opened_document(document, Some(path));
                self.status = format!("Opened {}", path.display());
                Disposition::Applied
            }
            Err(error) => {
                self.error = Some(error);
                Disposition::Failed
            }
        }
    }

    fn adopt_opened_document(&mut self, document: EditorDocument, path: Option<&Path>) {
        self.adopt_opened_document_with_library(document, path, false);
    }

    fn adopt_opened_document_with_library(
        &mut self,
        document: EditorDocument,
        path: Option<&Path>,
        keep_library_edits: bool,
    ) {
        self.park_browser_editor();
        let parked_library = if document.banks().is_none() {
            if self
                .document
                .as_ref()
                .is_some_and(|current| current.banks().is_some())
            {
                self.document.take().map(|mut library| {
                    if library.is_dirty() && !keep_library_edits {
                        library.discard_changes();
                    }
                    ParkedLibrary {
                        document: library,
                        path: self.source_path.take(),
                        origin: self.library_origin.take(),
                    }
                })
            } else {
                self.parked_library.take()
            }
        } else {
            None
        };
        self.adopt_document(document, path);
        self.parked_library = parked_library;
    }

    fn adopt_document(&mut self, document: EditorDocument, path: Option<&Path>) {
        self.park_browser_editor();
        self.export_selection.clear();
        self.librarian.reset();
        #[cfg(feature = "usb")]
        {
            self.startup_fallback = false;
            self.refresh.keep_open_document();
            self.live_edit.new_document();
            self.device_sync.dismiss_queued_sync();
        }
        self.document = Some(document);
        self.source_path = path.map(Path::to_owned);
        self.parked_library = None;
        self.library_origin = None;
        self.drag_origin = None;
        self.parameter_gesture = None;
        self.body_edit_trace = None;
        self.neck_edit_trace = None;
        self.clear_text_drafts();
        self.error = None;
    }

    pub(super) fn dirty(&self) -> bool {
        // Guitar open and read prompts use this. POD tones use the quit guard.
        self.document.as_ref().is_some_and(EditorDocument::is_dirty)
    }

    fn current_editor_pending_changes(&self) -> Vec<String> {
        if self.editing_library_browser() {
            Vec::new()
        } else {
            self.document
                .as_ref()
                .map_or_else(Vec::new, EditorDocument::pending_changes)
        }
    }

    pub(super) fn is_reading(&self) -> bool {
        #[cfg(test)]
        if self.read_receiver.is_some() {
            return true;
        }
        #[cfg(all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows", test)
        ))]
        if self.string_volume.active() {
            return true;
        }
        #[cfg(feature = "usb")]
        {
            self.refresh.busy() || self.device_sync.busy() || self.live_edit.restoring_history()
        }
        #[cfg(not(feature = "usb"))]
        {
            false
        }
    }

    fn file_edit_during_sync(&self) -> bool {
        #[cfg(feature = "usb")]
        {
            self.shared_sync_pending
                && self.source_path.is_some()
                && self.refresh.connection_read_active()
                && !self.device_sync.busy()
                && !self.live_edit.restoring_history()
                && !self.live_edit.busy()
                && {
                    #[cfg(any(
                        target_os = "linux",
                        target_os = "macos",
                        target_os = "windows",
                        test
                    ))]
                    {
                        !self.string_volume.active()
                    }
                    #[cfg(not(any(
                        target_os = "linux",
                        target_os = "macos",
                        target_os = "windows",
                        test
                    )))]
                    {
                        true
                    }
                }
        }
        #[cfg(not(feature = "usb"))]
        {
            false
        }
    }

    fn file_read_blocked(&self) -> bool {
        self.is_reading() && !self.file_edit_during_sync()
    }

    pub(super) fn cancel_read(&mut self) {
        #[cfg(feature = "usb")]
        {
            self.refresh.cancel();
            self.device_sync.cancel();
        }
        #[cfg(test)]
        if let Some((cancel, _)) = &self.read_worker {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            self.status = "Cancelling guitar read…".into();
        }
    }

    fn clear_text_drafts(&mut self) {
        for (draft, field) in [
            (&mut self.name_draft, TextField::ModelName),
            (&mut self.author_draft, TextField::Author),
        ] {
            if draft.take().is_some() {
                diagnostics::text_cancelled(field, WidgetInput::Other);
            }
        }
    }

    pub(super) fn undo(&mut self) {
        self.history_action(HistoryAction::Undo, &diagnostics::begin());
    }

    pub(super) fn redo(&mut self) {
        self.history_action(HistoryAction::Redo, &diagnostics::begin());
    }

    fn history_action(&mut self, action: HistoryAction, trace: &diagnostics::Operation) {
        let event = EditorAction::CommandResult {
            command: action.into(),
        };
        if (self.busy() && !self.file_edit_during_sync()) || self.pending.is_some() {
            trace.variax_editor(event, Disposition::Blocked);
            return;
        }
        let Some(document) = &self.document else {
            trace.variax_editor(event, Disposition::Blocked);
            return;
        };
        if !document.can_restore(action) {
            trace.variax_editor(event, Disposition::NoOp);
            return;
        }

        let preserve_selection =
            document.offline_history_preserves_selection(self.library_origin.is_some());
        #[cfg(feature = "usb")]
        if !self.file_edit_during_sync() && self.restore_live_history(action, trace) {
            return;
        }

        self.apply_history(action, preserve_selection, trace);
    }

    fn apply_history(
        &mut self,
        action: HistoryAction,
        preserve_selection: bool,
        trace: &diagnostics::Operation,
    ) {
        let changed = self
            .document
            .as_mut()
            .is_some_and(|document| document.restore(action, preserve_selection));
        if changed {
            self.drag_origin = None;
            self.parameter_gesture = None;
            self.clear_text_drafts();
        }
        trace.variax_editor(
            EditorAction::CommandResult {
                command: action.into(),
            },
            if changed {
                Disposition::Applied
            } else {
                Disposition::NoOp
            },
        );
    }

    #[cfg(test)]
    pub(super) fn start_read(&mut self) {
        // The user has locked all physical-device access during offline validation.
        if hardware_gates::is_locked(Gate::CurrentSettingsRead) {
            self.status = "Live access is locked while offline validation is in progress.".into();
            return;
        }
        if self.is_reading() {
            return;
        }
        if self.dirty() {
            self.pending = Some(GuitarPending::ReadCurrent);
            return;
        }
        self.launch_read();
    }

    #[cfg(test)]
    pub(super) fn launch_read(&mut self) {
        self.status = "Test builds do not open a USB device.".into();
    }

    #[cfg(test)]
    pub(super) fn poll_read(&mut self) {
        let result = self
            .read_receiver
            .as_ref()
            .and_then(|receiver| match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Guitar reader stopped unexpectedly".into()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            });
        if let Some(result) = result {
            self.read_receiver = None;
            if let Some((_, worker)) = self.read_worker.take() {
                let _ = worker.join();
            }
            match result.and_then(|current| {
                let version = current.identity.version_string();
                let preset = PresetFile::from_metadata(
                    &current.metadata,
                    current.identity.product_id(),
                    current.identity.version.unwrap_or(0),
                )?;
                Ok((preset, version))
            }) {
                Ok((preset, version)) => {
                    self.document = Some(EditorDocument::from_preset(
                        preset,
                        PathBuf::from("Variax current model"),
                    ));
                    self.status = format!(
                        "Read current model settings from Variax, firmware {version}. Save a copy to keep them."
                    );
                }
                Err(error) => {
                    self.error = Some(error);
                    self.status =
                        "Guitar read did not complete. Your current document is retained.".into();
                }
            }
        }
    }

    pub(super) fn artwork_dialog(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
    ) {
        if self.is_reading() || self.pending.is_some() {
            return;
        }
        diagnostics::request_picker(
            services,
            ctx,
            PickRequest::Artwork,
            Command::OpenArtworkFolder,
            |editor, path, _| {
                let Some(path) = path else {
                    return Disposition::Cancelled;
                };
                editor.choose_artwork(path);
                diagnostics::applied_or_failed(editor.error.is_none())
            },
        );
    }

    pub(in crate::editor) fn with_operation<T>(
        trace: &diagnostics::Operation,
        run: impl FnOnce() -> T,
    ) -> T {
        diagnostics::with_operation(trace, run)
    }

    fn pend(&mut self, pending: GuitarPending) {
        self.pending = Some(pending);
        self.pending_trace = Some(diagnostics::begin());
    }

    pub(in crate::editor) fn open_dialog(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
    ) {
        #[cfg(feature = "usb")]
        if self.auditioned_open.is_some() {
            diagnostics::command_result(Command::OpenFile, Disposition::Blocked);
            return;
        }
        if self.is_reading() || self.pending.is_some() {
            diagnostics::command_result(Command::OpenFile, Disposition::Blocked);
            return;
        }
        self.choose_open_file(ctx, services);
    }

    fn accept_open_candidate(&mut self, path: &Path) -> Disposition {
        if self.source_path.as_deref() == Some(path) {
            return Disposition::NoOp;
        }
        match EditorDocument::open(path) {
            Ok(document)
                if self.ask_save_needed() || (self.dirty() && document.banks().is_some()) =>
            {
                self.opened_candidate = Some(document);
                self.pend(GuitarPending::Open(OpenDestination::File));
                Disposition::Queued
            }
            Ok(document) => self.dispatch_open_candidate(document),
            Err(error) => {
                self.error = Some(error);
                Disposition::Failed
            }
        }
    }

    fn dispatch_open_candidate(&mut self, document: EditorDocument) -> Disposition {
        #[cfg(feature = "usb")]
        if let Some(disposition) = self.try_open_audition(&document, &diagnostics::begin()) {
            if disposition == Disposition::Queued {
                self.auditioned_open = Some(document);
            }
            return disposition;
        }
        self.open_candidate(document);
        Disposition::Applied
    }

    fn open_candidate(&mut self, document: EditorDocument) {
        let path = document.source.clone();
        self.adopt_opened_document_with_library(document, Some(&path), true);
        self.status = format!("Opened {}", path.display());
    }

    fn ask_save_needed(&self) -> bool {
        variax_workbench::session_patch::follow_standalone_needs_save(
            self.dirty(),
            self.document.as_ref().is_none_or(|document| {
                document.banks().is_some() && !document.has_unassigned_working_buffer()
            }),
        )
    }

    fn choose_open_file(&mut self, ctx: &egui::Context, services: &mut EditorServices<'_>) {
        use variax_workbench::variax_preferences::{EditorFamily, load, settings_path};
        let home = self
            .preferences_path
            .as_deref()
            .and_then(|path| load(&settings_path(path)).ok())
            .and_then(|settings| EditorFamily::Variax.library_home(&settings))
            .filter(|home| home.is_dir());
        if diagnostics::request_picker(
            services,
            ctx,
            PickRequest::OpenWorkbenchFile(home),
            Command::OpenFile,
            |editor, path, _| {
                editor.opening_file = false;
                let Some(path) = path else {
                    return Disposition::Cancelled;
                };
                editor.accept_open_candidate(&path)
            },
        ) {
            self.opening_file = true;
        }
    }

    fn save_dialog(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        continue_after_save: bool,
    ) {
        if self.file_read_blocked() {
            diagnostics::command_result(Command::SaveAs, Disposition::Blocked);
            return;
        }
        let Some(document) = &self.document else {
            diagnostics::command_result(Command::SaveAs, Disposition::Blocked);
            return;
        };
        let name = document
            .selected_preset()
            .map_or("New Collection", PresetFile::name);
        let extension = document.extension();
        let request = PickRequest::SaveWorkbenchFile {
            name: patch_filename(name, extension),
            extension: extension.into(),
        };
        let request = if extension == "vwm" {
            request.editor_save(true)
        } else {
            request
        };
        let continuation_ctx = ctx.clone();
        let closing = matches!(self.pending, Some(GuitarPending::Quit));
        let started = diagnostics::request_picker(
            services,
            ctx,
            request,
            Command::SaveAs,
            move |editor, path, services| {
                let outcome = if let Some(path) = path {
                    let saved = editor.save_copy_to(path, services.replace_selected_file);
                    if saved
                        && continue_after_save
                        && (!closing || editor.current_editor_pending_changes().is_empty())
                    {
                        editor.continue_pending(&continuation_ctx, services);
                    } else if !saved && continue_after_save {
                        editor.abort_failed_ask_save(services);
                    }
                    diagnostics::applied_or_failed(saved)
                } else {
                    if continue_after_save {
                        editor.cancel_pending(services);
                    }
                    Disposition::Cancelled
                };
                if closing {
                    services.close_save(outcome);
                }
                outcome
            },
        );
        if closing {
            services.close_save(if started {
                Disposition::Queued
            } else {
                Disposition::Blocked
            });
        }
    }

    fn save_copy_to(&mut self, path: PathBuf, replace: bool) -> bool {
        let Some(document) = &mut self.document else {
            return false;
        };
        let result = (|| {
            let path = match &self.new_file {
                Some(pending) => pending.destination(&path)?,
                None => path,
            };
            document.save_as_with_replace(&path, replace)?;
            Ok(document.source.clone())
        })();
        match result {
            Ok(path) => {
                self.error = None;
                self.source_path = Some(path.clone());
                self.update_active_browser_source();
                self.status = format!("Saved {}", path.display());
                true
            }
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }

    pub(in crate::editor) fn has_document(&self) -> bool {
        self.document.is_some()
    }

    pub(in crate::editor) fn save_file(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        continue_after_save: bool,
    ) {
        if self.file_read_blocked() {
            diagnostics::command_result(Command::Save, Disposition::Blocked);
            return;
        }
        if self.source_path.is_none() {
            self.save_dialog(ctx, services, continue_after_save);
            return;
        }
        if self
            .document
            .as_ref()
            .and_then(EditorDocument::matching_model_path)
            .is_some()
        {
            self.save_name_prompt = Some((continue_after_save, diagnostics::begin()));
            return;
        }
        self.finish_named_save(ctx, services, false, continue_after_save);
    }

    fn finish_named_save(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        match_name: bool,
        continue_after_save: bool,
    ) {
        let Some(document) = &mut self.document else {
            return;
        };
        let result = if match_name {
            document.save_matching_model_name()
        } else {
            document.save_open_file(&document.source.clone())
        };
        let saved = result.is_ok();
        diagnostics::command_result(Command::Save, diagnostics::applied_or_failed(saved));
        match result {
            Ok(()) => {
                let path = document.source.clone();
                self.status = format!("Saved {}", path.display());
                self.source_path = Some(path);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        let closing = matches!(self.pending, Some(GuitarPending::Quit));
        if closing {
            services.close_save(diagnostics::applied_or_failed(saved));
        }
        if continue_after_save {
            if saved || continue_after_failed_named_ask_save() {
                if !closing || !FamilyTab::dirty(self) {
                    self.continue_pending(ctx, services);
                }
            } else {
                self.abort_failed_ask_save(services);
            }
        }
    }

    fn abort_failed_ask_save(&mut self, services: &mut EditorServices<'_>) {
        if let Some(error) = &mut self.error {
            *error = ask_save_write_error(error);
        }
        self.cancel_pending(services);
    }

    fn return_to_library(&mut self) {
        let outcome = self.restore_parked_library();
        diagnostics::command_result(Command::ReturnToLibrary, outcome);
    }

    fn restore_parked_library(&mut self) -> Disposition {
        let Some(library) = self.parked_library.take() else {
            return Disposition::NoOp;
        };
        self.adopt_document(library.document, library.path.as_deref());
        self.library_origin = library.origin;
        self.status = "Editing the library.".into();
        Disposition::Applied
    }

    fn observe_device_state(
        &mut self,
        device: Option<&crate::editor::tabs::DeviceTab>,
        trace: Option<&diagnostics::Operation>,
    ) {
        #[cfg(not(feature = "usb"))]
        let _ = trace;
        self.connection_status = device.map(connection::status);
        self.firmware_notice =
            device.and_then(crate::editor::tabs::DeviceTab::guitar_firmware_notice);
        #[cfg(feature = "usb")]
        {
            let key = device
                .and_then(live_attachment::Attachment::editor_library)
                .map(|attachment| attachment.key);
            let has_library = self.has_session_library();
            self.reconnect
                .observe(key, self.document.as_ref(), has_library);
            // The shell supplies the tab kind after opening the editor.
            if std::mem::take(&mut self.startup_fallback) && device.is_some() {
                #[cfg(test)]
                if self
                    .library_origin
                    .as_ref()
                    .is_some_and(LibraryOrigin::is_guitar_library)
                {
                    self.refresh.require_explicit_download();
                }
                self.library_origin = None;
                self.document = None;
            }
            self.refresh.observe(device, trace);
            if let Some(device) = device.filter(|tab| tab.reuses_session_library())
                && !self.reconnect.pending()
            {
                self.accept_reconnected_library(&device.device.key);
            }
            self.follow.observe(device, trace);
            let attachment = device.and_then(live_attachment::Attachment::editor_library);
            self.live_edit.observe(
                device,
                device.and_then(live_attachment::Attachment::live_edit),
            );
            #[cfg(all(
                feature = "usb",
                any(target_os = "linux", target_os = "macos", target_os = "windows", test)
            ))]
            self.string_volume
                .observe(device.and_then(live_attachment::Attachment::string_volume));
            self.device_sync.observe(attachment);
        }
    }

    #[cfg(test)]
    pub(super) fn change(&mut self, change: impl FnOnce(&mut PresetFile) -> Result<(), String>) {
        self.apply_change(change);
    }

    fn blocking_editor_prompt(&self) -> bool {
        #[cfg(feature = "usb")]
        if self.refresh.confirming() || self.device_sync.prompting() {
            return true;
        }
        #[cfg(all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows", test)
        ))]
        if self.string_volume.active() {
            return true;
        }
        self.pending.is_some()
            || self.save_name_prompt.is_some()
            || self.tuning_dialog.is_some()
            || self.slot_replacement.is_some()
            || self.slot_transfer.is_some()
            || self.direct_transfer.is_some()
            || self.librarian.confirming()
            || self.pickup_position_dialog.is_some()
            || self.bank_rename.is_some()
            || self.author_preference.is_some()
            || self.new_file.is_some()
    }

    fn apply_change(
        &mut self,
        change: impl FnOnce(&mut PresetFile) -> Result<(), String>,
    ) -> Disposition {
        if self.file_read_blocked() || self.pending.is_some() {
            return Disposition::Blocked;
        }
        let Some(document) = &mut self.document else {
            return Disposition::Blocked;
        };
        match document.apply_with_outcome(change) {
            Ok(true) => Disposition::Applied,
            Ok(false) => Disposition::NoOp,
            Err(error) => {
                self.error = Some(error);
                Disposition::Failed
            }
        }
    }

    fn record_preset_edit(
        &mut self,
        trace: &diagnostics::Operation,
        action: EditorAction,
        outcome: Disposition,
    ) {
        trace.variax_editor(action, outcome);
        #[cfg(feature = "usb")]
        if outcome == Disposition::Applied && !self.file_edit_during_sync() {
            self.live_control_changed(action, trace);
        }
    }

    fn record_edit(&mut self, action: EditorAction, outcome: Disposition) {
        self.record_preset_edit(&diagnostics::begin(), action, outcome);
    }

    fn can_edit(&self, slot: u32, id: Option<u32>) -> bool {
        self.document
            .as_ref()
            .is_some_and(|d| d.preset().edit_availability(slot, id).is_ok())
    }

    pub(super) fn model_id(&self, slot: u32) -> Option<u32> {
        self.document.as_ref()?.preset().model(slot).map(|m| m.id)
    }
    pub(super) fn model_name(&self, slot: u32) -> String {
        self.model_id(slot)
            .and_then(|id| variax_workbench::variax_inspection::model_name(&self.catalog, id))
            .map(str::to_owned)
            .unwrap_or_else(|| "Unknown model".into())
    }
    pub(super) fn float(&self, slot: u32, id: u32) -> Option<f32> {
        let p = self.document.as_ref()?.preset().parameter(slot, id)?;
        (p.value_type == 1).then(|| f32::from_bits(p.bits))
    }
    pub(super) fn integer(&self, slot: u32, id: u32) -> Option<i32> {
        let p = self.document.as_ref()?.preset().parameter(slot, id)?;
        (p.value_type == 0).then_some(p.bits as i32)
    }

    fn float_control(
        &mut self,
        ui: &mut egui::Ui,
        slot: u32,
        id: u32,
        label: &str,
        format: ValueFormat,
    ) {
        if let Some(stored) = self.float(slot, id) {
            let mut value = stored;
            let Some(variax_workbench::edit::Domain::Float { min, max, .. }) =
                variax_workbench::edit::domain(slot, id)
            else {
                return;
            };
            if !value.is_finite() {
                ui.horizontal(|ui| {
                    ui.label(format!("{label}: {value} (stored)"));
                    let reset = ui.add_enabled(
                        self.can_edit(slot, Some(id)),
                        egui::Button::new("Reset to minimum"),
                    );
                    if let Some(input) = variax_workbench::ui::interaction::button_input(&reset) {
                        let outcome =
                            self.apply_change(|p| p.set_parameter(slot, id, 1, min.to_bits()));
                        self.record_edit(
                            EditorAction::ParameterNumber {
                                slot,
                                parameter: id,
                                old: None,
                                new: min,
                                gesture: NumericGesture::Reset,
                                input,
                            },
                            outcome,
                        );
                    }
                });
                return;
            }
            let response = ui.add_enabled(
                self.can_edit(slot, Some(id)),
                egui::Slider::new(&mut value, min..=max)
                    .clamping(egui::SliderClamping::Edits)
                    .text(label)
                    .custom_formatter(move |value, _| format.display(value))
                    .custom_parser(move |text| format.parse_edit(text, f64::from(stored)))
                    .update_while_editing(false),
            );
            #[cfg(test)]
            if slot == PICKUP1 && id == 0x200000 {
                self.pickup_slider = Some(response.rect);
            }
            self.apply_numeric_control(
                &response,
                diagnostics::NumberEdit {
                    slot,
                    parameter: id,
                    old: stored,
                    new: value,
                    gesture: NumericGesture::Slider,
                },
                |preset| preset.set_parameter(slot, id, 1, value.to_bits()),
            );
        }
    }

    fn apply_numeric_control(
        &mut self,
        response: &egui::Response,
        edit: diagnostics::NumberEdit,
        change: impl FnOnce(&mut PresetFile) -> Result<(), String>,
    ) {
        let diagnostics::NumberEdit {
            slot,
            parameter,
            old,
            new,
            gesture,
        } = edit;
        if response.drag_started()
            && let Some(document) = &mut self.document
        {
            document.begin_gesture();
            self.parameter_gesture = Some((slot, parameter, diagnostics::begin()));
        }
        if new.to_bits() != old.to_bits() {
            let outcome = self.apply_change(change);
            let trace = self
                .parameter_gesture
                .as_ref()
                .filter(|(model, control, _)| (*model, *control) == (slot, parameter))
                .map(|(_, _, trace)| trace.clone())
                .unwrap_or_else(diagnostics::begin);
            self.record_preset_edit(
                &trace,
                EditorAction::ParameterNumber {
                    slot,
                    parameter,
                    old: Some(old),
                    new,
                    gesture,
                    input: diagnostics::input(response),
                },
                outcome,
            );
        }
        if response.drag_stopped() {
            if self
                .parameter_gesture
                .as_ref()
                .is_some_and(|(model, control, _)| (*model, *control) == (slot, parameter))
            {
                self.parameter_gesture = None;
            }
            if let Some(document) = &mut self.document {
                document.end_gesture();
            }
        }
    }

    fn boolean_control(&mut self, ui: &mut egui::Ui, slot: u32, id: u32, label: &str) {
        if let Some(value) = self.integer(slot, id) {
            let mut checked = value != 0;
            let response = ui.add_enabled(
                self.can_edit(slot, Some(id)),
                egui::Checkbox::new(&mut checked, label),
            );
            if response.changed() {
                let outcome =
                    self.apply_change(|p| p.set_parameter(slot, id, 0, u32::from(checked)));
                self.record_edit(
                    EditorAction::ParameterSwitch {
                        slot,
                        parameter: id,
                        old: value != 0,
                        new: checked,
                        input: diagnostics::input(&response),
                    },
                    outcome,
                );
                #[cfg(feature = "usb")]
                if slot == WIRING
                    && id == 0x200005
                    && value == 0
                    && checked
                    && outcome == Disposition::Applied
                {
                    self.backfill_observed_tone();
                }
            }
        }
    }

    fn taper_control(&mut self, ui: &mut egui::Ui) {
        let Some(mut value) = self.integer(WIRING, 0x200001) else {
            return;
        };
        let original = value;
        let mut input = None;
        ui.vertical(|ui| {
            ui.label("Taper");
            let popup = egui::ComboBox::from_id_salt("volume-taper")
                .width(ui.available_width())
                .selected_text(
                    variax_workbench::variax_inspection::VOLUME_TAPERS
                        .iter()
                        .find_map(|&(id, label)| (id == value).then_some(label))
                        .unwrap_or("Unknown (stored)"),
                )
                .show_ui(ui, |ui| {
                    for (candidate, label) in variax_workbench::variax_inspection::VOLUME_TAPERS {
                        let response = ui.selectable_value(&mut value, candidate, label);
                        if let Some(selected) =
                            variax_workbench::ui::interaction::button_input(&response)
                        {
                            input = Some(selected);
                        }
                    }
                });
            diagnostics::popup_open(&popup, Command::OpenTaperChoices);
        });
        if let Some(input) = input {
            let outcome = if value == original {
                Disposition::NoOp
            } else {
                self.apply_change(|p| p.set_parameter(WIRING, 0x200001, 0, value as u32))
            };
            self.record_edit(
                EditorAction::ParameterInteger {
                    slot: WIRING,
                    parameter: 0x200001,
                    old: original,
                    new: value,
                    input,
                },
                outcome,
            );
        }
    }
    fn enabled_control(&mut self, ui: &mut egui::Ui, slot: u32, label: &str) {
        if let Some(model) = self.document.as_ref().and_then(|d| d.preset().model(slot)) {
            let old = model.enabled;
            let mut enabled = old;
            let response = ui.add_enabled(
                self.can_edit(slot, None),
                egui::Checkbox::new(&mut enabled, label),
            );
            if response.changed() {
                let outcome = if matches!(slot, PICKUP1 | PICKUP2) {
                    self.set_pickup_enabled(slot, enabled)
                } else {
                    self.apply_change(|p| p.set_enabled(slot, enabled))
                };
                self.record_edit(
                    EditorAction::ModelEnabled {
                        slot,
                        old,
                        new: enabled,
                        input: diagnostics::input(&response),
                    },
                    outcome,
                );
            }
            #[cfg(test)]
            if matches!(slot, PICKUP1 | PICKUP2) {
                self.pickup_controls
                    .insert((slot, "enabled"), response.rect);
            }
        }
    }

    /// Original rule: turning a pickup on brings that pickup forward, and
    /// turning one off brings the other forward. The forced enable, if any,
    /// is inside `set_enabled`, so it shares this edit's one undo step.
    fn set_pickup_enabled(&mut self, slot: u32, enabled: bool) -> Disposition {
        let outcome = self.apply_change(|preset| preset.set_enabled(slot, enabled));
        if matches!(outcome, Disposition::Applied | Disposition::NoOp) {
            let other = if slot == PICKUP1 { PICKUP2 } else { PICKUP1 };
            self.pickup_front = if enabled { slot } else { other };
        }
        outcome
    }

    fn front_control(&mut self, ui: &mut egui::Ui, slot: u32) -> egui::Response {
        let which = if slot == PICKUP1 { "1" } else { "2" };
        let response = ui
            .add(
                egui::Button::new("Front")
                    .small()
                    .selected(self.pickup_front == slot),
            )
            .on_hover_text(format!("Move pickup {which} to the front"));
        #[cfg(test)]
        self.pickup_controls.insert((slot, "front"), response.rect);
        response
    }
    fn model_control(&mut self, ui: &mut egui::Ui, slot: u32, kind: &str) {
        let Some(mut id) = self.model_id(slot) else {
            return;
        };
        let previous = id;
        let mut input = None;
        let popup = egui::ComboBox::from_id_salt(("model", slot))
            .selected_text(self.model_name(slot))
            .width(ui.available_width())
            .truncate()
            .show_ui(ui, |ui| {
                for model in self.catalog.iter().filter(|a| a.kind == kind) {
                    let response = ui.selectable_value(&mut id, model.id, &model.name);
                    if let Some(selected) =
                        variax_workbench::ui::interaction::button_input(&response)
                    {
                        input = Some(selected);
                    }
                }
            });
        diagnostics::popup_open(&popup, Command::OpenModelChoices);
        if let Some(input) = input {
            let outcome = if id == previous {
                Disposition::NoOp
            } else if matches!(slot, PICKUP1 | PICKUP2) {
                self.select_pickup_model(slot, id)
            } else {
                self.apply_change(|p| p.select_model(slot, id))
            };
            self.record_edit(
                EditorAction::Model {
                    slot,
                    old: previous,
                    new: id,
                    input,
                },
                outcome,
            );
        }
    }

    /// A pickup model change and the matching knob values are one undo step.
    /// The original does this from `OnParamChange` only while the preference is on.
    pub(super) fn select_pickup_model(&mut self, slot: u32, id: u32) -> Disposition {
        let auto = self.auto_select_controls;
        self.apply_change(|preset| preset.select_editor_model(slot, id, auto))
    }

    pub(super) fn set_auto_select_controls(&mut self, enabled: bool) -> (Disposition, Disposition) {
        self.auto_select_controls = enabled;
        let preference = if let Some(path) = &self.preferences_path
            && let Err(error) = save_auto_select(path, enabled)
        {
            self.error = Some(error);
            Disposition::Failed
        } else {
            Disposition::Applied
        };
        let edit = if enabled {
            self.apply_change(PresetFile::apply_pickup_control_values)
        } else {
            Disposition::NoOp
        };
        (preference, edit)
    }

    pub(super) fn texture(&mut self, ctx: &egui::Context, relative: &str) -> Option<TextureHandle> {
        self.artwork_texture(ctx, relative)
            .map(|artwork| artwork.handle)
    }

    fn artwork_texture(
        &mut self,
        ctx: &egui::Context,
        relative: &str,
    ) -> Option<body_scene::ArtworkTexture> {
        if let Some(texture) = self.textures.get(relative) {
            return Some(texture.clone());
        }
        if self.missing_textures.contains(relative) {
            return None;
        }
        match variax_workbench::ui::assets::load_variax_rgba(&self.artwork, relative) {
            Some(pixels) => {
                let texture = body_scene::ArtworkTexture::new(
                    ctx,
                    relative,
                    pixels,
                    relative.starts_with("pickups/"),
                );
                self.textures.insert(relative.to_owned(), texture.clone());
                Some(texture)
            }
            None => {
                self.missing_textures.insert(relative.to_owned());
                None
            }
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui, available: bool, can_edit: bool) {
        let slider_width = (ui.available_width() * 0.45).min(190.0);
        let compact = ui.ctx().content_rect().height() < 720.0;
        let style = ui.style_mut();
        style.spacing.item_spacing.y = if compact { 1.0 } else { 3.0 };
        style.spacing.button_padding.y = if compact { 1.0 } else { 2.0 };
        style.spacing.interact_size.y = if compact { 15.0 } else { 17.0 };
        style.spacing.slider_width = slider_width;
        ui.allocate_ui_with_layout(
            ui.available_size(),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(self.model_name(BODY));
                    for (tab, title) in [
                        (Tab::Body, "Body type"),
                        (Tab::Pickups, "Pickups"),
                        (Tab::Controls, "Controls"),
                    ] {
                        let button = egui::Button::selectable(self.tab == tab, title)
                            .min_size(egui::vec2(0.0, variax_workbench::ui::theme::TARGET));
                        let response = ui.add_enabled(can_edit, button);
                        if let Some(input) =
                            variax_workbench::ui::interaction::button_input(&response)
                        {
                            let old = self.tab;
                            self.tab = tab;
                            diagnostics::action(
                                EditorAction::Inspector {
                                    old: old.into(),
                                    new: tab.into(),
                                    input,
                                },
                                if old == tab {
                                    Disposition::NoOp
                                } else {
                                    Disposition::Applied
                                },
                            );
                        }
                    }
                    ui.add_enabled_ui(available, |ui| self.preference_button(ui));
                });
                ui.separator();
                ui.add_enabled_ui(can_edit, |ui| {
                    // Scroll to the end even when the inspector is shorter than egui's default minimum.
                    egui::ScrollArea::vertical()
                        .min_scrolled_height(0.0)
                        .id_salt(self.tab)
                        .show(ui, |ui| self.tab_controls(ui));
                });
            },
        );
    }

    fn acoustic_body(&self) -> bool {
        self.model_id(BODY)
            .is_some_and(variax_workbench::edit::is_acoustic)
    }

    fn tab_controls(&mut self, ui: &mut egui::Ui) {
        #[cfg(test)]
        {
            self.pickup_controls.clear();
            self.auto_select_checkbox = None;
        }
        let panel = Inspector::from(self.tab);
        let slot = panel.slots()[0];
        let availability = self
            .document
            .as_ref()
            .map(|d| d.preset().edit_availability(slot, None));
        let acoustic = self.acoustic_body();
        if acoustic && self.tab == Tab::Pickups {
            ui.strong("No pickups available");
            ui.label(panel.acoustic_notice().expect("acoustic pickup notice"));
        } else if acoustic && self.tab == Tab::Controls {
            ui.strong("Volume knob");
            ui.label("Controls output level.");
            ui.strong("Tone knob");
            ui.label("Changes the modeled microphone position.");
            ui.label("Electrical controls are unavailable for this body.");
            return;
        } else if let Some(Err(reason)) = &availability {
            ui.label("These controls are unavailable for this model.")
                .on_hover_text(reason);
        }
        ui.add_enabled_ui(availability.is_some_and(|a| a.is_ok()), |ui| {
            match self.tab {
                Tab::Body => {
                    ui.strong("Guitar body");
                    self.model_control(ui, BODY, "body");
                    self.body_outline(ui);
                }
                Tab::Pickups => {
                    ui.columns(2, |columns| {
                        self.pickup_column(&mut columns[0], PICKUP1, "Pickup 1");
                        self.pickup_column(&mut columns[1], PICKUP2, "Pickup 2");
                    });
                    ui.horizontal_wrapped(|ui| {
                        use variax_workbench::variax_inspection::{PICKUP_PHASE, PICKUP_SERIES};
                        self.boolean_control(ui, PICKUP2, 0x200002, PICKUP_PHASE);
                        self.boolean_control(ui, PICKUP2, 0x200004, PICKUP_SERIES);
                    });
                }
                Tab::Controls => self.electrical_controls(ui),
            }
        });
    }

    fn pickup_column(&mut self, ui: &mut egui::Ui, slot: u32, title: &str) {
        ui.horizontal_wrapped(|ui| {
            ui.strong(title);
            self.enabled_control(ui, slot, "Enabled");
            if let Some(input) =
                variax_workbench::ui::interaction::button_input(&self.front_control(ui, slot))
            {
                let old = self.pickup_front;
                self.pickup_front = slot;
                diagnostics::action(
                    EditorAction::FrontPickup {
                        old,
                        new: slot,
                        input,
                    },
                    if old == slot {
                        Disposition::NoOp
                    } else {
                        Disposition::Applied
                    },
                );
            }
        });
        self.model_control(ui, slot, "pickup");
        self.standard_pickup_positions(ui, slot);
        if ui.available_width() >= 130.0 {
            ui.spacing_mut().slider_width = (ui.available_width() - 100.0).clamp(30.0, 190.0);
        } else {
            ui.spacing_mut().slider_width = 40.0;
        }
        for ((parameter, label), format) in variax_workbench::variax_inspection::PICKUP_FIELDS
            .into_iter()
            .zip([
                ValueFormat::POSITION,
                ValueFormat::ANGLE,
                ValueFormat::LEVEL,
            ])
        {
            ui.label(label);
            self.float_control(ui, slot, parameter, "", format);
        }
    }

    pub(super) fn guitar_workspace(
        &mut self,
        services: &mut EditorServices<'_>,
        ui: &mut egui::Ui,
    ) {
        let viewport = ui.available_rect_before_wrap().intersect(ui.clip_rect());
        if let Some(notice) = self.firmware_notice {
            use variax_workbench::ui::theme;
            let color = if notice.variax_500_editor_connected() {
                theme::MUTED
            } else {
                theme::AMBER
            };
            ui.colored_label(color, notice.message());
        }
        #[cfg(feature = "usb")]
        if self.device_sync.stopped_after_store() {
            ui.label("Guitar actions are paused after an unverified store. Follow the store recovery instructions before using the guitar again.");
        }
        if self.document.is_none() {
            ui.horizontal_wrapped(|ui| services.show_family_actions(ui, self));
            self.device_edit_controls(ui);
            guitar_panel().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    #[cfg(feature = "usb")]
                    self.download_button(ui);
                    ui.add_enabled_ui(!self.is_reading() && self.pending.is_none(), |ui| {
                        if let Some(trace) =
                            diagnostics::command_button(&ui.button("Open file…"), Command::OpenFile)
                        {
                            Self::with_operation(&trace, || self.open_dialog(ui.ctx(), services));
                        }
                        if self.preferences_path.is_some()
                            && let Some(trace) = diagnostics::command_button(
                                &ui.button("Open library backup…"),
                                Command::OpenLibraryBackup,
                            )
                        {
                            Self::with_operation(&trace, || {
                                self.choose_library_backup(ui.ctx(), services)
                            });
                        }
                        if self.connection_status.is_none()
                            && self.preferences_path.is_some()
                            && let Some(trace) = diagnostics::command_button(
                                &ui.button("Choose factory firmware…"),
                                Command::OpenFactoryArchive,
                            )
                        {
                            Self::with_operation(&trace, || {
                                self.choose_factory_archive(ui.ctx(), services)
                            });
                        }
                        self.preference_button(ui);
                    });
                });
            });
            return;
        }
        let available = !self.file_read_blocked() && !self.blocking_prompt();
        if self
            .document
            .as_ref()
            .and_then(EditorDocument::selected_preset)
            .is_none()
        {
            ui.horizontal_wrapped(|ui| services.show_family_actions(ui, self));
            self.device_edit_controls(ui);
            guitar_panel().show(ui, |ui| {
                self.empty_collection(ui, available, services);
                ui.add_enabled_ui(available, |ui| self.preference_button(ui));
            });
            return;
        }
        if let Some(trace) = self.guitar_header(ui, available) {
            Self::with_operation(&trace, || self.choose_library_backup(ui.ctx(), services));
        }
        #[cfg(feature = "usb")]
        let available = available && !self.live_edit.selecting();
        self.slot_file_actions(services, ui, available);
        let editable = self
            .document
            .as_ref()
            .is_some_and(|document| matches!(document.preset().device_id(), 0x70000 | 0x70004));
        let can_edit = editable && available;
        if !editable {
            ui.label("Editing supports legacy electric Variax presets.");
        }

        use variax_workbench::ui::editor_layout::bottom_band_regions;

        // The bank and model header can grow its UI past the viewport.
        let workspace = ui.available_rect_before_wrap().intersect(viewport);
        if !workspace.is_positive() {
            return;
        }
        let regions = bottom_band_regions(
            workspace,
            self.body_placement().art,
            self.has_twelve_string(),
        );
        let mut body = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("guitar-body")
                .max_rect(regions.body),
        );
        body.set_clip_rect(viewport.intersect(regions.body));
        self.guitar(&mut body, regions.body.height(), can_edit);

        let mut inspector = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("guitar-inspector")
                .max_rect(regions.inspector),
        );
        inspector.set_clip_rect(viewport.intersect(regions.inspector));
        egui::Frame::new()
            .inner_margin(10)
            .corner_radius(theme::RADIUS_PANEL)
            .fill(theme::PANEL)
            .stroke(egui::Stroke::new(1.0_f32, theme::LINE))
            .show(&mut inspector, |ui| {
                ui.set_min_size(ui.available_size());
                self.controls(ui, available, can_edit);
            });

        let mut tuning = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("guitar-tuning")
                .max_rect(regions.tuning),
        );
        tuning.set_clip_rect(viewport.intersect(regions.tuning));
        // The scroll limit must use the visible band even when it is shorter
        // than egui's default minimum viewport.
        egui::ScrollArea::vertical()
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .show(&mut tuning, |ui| {
                self.fretboard(ui, can_edit, regions.twelve_string_width)
            });
        #[cfg(test)]
        {
            self.workspace_cards = Some((regions.body, regions.inspector));
            self.workspace_tuning = Some(regions.tuning);
        }
        ui.advance_cursor_after_rect(workspace);
    }

    fn unsynced_close_count(&self) -> usize {
        #[cfg(feature = "usb")]
        {
            let count = |document: &EditorDocument| {
                document
                    .banks()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(bank, _)| document.modified_guitar_models(bank).count())
                    .sum::<usize>()
            };
            let active = self
                .document
                .as_ref()
                .filter(|_| self.has_current_guitar_library())
                .map_or(0, count);
            let parked = self.parked_library.as_ref().filter(|library| {
                library
                    .origin
                    .as_ref()
                    .is_some_and(|origin| origin.belongs_to(self.connected_library_attachment()))
            });
            active + parked.map_or(0, |library| count(&library.document))
        }
        #[cfg(not(feature = "usb"))]
        {
            0
        }
    }

    fn parked_offline_bundle_dirty(&self) -> bool {
        self.parked_library.as_ref().is_some_and(|library| {
            if !library.document.is_dirty() {
                return false;
            }
            #[cfg(feature = "usb")]
            if library
                .origin
                .as_ref()
                .is_some_and(|origin| origin.belongs_to(self.connected_library_attachment()))
            {
                return false;
            }
            true
        })
    }

    fn guitar_parked_close(&mut self, services: &mut EditorServices<'_>, ui: &mut egui::Ui) {
        let collection = self
            .parked_library
            .as_ref()
            .and_then(|library| library.document.bundle())
            .is_some_and(|bundle| !bundle.fixed);
        ui.label(bundle_close_message(collection));
        match Self::close_save_choice(ui, services, None) {
            Some(Decision::Save) => self.save_parked_library(ui.ctx(), services),
            Some(Decision::Discard) => self.continue_pending(ui.ctx(), services),
            Some(Decision::Cancel) => self.cancel_pending(services),
            _ => {}
        }
    }

    fn save_parked_library(&mut self, ctx: &egui::Context, services: &mut EditorServices<'_>) {
        let Some(library) = self.parked_library.as_mut() else {
            return;
        };
        if let Some(path) = library.path.as_ref() {
            let result = library.document.save_open_file(path);
            self.finish_parked_library_save(ctx, services, result);
            return;
        }
        let extension = library.document.extension();
        let continuation = ctx.clone();
        diagnostics::request_picker(
            services,
            ctx,
            PickRequest::SaveWorkbenchFile {
                name: format!("Variax Library.{extension}"),
                extension: extension.into(),
            },
            Command::SaveAs,
            move |editor, path, services| {
                let Some(path) = path else {
                    editor.cancel_pending(services);
                    return Disposition::Cancelled;
                };
                let result = editor
                    .parked_library
                    .as_mut()
                    .ok_or("The library is closed.".to_owned())
                    .and_then(|library| {
                        library
                            .document
                            .save_as_with_replace(&path, services.replace_selected_file)?;
                        library.path = Some(library.document.source.clone());
                        Ok(())
                    });
                let saved = result.is_ok();
                editor.finish_parked_library_save(&continuation, services, result);
                diagnostics::applied_or_failed(saved)
            },
        );
    }

    fn finish_parked_library_save(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        result: Result<(), String>,
    ) {
        services.close_save(diagnostics::applied_or_failed(result.is_ok()));
        match result {
            Ok(()) => self.continue_pending(ctx, services),
            Err(error) => {
                self.error = Some(error);
                self.abort_failed_ask_save(services);
            }
        }
    }

    fn guitar_unsynced_close(&mut self, services: &mut EditorServices<'_>, ui: &mut egui::Ui) {
        ui.label(unsynced_quit_message(
            "Variax Workbench",
            "Model",
            self.unsynced_close_count(),
        ));
        let unavailable = "Save is unavailable for unstored guitar changes.";
        match Self::close_save_choice(ui, services, Some(unavailable)) {
            Some(Decision::Cancel) => self.cancel_pending(services),
            Some(Decision::Discard) => {
                if services.close_discards.is_some() {
                    services.defer_discard::<Self>(egui::Id::new("variax-device-changes"), |_| {});
                }
                if !self.parked_offline_bundle_dirty() {
                    services.close = CloseResult::Ready;
                    self.pending = None;
                    self.pending_trace = None;
                }
            }
            _ => {}
        }
    }

    fn current_patch_actions(&mut self, ui: &mut egui::Ui, available: bool) {
        use CurrentPatchAction::{Copy, CopyToSwap, Paste, PasteSwap, Swap};
        let menu = ui.add_enabled_ui(available, |ui| {
            ui.menu_button("Model settings", |ui| {
                for (label, command, action) in [
                    ("Copy All Settings", Command::CopyCurrentPatch, Copy),
                    ("Paste All Settings", Command::PasteCurrentPatch, Paste),
                    (
                        "Copy to Swap Buffer",
                        Command::CopyCurrentPatchToSwap,
                        CopyToSwap,
                    ),
                    (
                        "Paste Swap Buffer",
                        Command::PasteCurrentPatchFromSwap,
                        PasteSwap,
                    ),
                    ("Swap with Swap Buffer", Command::SwapCurrentPatch, Swap),
                ] {
                    let response = ui.button(label);
                    if let Some(trace) = diagnostics::command_button(&response, command) {
                        Self::with_operation(&trace, || {
                            let result = self
                                .document
                                .as_mut()
                                .ok_or_else(|| "Select a Variax model first.".to_owned())
                                .and_then(|document| {
                                    self.current_patch_buffers.apply(document, action)
                                });
                            let outcome = match result {
                                Ok(true) => Disposition::Applied,
                                Ok(false) => Disposition::NoOp,
                                Err(error) => {
                                    self.error = Some(error);
                                    Disposition::Failed
                                }
                            };
                            diagnostics::command_result(command, outcome);
                        });
                        ui.close();
                    }
                }
            })
        });
        diagnostics::button(&menu.inner.response, Command::OpenCurrentPatchMenu);
    }

    fn device_edit_controls(&mut self, ui: &mut egui::Ui) {
        #[cfg(feature = "usb")]
        if self.connection_status.is_some() {
            self.follow_panel(ui);
        }
        #[cfg(not(feature = "usb"))]
        let _ = ui;
    }

    pub(super) fn variax_pending_dialog(
        &mut self,
        services: &mut EditorServices<'_>,
        ctx: &egui::Context,
    ) {
        if let Some((continuing, trace)) = self.save_name_prompt.clone() {
            Self::with_operation(&trace, || {
                self.show_save_name_prompt(services, ctx, continuing);
            });
            return;
        }
        if self.pending.is_some() || self.new_file.is_some() {
            let trace = self
                .pending_trace
                .clone()
                .unwrap_or_else(diagnostics::begin);
            Self::with_operation(&trace, || self.unsaved_dialog(services, ctx));
        }
    }

    fn show_save_name_prompt(
        &mut self,
        services: &mut EditorServices<'_>,
        ctx: &egui::Context,
        continuing: bool,
    ) {
        egui::Window::new("Rename?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                self.save_name_controls(ui, services, ctx, continuing);
            });
    }

    fn save_name_controls(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
        ctx: &egui::Context,
        continuing: bool,
    ) {
        ui.label("Would you like to rename this file to match the Model name?");
        ui.horizontal(|ui| {
            for (label, key, decision, save) in [
                ("Rename", "rename", Decision::MatchFilename, Some(true)),
                (
                    "Keep name",
                    "keep-name",
                    Decision::KeepFilename,
                    Some(false),
                ),
                ("Cancel", "cancel-name", Decision::Cancel, None),
            ] {
                let response = ui.button(label);
                #[cfg(test)]
                services.prompt_buttons.insert(key, response.rect);
                #[cfg(not(test))]
                let _ = key;
                if diagnostics::decision(&response, Dialog::MatchFilename, decision) {
                    self.save_name_prompt = None;
                    match save {
                        Some(match_name) => {
                            self.finish_named_save(ctx, services, match_name, continuing)
                        }
                        None => {
                            diagnostics::command_result(Command::Save, Disposition::Cancelled);
                            if continuing {
                                self.cancel_pending(services);
                            }
                        }
                    }
                }
            }
        });
    }

    fn unsaved_dialog(&mut self, services: &mut EditorServices<'_>, ctx: &egui::Context) {
        egui::Window::new("Save Changes?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| self.unsaved_controls(services, ctx, ui));
    }

    fn unsaved_controls(
        &mut self,
        services: &mut EditorServices<'_>,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
    ) {
        let closing = matches!(self.pending, Some(GuitarPending::Quit));
        let saving_patch = closing
            || matches!(self.pending, Some(GuitarPending::Open(_)))
            || matches!(self.pending, Some(GuitarPending::Select(..)))
            || self.waiting_for_follow_save()
            || self
                .new_file
                .as_ref()
                .is_some_and(|new| matches!(new.command(), Command::NewModel));
        let save_open = saving_patch && self.source_path.is_some();
        if closing && let Some(bundle) = self.document.as_ref().and_then(EditorDocument::bundle) {
            ui.label(bundle_close_message(!bundle.fixed));
        } else {
            let filename = self.source_path.as_deref().and_then(Path::file_name);
            let patch = if self
                .document
                .as_ref()
                .is_some_and(EditorDocument::has_unassigned_working_buffer)
            {
                "tone"
            } else {
                "Model"
            };
            ui.label(ask_save_message(filename, patch));
        }
        if let Some(error) = &self.error {
            ui.label(error);
        }
        let choice = if closing {
            Self::close_save_choice(ui, services, None)
        } else {
            ui.horizontal(|ui| {
                let save = ui.button("Yes");
                let discard = ui.button("No");
                let cancel = ui.button("Cancel");
                Self::ask_save_choice(services, &save, &discard, &cancel)
            })
            .inner
        };
        match choice {
            Some(Decision::Cancel) => {
                #[cfg(feature = "usb")]
                let restore = matches!(
                    self.pending,
                    Some(GuitarPending::Open(OpenDestination::File))
                ) && self.opened_candidate.as_ref().is_some_and(|document| {
                    document.banks().is_none()
                        && document
                            .selected_preset()
                            .is_some_and(PresetFile::is_legacy_electric)
                });
                #[cfg(feature = "usb")]
                let trace = self.pending_trace.clone();
                self.cancel_pending(services);
                #[cfg(feature = "usb")]
                if restore {
                    self.restore_declined_open(&trace.unwrap_or_else(diagnostics::begin));
                }
            }
            Some(Decision::Save) => {
                if save_open {
                    self.save_file(ctx, services, true);
                } else {
                    self.save_dialog(ctx, services, true);
                }
            }
            Some(Decision::Discard) => {
                if closing && services.close_discards.is_some() {
                    services.defer_discard::<Self>(egui::Id::new("variax-tab"), |_| {});
                    if self.ask_save_needed()
                        && (self.unsynced_close_count() > 0 || self.parked_offline_bundle_dirty())
                    {
                        return;
                    }
                }
                if let Some(document) = &mut self.document {
                    document.discard_unassigned_working_changes();
                }
                self.continue_pending(ctx, services);
            }
            _ => {}
        }
    }

    fn close_save_choice(
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
        save_unavailable: Option<&str>,
    ) -> Option<Decision> {
        let buttons = chrome::close_buttons(ui, save_unavailable);
        Self::ask_save_choice(
            services,
            &buttons.save,
            &buttons.discard,
            &buttons.keep_editing,
        )
    }

    fn ask_save_choice(
        services: &mut EditorServices<'_>,
        save: &egui::Response,
        discard: &egui::Response,
        cancel: &egui::Response,
    ) -> Option<Decision> {
        #[cfg(not(test))]
        let _ = services;
        let choices = [
            (save, "save", Decision::Save),
            (discard, "discard", Decision::Discard),
            (cancel, "cancel", Decision::Cancel),
        ];
        choices.into_iter().find_map(|(response, key, decision)| {
            #[cfg(test)]
            services.prompt_buttons.insert(key, response.rect);
            #[cfg(not(test))]
            let _ = key;
            diagnostics::decision(response, Dialog::UnsavedChanges, decision).then_some(decision)
        })
    }

    fn waiting_for_follow_save(&self) -> bool {
        #[cfg(feature = "usb")]
        if matches!(self.pending, Some(GuitarPending::Follow(_))) {
            return true;
        }
        false
    }

    fn cancel_pending(&mut self, services: &mut EditorServices<'_>) {
        let declined_browser = matches!(
            self.pending,
            Some(GuitarPending::Open(OpenDestination::Browser))
        );
        #[cfg(feature = "usb")]
        if matches!(
            self.pending,
            Some(GuitarPending::Open(OpenDestination::EditBuffer))
        ) {
            self.cancel_get_edit_buffer();
        }
        #[cfg(feature = "usb")]
        if let Some(GuitarPending::Follow(position)) = self.pending {
            let trace = self.pending_trace.take().unwrap_or_else(diagnostics::begin);
            Self::with_operation(&trace, || self.cancel_follow_selection(position));
        }
        #[cfg(feature = "usb")]
        if let Some(GuitarPending::Select(position, _)) = self.pending {
            let trace = self.pending_trace.take().unwrap_or_else(diagnostics::begin);
            Self::with_operation(&trace, || self.cancel_follow_selection(position));
        }
        if matches!(self.pending, Some(GuitarPending::Quit)) {
            services.close = CloseResult::Cancelled;
        }
        if let Some(command) = self
            .new_file
            .as_ref()
            .map(NewFile::command)
            .or_else(|| self.pending.as_ref().and_then(GuitarPending::command))
        {
            diagnostics::command_result(command, Disposition::Cancelled);
        }
        self.pending = None;
        self.pending_trace = None;
        self.new_file = None;
        self.library_import = None;
        self.opened_candidate = None;
        if declined_browser {
            self.decline_browser_load();
        }
    }

    fn continue_pending(&mut self, ctx: &egui::Context, services: &mut EditorServices<'_>) {
        let trace = self.pending_trace.take().unwrap_or_else(diagnostics::begin);
        Self::with_operation(&trace, || self.resume_pending(ctx, services));
    }

    fn resume_pending(&mut self, _ctx: &egui::Context, services: &mut EditorServices<'_>) {
        if self.new_file.is_some() {
            self.create_pending_file();
            return;
        }
        if (matches!(self.pending, Some(GuitarPending::Select(..)))
            || self.waiting_for_follow_save())
            && self
                .document
                .as_ref()
                .is_some_and(EditorDocument::has_unassigned_working_buffer)
        {
            self.source_path = None;
        }
        match self.pending.take() {
            Some(GuitarPending::Open(OpenDestination::File)) => {
                if let Some(document) = self.opened_candidate.take() {
                    let disposition = self.dispatch_open_candidate(document);
                    diagnostics::command_result(Command::OpenFile, disposition);
                }
            }
            Some(GuitarPending::Open(OpenDestination::Library)) => self.return_to_library(),
            Some(GuitarPending::Open(OpenDestination::Browser)) => self.continue_browser_load(),
            Some(GuitarPending::Open(OpenDestination::Backup)) => {
                self.adopt_imported_library();
            }
            #[cfg(feature = "usb")]
            Some(GuitarPending::Open(OpenDestination::Download)) => self.open_download(),
            #[cfg(feature = "usb")]
            Some(GuitarPending::Open(OpenDestination::EditBuffer)) => self.accept_get_edit_buffer(),
            Some(GuitarPending::Select(position, input)) => {
                let trace = diagnostics::begin();
                self.select_library_position(None, Some(position), Some(input), "", true, &trace);
            }
            #[cfg(feature = "usb")]
            Some(GuitarPending::Follow(position)) => self.continue_follow_selection(position),
            #[cfg(test)]
            Some(GuitarPending::ReadCurrent) => self.launch_read(),
            Some(GuitarPending::Quit) => services.finish_close_if(true),
            None => {}
        }
    }
}

#[cfg(test)]
impl Drop for VariaxEditor {
    fn drop(&mut self) {
        if let Some((cancel, worker)) = self.read_worker.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = worker.join();
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum GuitarPending {
    Open(OpenDestination),
    Select((usize, usize), WidgetInput),
    #[cfg(feature = "usb")]
    Follow((usize, usize)),
    #[cfg(test)]
    ReadCurrent,
    Quit,
}

impl GuitarPending {
    fn command(&self) -> Option<Command> {
        match self {
            Self::Open(OpenDestination::File) => Some(Command::OpenFile),
            Self::Open(OpenDestination::Library) => Some(Command::ReturnToLibrary),
            Self::Open(OpenDestination::Browser) => Some(Command::EditLibraryModel),
            Self::Open(OpenDestination::Backup) => Some(Command::OpenLibraryBackup),
            #[cfg(feature = "usb")]
            Self::Open(OpenDestination::Download) => Some(Command::OpenDownloadedLibrary),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum OpenDestination {
    File,
    Library,
    Browser,
    Backup,
    #[cfg(feature = "usb")]
    Download,
    #[cfg(feature = "usb")]
    EditBuffer,
}

impl FamilyTab for VariaxEditor {
    #[cfg(feature = "usb")]
    fn reconnect_pending(&self) -> bool {
        VariaxEditor::reconnect_pending(self)
    }
    #[cfg(feature = "usb")]
    fn poll_same_guitar_reconnect(
        &mut self,
        ctx: &egui::Context,
        trace: &diagnostics::Operation,
    ) -> crate::editor::tabs::ReconnectProgress {
        VariaxEditor::poll_same_guitar_reconnect(self, ctx, trace)
    }
    #[cfg(feature = "usb")]
    fn reject_guitar_reconnect(&mut self, trace: &diagnostics::Operation) {
        VariaxEditor::reject_guitar_reconnect(self, trace);
    }
    #[cfg(feature = "usb")]
    fn fail_guitar_reconnect(&mut self, trace: &diagnostics::Operation) {
        VariaxEditor::fail_guitar_reconnect(self, trace);
    }
    fn observe_sync_pending(&mut self, pending: bool) {
        self.shared_sync_pending = pending;
    }
    fn sync_library_empty(&self) -> bool {
        self.document.is_none()
    }
    fn sync_labels(&self) -> Option<crate::editor::tabs::SyncLabels> {
        Some(crate::editor::tabs::SyncLabels {
            resource: "guitar",
            library: "guitar library",
            cancel: "Cancel guitar read",
        })
    }
    fn show_file_during_sync(&self) -> bool {
        self.source_path.is_some() || self.dirty()
    }
    #[cfg(feature = "usb")]
    fn local_sync_phase(&self) -> Option<crate::editor::shell::sync_presentation::Phase> {
        VariaxEditor::local_sync_phase(self)
    }
    #[cfg(feature = "usb")]
    fn cancel_local_sync(&mut self) {
        VariaxEditor::cancel_local_sync(self);
    }
    #[cfg(feature = "usb")]
    fn local_sync_cleanup_failed(&self) -> bool {
        VariaxEditor::local_sync_cleanup_failed(self)
    }
    fn general_preferences_changed(&mut self) {
        use variax_workbench::variax_preferences::{EditorFamily, load, settings_path};
        if let Some(path) = &self.preferences_path
            && let Ok(settings) = load(&settings_path(path))
        {
            self.double_click_opens_editor = settings.double_click_opens_editor;
            if let Some(home) = EditorFamily::Variax.library_home(&settings) {
                self.update_library_home(home);
            }
        }
    }
    fn editor_window(
        &mut self,
        ctx: &egui::Context,
        window: crate::editor::tabs::EditorWindow,
    ) -> bool {
        use crate::editor::tabs::EditorWindow;
        if !self.has_document() {
            return false;
        }
        match window {
            EditorWindow::Editor => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
            EditorWindow::ShowLibrarian => {
                self.librarian_visible = true;
                self.librarian_focus = true;
            }
            EditorWindow::HideLibrarian => self.librarian_visible = false,
        }
        true
    }

    fn show(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        self.guitar_workspace(services, ui);
        self.show_librarian(ui.ctx(), services, ui.is_enabled());
    }
    fn pending_changes(&self) -> crate::editor::tabs::PendingChanges {
        let mut summary = self.browser_changes();
        summary.extend(self.current_editor_pending_changes());
        if let Some(parked) = &self.parked_library {
            summary.extend(
                parked
                    .document
                    .pending_changes()
                    .into_iter()
                    .map(|item| format!("Library · {item}")),
            );
        }
        summary
    }
    fn close_prompt_title(&self, services: &EditorServices<'_>) -> &'static str {
        if self.save_name_prompt.is_some() {
            "Rename?"
        } else if (self.unsynced_close_count() > 0 || self.parked_offline_bundle_dirty())
            && (!self.ask_save_needed() || services.discard_approved(egui::Id::new("variax-tab")))
            || self
                .document
                .as_ref()
                .is_some_and(|doc| doc.bundle().is_some())
        {
            "Are you sure?"
        } else {
            "Save Changes?"
        }
    }

    fn close_prompt(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        if self.browser_quit_prompt(ui, services) {
            return;
        }
        if self.has_browser_close_context() && self.current_editor_pending_changes().is_empty() {
            services.finish_close_if(true);
            return;
        }
        if self.pending.is_none() {
            self.pend(GuitarPending::Quit);
        }
        let trace = self
            .pending_trace
            .clone()
            .unwrap_or_else(diagnostics::begin);
        let ctx = ui.ctx().clone();
        Self::with_operation(&trace, || {
            if let Some((continuing, _)) = self.save_name_prompt.as_ref() {
                self.save_name_controls(ui, services, &ctx, *continuing);
            } else if self.ask_save_needed()
                && !services.discard_approved(egui::Id::new("variax-tab"))
            {
                self.unsaved_controls(services, &ctx, ui);
            } else if self.unsynced_close_count() > 0
                && !services.discard_approved(egui::Id::new("variax-device-changes"))
            {
                self.guitar_unsynced_close(services, ui);
            } else if self.parked_offline_bundle_dirty() {
                self.guitar_parked_close(services, ui);
            } else {
                self.unsaved_controls(services, &ctx, ui);
            }
        });
    }
    #[cfg(feature = "usb")]
    fn begin_close(&mut self) {
        self.live_edit.stop();
        self.follow
            .begin_close(variax_workbench::session_log::ConnectionReason::TabClosed);
    }
    #[cfg(feature = "usb")]
    fn begin_quit(&mut self) {
        self.live_edit.stop();
        self.follow
            .begin_close(variax_workbench::session_log::ConnectionReason::ApplicationQuit);
    }
    #[cfg(feature = "usb")]
    fn poll_close(&mut self) -> std::task::Poll<crate::editor::tabs::CloseRelease> {
        self.follow.poll_close()
    }
    fn status(&self) -> (&str, Option<&str>) {
        #[cfg(feature = "usb")]
        if self.live_edit.waiting && self.live_edit.background_send() {
            return ("Waiting for the guitar…", self.error.as_deref());
        }
        (&self.status, self.error.as_deref())
    }
    fn source_path(&self) -> Option<&Path> {
        self.source_path.as_deref()
    }
    fn save_copy(&mut self, ctx: &egui::Context, services: &mut EditorServices<'_>) {
        self.save_dialog(ctx, services, false);
    }
    fn undo(&mut self) {
        VariaxEditor::undo(self);
    }
    fn redo(&mut self) {
        VariaxEditor::redo(self);
    }

    fn history_available(&self, action: HistoryAction) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.can_restore(action))
    }

    fn run_history(&mut self, action: HistoryAction, trace: &diagnostics::Operation) {
        self.history_action(action, trace);
    }
    fn observe_device(&mut self, device: Option<&crate::editor::tabs::DeviceTab>) {
        self.observe_device_state(device, None);
    }
    fn observe_device_with_operation(
        &mut self,
        device: Option<&crate::editor::tabs::DeviceTab>,
        trace: &diagnostics::Operation,
    ) {
        self.observe_device_state(device, Some(trace));
    }
    fn poll(&mut self, ctx: &egui::Context) {
        #[cfg(feature = "usb")]
        {
            self.poll_device_sync(ctx);
            // Apply any queued disconnect before accepting a completed download.
            self.observe_follow(ctx);
            #[cfg(test)]
            if ctx
                .data(|data| data.get_temp::<u8>(egui::Id::new("test-held-startup-frame")))
                .is_some()
            {
                let mode = ctx
                    .data(|data| data.get_temp::<u8>(egui::Id::new("test-held-startup-frame")))
                    .unwrap();
                refresh::tests::use_held_startup_frame_fixture(self, mode);
            } else if ctx
                .data(|data| {
                    data.get_temp::<bool>(egui::Id::new("test-shell-variax-checked-startup"))
                })
                .unwrap_or(false)
            {
                refresh::tests::use_startup_refresh_fixture(self);
            } else if ctx
                .data(|data| data.get_temp::<bool>(egui::Id::new("test-shell-variax-download")))
                .unwrap_or(false)
            {
                refresh::tests::allow_fake_automatic_download(self);
            } else {
                self.start_automatic_download();
            }
            self.poll_refresh(ctx);
            self.advance_follow(ctx);
            self.poll_edit_buffer(ctx);
            self.open_queued_sync();
        }
        #[cfg(all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows", test)
        ))]
        self.poll_string_volume(ctx);
        #[cfg(test)]
        self.poll_read();
        if self.is_reading() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
    #[cfg(feature = "usb")]
    fn has_session_library(&self) -> bool {
        self.has_session_library()
    }
    #[cfg(feature = "usb")]
    fn connection_sync_admission(&self, consent: bool) -> crate::editor::tabs::SyncAdmission {
        self.connection_sync_admission(consent)
    }
    #[cfg(feature = "usb")]
    fn start_connection_sync(
        &mut self,
        _ctx: &egui::Context,
        trace: &diagnostics::Operation,
    ) -> Result<(), String> {
        self.start_connection_sync(trace)
    }
    #[cfg(feature = "usb")]
    fn connection_sync_update(&mut self) -> Option<crate::editor::tabs::SyncUpdate> {
        self.connection_sync_update()
    }
    #[cfg(feature = "usb")]
    fn permit_connection_retry(&mut self) {
        self.permit_connection_retry();
    }
    #[cfg(feature = "usb")]
    fn cancel_connection_sync(&mut self) {
        VariaxEditor::cancel_connection_sync(self);
    }
    #[cfg(feature = "usb")]
    fn take_device_event(&mut self) -> Option<crate::editor::tabs::DeviceEvent> {
        self.follow
            .take_device_event()
            .or_else(|| self.take_refresh_warning())
    }
    fn local_prompt(&mut self, ctx: &egui::Context, services: &mut EditorServices<'_>) {
        self.variax_pending_dialog(services, ctx);
        self.preference_dialog(ctx, services);
        self.tuning_presets_dialog(ctx);
        self.slot_replacement_dialog(services, ctx);
        self.slot_transfer_dialog(services, ctx);
        self.direct_transfer_dialog(ctx);
        self.library_edit_dialog(ctx, services);
        self.pickup_position_dialog(ctx, services);
        self.rename_bank_dialog(services, ctx);
        #[cfg(feature = "usb")]
        {
            self.refresh_confirmation(ctx);
            self.sync_dialog(ctx);
            self.follow.dsp_overload_dialog(ctx);
        }
        #[cfg(all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows", test)
        ))]
        self.string_volume_dialog(ctx);
    }
    fn busy(&self) -> bool {
        #[cfg(feature = "usb")]
        if self.live_edit.busy() {
            return true;
        }
        self.is_reading()
    }
    fn menu_busy(&self) -> bool {
        self.shows_operation_progress()
    }
    fn file_menu_busy(&self) -> bool {
        self.menu_busy() && !self.file_edit_during_sync()
    }
    fn history_while_busy(&self, _action: HistoryAction) -> bool {
        self.file_edit_during_sync()
    }
    #[cfg(feature = "usb")]
    fn wait_for_live_send(&mut self) -> bool {
        if self.live_edit.background_send() {
            self.live_edit.waiting = true;
            true
        } else {
            false
        }
    }
    fn shows_operation_progress(&self) -> bool {
        #[cfg(feature = "usb")]
        if self.live_edit.shows_operation_progress() {
            return true;
        }
        self.is_reading()
    }
    fn cancel_operation(&mut self) {
        self.cancel_read();
        #[cfg(feature = "usb")]
        {
            self.live_edit.stop();
            self.device_sync.dismiss_queued_sync();
        }
        #[cfg(all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows", test)
        ))]
        self.string_volume.cancel();
    }
    fn blocking_prompt(&self) -> bool {
        #[cfg(feature = "usb")]
        if self.follow.dsp_overload_pending() {
            return true;
        }
        self.blocking_editor_prompt()
    }
    fn actions(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
    ) -> Option<variax_workbench::session_log::ShellAction> {
        use variax_workbench::session_log::ShellAction;
        let save = super::shell::toolbar_command(ui, "Save", self.has_document()).clicked();
        let save_as = super::shell::toolbar_command(ui, "Save As…", self.has_document()).clicked();
        self.new_file_menu(ui, services);
        #[cfg(feature = "usb")]
        ui.add_enabled_ui(!self.is_reading() && !self.shared_sync_pending, |ui| {
            self.sync_button(ui);
            self.open_download_button(ui);
            let ready = self.download_target_ready();
            if self.connection_status.is_some() {
                let menu = ui.menu_button("Guitar actions", |ui| {
                    if ready
                        && !self.shared_sync_pending
                        && self.document.is_some()
                        && self.download_button(ui).clicked()
                    {
                        ui.close();
                    }
                    self.backup_bundle_button(ui, services);
                    self.edit_buffer_actions(ui);
                    #[cfg(any(
                        target_os = "linux",
                        target_os = "macos",
                        target_os = "windows",
                        test
                    ))]
                    self.string_volume_button(ui);
                });
                diagnostics::button(&menu.response, Command::OpenGuitarMenu);
            }
        });
        if save {
            Some(ShellAction::Save)
        } else {
            save_as.then_some(ShellAction::SaveAs)
        }
    }
}

pub(super) struct Family;

pub(super) const FAMILY: Family = Family;

impl ProductFamily for Family {
    fn info(&self) -> FamilyInfo {
        FamilyInfo {
            id: "variax",
            title: "Variax Workbench",
            new_label: "Variax",
            extensions: &["vwm", "vwb", "l6c"],
            ceiling: variax_workbench::document::FILE_BYTES_CEILING,
        }
    }

    fn claims(&self, bytes: &[u8]) -> bool {
        if matches!(bytes.get(8..12), Some(b"L6BA" | b"L6CO")) {
            variax_workbench::bundle::BundleFile::parse(bytes.to_vec()).is_ok_and(|file| {
                let mut patches = file
                    .banks()
                    .iter()
                    .flat_map(|bank| bank.presets())
                    .peekable();
                if patches.peek().is_some() {
                    patches.all(PresetFile::is_legacy_electric)
                } else {
                    file.is_empty_collection()
                }
            })
        } else {
            PresetFile::parse(bytes.to_vec()).is_ok_and(|patch| patch.is_legacy_electric())
        }
    }

    fn open(
        &self,
        defaults: &EditorDefaults,
        source: TabSource,
    ) -> Result<Box<dyn FamilyTab>, String> {
        let mut editor = VariaxEditor::new(defaults);
        match source {
            TabSource::New => {
                editor.load_initial_library(defaults);
                #[cfg(feature = "usb")]
                {
                    editor.startup_fallback = editor.library_origin.is_some();
                }
            }
            TabSource::File(path, bytes) => {
                editor.adopt_document(EditorDocument::from_file_bytes(bytes, &path)?, Some(&path));
                editor.status = format!("Opened {}", path.display());
            }
        }
        editor.tab = match defaults.startup_panel {
            Some("body") => Tab::Body,
            Some("pickups") => Tab::Pickups,
            Some("controls") => Tab::Controls,
            _ => editor.tab,
        };
        Ok(Box::new(editor))
    }

    fn help(&self, ui: &mut egui::Ui) {
        guitar::milestones(ui);
    }
}
