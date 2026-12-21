//! Variax offline editor state and document history.
use crate::{
    History, HistoryAction,
    bundle::{Bank, BundleFile},
    preset::PresetFile,
    session_patch::SessionCopies,
};
#[cfg(test)]
use std::fs;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

pub use crate::shared::document::{save_editor_copy, save_new, save_new_from};

mod browser;
pub use browser::{LibraryDirectory, is_library_file};
mod transfers;
use transfers::SlotBuffers;
pub use transfers::{CollectionEdit, LibraryTransfer, SlotBuffer, save_selected_variax_models};

pub fn with_file_extension(path: PathBuf, extension: &str) -> PathBuf {
    if path
        .extension()
        .is_some_and(|current| current.eq_ignore_ascii_case(extension))
    {
        path
    } else {
        let mut name = path.into_os_string();
        name.push(".");
        name.push(extension);
        name.into()
    }
}

#[derive(Clone)]
struct SelectedBundle {
    file: Arc<BundleFile>,
    bank: usize,
    preset: usize,
    bank_selected: bool,
    slot_selected: bool,
    working_buffer: bool,
    working_matches: Option<u8>,
}

#[derive(Clone)]
struct DocumentState {
    preset: Option<PresetFile>,
    bundle: Option<SelectedBundle>,
    buffers: SlotBuffers,
    pasted_positions: BTreeSet<(usize, usize)>,
}
impl DocumentState {
    fn same_contents(&self, other: &Self) -> bool {
        self.bytes() == other.bytes()
            && self.bundle.as_ref().map(|bundle| bundle.file.as_bytes())
                == other.bundle.as_ref().map(|bundle| bundle.file.as_bytes())
            && self.bundle.as_ref().is_none_or(|bundle| {
                bundle.slot_selected
                    || self.preset.as_ref().map(PresetFile::as_bytes)
                        == other.preset.as_ref().map(PresetFile::as_bytes)
            })
            && self.pasted_positions == other.pasted_positions
            && self.buffers.same_contents(&other.buffers)
    }

    fn select(&mut self, bank: usize, preset: usize) -> Result<(), String> {
        let bundle = self
            .bundle
            .as_mut()
            .ok_or("document is an individual preset")?;
        let next = bundle
            .file
            .banks()
            .get(bank)
            .and_then(|b| b.presets().get(preset))
            .ok_or("bank/preset selection is out of range")?;
        bundle.bank = bank;
        bundle.preset = preset;
        bundle.bank_selected = true;
        bundle.slot_selected = true;
        bundle.working_buffer = false;
        bundle.working_matches = None;
        self.preset = Some(next.clone());
        Ok(())
    }

    fn bytes(&self) -> &[u8] {
        self.bundle.as_ref().map_or_else(
            || self.preset.as_ref().expect("standalone model").as_bytes(),
            |b| {
                if b.working_buffer
                    && let Some(preset) = &self.preset
                {
                    preset.as_bytes()
                } else {
                    b.file.as_bytes()
                }
            },
        )
    }

    fn bank_name(&self, bank: usize) -> Option<&str> {
        self.bundle
            .as_ref()?
            .file
            .banks()
            .get(bank)
            .map(|bank| bank.name.as_str())
    }

    fn slot_bytes(&self, bank: usize, preset: usize) -> Option<&[u8]> {
        self.bundle
            .as_ref()?
            .file
            .banks()
            .get(bank)?
            .presets()
            .get(preset)
            .map(PresetFile::as_bytes)
    }
}

#[derive(Clone)]
pub struct EditorDocument {
    state: DocumentState,
    history: History<DocumentState>,
    saved: DocumentState,
    library_baseline: Option<Arc<BundleFile>>,
    verified_guitar_positions: BTreeSet<(usize, usize)>,
    verified_guitar_banks: BTreeSet<usize>,
    pub source: PathBuf,
}

// The bundle owns the session's per-position working copies. Keep the
// lookup tied to that bundle so Undo and Redo restore the same copies.
impl SessionCopies<(usize, usize)> for EditorDocument {
    type Patch = PresetFile;

    fn modified_copy(&self, (bank, slot): (usize, usize)) -> Option<&PresetFile> {
        self.slot_is_unsent(bank, slot)
            .then(|| self.slot_model(bank, slot))
            .flatten()
    }
}

struct UnsavedCopies<'a>(&'a EditorDocument);

impl SessionCopies<(usize, usize)> for UnsavedCopies<'_> {
    type Patch = PresetFile;

    fn modified_copy(&self, (bank, slot): (usize, usize)) -> Option<&PresetFile> {
        if self.0.slot_has_unsaved_changes(bank, slot) {
            self.0.slot_model(bank, slot)
        } else {
            None
        }
    }
}

