use line6_devices::{
    family::workbench_hd::{Guitar, PresetSlot as DeviceSlot},
    session::Link,
};
use serde::Serialize;
use std::path::PathBuf;

use super::{Document, Revision};
use crate::{
    families::workbench_hd::{
        bank_bundle::{BANKS_PER_BUNDLE, PRESETS_PER_BANK},
        file_document::{Document as FileDocument, RecordEdit},
        preset::PresetParameter,
        preview::{FILE_BYTES_CEILING, FileKind},
    },
    session_log::{Disposition, Operation, WidgetInput, WorkbenchHdIntent},
};

/// Logical location within the loaded WB2 file. A standalone preset is 0/0.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize)]
pub struct PresetSlot {
    bank_index: usize,
    slot_index: usize,
}

impl PresetSlot {
    pub fn new(bank_index: usize, slot_index: usize) -> Result<Self, String> {
        if bank_index >= BANKS_PER_BUNDLE || slot_index >= PRESETS_PER_BANK {
            return Err("Workbench HD bank or slot is out of range.".into());
        }
        Ok(Self {
            bank_index,
            slot_index,
        })
    }

    fn from_index(index: usize) -> Self {
        Self {
            bank_index: index / PRESETS_PER_BANK,
            slot_index: index % PRESETS_PER_BANK,
        }
    }

    fn index(self) -> usize {
        self.bank_index * PRESETS_PER_BANK + self.slot_index
    }
}

#[derive(Clone, Copy)]
pub enum LibrarianAction {
    Select(PresetSlot),
    SelectAll,
    Copy,
    Paste,
}

/// The verified session supplied by the caller. File-only callers omit it.
pub type VerifiedGuitar<'session, 'policy, 'link> = Guitar<'session, 'policy, &'link mut dyn Link>;

/// The editable presets from one source file. The active preset supplies the
/// editor and the paste start. Select All only changes the list selection.
#[derive(Default)]
pub struct Drafts {
    entries: Vec<Document>,
    selected: usize,
    all_selected: bool,
    clipboard: Vec<Revision>,
}

