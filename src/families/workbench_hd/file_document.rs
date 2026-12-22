//! Shared Workbench HD open and atomic save operations.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use super::{
    bank_bundle::{BANKS_PER_BUNDLE, PRESETS_PER_BANK, Wb2Bank, Wb2Bundle, Wb2PresetRecord},
    preset::PresetParameter,
    preview::{FILE_BYTES_CEILING, FileKind},
};
use crate::shared::{document, file};

pub struct Document {
    source: PathBuf,
    kind: FileKind,
    names: Vec<String>,
    bytes: Vec<u8>,
}

/// A complete ordered parameter revision for one zero-based bank and slot.
pub struct PresetEdits<'a> {
    pub bank_index: usize,
    pub slot_index: usize,
    pub parameters: &'a [PresetParameter],
}

#[derive(Clone, Copy)]
pub(super) enum RecordEdit<'a> {
    Parameters(&'a [PresetParameter]),
    Replacement(&'a [u8]),
}

impl<'a> RecordEdit<'a> {
    fn encode(self, record: &Wb2PresetRecord<'a>) -> Result<Cow<'a, [u8]>, String> {
        match self {
            Self::Parameters(parameters) => record.with_parameters(parameters),
            Self::Replacement(bytes) => Ok(Cow::Borrowed(bytes)),
        }
    }
}

type BankEdits<'a> = [Option<RecordEdit<'a>>; PRESETS_PER_BANK];

impl Document {
    pub fn open(source: PathBuf, expected: FileKind) -> Result<Self, String> {
        let bytes = file::open_candidate(&source, FILE_BYTES_CEILING)?;
        Self::parse(source, bytes, Some(expected))
    }

    pub fn parse(
        source: PathBuf,
        bytes: Vec<u8>,
        expected: Option<FileKind>,
    ) -> Result<Self, String> {
        if bytes.len() as u64 > FILE_BYTES_CEILING {
            return Err("File exceeds the offline open size limit.".into());
        }
        let kind = FileKind::identify(&bytes)
            .filter(|kind| expected.is_none_or(|expected| *kind == expected))
            .ok_or_else(|| match expected {
                Some(kind) => format!("Expected a {} (FORM/{}).", kind.label(), kind.tag()),
                None => "Expected a Workbench HD preset, bank, or bundle.".into(),
            })?;
        let names = kind.read_names(&bytes)?;
        Ok(Self {
            source,
            kind,
            names,
            bytes,
        })
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    pub fn kind(&self) -> FileKind {
        self.kind
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn preset_record(&self, bank: usize, slot: usize) -> Result<Wb2PresetRecord<'_>, String> {
        let record = match self.kind {
            FileKind::Preset if bank == 0 && slot == 0 => {
                return Wb2PresetRecord::parse(&self.bytes);
            }
            FileKind::Bank if bank == 0 => {
                Wb2Bank::parse(&self.bytes)?.presets().get(slot).cloned()
            }
            FileKind::Bundle => Wb2Bundle::parse(&self.bytes)?
                .banks()
                .get(bank)
                .and_then(|bank| bank.presets().get(slot))
                .cloned(),
            _ => None,
        };
        record.ok_or_else(|| "Workbench HD preset position is outside the open file.".into())
    }

    /// Adopt the new path only once publication has succeeded.
    pub fn save_as(&mut self, destination: PathBuf) -> Result<(), String> {
        self.save_as_with_replace(destination, false)
    }

    pub fn save_as_with_replace(
        &mut self,
        destination: PathBuf,
        replace: bool,
    ) -> Result<(), String> {
        self.publish(destination, replace, std::iter::empty())
    }

    /// Save the retained editor revision without changing its history or the
    /// original file. The caller can update its saved checkpoint on success.
    pub fn save_as_with_edits(
        &mut self,
        destination: PathBuf,
        edits: &[PresetEdits<'_>],
    ) -> Result<(), String> {
        self.publish(
            destination,
            false,
            edits.iter().map(|edit| {
                (
                    edit.bank_index,
                    edit.slot_index,
                    RecordEdit::Parameters(edit.parameters),
                )
            }),
        )
    }

    pub(super) fn publish<'a>(
        &mut self,
        destination: PathBuf,
        replace: bool,
        edits: impl IntoIterator<Item = (usize, usize, RecordEdit<'a>)>,
    ) -> Result<(), String> {
        let mut edits = edits.into_iter().peekable();
        if edits.peek().is_some() {
            let bytes = self.encode_edits(edits)?;
            if bytes.len() as u64 > FILE_BYTES_CEILING {
                return Err("Workbench HD drafts exceed the offline file size limit.".into());
            }
            let names = self.kind.read_names(&bytes)?;
            document::save_editor_copy(&destination, &bytes, replace)?;
            self.bytes = bytes;
            self.names = names;
        } else {
            document::save_editor_copy(&destination, &self.bytes, replace)?;
        }
        self.source = destination;
        Ok(())
    }

    fn encode_edits<'a>(
        &self,
        edits: impl IntoIterator<Item = (usize, usize, RecordEdit<'a>)>,
    ) -> Result<Vec<u8>, String> {
        let bank_count = if self.kind == FileKind::Bundle {
            BANKS_PER_BUNDLE
        } else {
            1
        };
        let slot_count = if self.kind == FileKind::Preset {
            1
        } else {
            PRESETS_PER_BANK
        };
        let mut revisions = [[None; PRESETS_PER_BANK]; BANKS_PER_BUNDLE];
        for (bank, slot, edit) in edits {
            if bank >= bank_count || slot >= slot_count {
                return Err("Workbench HD preset position is outside the open file.".into());
            }
            let slot = &mut revisions[bank][slot];
            if slot.replace(edit).is_some() {
                return Err(
                    "More than one revision was supplied for a Workbench HD preset.".into(),
                );
            }
        }

        match self.kind {
            FileKind::Preset => Ok(revisions[0][0]
                .expect("one standalone revision")
                .encode(&Wb2PresetRecord::parse(&self.bytes)?)?
                .into_owned()),
            FileKind::Bank => encode_bank(&Wb2Bank::parse(&self.bytes)?, revisions[0]),
            FileKind::Bundle => {
                let bundle = Wb2Bundle::parse(&self.bytes)?;
                let banks = bundle
                    .banks()
                    .iter()
                    .zip(revisions)
                    .map(|(bank, edits)| encode_bank(bank, edits))
                    .collect::<Result<Vec<_>, _>>()?;
                bundle.encode_banks(banks)
            }
        }
    }
}

fn encode_bank(bank: &Wb2Bank<'_>, edits: BankEdits<'_>) -> Result<Vec<u8>, String> {
    let presets = bank
        .presets()
        .iter()
        .zip(edits)
        .map(|(record, parameters)| match parameters {
            Some(edit) => edit.encode(record),
            None => Ok(Cow::Borrowed(record.as_bytes())),
        })
        .collect::<Result<Vec<_>, _>>()?;
    bank.encode_presets(presets)
}

impl FileKind {
    pub const fn open_action(self) -> crate::session_log::ShellAction {
        use crate::session_log::ShellAction::*;
        match self {
            Self::Preset => OpenWb2Preset,
            Self::Bank => OpenWb2Bank,
            Self::Bundle => OpenWb2Bundle,
        }
    }

    pub const fn save_action(self) -> crate::session_log::ShellAction {
        use crate::session_log::ShellAction::*;
        match self {
            Self::Preset => SaveWb2PresetAs,
            Self::Bank => SaveWb2BankAs,
            Self::Bundle => SaveWb2BundleAs,
        }
    }
}

#[cfg(test)]
mod tests;