impl EditorDocument {
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::from_file_bytes(read_variax_file(path)?, path)
    }

    pub fn from_file_bytes(bytes: Vec<u8>, path: &Path) -> Result<Self, String> {
        if matches!(bytes.get(8..12), Some(b"L6BA" | b"L6CO")) {
            let file = BundleFile::parse(bytes)?;
            for model in file.banks().iter().flat_map(Bank::presets) {
                validate_open_model(model)?;
            }
            Self::from_bundle(file, path.to_owned())
        } else {
            let preset = PresetFile::parse(bytes)?;
            validate_open_model(&preset)?;
            Ok(Self::from_preset(preset, path.to_owned()))
        }
    }

    pub fn from_preset(preset: PresetFile, source: PathBuf) -> Self {
        Self::from_state(
            DocumentState {
                preset: Some(preset),
                bundle: None,
                buffers: SlotBuffers::default(),
                pasted_positions: BTreeSet::new(),
            },
            source,
        )
    }

    pub fn from_bundle(file: BundleFile, source: PathBuf) -> Result<Self, String> {
        let (bank, preset) = if let Some((bank, preset)) = file
            .banks()
            .iter()
            .enumerate()
            .find_map(|(i, bank)| bank.presets().first().map(|preset| (i, preset.clone())))
        {
            (bank, Some(preset))
        } else if file.is_empty_collection() {
            (0, None)
        } else {
            return Err(
                "bank/collection contains no presets to edit; file is retained unchanged".into(),
            );
        };
        Ok(Self::from_state(
            DocumentState {
                preset,
                bundle: Some(SelectedBundle {
                    file: Arc::new(file),
                    bank,
                    preset: 0,
                    bank_selected: true,
                    slot_selected: true,
                    working_buffer: false,
                    working_matches: None,
                }),
                buffers: SlotBuffers::default(),
                pasted_positions: BTreeSet::new(),
            },
            source,
        ))
    }

    #[cfg(any(
        test,
        all(
            feature = "usb",
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        )
    ))]
    pub(crate) fn use_guitar_baseline(&mut self, baseline: BundleFile) -> Result<(), String> {
        use line6_devices::family::variax::{BANKS, PRESETS_PER_BANK};

        if !self.bundle().is_some_and(|bundle| {
            bundle.fixed
                && bundle.banks().len() == BANKS.len()
                && bundle
                    .banks()
                    .iter()
                    .all(|bank| bank.presets().len() == usize::from(PRESETS_PER_BANK))
        }) {
            return Err("Choose a complete fixed Variax library draft (.vwb).".into());
        }
        self.library_baseline = Some(Arc::new(baseline));
        Ok(())
    }

    fn from_state(state: DocumentState, source: PathBuf) -> Self {
        Self {
            saved: state.clone(),
            library_baseline: state.bundle.as_ref().map(|bundle| Arc::clone(&bundle.file)),
            verified_guitar_positions: BTreeSet::new(),
            verified_guitar_banks: BTreeSet::new(),
            history: History::new(state.clone()),
            state,
            source,
        }
    }

    /// The active model of a populated document. Use `selected_preset` when
    /// working with collections that may be empty.
    pub fn preset(&self) -> &PresetFile {
        self.selected_preset().expect("no model selected")
    }

    pub fn selected_preset(&self) -> Option<&PresetFile> {
        self.state.preset.as_ref()
    }
    pub fn as_bytes(&self) -> &[u8] {
        self.state.bytes()
    }
    pub fn bundle(&self) -> Option<&BundleFile> {
        self.state
            .bundle
            .as_ref()
            .map(|bundle| bundle.file.as_ref())
    }

    pub fn banks(&self) -> Option<&[Bank]> {
        self.bundle().map(BundleFile::banks)
    }

    /// Select a bank or folder, including a collection folder with no models.
    pub fn select_bank(&mut self, bank: usize) -> Result<(), String> {
        let bank_entry = self
            .banks()
            .and_then(|banks| banks.get(bank))
            .ok_or("bank selection is out of range")?;
        if !bank_entry.presets().is_empty() {
            return self.select(bank, 0);
        }
        self.end_gesture();
        let bundle = self.state.bundle.as_mut().expect("selected bundle");
        bundle.bank = bank;
        bundle.preset = 0;
        bundle.bank_selected = true;
        bundle.slot_selected = false;
        bundle.working_buffer = false;
        bundle.working_matches = None;
        self.state.preset = None;
        Ok(())
    }
    pub fn selection(&self) -> Option<(usize, usize)> {
        self.selected_preset()?;
        self.state
            .bundle
            .as_ref()
            .filter(|b| b.slot_selected)
            .map(|b| (b.bank, b.preset))
    }

    pub fn selected_bank(&self) -> Option<(usize, &Bank)> {
        let bundle = self.state.bundle.as_ref()?;
        if !bundle.bank_selected {
            return None;
        }
        Some((bundle.bank, &bundle.file.banks()[bundle.bank]))
    }

    /// Present the captured working buffer without claiming it belongs to a slot.
    pub fn working_matches(&self) -> Option<u8> {
        self.state.bundle.as_ref()?.working_matches
    }

    pub fn has_unassigned_working_buffer(&self) -> bool {
        self.state
            .bundle
            .as_ref()
            .is_some_and(|bundle| bundle.working_buffer)
    }

    pub fn discard_unassigned_working_changes(&mut self) {
        if self.has_unassigned_working_buffer() {
            self.saved = self.state.clone();
        }
    }

    pub fn show_working_buffer(
        &mut self,
        bank: Option<usize>,
        preset: PresetFile,
        matches: Option<u8>,
    ) -> Result<(), String> {
        let bundle = self
            .state
            .bundle
            .as_mut()
            .ok_or("document is an individual preset")?;
        if let Some(bank) = bank {
            if bank >= bundle.file.banks().len() {
                return Err("bank selection is out of range".into());
            }
            bundle.bank = bank;
        }
        bundle.bank_selected = bank.is_some();
        bundle.slot_selected = false;
        bundle.working_buffer = true;
        bundle.working_matches = matches;
        self.state.preset = Some(preset);
        self.saved = self.state.clone();
        self.history = History::new(self.state.clone());
        Ok(())
    }
    pub fn extension(&self) -> &'static str {
        match &self.state.bundle {
            None => "vwm",
            Some(b) if b.working_buffer => "vwm",
            Some(b) if b.file.fixed => "vwb",
            Some(_) => "l6c",
        }
    }

    /// Browsing does not edit the file or clear redo. An invalid selection is
    /// rejected before even ending an active gesture.
    pub fn select(&mut self, bank: usize, preset: usize) -> Result<(), String> {
        let working_buffer = self
            .state
            .bundle
            .as_ref()
            .is_some_and(|bundle| bundle.working_buffer)
            && self.state.preset.is_some();
        if working_buffer && self.is_dirty() {
            return Err("Save the working buffer before selecting a library slot.".into());
        }
        let mut selected = self.state.clone();
        selected.select(bank, preset)?;
        self.end_gesture();
        self.state = selected;
        if working_buffer {
            self.saved.select(bank, preset)?;
            self.history = History::new(self.state.clone());
        }
        Ok(())
    }

    /// The current standalone model inside an open bank or collection.
    pub fn selected_slot_model(&self) -> Result<&PresetFile, String> {
        self.selection()
            .ok_or("Open a bank or collection and select a model slot.")?;
        validate_slot_model(self.preset())?;
        Ok(self.preset())
    }

    pub fn validate_slot_replacement(&self, replacement: &PresetFile) -> Result<(), String> {
        self.selected_slot_model()?;
        validate_slot_model(replacement)
    }

    pub fn read_slot_replacement(&self, path: &Path) -> Result<PresetFile, String> {
        let replacement = PresetFile::parse(read_variax_file(path)?)?;
        self.validate_slot_replacement(&replacement)?;
        Ok(replacement)
    }

    /// Replace the selected model in one undo step, retaining the source bytes.
    pub fn replace_slot_model(&mut self, replacement: PresetFile) -> Result<(), String> {
        self.validate_slot_replacement(&replacement)?;
        self.end_gesture();
        self.apply(|preset| {
            *preset = replacement;
            Ok(())
        })
    }

    /// Compare with the library before local changes. Saving a file copy
    /// does not establish that the guitar's stored position changed.
    pub fn slot_is_unsent(&self, bank: usize, slot: usize) -> bool {
        self.state.pasted_positions.contains(&(bank, slot))
            || self.slot_differs_from_guitar(bank, slot)
    }

    fn slot_model(&self, bank: usize, slot: usize) -> Option<&PresetFile> {
        self.banks()?.get(bank)?.presets().get(slot)
    }

    pub fn modified_guitar_models(
        &self,
        bank: usize,
    ) -> impl Iterator<Item = (usize, &PresetFile)> {
        let slots = self
            .banks()
            .and_then(|banks| banks.get(bank))
            .map_or(0, |entry| entry.presets().len());
        self.modified_items((0..slots).map(move |slot| (bank, slot)))
            .map(|((_, slot), model)| (slot, model))
    }

    fn slot_differs_from_guitar(&self, bank: usize, slot: usize) -> bool {
        let baseline = self
            .library_baseline
            .as_ref()
            .and_then(|bundle| bundle.banks().get(bank))
            .and_then(|bank| bank.presets().get(slot))
            .map(PresetFile::as_bytes);
        self.state.slot_bytes(bank, slot) != baseline
    }

    pub fn has_pending_slot_pastes(&self) -> bool {
        !self.state.pasted_positions.is_empty()
    }

    pub fn slot_has_unsaved_changes(&self, bank: usize, slot: usize) -> bool {
        let position = (bank, slot);
        let file_dirty = self.slot_is_dirty(bank, slot);
        let pasted = self.state.pasted_positions.contains(&position);
        if !pasted && !self.verified_guitar_positions.contains(&position) {
            return file_dirty;
        }
        // A same-byte device paste carries a position-specific intent a copy
        // cannot record. Other models are covered by either persistence path.
        if self.slot_differs_from_guitar(bank, slot) {
            file_dirty
        } else {
            pasted
        }
    }

    pub fn bank_name_is_dirty(&self, bank: usize) -> bool {
        self.state.bank_name(bank) != self.saved.bank_name(bank)
    }

    pub fn bank_name_is_unsent(&self, bank: usize) -> bool {
        fn readable(name: &str) -> &str {
            name.trim_end_matches([' ', '\0'])
        }
        let baseline = self
            .library_baseline
            .as_ref()
            .and_then(|bundle| bundle.banks().get(bank))
            .map(|bank| bank.name.as_str());
        self.state.bank_name(bank).map(readable) != baseline.map(readable)
    }

    pub fn bundle_layout_is_dirty(&self) -> bool {
        match (&self.state.bundle, &self.saved.bundle) {
            (Some(current), Some(saved)) => {
                let count_slots = |bank: &Bank| bank.presets().len();
                current.file.banks().iter().map(count_slots).ne(saved
                    .file
                    .banks()
                    .iter()
                    .map(count_slots))
            }
            _ => false,
        }
    }

    /// Accept verified guitar state independently from the file-save baseline.
    /// A verified read or write establishes a new history baseline.
    pub fn accept_guitar_models(
        &mut self,
        models: &[(usize, usize, PresetFile)],
        replace_working: bool,
    ) -> Result<(), String> {
        self.accept_guitar_sync(models, &[], replace_working)
    }

    pub fn accept_guitar_sync(
        &mut self,
        models: &[(usize, usize, PresetFile)],
        names: &[(usize, String)],
        replace_working: bool,
    ) -> Result<(), String> {
        if models.is_empty() && names.is_empty() {
            return Ok(());
        }
        let Some(baseline) = &self.library_baseline else {
            return Err("Open a guitar library first.".into());
        };
        let mut baseline = (**baseline).clone();
        let mut next = self.state.clone();
        let selected = next.bundle.as_mut().ok_or("Open a guitar library first.")?;
        let mut working = (*selected.file).clone();
        for (bank, name) in names {
            baseline = baseline.with_renamed_bank(*bank, name)?;
            if replace_working {
                working = working.with_renamed_bank(*bank, name)?;
            }
        }
        for (bank, slot, model) in models {
            validate_slot_model(model)?;
            baseline.replace(*bank, *slot, model)?;
            if replace_working {
                working.replace(*bank, *slot, model)?;
            }
        }
        if replace_working {
            next.preset = working
                .banks()
                .get(selected.bank)
                .and_then(|bank| bank.presets().get(selected.preset))
                .cloned();
            selected.file = Arc::new(working);
        }
        for (bank, slot, _) in models {
            next.pasted_positions.remove(&(*bank, *slot));
        }
        let mut original = next.clone();
        let baseline = Arc::new(baseline);
        let selected = original.bundle.as_mut().expect("guitar library");
        selected.file = Arc::clone(&baseline);
        let position = (selected.bank, selected.preset);
        if original.select(position.0, position.1).is_err() {
            if let Some(bank) = baseline
                .banks()
                .iter()
                .position(|bank| !bank.presets().is_empty())
            {
                original.select(bank, 0)?;
            } else {
                original.preset = None;
            }
        }
        original.pasted_positions.clear();

        self.verified_guitar_positions
            .extend(models.iter().map(|&(bank, slot, _)| (bank, slot)));
        self.verified_guitar_banks
            .extend(names.iter().map(|(bank, _)| *bank));
        self.library_baseline = Some(baseline);
        self.history.reset(original);
        self.state = next;
        Ok(())
    }

    pub fn discard_changes(&mut self) {
        let selection = self.selection();
        self.state = self.saved.clone();
        self.history.clear_steps();
        if let Some((bank, slot)) = selection {
            let _ = self.select(bank, slot);
        }
    }

    pub fn rename_selected_bank(&mut self, name: &str) -> Result<(), String> {
        let bundle = self
            .state
            .bundle
            .as_ref()
            .ok_or("Select a bank or folder first.")?;
        let existing = &bundle.file.banks()[bundle.bank].name;
        if existing == name {
            return Ok(());
        }
        let file = bundle.file.with_renamed_bank(bundle.bank, name)?;
        if file.as_bytes() == bundle.file.as_bytes() {
            return Ok(());
        }
        self.end_gesture();
        let mut next = self.state.clone();
        next.bundle.as_mut().expect("selected bank").file = Arc::new(file);
        self.commit_state(next);
        Ok(())
    }

    pub fn append_collection_model(&mut self, model: PresetFile) -> Result<(), String> {
        validate_slot_model(&model)?;
        let bundle = self
            .state
            .bundle
            .as_ref()
            .ok_or("Select a collection folder first.")?;
        let file = bundle.file.with_appended_model(bundle.bank, &model)?;
        let slot = file.banks()[bundle.bank].presets().len() - 1;
        self.end_gesture();
        let mut next = self.state.clone();
        let bundle = next.bundle.as_mut().expect("selected folder");
        bundle.file = Arc::new(file);
        bundle.preset = slot;
        bundle.slot_selected = true;
        bundle.working_buffer = false;
        next.preset = Some(model);
        self.commit_state(next);
        Ok(())
    }

    /// Describe edits that would be lost if the editor closed now.
    pub fn pending_changes(&self) -> Vec<String> {
        let mut pending = Vec::new();
        if !self.is_dirty() && !self.has_pending_slot_pastes() {
            return pending;
        }
        if let Some(banks) = self.banks() {
            let unsaved = UnsavedCopies(self);
            for (bank, entry) in banks.iter().enumerate() {
                if self.bank_name_is_dirty(bank)
                    && (!self.verified_guitar_banks.contains(&bank)
                        || self.bank_name_is_unsent(bank))
                {
                    pending.push(format!("Bank {} name: {}", bank + 1, entry.name));
                }
                pending.extend(
                    unsaved
                        .modified_items((0..entry.presets().len()).map(|slot| (bank, slot)))
                        .map(|((_, slot), preset)| {
                            format!("Position {}-{}: {}", bank + 1, slot + 1, preset.name())
                        }),
                );
            }
            if self.bundle_layout_is_dirty() {
                pending.push("Variax bank or collection layout".into());
            }
        } else if self.is_dirty() {
            pending.push(format!("Variax model: {}", self.preset().name()));
        }
        pending
    }

    pub fn is_dirty(&self) -> bool {
        self.as_bytes() != self.saved.bytes()
    }

    /// Compare one bundle slot with the last opened, read or saved state.
    pub fn slot_is_dirty(&self, bank: usize, preset: usize) -> bool {
        self.state.slot_bytes(bank, preset) != self.saved.slot_bytes(bank, preset)
    }
    pub fn can_undo(&self) -> bool {
        self.can_restore(HistoryAction::Undo)
    }

    pub fn can_redo(&self) -> bool {
        self.can_restore(HistoryAction::Redo)
    }

    pub fn can_restore(&self, action: HistoryAction) -> bool {
        self.history_target(action).is_some()
    }

    fn history_target(&self, action: HistoryAction) -> Option<&DocumentState> {
        self.history
            .target(action, &self.state, DocumentState::same_contents)
    }

    /// Look up the model that would play after restoring the document.
    pub fn restore_target(
        &self,
        action: HistoryAction,
        preserve_selection: bool,
    ) -> Option<(Option<(usize, usize)>, &PresetFile)> {
        let target = self.history_target(action)?;
        if preserve_selection
            && let Some((bank, slot)) = self.selection()
            && let Some(model) = target
                .bundle
                .as_ref()
                .and_then(|bundle| bundle.file.banks().get(bank))
                .and_then(|bank| bank.presets().get(slot))
        {
            return Some((Some((bank, slot)), model));
        }
        let position = target
            .bundle
            .as_ref()
            .map(|bundle| (bundle.bank, bundle.preset));
        Some((position, target.preset.as_ref()?))
    }

    pub fn apply(
        &mut self,
        change: impl FnOnce(&mut PresetFile) -> Result<(), String>,
    ) -> Result<(), String> {
        self.apply_preset_change(change, false).map(|_| ())
    }

    #[cfg(feature = "gui")]
    pub fn apply_with_outcome(
        &mut self,
        change: impl FnOnce(&mut PresetFile) -> Result<(), String>,
    ) -> Result<bool, String> {
        self.apply_preset_change(change, false)
    }

    fn apply_preset_change(
        &mut self,
        change: impl FnOnce(&mut PresetFile) -> Result<(), String>,
        mark_position: bool,
    ) -> Result<bool, String> {
        let mut next = self.state.clone();
        let preset = next.preset.as_mut().ok_or("No model is selected.")?;
        change(preset)?;
        let changed = preset.as_bytes() != self.preset().as_bytes();
        let marked = mark_position
            && self
                .selection()
                .is_some_and(|position| next.pasted_positions.insert(position));
        if changed || marked {
            if changed
                && let Some(bundle) = &mut next.bundle
                && bundle.slot_selected
            {
                bundle.file = Arc::new(
                    bundle
                        .file
                        .with_replaced_models(bundle.bank, [(bundle.preset, &*preset)])?,
                );
            }
            self.commit_state(next);
            return Ok(true);
        }
        Ok(false)
    }

    fn commit_state(&mut self, next: DocumentState) {
        self.history
            .record(std::mem::replace(&mut self.state, next));
    }

    pub fn undo(&mut self) {
        self.restore(HistoryAction::Undo, false);
    }

    pub fn redo(&mut self) {
        self.restore(HistoryAction::Redo, false);
    }

    /// Keep navigation independent of edits for a library opened from a
    /// download, a backup or the factory presets.
    pub fn offline_history_preserves_selection(&self, has_library_origin: bool) -> bool {
        has_library_origin && self.selection().is_some()
    }

    pub fn restore(&mut self, action: HistoryAction, preserve_selection: bool) -> bool {
        let selection = self.selection().filter(|_| preserve_selection);
        if !self
            .history
            .apply(action, &mut self.state, DocumentState::same_contents)
        {
            return false;
        }
        if let Some((bank, slot)) = selection {
            let _ = self.state.select(bank, slot);
        }
        true
    }

    pub fn save_copy(&mut self, path: &Path) -> Result<(), String> {
        self.save_copy_with_replace(path, false)
    }

    pub fn save_copy_with_replace(&mut self, path: &Path, replace: bool) -> Result<(), String> {
        self.end_gesture();
        crate::document::save_editor_copy(path, self.as_bytes(), replace)?;
        self.mark_saved();
        Ok(())
    }

    /// Publish a new file and use it as the source for subsequent Save actions.
    pub fn save_as(&mut self, path: &Path) -> Result<(), String> {
        self.save_as_with_replace(path, false)
    }

    pub fn save_as_with_replace(&mut self, path: &Path, replace: bool) -> Result<(), String> {
        let path = with_file_extension(path.to_owned(), self.extension());
        self.save_copy_with_replace(&path, replace)?;
        self.source = path;
        Ok(())
    }

    /// A matching-name Save publishes a new file beside the eligible source.
    pub fn save_matching_model_name(&mut self) -> Result<(), String> {
        let path = self
            .matching_model_path()
            .ok_or("The model and filename already match.")?;
        self.replaceable_source(&self.source)?;
        self.save_as(&path)
    }

    pub fn matching_model_path(&self) -> Option<PathBuf> {
        let model = self.selected_preset().filter(|_| self.bundle().is_none())?;
        matching_patch_path(&self.source, model.name(), self.extension())
    }

    pub fn save_open_file(&mut self, path: &Path) -> Result<(), String> {
        let path = self.replaceable_source(path)?;
        crate::shared::file::replace_editor_file(&path, self.saved.bytes(), self.as_bytes())?;
        self.end_gesture();
        self.mark_saved();
        Ok(())
    }

    fn replaceable_source(&self, path: &Path) -> Result<PathBuf, String> {
        let protected = crate::shared::file::PROTECTED_EDITOR_SAVE;
        if self.source != path
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(self.extension()))
        {
            return Err(protected.into());
        }
        crate::shared::file::editor_save_target(path)
    }

    fn mark_saved(&mut self) {
        self.saved = self.state.clone();
    }

    pub fn begin_gesture(&mut self) {
        self.history.begin_gesture(&self.state);
    }

    pub fn end_gesture(&mut self) {
        self.history
            .end_gesture(&self.state, DocumentState::same_contents);
    }
}

