//! Offline HD Edit document state shared by the desktop and command session.
mod choices;

use std::{collections::HashMap, path::Path};

use crate::{
    pod_preset::{self, HdEditFile, HdEditorLibrary},
    rig::{ProductProfile, Rejection, Session},
    session_log::{Disposition, Hd500xEdit, Hd500xIntent, Hd500xSurface, Hd500xValue},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingHdType9Choice {
    pub file_index: usize,
    pub slot: pod_preset::HdFxSlot,
    pub model_id: u32,
    pub choice: pod_preset::HdType9Choice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingHdType8Choice {
    pub file_index: usize,
    pub slot: pod_preset::HdFxSlot,
    pub model_id: u32,
    pub choice: pod_preset::HdType8Choice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingHdType10Choice {
    pub file_index: usize,
    pub slot: pod_preset::HdFxSlot,
    pub model_id: u32,
    pub choice: pod_preset::HdType10Choice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingHdType11Choice {
    pub file_index: usize,
    pub slot: pod_preset::HdFxSlot,
    pub model_id: u32,
    pub control: pod_preset::HdType11Control,
    pub choice: pod_preset::HdType11Choice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingHdType12Choice {
    pub file_index: usize,
    pub slot: pod_preset::HdFxSlot,
    pub model_id: u32,
    pub control: pod_preset::HdType12Control,
    pub choice: pod_preset::HdType12Choice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingHdType13Choice {
    pub file_index: usize,
    pub slot: pod_preset::HdFxSlot,
    pub model_id: u32,
    pub control: pod_preset::HdType13Control,
    pub choice: pod_preset::HdType13Choice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingHdType19Choice {
    pub file_index: usize,
    pub slot: pod_preset::HdFxSlot,
    pub model_id: u32,
    pub control: pod_preset::HdType19Control,
    pub choice: pod_preset::HdType19Choice,
}

#[derive(Clone, Copy)]
pub enum PendingChoice {
    Type8(PendingHdType8Choice),
    Type9(PendingHdType9Choice),
    Type10(PendingHdType10Choice),
    Type11(PendingHdType11Choice),
    Type12(PendingHdType12Choice),
    Type13(PendingHdType13Choice),
    Type19(PendingHdType19Choice),
}

impl PendingChoice {
    pub fn file_index(self) -> usize {
        match self {
            Self::Type8(pending) => pending.file_index,
            Self::Type9(pending) => pending.file_index,
            Self::Type10(pending) => pending.file_index,
            Self::Type11(pending) => pending.file_index,
            Self::Type12(pending) => pending.file_index,
            Self::Type13(pending) => pending.file_index,
            Self::Type19(pending) => pending.file_index,
        }
    }
}

#[derive(Clone, Copy)]
pub enum ChoiceDecision {
    Apply,
    Discard,
    KeepEditing,
}

impl ChoiceDecision {
    fn edit(self) -> Hd500xEdit {
        match self {
            Self::Apply => Hd500xEdit::Apply,
            Self::Discard => Hd500xEdit::Discard,
            Self::KeepEditing => Hd500xEdit::KeepEditing,
        }
    }
}

pub struct HdDocument {
    pub hd_library: HdEditorLibrary,
    pub hd_selected: Option<usize>,
    pub hd_effect_slot: usize,
    pub hd_default_target: pod_preset::HdDistortionDefault,
    pub hd_dynamics_default_target: pod_preset::HdDynamicsDefault,
    pub reverb_defaults_open: bool,
    pub hd_reverb_default_target: pod_preset::HdReverbDefault,
    pub hd_control: pod_preset::HdType1Control,
    pub hd_mapped_control: pod_preset::HdType1MappedControl,
    pub hd_control_percent: u8,
    pub hd_numeric_control: pod_preset::HdNumericControl,
    pub hd_numeric_value: i32,
    pub hd_type9_pending: Option<PendingHdType9Choice>,
    pub hd_type8_pending: Option<PendingHdType8Choice>,
    pub hd_type10_pending: Option<PendingHdType10Choice>,
    pub hd_type11_pending:
        HashMap<(usize, pod_preset::HdFxSlot, pod_preset::HdType11Control), PendingHdType11Choice>,
    pub hd_type12_pending:
        HashMap<(usize, pod_preset::HdFxSlot, pod_preset::HdType12Control), PendingHdType12Choice>,
    pub hd_type13_pending:
        HashMap<(usize, pod_preset::HdFxSlot, pod_preset::HdType13Control), PendingHdType13Choice>,
    pub hd_type19_pending:
        HashMap<(usize, pod_preset::HdFxSlot, pod_preset::HdType19Control), PendingHdType19Choice>,
    pub hd_setlist_index: usize,
    pub hd_preset_index: usize,
    pub hd_message: String,
}

impl Default for HdDocument {
    fn default() -> Self {
        Self {
            hd_library: Session::initial_rig().new_hd_editor_library(),
            hd_selected: None,
            hd_effect_slot: 0,
            hd_default_target: pod_preset::HdDistortionDefault::JetFuzz,
            hd_dynamics_default_target: pod_preset::HdDynamicsDefault::HardGate,
            reverb_defaults_open: true,
            hd_reverb_default_target: pod_preset::HdReverbDefault::Octo,
            hd_control: pod_preset::HdType1Control::Screamer(pod_preset::ScreamerControl::Drive),
            hd_mapped_control: pod_preset::HD_TYPE1_MAPPED_CONTROLS[0],
            hd_control_percent: 0,
            hd_numeric_control: pod_preset::HD_NUMERIC_CONTROLS[0],
            hd_numeric_value: 0,
            hd_type9_pending: None,
            hd_type8_pending: None,
            hd_type10_pending: None,
            hd_type11_pending: HashMap::new(),
            hd_type12_pending: HashMap::new(),
            hd_type13_pending: HashMap::new(),
            hd_type19_pending: HashMap::new(),
            hd_setlist_index: 0,
            hd_preset_index: 0,
            hd_message: String::new(),
        }
    }
}

impl HdDocument {
    pub fn discard_hd_at(&mut self, index: usize) -> bool {
        match self.hd_library.revert_unsaved(index) {
            Ok(()) => {
                if self
                    .hd_type9_pending
                    .is_some_and(|pending| pending.file_index == index)
                {
                    self.hd_type9_pending = None;
                }
                if self
                    .hd_type8_pending
                    .is_some_and(|pending| pending.file_index == index)
                {
                    self.hd_type8_pending = None;
                }
                if self
                    .hd_type10_pending
                    .is_some_and(|pending| pending.file_index == index)
                {
                    self.hd_type10_pending = None;
                }
                self.hd_type11_pending
                    .retain(|(file_index, _, _), _| *file_index != index);
                self.hd_type12_pending
                    .retain(|(file_index, _, _), _| *file_index != index);
                self.hd_type13_pending
                    .retain(|(file_index, _, _), _| *file_index != index);
                self.hd_type19_pending
                    .retain(|(file_index, _, _), _| *file_index != index);
                self.hd_message = "Discarded one unsaved HD Edit file change.".into();
                true
            }
            Err(error) => {
                self.hd_message = error.detail();
                false
            }
        }
    }

    pub fn hd_slot_changed(&mut self, preset: &pod_preset::OpaqueH5epPreset) {
        if self.hd_type9_pending.take().is_some() {
            self.hd_message = "Cleared the staged type-9 choice after changing FX slot.".into();
        }
        if self.hd_type8_pending.take().is_some() {
            self.hd_message = "Cleared the staged type-8 choice after changing FX slot.".into();
        }
        if self.hd_type10_pending.take().is_some() {
            self.hd_message = "Cleared the staged type-10 choice after changing FX slot.".into();
        }
        if self.hd_selected.is_some_and(|index| {
            let before = self.hd_type11_pending.len();
            self.hd_type11_pending
                .retain(|(file_index, _, _), _| *file_index != index);
            before != self.hd_type11_pending.len()
        }) {
            self.hd_message = "Cleared staged type-11 choices after changing FX slot.".into();
        }
        if self.hd_selected.is_some_and(|index| {
            let before = self.hd_type12_pending.len();
            self.hd_type12_pending
                .retain(|(file_index, _, _), _| *file_index != index);
            before != self.hd_type12_pending.len()
        }) {
            self.hd_message = "Cleared staged type-12 choice after changing FX slot.".into();
        }
        if self.hd_selected.is_some_and(|index| {
            let before = self.hd_type13_pending.len();
            self.hd_type13_pending
                .retain(|(file_index, _, _), _| *file_index != index);
            before != self.hd_type13_pending.len()
        }) {
            self.hd_message = "Cleared the staged type-0x0D choice after changing FX slot.".into();
        }
        if self.hd_selected.is_some_and(|index| {
            let before = self.hd_type19_pending.len();
            self.hd_type19_pending
                .retain(|(file_index, _, _), _| *file_index != index);
            before != self.hd_type19_pending.len()
        }) {
            self.hd_message = "Cleared the staged type-0x13 choice after changing FX slot.".into();
        }
        let selected_model_id = preset.effect_model_id(self.hd_effect_slot);
        if let Some(model_id) = selected_model_id
            && let Some(control) = pod_preset::HdType1Control::ALL
                .into_iter()
                .find(|control| control.model_id() == model_id)
        {
            self.hd_control = control;
        }
        self.hd_control_percent = preset
            .hd_type1_control_percent(self.hd_effect_slot, self.hd_control)
            .unwrap_or(0);
        if let Some(model_id) = selected_model_id
            && let Some(control) =
                pod_preset::HD_TYPE1_MAPPED_CONTROLS
                    .into_iter()
                    .find(|control| {
                        control.model_id() == model_id
                            && preset
                                .hd_type1_mapped_control_percent(self.hd_effect_slot, *control)
                                .is_some()
                    })
        {
            self.hd_mapped_control = control;
            self.hd_control_percent = preset
                .hd_type1_mapped_control_percent(self.hd_effect_slot, control)
                .unwrap_or(self.hd_control_percent);
        }
        if let Some(control) = pod_preset::HD_NUMERIC_CONTROLS.into_iter().find(|control| {
            control.model_id()
                == preset
                    .effect_model_id(self.hd_effect_slot)
                    .unwrap_or_default()
                && preset
                    .hd_numeric_control_value(self.hd_effect_slot, *control)
                    .is_some()
        }) {
            self.hd_numeric_control = control;
            self.hd_numeric_value = preset
                .hd_numeric_control_value(self.hd_effect_slot, control)
                .unwrap_or(control.min());
        }
    }

    pub fn clear_stale_choices(&mut self, index: usize, preset: &pod_preset::OpaqueH5epPreset) {
        let model_id = preset
            .effect_model_id(self.hd_effect_slot)
            .unwrap_or_default();
        if self.hd_type8_pending.is_some_and(|pending| {
            pending.file_index == index
                && (pending.slot.index() != self.hd_effect_slot || pending.model_id != model_id)
        }) {
            self.hd_type8_pending = None;
            self.hd_message =
                "Cleared a stale staged type-8 choice after the selected model changed.".into();
        }
        if self.hd_type9_pending.is_some_and(|pending| {
            pending.file_index == index
                && (pending.slot.index() != self.hd_effect_slot || pending.model_id != model_id)
        }) {
            self.hd_type9_pending = None;
            self.hd_message =
                "Cleared a stale staged type-9 choice after the selected model changed.".into();
        }
        if self.hd_type10_pending.is_some_and(|pending| {
            pending.file_index == index
                && (pending.slot.index() != self.hd_effect_slot || pending.model_id != model_id)
        }) {
            self.hd_type10_pending = None;
            self.hd_message =
                "Cleared a stale staged type-10 choice after the selected model changed.".into();
        }
        let current_slot = pod_preset::HdFxSlot::new(self.hd_effect_slot)
            .expect("the visible FX slot slider is bounded to 0..=7");
        self.hd_type11_pending
            .retain(|(_, slot, control), pending| {
                !(pending.file_index == index
                    && (*slot != current_slot
                        || control.model_id() != model_id
                        || pending.model_id != model_id))
            });
        self.hd_type12_pending
            .retain(|(_, slot, control), pending| {
                !(pending.file_index == index
                    && (*slot != current_slot
                        || control.model_id() != model_id
                        || pending.model_id != model_id))
            });
        self.hd_type13_pending
            .retain(|(_, slot, control), pending| {
                !(pending.file_index == index
                    && (*slot != current_slot
                        || control.model_id() != model_id
                        || pending.model_id != model_id))
            });
        self.hd_type19_pending
            .retain(|(_, slot, control), pending| {
                !(pending.file_index == index
                    && (*slot != current_slot
                        || control.model_id() != model_id
                        || pending.model_id != model_id))
            });
    }

    pub fn select_hd_file(&mut self, index: usize) {
        if let Some(previous) = self.hd_selected {
            self.hd_type11_pending
                .retain(|(file_index, _, _), _| *file_index != previous);
            self.hd_type12_pending
                .retain(|(file_index, _, _), _| *file_index != previous);
            self.hd_type13_pending
                .retain(|(file_index, _, _), _| *file_index != previous);
            self.hd_type19_pending
                .retain(|(file_index, _, _), _| *file_index != previous);
        }
        if self.hd_type9_pending.take().is_some() {
            self.hd_message =
                "Cleared a staged type-9 choice after changing HD file selection.".into();
        }
        if self.hd_type8_pending.take().is_some() {
            self.hd_message =
                "Cleared a staged type-8 choice after changing HD file selection.".into();
        }
        if self.hd_type10_pending.take().is_some() {
            self.hd_message =
                "Cleared a staged type-10 choice after changing HD file selection.".into();
        }
        self.hd_selected = Some(index);
        self.hd_effect_slot = 0;
        self.hd_control = self
            .hd_library
            .file(index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => {
                    let model = preset.effect_model_id(0)?;
                    pod_preset::HdType1Control::ALL
                        .into_iter()
                        .find(|control| control.model_id() == model)
                }
                _ => None,
            })
            .unwrap_or(pod_preset::HdType1Control::Screamer(
                pod_preset::ScreamerControl::Drive,
            ));
        self.hd_control_percent = self
            .hd_library
            .file(index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => preset.hd_type1_control_percent(0, self.hd_control),
                _ => None,
            })
            .unwrap_or(0);
        self.hd_mapped_control = self
            .hd_library
            .file(index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => {
                    let model = preset.effect_model_id(0)?;
                    pod_preset::HD_TYPE1_MAPPED_CONTROLS
                        .into_iter()
                        .find(|control| {
                            control.model_id() == model
                                && preset
                                    .hd_type1_mapped_control_percent(0, *control)
                                    .is_some()
                        })
                }
                _ => None,
            })
            .unwrap_or(pod_preset::HD_TYPE1_MAPPED_CONTROLS[0]);
        self.hd_control_percent = self
            .hd_library
            .file(index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => {
                    preset.hd_type1_mapped_control_percent(0, self.hd_mapped_control)
                }
                _ => None,
            })
            .unwrap_or(self.hd_control_percent);
        self.hd_numeric_control = self
            .hd_library
            .file(index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => {
                    let model = preset.effect_model_id(0)?;
                    pod_preset::HD_NUMERIC_CONTROLS.into_iter().find(|control| {
                        control.model_id() == model
                            && preset.hd_numeric_control_value(0, *control).is_some()
                    })
                }
                _ => None,
            })
            .unwrap_or(pod_preset::HD_NUMERIC_CONTROLS[0]);
        self.hd_numeric_value = self
            .hd_library
            .file(index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => {
                    preset.hd_numeric_control_value(0, self.hd_numeric_control)
                }
                _ => None,
            })
            .unwrap_or(self.hd_numeric_control.min());
    }

    pub fn apply_hd_control(&mut self, index: usize) -> bool {
        let result = Session::initial_rig().set_hd_type1_control_percent(
            &mut self.hd_library,
            index,
            self.hd_effect_slot,
            self.hd_control,
            self.hd_control_percent,
        );
        let applied = result.is_ok();
        match result {
            Ok(()) => {
                self.hd_message =
                    "Updated only the traced in-memory value. Nothing was sent.".into();
            }
            Err(error) => self.hd_message = hd_rejection_text(&error),
        }
        applied
    }

    pub fn apply_hd_mapped_control(&mut self, index: usize) -> bool {
        let result = Session::initial_rig().set_hd_type1_mapped_control_percent(
            &mut self.hd_library,
            index,
            self.hd_effect_slot,
            self.hd_mapped_control,
            self.hd_control_percent,
        );
        let applied = result.is_ok();
        match result {
            Ok(()) => {
                self.hd_message =
                    "Updated only the traced in-memory value. Nothing was sent.".into();
            }
            Err(error) => self.hd_message = hd_rejection_text(&error),
        }
        applied
    }

    pub fn apply_hd_numeric_control(&mut self, index: usize) -> bool {
        let result = Session::initial_rig().set_hd_numeric_control_value(
            &mut self.hd_library,
            index,
            self.hd_effect_slot,
            self.hd_numeric_control,
            self.hd_numeric_value,
        );
        let applied = result.is_ok();
        match result {
            Ok(()) => {
                self.hd_message =
                    "Updated only the traced in-memory value. Nothing was sent.".into();
            }
            Err(error) => self.hd_message = hd_rejection_text(&error),
        }
        applied
    }

    pub fn apply_hd_type9_choice(
        &mut self,
        file_index: usize,
        slot: pod_preset::HdFxSlot,
        model_id: u32,
        choice: pod_preset::HdType9Choice,
    ) -> Disposition {
        let current_model_id = self
            .hd_library
            .file(file_index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => preset.effect_model_id(slot.index()),
                _ => None,
            });
        if current_model_id != Some(model_id) {
            if self
                .hd_type9_pending
                .is_some_and(|pending| pending.file_index == file_index && pending.slot == slot)
            {
                self.hd_type9_pending = None;
            }
            self.hd_message =
                "Cleared a staged type-9 choice after its model context changed.".into();
            return Disposition::Blocked;
        }
        let result = Session::extension(ProductProfile::PodHd500x).and_then(|session| {
            session.set_hd_type9_choice(&mut self.hd_library, file_index, slot, choice)
        });
        match result {
            Ok(()) => {
                if self.hd_type9_pending.is_some_and(|pending| {
                    pending.file_index == file_index
                        && pending.slot == slot
                        && pending.choice == choice
                }) {
                    self.hd_type9_pending = None;
                }
                self.hd_message = "Applied the type-9 choice to this offline H5EP entry. Nothing was sent; save a new copy to keep the change.".into();
                Disposition::Applied
            }
            Err(error) => {
                self.hd_message = hd_rejection_text(&error);
                Disposition::Failed
            }
        }
    }

    pub fn apply_hd_type8_choice(
        &mut self,
        file_index: usize,
        slot: pod_preset::HdFxSlot,
        model_id: u32,
        choice: pod_preset::HdType8Choice,
    ) -> Disposition {
        let current_model_id = self
            .hd_library
            .file(file_index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => preset.effect_model_id(slot.index()),
                _ => None,
            });
        if current_model_id != Some(model_id) || pod_preset::hd_type8_choice_key(model_id).is_none()
        {
            if self
                .hd_type8_pending
                .is_some_and(|pending| pending.file_index == file_index && pending.slot == slot)
            {
                self.hd_type8_pending = None;
            }
            self.hd_message =
                "Cleared a staged type-8 choice after its model context changed.".into();
            return Disposition::Blocked;
        }
        let result = Session::extension(ProductProfile::PodHd500x).and_then(|session| {
            session.set_hd_type8_choice(&mut self.hd_library, file_index, slot, choice)
        });
        match result {
            Ok(()) => {
                if self.hd_type8_pending.is_some_and(|pending| {
                    pending.file_index == file_index
                        && pending.slot == slot
                        && pending.model_id == model_id
                        && pending.choice == choice
                }) {
                    self.hd_type8_pending = None;
                }
                self.hd_message = "Applied the type-8 two-choice value to this offline H5EP entry. Nothing was sent; save a new copy to keep the change.".into();
                Disposition::Applied
            }
            Err(error) => {
                self.hd_message = hd_rejection_text(&error);
                Disposition::Failed
            }
        }
    }

    pub fn apply_hd_type10_choice(
        &mut self,
        file_index: usize,
        slot: pod_preset::HdFxSlot,
        model_id: u32,
        choice: pod_preset::HdType10Choice,
    ) -> Disposition {
        let current = self.hd_library.file(file_index).and_then(|f| match f {
            HdEditFile::H5ep(p) => p.effect_model_id(slot.index()),
            _ => None,
        });
        if current != Some(model_id) || pod_preset::hd_type10_choice_key(model_id).is_none() {
            if self
                .hd_type10_pending
                .is_some_and(|p| p.file_index == file_index && p.slot == slot)
            {
                self.hd_type10_pending = None;
            }
            self.hd_message =
                "Cleared a staged type-10 choice after its model context changed.".into();
            return Disposition::Blocked;
        }
        let result = Session::extension(ProductProfile::PodHd500x)
            .and_then(|s| s.set_hd_type10_choice(&mut self.hd_library, file_index, slot, choice));
        match result {
            Ok(()) => {
                if self.hd_type10_pending.is_some_and(|p| {
                    p.file_index == file_index
                        && p.slot == slot
                        && p.model_id == model_id
                        && p.choice == choice
                }) {
                    self.hd_type10_pending = None;
                }
                self.hd_message = "Applied the type-10 choice to this offline H5EP entry. Nothing was sent; save a new copy to keep the change.".into();
                Disposition::Applied
            }
            Err(error) => {
                self.hd_message = hd_rejection_text(&error);
                Disposition::Failed
            }
        }
    }

    pub fn apply_hd_type11_choice(&mut self, pending: PendingHdType11Choice) -> Disposition {
        let key = (pending.file_index, pending.slot, pending.control);
        let current_model = self
            .hd_library
            .file(pending.file_index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => preset.effect_model_id(pending.slot.index()),
                _ => None,
            });
        if current_model != Some(pending.model_id)
            || pending.model_id != pending.control.model_id()
            || !pod_preset::HD_TYPE11_CHOICE_MODEL_KEYS
                .contains(&(pending.control.model_id(), pending.control.key()))
        {
            self.hd_type11_pending.remove(&key);
            self.hd_message = format!(
                "Cleared the staged {} choice after its model context changed.",
                pending.control.label()
            );
            return Disposition::Blocked;
        }
        let result = Session::extension(ProductProfile::PodHd500x).and_then(|session| {
            session.set_hd_type11_choice(
                &mut self.hd_library,
                pending.file_index,
                pending.slot,
                pending.control,
                pending.choice,
            )
        });
        match result {
            Ok(()) => {
                if self.hd_type11_pending.get(&key) == Some(&pending) {
                    self.hd_type11_pending.remove(&key);
                }
                self.hd_message = format!(
                    "Applied the {} menu value to this offline H5EP entry. Nothing was sent; save a new copy to keep the change.",
                    pending.control.label()
                );
                Disposition::Applied
            }
            Err(error) => {
                self.hd_message = hd_rejection_text(&error);
                Disposition::Failed
            }
        }
    }

    pub fn apply_hd_type12_choice(&mut self, pending: PendingHdType12Choice) -> Disposition {
        let key = (pending.file_index, pending.slot, pending.control);
        let current_model = self
            .hd_library
            .file(pending.file_index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => preset.effect_model_id(pending.slot.index()),
                _ => None,
            });
        if current_model != Some(pending.model_id) || pending.model_id != pending.control.model_id()
        {
            self.hd_type12_pending.remove(&key);
            self.hd_message =
                "Cleared the staged type-12 choice after its model context changed.".into();
            return Disposition::Blocked;
        }
        let result = Session::extension(ProductProfile::PodHd500x).and_then(|session| {
            session.set_hd_type12_choice(
                &mut self.hd_library,
                pending.file_index,
                pending.slot,
                pending.control,
                pending.choice,
            )
        });
        match result {
            Ok(()) => {
                if self.hd_type12_pending.get(&key) == Some(&pending) {
                    self.hd_type12_pending.remove(&key);
                }
                self.hd_message = "Applied the type-12 menu value to this offline H5EP entry. Nothing was sent; save a new copy to keep the change.".into();
                Disposition::Applied
            }
            Err(error) => {
                self.hd_message = hd_rejection_text(&error);
                Disposition::Failed
            }
        }
    }

    pub fn apply_hd_type13_choice(&mut self, pending: PendingHdType13Choice) -> Disposition {
        let key = (pending.file_index, pending.slot, pending.control);
        let current_model = self
            .hd_library
            .file(pending.file_index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => preset.effect_model_id(pending.slot.index()),
                _ => None,
            });
        if current_model != Some(pending.model_id) || pending.model_id != pending.control.model_id()
        {
            self.hd_type13_pending.remove(&key);
            self.hd_message =
                "Cleared the staged type-0x0D choice after its model context changed.".into();
            return Disposition::Blocked;
        }
        let result = Session::extension(ProductProfile::PodHd500x).and_then(|session| {
            session.set_hd_type13_choice(
                &mut self.hd_library,
                pending.file_index,
                pending.slot,
                pending.control,
                pending.choice,
            )
        });
        match result {
            Ok(()) => {
                if self.hd_type13_pending.get(&key) == Some(&pending) {
                    self.hd_type13_pending.remove(&key);
                }
                self.hd_message = "Applied the static-derived type-0x0D choice to this offline H5EP entry. Nothing was sent; save a new copy to keep the change.".into();
                Disposition::Applied
            }
            Err(error) => {
                self.hd_message = hd_rejection_text(&error);
                Disposition::Failed
            }
        }
    }

    pub fn stage_hd_type13_choice(
        &mut self,
        file_index: usize,
        slot: pod_preset::HdFxSlot,
        model_id: u32,
        control: pod_preset::HdType13Control,
        choice: pod_preset::HdType13Choice,
    ) {
        if model_id != control.model_id() {
            return;
        }
        self.hd_type13_pending.insert(
            (file_index, slot, control),
            PendingHdType13Choice {
                file_index,
                slot,
                model_id,
                control,
                choice,
            },
        );
    }

    pub fn apply_hd_type19_choice(&mut self, pending: PendingHdType19Choice) -> Disposition {
        let key = (pending.file_index, pending.slot, pending.control);
        let current_model = self
            .hd_library
            .file(pending.file_index)
            .and_then(|file| match file {
                HdEditFile::H5ep(preset) => preset.effect_model_id(pending.slot.index()),
                _ => None,
            });
        if current_model != Some(pending.model_id) || pending.model_id != pending.control.model_id()
        {
            self.hd_type19_pending.remove(&key);
            self.hd_message =
                "Cleared the staged type-0x13 choice after its model context changed.".into();
            return Disposition::Blocked;
        }
        let result = Session::extension(ProductProfile::PodHd500x).and_then(|session| {
            session.set_hd_type19_choice(
                &mut self.hd_library,
                pending.file_index,
                pending.slot,
                pending.control,
                pending.choice,
            )
        });
        match result {
            Ok(()) => {
                if self.hd_type19_pending.get(&key) == Some(&pending) {
                    self.hd_type19_pending.remove(&key);
                }
                self.hd_message = "Applied the static-derived type-0x13 choice to this offline H5EP entry. Nothing was sent; save a new copy to keep the change.".into();
                Disposition::Applied
            }
            Err(error) => {
                self.hd_message = hd_rejection_text(&error);
                Disposition::Failed
            }
        }
    }

    pub fn stage_hd_type19_choice(
        &mut self,
        file_index: usize,
        slot: pod_preset::HdFxSlot,
        model_id: u32,
        control: pod_preset::HdType19Control,
        choice: pod_preset::HdType19Choice,
    ) {
        if model_id != control.model_id() {
            return;
        }
        self.hd_type19_pending.insert(
            (file_index, slot, control),
            PendingHdType19Choice {
                file_index,
                slot,
                model_id,
                control,
                choice,
            },
        );
    }

    pub fn stage_hd_type12_choice(
        &mut self,
        file_index: usize,
        slot: pod_preset::HdFxSlot,
        model_id: u32,
        control: pod_preset::HdType12Control,
        choice: pod_preset::HdType12Choice,
    ) {
        if model_id != control.model_id() {
            return;
        }
        self.hd_type12_pending.insert(
            (file_index, slot, control),
            PendingHdType12Choice {
                file_index,
                slot,
                model_id,
                control,
                choice,
            },
        );
    }

    pub fn stage_hd_type11_choice(
        &mut self,
        file_index: usize,
        slot: pod_preset::HdFxSlot,
        model_id: u32,
        control: pod_preset::HdType11Control,
        choice: pod_preset::HdType11Choice,
    ) {
        if model_id != control.model_id() {
            return;
        }
        self.hd_type11_pending.insert(
            (file_index, slot, control),
            PendingHdType11Choice {
                file_index,
                slot,
                model_id,
                control,
                choice,
            },
        );
    }

    pub fn stage_hd_type10_choice(
        &mut self,
        file_index: usize,
        slot: pod_preset::HdFxSlot,
        model_id: u32,
        choice: pod_preset::HdType10Choice,
    ) {
        self.hd_type10_pending = Some(PendingHdType10Choice {
            file_index,
            slot,
            model_id,
            choice,
        });
    }

    pub fn stage_hd_type9_choice(
        &mut self,
        file_index: usize,
        slot: pod_preset::HdFxSlot,
        model_id: u32,
        choice: pod_preset::HdType9Choice,
    ) {
        self.hd_type8_pending = None;
        self.hd_type9_pending = Some(PendingHdType9Choice {
            file_index,
            slot,
            model_id,
            choice,
        });
    }

    pub fn stage_hd_type8_choice(
        &mut self,
        file_index: usize,
        slot: pod_preset::HdFxSlot,
        model_id: u32,
        choice: pod_preset::HdType8Choice,
    ) {
        self.hd_type9_pending = None;
        self.hd_type8_pending = Some(PendingHdType8Choice {
            file_index,
            slot,
            model_id,
            choice,
        });
    }

    pub fn import_hd_bytes(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        let summary = Session::initial_rig()
            .import_hd_editor_file(&mut self.hd_library, bytes)
            .map_err(|error| hd_rejection_text(&error))?;
        self.select_hd_file(summary.index);
        self.hd_message = "Loaded an offline HD Edit file. Internal product target and physical compatibility remain unverified.".into();
        Ok(())
    }

    pub fn staged_choices(&self) -> impl Iterator<Item = PendingChoice> + '_ {
        self.hd_type8_pending
            .map(PendingChoice::Type8)
            .into_iter()
            .chain(self.hd_type9_pending.map(PendingChoice::Type9))
            .chain(self.hd_type10_pending.map(PendingChoice::Type10))
            .chain(
                self.hd_type11_pending
                    .values()
                    .copied()
                    .map(PendingChoice::Type11),
            )
            .chain(
                self.hd_type12_pending
                    .values()
                    .copied()
                    .map(PendingChoice::Type12),
            )
            .chain(
                self.hd_type13_pending
                    .values()
                    .copied()
                    .map(PendingChoice::Type13),
            )
            .chain(
                self.hd_type19_pending
                    .values()
                    .copied()
                    .map(PendingChoice::Type19),
            )
    }

    pub fn has_staged_choice(&self) -> bool {
        self.hd_type9_pending.is_some()
            || self.hd_type8_pending.is_some()
            || self.hd_type10_pending.is_some()
            || !self.hd_type11_pending.is_empty()
            || !self.hd_type12_pending.is_empty()
            || !self.hd_type13_pending.is_empty()
            || !self.hd_type19_pending.is_empty()
    }
    pub fn pending_changes(&self) -> Vec<String> {
        let mut pending = (0..self.hd_library.len())
            .filter(|&index| self.hd_library.is_dirty(index))
            .filter_map(|index| {
                self.hd_library
                    .file(index)
                    .map(|file| format!("Offline HD Edit {} (file {})", file.kind(), index + 1))
            })
            .collect::<Vec<_>>();
        let staged = self.staged_choices().count();
        if staged > 0 {
            pending.push(format!("Staged HD Edit choices: {staged}"));
        }
        pending
    }
    fn hd_choice_intent(
        &self,
        pending: PendingChoice,
        decision: ChoiceDecision,
        surface: Hd500xSurface,
    ) -> Option<Hd500xIntent> {
        let HdEditFile::H5ep(preset) = self.hd_library.file(pending.file_index())? else {
            return None;
        };
        let stored = match pending {
            PendingChoice::Type8(pending) => match preset.hd_type8_choice_value(pending.slot) {
                pod_preset::HdType8ChoiceValue::Choice(choice) => Some(choice.index()),
                _ => None,
            },
            PendingChoice::Type9(pending) => match preset.hd_type9_choice_value(pending.slot) {
                pod_preset::HdType9ChoiceValue::Choice(choice) => Some(choice.index()),
                _ => None,
            },
            PendingChoice::Type10(pending) => match preset.hd_type10_choice_value(pending.slot) {
                pod_preset::HdType10ChoiceValue::Choice(choice) => Some(choice.index()),
                _ => None,
            },
            PendingChoice::Type11(pending) => {
                match preset.hd_type11_choice_value(pending.slot, pending.control) {
                    pod_preset::HdType11ChoiceValue::Choice(choice) => Some(choice.index()),
                    _ => None,
                }
            }
            PendingChoice::Type12(pending) => {
                match preset.hd_type12_choice_value(pending.slot, pending.control) {
                    pod_preset::HdType12ChoiceValue::Choice(choice) => Some(choice.index()),
                    _ => None,
                }
            }
            PendingChoice::Type13(pending) => {
                match preset.hd_type13_choice_value(pending.slot, pending.control) {
                    pod_preset::HdType13ChoiceValue::Choice(choice) => Some(choice.index()),
                    _ => None,
                }
            }
            PendingChoice::Type19(pending) => {
                match preset.hd_type19_choice_value(pending.slot, pending.control) {
                    pod_preset::HdType19ChoiceValue::Choice(choice) => Some(choice.index()),
                    _ => None,
                }
            }
        };
        let staged = Some(Hd500xValue::Choice(pending.choice_index()));
        let stored = stored.map(Hd500xValue::Choice);
        let (old, new) = match decision {
            ChoiceDecision::Apply => (stored, staged),
            ChoiceDecision::Discard => (staged, stored),
            ChoiceDecision::KeepEditing => (staged, staged),
        };
        Some(Hd500xIntent::Edit {
            edit: decision.edit(),
            surface,
            field: pending.field()?,
            old,
            new,
        })
    }

    pub fn resolve_hd_choice(
        &mut self,
        pending: PendingChoice,
        decision: ChoiceDecision,
        surface: Hd500xSurface,
    ) -> (Option<Hd500xIntent>, Disposition) {
        let intent = self.hd_choice_intent(pending, decision, surface);
        let disposition = match decision {
            ChoiceDecision::Apply => match pending {
                PendingChoice::Type8(p) => {
                    self.apply_hd_type8_choice(p.file_index, p.slot, p.model_id, p.choice)
                }
                PendingChoice::Type9(p) => {
                    self.apply_hd_type9_choice(p.file_index, p.slot, p.model_id, p.choice)
                }
                PendingChoice::Type10(p) => {
                    self.apply_hd_type10_choice(p.file_index, p.slot, p.model_id, p.choice)
                }
                PendingChoice::Type11(p) => self.apply_hd_type11_choice(p),
                PendingChoice::Type12(p) => self.apply_hd_type12_choice(p),
                PendingChoice::Type13(p) => self.apply_hd_type13_choice(p),
                PendingChoice::Type19(p) => self.apply_hd_type19_choice(p),
            },
            ChoiceDecision::Discard => {
                self.discard_hd_choice(pending);
                Disposition::Applied
            }
            ChoiceDecision::KeepEditing => Disposition::Cancelled,
        };
        let disposition = match (intent, disposition) {
            (
                Some(Hd500xIntent::Edit {
                    edit: Hd500xEdit::Apply,
                    old,
                    new,
                    ..
                }),
                Disposition::Applied,
            ) if old == new => Disposition::NoOp,
            _ => disposition,
        };
        (intent, disposition)
    }

    fn discard_hd_choice(&mut self, pending: PendingChoice) {
        self.hd_message = match pending {
            PendingChoice::Type8(_) => {
                self.hd_type8_pending = None;
                "Discarded the staged HD type-8 choice.".into()
            }
            PendingChoice::Type9(_) => {
                self.hd_type9_pending = None;
                "Discarded the staged HD type-9 choice.".into()
            }
            PendingChoice::Type10(_) => {
                self.hd_type10_pending = None;
                "Discarded the staged type-10 choice.".into()
            }
            PendingChoice::Type11(p) => {
                self.hd_type11_pending
                    .remove(&(p.file_index, p.slot, p.control));
                format!("Discarded the staged {} choice.", p.control.label())
            }
            PendingChoice::Type12(p) => {
                self.hd_type12_pending
                    .remove(&(p.file_index, p.slot, p.control));
                "Discarded the staged type-12 choice.".into()
            }
            PendingChoice::Type13(p) => {
                self.hd_type13_pending
                    .remove(&(p.file_index, p.slot, p.control));
                "Discarded the staged type-0x0D choice.".into()
            }
            PendingChoice::Type19(p) => {
                self.hd_type19_pending
                    .remove(&(p.file_index, p.slot, p.control));
                "Discarded the staged type-0x13 choice.".into()
            }
        };
    }

    /// Save an offline copy and advance this entry's saved baseline only on success.
    pub fn save_copy(&mut self, index: usize, path: &Path) -> Result<(), String> {
        self.save_copy_with_replace(index, path, false)
    }

    pub fn save_copy_with_replace(
        &mut self,
        index: usize,
        path: &Path,
        replace: bool,
    ) -> Result<(), String> {
        Session::initial_rig()
            .save_hd_editor_copy_with_replace(&self.hd_library, path, index, replace)
            .map_err(|error| hd_rejection_text(&error))?;
        self.hd_library
            .note_saved(index)
            .map_err(|error| error.detail())
    }
}

pub fn hd_rejection_text(rejection: &Rejection) -> String {
    match rejection {
        Rejection::Format { detail } => detail.clone(),
        other => format!("{other:?}"),
    }
}