impl Drafts {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let kind =
            FileKind::identify(bytes).ok_or("Expected a Workbench HD preset, bank, or bundle.")?;
        Ok(Self {
            entries: kind.map_presets(bytes, Document::from_record)?,
            ..Self::default()
        })
    }

    pub fn selected(&self) -> Option<PresetSlot> {
        self.active().map(|_| PresetSlot::from_index(self.selected))
    }

    pub fn active(&self) -> Option<&Document> {
        self.entries.get(self.selected)
    }

    pub fn active_mut(&mut self) -> Option<&mut Document> {
        self.entries.get_mut(self.selected)
    }

    pub fn entry(&self, slot: PresetSlot) -> Option<(&str, bool)> {
        self.entries
            .get(slot.index())
            .map(|entry| (entry.name(), entry.is_dirty()))
    }

    pub fn dirty_entries(&self) -> impl Iterator<Item = &str> {
        self.entries
            .iter()
            .filter(|entry| entry.is_dirty())
            .map(|entry| entry.name())
    }

    pub fn is_selected(&self, slot: PresetSlot) -> bool {
        slot.index() < self.entries.len() && (self.all_selected || self.selected == slot.index())
    }

    pub fn is_modified(&self, slot: PresetSlot) -> bool {
        self.entries
            .get(slot.index())
            .is_some_and(Document::is_modified)
    }

    pub fn can_paste(&self) -> bool {
        !self.clipboard.is_empty() && self.active().is_some()
    }

    /// Ordered known-group values of dirty presets, for inspection.
    pub fn parameter_edits(&self) -> impl Iterator<Item = (usize, usize, &[PresetParameter])> {
        self.changed_entries()
            .map(|(slot, entry)| (slot.bank_index, slot.slot_index, entry.parameters()))
    }

    fn changed_entries(&self) -> impl Iterator<Item = (PresetSlot, &Document)> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.is_dirty())
            .map(|(index, entry)| (PresetSlot::from_index(index), entry))
    }

    /// Adopt all current preset revisions as saved after publication succeeds.
    /// The loaded original and undo/redo steps remain available.
    pub fn mark_saved(&mut self) {
        for entry in &mut self.entries {
            entry.mark_saved();
        }
    }

    /// Publish the dirty records against the retained source and then update
    /// the saved checkpoint without replacing the selection or history.
    pub fn save_as(
        &mut self,
        source: &mut FileDocument,
        destination: PathBuf,
    ) -> Result<(), String> {
        self.save_as_with_replace(source, destination, false)
    }

    pub fn save_as_with_replace(
        &mut self,
        source: &mut FileDocument,
        destination: PathBuf,
        replace: bool,
    ) -> Result<(), String> {
        // Clipboard copies can increase the bundle size. Bound the record
        // bytes before encoding them, then check the exact container size.
        let record_bytes: usize = self
            .entries
            .iter()
            .filter_map(|entry| entry.current.source.bytes.as_ref())
            .map(|record| record.len())
            .sum();
        if record_bytes as u64 > FILE_BYTES_CEILING {
            return Err("Workbench HD drafts exceed the offline file size limit.".into());
        }
        let records = self
            .changed_entries()
            .map(|(slot, entry)| Ok((slot, entry.current.encoded()?)))
            .collect::<Result<Vec<_>, String>>()?;
        source.publish(
            destination,
            replace,
            records.iter().map(|(slot, bytes)| {
                (
                    slot.bank_index,
                    slot.slot_index,
                    RecordEdit::Replacement(bytes.as_ref()),
                )
            }),
        )?;
        self.mark_saved();
        Ok(())
    }

    pub fn select(
        &mut self,
        slot: PresetSlot,
        input: WidgetInput,
        operation: &Operation,
    ) -> Result<(), String> {
        self.librarian(LibrarianAction::Select(slot), input, operation)
            .map(|_| ())
    }

    /// Both front ends dispatch here. Clipboard revisions have no route to a
    /// device and never change the loaded file until a separate Save As.
    pub fn librarian(
        &mut self,
        action: LibrarianAction,
        input: WidgetInput,
        operation: &Operation,
    ) -> Result<Disposition, String> {
        self.librarian_with_guitar(action, input, operation, None)
    }

    pub fn librarian_with_guitar(
        &mut self,
        action: LibrarianAction,
        input: WidgetInput,
        operation: &Operation,
        guitar: Option<&mut VerifiedGuitar<'_, '_, '_>>,
    ) -> Result<Disposition, String> {
        let (intent, result) = match action {
            LibrarianAction::Select(slot) => (
                WorkbenchHdIntent::SelectPreset { slot },
                self.select_slot(slot, operation, guitar),
            ),
            LibrarianAction::SelectAll => {
                let changed = self.entries.len() > 1 && !self.all_selected;
                self.all_selected |= self.entries.len() > 1;
                (WorkbenchHdIntent::SelectAll, Ok(changed))
            }
            LibrarianAction::Copy => {
                let selection = if self.all_selected {
                    self.entries.as_slice()
                } else {
                    self.entries
                        .get(self.selected..=self.selected)
                        .unwrap_or(&[])
                };
                self.clipboard = selection
                    .iter()
                    .map(|entry| entry.current.clone())
                    .collect();
                (
                    WorkbenchHdIntent::CopyPresets {
                        count: self.clipboard.len(),
                    },
                    Ok(!self.clipboard.is_empty()),
                )
            }
            LibrarianAction::Paste => (
                WorkbenchHdIntent::PastePresets {
                    start: self.selected(),
                    count: self.clipboard.len(),
                },
                self.paste(),
            ),
        };
        let result = result.map(|changed| {
            if changed {
                Disposition::Applied
            } else {
                Disposition::NoOp
            }
        });
        operation.workbench_hd_editor(
            input,
            intent,
            result.as_ref().copied().unwrap_or(Disposition::Failed),
        );
        result
    }

    fn select_slot(
        &mut self,
        slot: PresetSlot,
        operation: &Operation,
        guitar: Option<&mut VerifiedGuitar<'_, '_, '_>>,
    ) -> Result<bool, String> {
        let index = slot.index();
        if index >= self.entries.len() {
            return Err("That Workbench HD preset is outside the loaded file.".into());
        }
        let changed = index != self.selected || self.all_selected || guitar.is_some();
        if let Some(guitar) = guitar {
            let device_slot = DeviceSlot::new(slot.bank_index, slot.slot_index)?;
            operation.observe_device(|| guitar.select(device_slot))?;
        }
        if let Some(document) = self.active_mut() {
            document.end_gesture();
        }
        self.selected = index;
        self.all_selected = false;
        Ok(changed)
    }

    fn paste(&mut self) -> Result<bool, String> {
        if self.clipboard.is_empty() {
            return Err("Copy a Workbench HD preset before pasting.".into());
        }
        let end = self.selected + self.clipboard.len();
        let destinations = self
            .entries
            .get_mut(self.selected..end)
            .ok_or("The copied presets do not fit from the active Workbench HD slot.")?;
        let mut changed = false;
        for (destination, revision) in destinations.iter_mut().zip(&self.clipboard) {
            changed |= destination.replace(revision);
        }
        Ok(changed)
    }
}