#[derive(Clone, Copy)]
pub enum CurrentPatchAction {
    Copy,
    Paste,
    CopyToSwap,
    PasteSwap,
    Swap,
}

#[derive(Default)]
pub struct CurrentPatchBuffers {
    clipboard: Option<PresetFile>,
    swap: Option<PresetFile>,
}

impl CurrentPatchBuffers {
    pub fn apply(
        &mut self,
        document: &mut EditorDocument,
        action: CurrentPatchAction,
    ) -> Result<bool, String> {
        use CurrentPatchAction::{Copy, CopyToSwap, Paste, PasteSwap, Swap};
        let current = document
            .selected_preset()
            .ok_or("Select a Variax model first.")?;
        if !current.is_legacy_electric() {
            return Err("Select a Variax 300/600 or 500/700 model.".into());
        }
        let previous = matches!(action, Copy | CopyToSwap | Swap).then(|| current.clone());
        let source = match action {
            Paste => self.clipboard.as_ref(),
            PasteSwap | Swap => self.swap.as_ref(),
            Copy | CopyToSwap => None,
        };
        if let Some(source) = source {
            document.apply_preset_change(|preset| preset.copy_model_data_from(source), true)?;
        }
        let applied = source.is_some() || previous.is_some();
        match action {
            Copy => self.clipboard = previous,
            CopyToSwap | Swap => self.swap = previous,
            Paste | PasteSwap => {}
        }
        Ok(applied)
    }
}

pub fn ask_save_message(filename: Option<&std::ffi::OsStr>, patch: &str) -> String {
    match filename {
        Some(name) => format!(
            "You have made changes to the file {}. Do you want to save your changes?",
            name.to_string_lossy()
        ),
        None => format!("You have made changes to this {patch}. Do you want to save it to disk?"),
    }
}

pub fn unsynced_quit_message(application: &str, patch: &str, count: usize) -> String {
    format!(
        "Are you sure you want to exit {application}?\nThere are {count} modified {patch}s.\nThe changes you have made to these {patch}s will be lost if you exit."
    )
}

pub fn bundle_close_message(collection: bool) -> String {
    let kind = if collection { "collection" } else { "bundle" };
    format!("You have made changes to this {kind}. Do you want to save it?")
}

pub fn ask_save_write_error(error: &str) -> String {
    format!("Your changes were not saved. {error}")
}

/// The #401 owner decision aborts AskSave transitions when a named-file write fails.
pub fn continue_after_failed_named_ask_save() -> bool {
    false
}

pub fn patch_filename(name: &str, extension: &str) -> String {
    let stem: String = name
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || matches!(character, ' ' | '-') {
                character
            } else {
                '_'
            }
        })
        .collect();
    let stem = stem.trim();
    let stem = if stem.is_empty() { "Untitled" } else { stem };
    format!("{stem}.{extension}")
}

pub fn matching_patch_path(source: &Path, name: &str, extension: &str) -> Option<PathBuf> {
    let filename = patch_filename(name, extension);
    let current_stem = source.file_stem()?;
    (current_stem != name && source.file_name()? != filename.as_str())
        .then(|| source.with_file_name(filename))
}

/// Workbench's offline open limit for Variax models, banks and collections.
pub const FILE_BYTES_CEILING: u64 = 16_777_216;

fn read_variax_file(path: &Path) -> Result<Vec<u8>, String> {
    let with_path = |error: std::io::Error| format!("{}: {error}", path.display());
    let facts = crate::path_facts(path).map_err(with_path)?;
    if !facts.regular_file {
        return Err("Choose a regular preset, bank, or collection file.".into());
    }
    let too_large = "File exceeds the offline open size limit.";
    if facts.len > FILE_BYTES_CEILING {
        return Err(too_large.into());
    }
    crate::shared::file::read_bounded_file(
        crate::open_regular_file(path).map_err(with_path)?,
        FILE_BYTES_CEILING,
        too_large,
    )
    .map_err(|error| error.detail())
}

fn validate_open_model(model: &PresetFile) -> Result<(), String> {
    if model.is_podxt_live_target() {
        return Err("A PODxt Live tone belongs in the PODxt editor.".into());
    }
    // The offline file editor also opens legacy Variax files for inspection.
    // Placing a model in an electric library has its own compatibility check.
    if model.device_id() & 0xffff_0000 != 0x0007_0000
        || model.as_bytes().get(8..12) != Some(b"L6PA")
    {
        return Err("Choose a Variax model (.vwm) or a library of Variax models.".into());
    }
    Ok(())
}

fn validate_slot_model(model: &PresetFile) -> Result<(), String> {
    if model.is_podxt_live_target() {
        return Err("A PODxt Live tone cannot be placed in a Variax model slot.".into());
    }
    // Workbench's L6ToneCompatibilityFilter treats these legacy electric IDs
    // as data-compatible. A fixed bundle replacement keeps the model's target ID.
    if !model.is_legacy_electric() {
        return Err("The model must target a Variax 300/600 or 500/700.".into());
    }
    if model.as_bytes().get(8..12) != Some(b"L6PA") {
        return Err("Choose a standalone Workbench model (.vwm).".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unslotted_working_buffer_saves_as_a_model_without_replacing_a_library_slot() {
        let folder = tempfile::tempdir().unwrap();
        let bundle = BundleFile::new_default_bundle().unwrap();
        let original = bundle.as_bytes().to_vec();
        let mut doc = EditorDocument::from_bundle(bundle, PathBuf::new()).unwrap();
        let working = doc.preset().clone();
        doc.show_working_buffer(Some(2), working, Some(0)).unwrap();
        assert_eq!(doc.selection(), None);
        assert_eq!(doc.selected_bank().unwrap().0, 2);
        assert!(!doc.is_dirty());
        doc.apply(|model| model.rename("Working edit")).unwrap();
        assert!(doc.is_dirty());
        assert_eq!(doc.bundle().unwrap().as_bytes(), original);
        let path = folder.path().join("working.vwm");
        doc.save_as(&path).unwrap();
        assert_eq!(
            EditorDocument::open(&path).unwrap().preset().name(),
            "Working edit"
        );
        assert!(!doc.is_dirty());
        doc.select(2, 1).unwrap();
        assert_eq!(doc.selection(), Some((2, 1)));
        assert!(!doc.is_dirty());
        assert_eq!(doc.bundle().unwrap().as_bytes(), original);
    }

    #[test]
    fn guitar_read_store_and_sync_reset_the_original_to_verified_rows() {
        let mut doc = EditorDocument::from_bundle(
            BundleFile::new_default_bundle().unwrap(),
            "guitar.vwb".into(),
        )
        .unwrap();
        let original = doc.preset().clone();
        doc.apply(|model| model.rename("Draft")).unwrap();
        doc.accept_guitar_models(&[], false).unwrap();
        assert!(doc.can_undo());

        let mut read = original.clone();
        read.rename("Read").unwrap();
        doc.accept_guitar_models(&[(0, 0, read)], true).unwrap();
        assert_eq!(doc.preset().name(), "Read");
        assert!(!doc.can_undo());
        assert!(!doc.can_restore(HistoryAction::RevertToOriginal));

        doc.apply(|model| model.rename("Stored")).unwrap();
        let stored = doc.preset().clone();
        doc.accept_guitar_models(&[(0, 0, stored)], false).unwrap();
        doc.apply(|model| model.rename("New draft")).unwrap();
        assert!(doc.restore(HistoryAction::RevertToOriginal, true));
        assert_eq!(doc.preset().name(), "Stored");

        doc.select(0, 1).unwrap();
        let mut read = original.clone();
        read.rename("Synced").unwrap();
        doc.accept_guitar_sync(&[(0, 0, read)], &[(0, "Synced bank".into())], true)
            .unwrap();
        doc.apply(|model| model.rename("Other draft")).unwrap();
        assert!(doc.restore(HistoryAction::RevertToOriginal, true));
        assert_eq!(doc.selection(), Some((0, 1)));
        assert_eq!(doc.banks().unwrap()[0].name, "Synced bank");
        assert_eq!(doc.banks().unwrap()[0].presets()[0].name(), "Synced");
    }

    #[test]
    fn saving_a_library_copy_does_not_mark_edited_positions_as_stored() {
        let bundle = BundleFile::new_default_bundle().unwrap();
        let mut doc = EditorDocument::from_bundle(bundle, PathBuf::new()).unwrap();
        doc.apply(|preset| preset.rename("Changed pickup")).unwrap();
        assert!(doc.slot_is_unsent(0, 0));
        assert!(!doc.slot_is_unsent(0, 1));
        let directory = tempfile::tempdir().unwrap();
        doc.save_copy(&directory.path().join("edited.vwb")).unwrap();
        assert!(!doc.is_dirty());
        assert!(doc.slot_is_unsent(0, 0));

        doc.undo();
        assert!(!doc.slot_is_unsent(0, 0));
        doc.redo();
        assert!(doc.slot_is_unsent(0, 0));
    }

    #[test]
    fn fixed_template_uses_workbench_topology_and_default_model_settings() {
        let default = PresetFile::default_legacy_model().unwrap();
        assert_eq!(default.name(), "Default Patch");
        assert_eq!(default.device_id(), 0x0007_0000);
        let parameters = default.models();
        assert_eq!(parameters.len(), 6);
        let pickup = default.model(crate::edit::PICKUP1).unwrap();
        assert!(pickup.enabled);
        assert_eq!(pickup.id, 0x0311_0004);
        assert_eq!(
            default
                .parameter(crate::edit::PICKUP1, 0x200000)
                .unwrap()
                .bits,
            0x3fe6_cc00
        );
        assert!(!default.model(crate::edit::PICKUP2).unwrap().enabled);
        assert!(!default.model(crate::edit::TUNING).unwrap().enabled);

        let bundle = BundleFile::new_default_bundle().unwrap();
        assert!(bundle.fixed);
        let banks = bundle.banks();
        assert_eq!(
            banks
                .iter()
                .map(|bank| bank.name.as_str())
                .collect::<Vec<_>>(),
            [
                "Custom 1", "T-Model", "Spank", "Lester", "Special", "R-Billy", "Chime", "Semi",
                "Jazzbox", "Acoustic", "Reso", "Custom 2"
            ]
        );
        for bank in banks {
            assert!(bank.fixed);
            assert_eq!(bank.presets().len(), 5);
            assert!(
                bank.presets()
                    .iter()
                    .all(|model| model.as_bytes() == default.as_bytes())
            );
        }
    }

    #[test]
    fn empty_collection_can_be_renamed_and_populated_with_undo_and_redo() {
        let file = BundleFile::new_collection().unwrap();
        assert!(file.is_empty_collection());
        let original = file.as_bytes().to_vec();
        let mut document =
            EditorDocument::from_file_bytes(original.clone(), Path::new("empty.l6c")).unwrap();
        assert!(document.selected_preset().is_none());
        assert_eq!(document.selected_bank().unwrap().1.name, "New Folder");
        assert!(!document.is_dirty());
        assert!(
            document
                .apply(|_| panic!("no model should be editable"))
                .is_err()
        );

        document.rename_selected_bank("My Folder").unwrap();
        assert_eq!(document.selected_bank().unwrap().1.name, "My Folder");
        let renamed = document.as_bytes().to_vec();
        document
            .append_collection_model(PresetFile::default_legacy_model().unwrap())
            .unwrap();
        let populated = document.as_bytes().to_vec();
        assert_eq!(document.selection(), Some((0, 0)));
        assert_eq!(document.preset().name(), "Default Patch");
        assert!(document.slot_is_dirty(0, 0));
        document.undo();
        assert_eq!(document.as_bytes(), renamed);
        assert!(document.selected_preset().is_none());
        document.undo();
        assert_eq!(document.as_bytes(), original);
        assert!(!document.can_undo());
        document.redo();
        document.redo();
        assert_eq!(document.as_bytes(), populated);
    }

    fn model_bytes(device: u32, form: &[u8; 4]) -> Vec<u8> {
        let mut bytes = include_bytes!("../../../../tests/fixtures/editor-preset.vwm").to_vec();
        bytes[8..12].copy_from_slice(form);
        bytes[24..28].copy_from_slice(&device.to_be_bytes());
        bytes
    }

    #[test]
    fn model_slot_replacement_supports_fixed_banks_and_collections() {
        let replacement = PresetFile::parse(model_bytes(0x0007_0000, b"L6PA")).unwrap();
        for (path, bytes) in [
            (
                Path::new("bank.vwb"),
                include_bytes!("../../../../tests/fixtures/synthetic-bank.vwb").as_slice(),
            ),
            (
                Path::new("collection.l6c"),
                include_bytes!("../../../../tests/fixtures/synthetic-collection.l6c").as_slice(),
            ),
        ] {
            let mut document = EditorDocument::from_file_bytes(bytes.to_vec(), path).unwrap();
            let selected = document.selection().unwrap();
            assert_eq!(
                document.selected_slot_model().unwrap().device_id(),
                0x0007_0004
            );
            document.replace_slot_model(replacement.clone()).unwrap();
            assert!(document.slot_is_dirty(selected.0, selected.1));
            let current = document.as_bytes().to_vec();
            let reopened = BundleFile::parse(current.clone()).unwrap();
            assert_eq!(
                reopened.banks()[selected.0].presets()[selected.1].as_bytes(),
                replacement.as_bytes()
            );
            document.undo();
            assert_eq!(document.as_bytes(), bytes);
            assert!(!document.can_undo());
            document.redo();
            assert_eq!(document.as_bytes(), current);
        }
    }

    #[test]
    fn model_slot_validation_preserves_the_document_on_rejection_and_identical_replacement() {
        let bytes = include_bytes!("../../../../tests/fixtures/synthetic-bank.vwb");
        let mut document =
            EditorDocument::from_file_bytes(bytes.to_vec(), Path::new("bank.vwb")).unwrap();
        for (target, form, error) in [
            (0x0003_000a, b"L6PA", "PODxt Live"),
            (0x0007_0001, b"L6PA", "300/600 or 500/700"),
            (0x0007_0005, b"L6PA", "300/600 or 500/700"),
            (0x0007_0004, b"L6FS", "standalone Workbench model"),
            (0x0007_0004, b"L6AS", "standalone Workbench model"),
        ] {
            let replacement = PresetFile::parse(model_bytes(target, form)).unwrap();
            let failure = document.replace_slot_model(replacement).unwrap_err();
            assert!(failure.contains(error), "{failure}");
        }
        document
            .replace_slot_model(document.preset().clone())
            .unwrap();
        assert_eq!(document.as_bytes(), bytes);
        assert!(!document.can_undo());
        assert!(!document.is_dirty());

        let model = PresetFile::parse(model_bytes(0x0007_0004, b"L6PA")).unwrap();
        let mut single = EditorDocument::from_preset(model.clone(), PathBuf::from("single.vwm"));
        assert!(single.selected_slot_model().is_err());
        assert!(single.replace_slot_model(model).is_err());
        assert!(!single.can_undo());
    }

    #[test]
    fn guitar_document_rejects_foreign_tones_in_models_and_mixed_banks() {
        let bank_bytes = include_bytes!("../../../../tests/fixtures/synthetic-bank.vwb");
        let bank_target = bank_bytes
            .windows(4)
            .position(|item| item == 0x0007_0004u32.to_be_bytes())
            .expect("bank fixture has a Variax 300/600 id");
        for (target, error_fragment) in [
            (0x0003_000au32, "PODxt Live"),
            (0x0003_0002, "Choose a Variax model"),
        ] {
            let model = model_bytes(target, b"L6PA");
            let mut bank = bank_bytes.to_vec();
            bank[bank_target..bank_target + 4].copy_from_slice(&target.to_be_bytes());
            for (bytes, name) in [(model, "foreign.vwm"), (bank, "mixed.vwb")] {
                let result = EditorDocument::from_file_bytes(bytes, Path::new(name));
                match result {
                    Err(error) => assert!(error.contains(error_fragment), "{error}"),
                    Ok(_) => panic!("opened incompatible document {name}"),
                }
            }
        }
    }

    #[test]
    fn guitar_document_requires_model_form_and_keeps_offline_variax_reads() {
        let path = Path::new("offline.vwm");
        for target in [0x0007_0000, 0x0007_0001, 0x0007_0004] {
            let bytes = model_bytes(target, b"L6PA");
            let document = EditorDocument::from_file_bytes(bytes.clone(), path).unwrap();
            assert_eq!(document.as_bytes(), bytes);
        }
        for form in [b"L6AS", b"L6FS"] {
            assert!(EditorDocument::from_file_bytes(model_bytes(0x0007_0004, form), path).is_err());
        }
    }
}

#[cfg(test)]
#[test]
fn editor_save_refuses_protected_files_and_external_changes() {
    let folder = tempfile::tempdir().unwrap();
    let original = PresetFile::default_legacy_model().unwrap();
    let path = folder.path().join("open.vwm");
    save_new(&path, original.as_bytes()).unwrap();
    let mut document = EditorDocument::open(&path).unwrap();
    document
        .apply(|preset| preset.rename("Edited here"))
        .unwrap();
    let expected = document.as_bytes().to_vec();

    let mut external = original.clone();
    external.rename("Edited elsewhere").unwrap();
    fs::write(&path, external.as_bytes()).unwrap();
    assert!(
        document
            .save_open_file(&path)
            .unwrap_err()
            .contains("changed on disk")
    );
    assert_eq!(fs::read(&path).unwrap(), external.as_bytes());
    assert_eq!(document.as_bytes(), expected);
    assert!(document.is_dirty());

    let backup = folder.path().join("download");
    fs::create_dir(&backup).unwrap();
    save_new(&backup.join("MANIFEST.sha256"), b"test backup marker").unwrap();
    let file = backup.join("preset.vwm");
    save_new(&file, original.as_bytes()).unwrap();
    let mut protected = EditorDocument::open(&file).unwrap();
    protected
        .apply(|preset| preset.rename("Protected"))
        .unwrap();
    assert!(
        protected
            .save_open_file(&file)
            .unwrap_err()
            .contains("outside backups")
    );
    assert_eq!(fs::read(&file).unwrap(), original.as_bytes());
    assert!(protected.is_dirty());
}
