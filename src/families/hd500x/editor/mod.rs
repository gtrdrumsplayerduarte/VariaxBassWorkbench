use super::*;
#[cfg(test)]
use variax_workbench::hd_editor::PendingHdType9Choice;
use variax_workbench::hd_editor::{ChoiceDecision, HdDocument, PendingChoice, hd_rejection_text};
use variax_workbench::pod_preset::{HdEditFile, HdEditorLibrary};
#[cfg(test)]
use variax_workbench::session_log;
use variax_workbench::session_log::{
    Control, Disposition, Endpoint, Hd500xChoices, Hd500xDefaultGroup, Hd500xEdit, Hd500xField,
    Hd500xFileCommand, Hd500xFilePhase, Hd500xIntent, Hd500xParameter, Hd500xSurface, Hd500xValue,
    Operation, UiAction, WidgetInput,
};
use variax_workbench::ui::interaction::{self, ValueOutput};

mod logging;
use logging::*;

#[cfg(test)]
mod tests;

#[cfg(test)]
fn hd_type12_combo_button() -> &'static str {
    "hd-type12-combo"
}

#[cfg(test)]
fn hd_type12_option_button(choice: pod_preset::HdType12Choice) -> &'static str {
    ["hd-type12-option-0", "hd-type12-option-1"][choice.index() as usize]
}

fn hd_type12_apply_button() -> &'static str {
    "apply-hd-type12"
}

fn hd_type12_discard_button() -> &'static str {
    "discard-hd-type12"
}

#[cfg(test)]
fn hd_type13_option_button(choice: pod_preset::HdType13Choice) -> &'static str {
    [
        "hd-type13-option-0",
        "hd-type13-option-1",
        "hd-type13-option-2",
        "hd-type13-option-3",
    ][choice.index() as usize]
}

fn hd_type13_apply_button() -> &'static str {
    "apply-hd-type13"
}

fn hd_type13_discard_button() -> &'static str {
    "discard-hd-type13"
}

#[cfg(test)]
fn hd_type19_option_button(choice: pod_preset::HdType19Choice) -> &'static str {
    [
        "hd-type19-option-0",
        "hd-type19-option-1",
        "hd-type19-option-2",
        "hd-type19-option-3",
        "hd-type19-option-4",
        "hd-type19-option-5",
        "hd-type19-option-6",
        "hd-type19-option-7",
    ][choice.index() as usize]
}

fn hd_type19_apply_button() -> &'static str {
    "apply-hd-type19"
}

fn hd_type19_discard_button() -> &'static str {
    "discard-hd-type19"
}

fn hd_type11_control_index(control: pod_preset::HdType11Control) -> usize {
    match control {
        pod_preset::HdType11Control::Model020a001eKey3f100002 => 0,
        pod_preset::HdType11Control::Model020a001eKey3f100003 => 1,
        pod_preset::HdType11Control::Model020a001dKey3f100001 => 2,
        pod_preset::HdType11Control::Model020a001dKey3f100002 => 3,
    }
}

#[cfg(test)]
fn hd_type11_combo_button(control: pod_preset::HdType11Control) -> &'static str {
    [
        "hd-type11-combo-0",
        "hd-type11-combo-1",
        "hd-type11-combo-2",
        "hd-type11-combo-3",
    ][hd_type11_control_index(control)]
}

#[cfg(test)]
fn hd_type11_option_button(
    control: pod_preset::HdType11Control,
    choice: pod_preset::HdType11Choice,
) -> &'static str {
    const IDS: [[&str; 5]; 4] = [
        [
            "hd-type11-option-0-0",
            "hd-type11-option-0-1",
            "hd-type11-option-0-2",
            "hd-type11-option-0-3",
            "hd-type11-option-0-4",
        ],
        [
            "hd-type11-option-1-0",
            "hd-type11-option-1-1",
            "hd-type11-option-1-2",
            "hd-type11-option-1-3",
            "hd-type11-option-1-4",
        ],
        [
            "hd-type11-option-2-0",
            "hd-type11-option-2-1",
            "hd-type11-option-2-2",
            "hd-type11-option-2-3",
            "hd-type11-option-2-4",
        ],
        [
            "hd-type11-option-3-0",
            "hd-type11-option-3-1",
            "hd-type11-option-3-2",
            "hd-type11-option-3-3",
            "hd-type11-option-3-4",
        ],
    ];
    IDS[hd_type11_control_index(control)][choice.index() as usize]
}

fn hd_type11_apply_button(control: pod_preset::HdType11Control) -> &'static str {
    [
        "apply-hd-type11-0",
        "apply-hd-type11-1",
        "apply-hd-type11-2",
        "apply-hd-type11-3",
    ][hd_type11_control_index(control)]
}

fn hd_type11_discard_button(control: pod_preset::HdType11Control) -> &'static str {
    [
        "discard-hd-type11-0",
        "discard-hd-type11-1",
        "discard-hd-type11-2",
        "discard-hd-type11-3",
    ][hd_type11_control_index(control)]
}
pub(super) struct HdEditor {
    document: HdDocument,
    hd_slider_drag: Option<(egui::Id, Operation)>,
    #[cfg(test)]
    session_log: Option<session_log::SessionLog>,
    #[cfg(test)]
    hd_buttons: HashMap<&'static str, Rect>,
    #[cfg(test)]
    hd_scroll_area: Option<(egui::Id, Rect, f32)>,
}

impl std::ops::Deref for HdEditor {
    type Target = HdDocument;

    fn deref(&self) -> &Self::Target {
        &self.document
    }
}

impl std::ops::DerefMut for HdEditor {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.document
    }
}

impl HdEditor {
    fn new() -> Self {
        Self {
            document: HdDocument::default(),
            hd_slider_drag: None,
            #[cfg(test)]
            session_log: None,
            #[cfg(test)]
            hd_buttons: HashMap::new(),
            #[cfg(test)]
            hd_scroll_area: None,
        }
    }

    fn select_hd_file(&mut self, index: usize) {
        self.document.select_hd_file(index);
        self.hd_slider_drag = None;
    }

    fn import_hd_bytes(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        self.document.import_hd_bytes(bytes)?;
        self.hd_slider_drag = None;
        Ok(())
    }

    fn log_operation(&self) -> Operation {
        #[cfg(test)]
        if let Some(log) = &self.session_log {
            return Operation::with_log(log, Endpoint::Hd500x);
        }
        Operation::begin(Endpoint::Hd500x)
    }

    pub(super) fn show_hd_panel(&mut self, services: &mut EditorServices<'_>, ui: &mut egui::Ui) {
        if let Some(input) = self.hd_button(ui, "load-hd-file", "Open HD Edit file…") {
            self.open_hd_file(ui.ctx(), services, input);
        }
        let selected_enable = self.hd_selected.and_then(|index| {
            let slot = pod_preset::HdFxSlot::new(self.hd_effect_slot).ok()?;
            let HdEditFile::H5ep(preset) = self.hd_library.file(index)? else {
                return None;
            };
            Some((index, slot, preset.effect_enabled(slot)?))
        });
        if let Some((index, slot, enabled)) = selected_enable {
            let (button_id, label) = if enabled {
                ("disable-hd-effect", "Disable effect offline")
            } else {
                ("enable-hd-effect", "Enable effect offline")
            };
            if let Some(input) = self.hd_button(ui, button_id, label) {
                let result = Session::extension(ProductProfile::PodHd500x).and_then(|session| {
                    session.set_hd_effect_enabled(
                        &mut self.document.hd_library,
                        index,
                        slot,
                        !enabled,
                    )
                });
                let operation = self.log_operation();
                record_hd(
                    &operation,
                    input,
                    hd_edit(
                        Hd500xEdit::Apply,
                        Hd500xField::EffectEnabled {
                            slot: slot.index() as u8,
                        },
                        Some(Hd500xValue::Toggle(enabled)),
                        Some(Hd500xValue::Toggle(!enabled)),
                    ),
                    if result.is_ok() {
                        Disposition::Applied
                    } else {
                        Disposition::Failed
                    },
                );
                operation.finished(result.is_ok());
                match result {
                    Ok(()) => {
                        self.hd_message = format!(
                            "Effect {} updated in this offline preset. Nothing was sent; save a new copy to keep the change.",
                            if enabled { "disabled" } else { "enabled" }
                        );
                    }
                    Err(error) => self.hd_message = hd_rejection_text(&error),
                }
            }
        }
        if let Some(pending) = self.hd_type9_pending
            && self.hd_selected == Some(pending.file_index)
            && self.hd_effect_slot == pending.slot.index()
        {
            ui.label(format!(
                "{} for FX slot {} is staged.",
                pending.choice.label(),
                pending.slot.index()
            ));
            ui.horizontal(|ui| {
                if let Some(input) =
                    self.hd_button(ui, "apply-hd-type9-choice", "Apply offline choice")
                {
                    self.resolve_hd_choice(
                        input,
                        PendingChoice::Type9(pending),
                        ChoiceDecision::Apply,
                        Hd500xSurface::Editor,
                    );
                }
                if let Some(input) =
                    self.hd_button(ui, "discard-hd-type9-choice", "Discard staged choice")
                {
                    self.resolve_hd_choice(
                        input,
                        PendingChoice::Type9(pending),
                        ChoiceDecision::Discard,
                        Hd500xSurface::Editor,
                    );
                }
            });
        }
        if let Some(pending) = self.hd_type8_pending
            && self.hd_selected == Some(pending.file_index)
            && self.hd_effect_slot == pending.slot.index()
        {
            ui.label(format!(
                "{} for FX slot {} is staged.",
                pending.choice.label(),
                pending.slot.index()
            ));
            ui.horizontal(|ui| {
                if let Some(input) =
                    self.hd_button(ui, "apply-hd-type8-choice", "Apply offline choice")
                {
                    self.resolve_hd_choice(
                        input,
                        PendingChoice::Type8(pending),
                        ChoiceDecision::Apply,
                        Hd500xSurface::Editor,
                    );
                }
                if let Some(input) =
                    self.hd_button(ui, "discard-hd-type8-choice", "Discard staged choice")
                {
                    self.resolve_hd_choice(
                        input,
                        PendingChoice::Type8(pending),
                        ChoiceDecision::Discard,
                        Hd500xSurface::Editor,
                    );
                }
            });
        }
        if let Some(pending) = self.hd_type10_pending
            && self.hd_selected == Some(pending.file_index)
            && self.hd_effect_slot == pending.slot.index()
        {
            ui.label(format!(
                "{} for FX slot {} is staged.",
                pending.choice.label(),
                pending.slot.index()
            ));
            ui.horizontal(|ui| {
                if let Some(input) =
                    self.hd_button(ui, "apply-hd-type10-choice", "Apply offline choice")
                {
                    self.resolve_hd_choice(
                        input,
                        PendingChoice::Type10(pending),
                        ChoiceDecision::Apply,
                        Hd500xSurface::Editor,
                    );
                }
                if let Some(input) =
                    self.hd_button(ui, "discard-hd-type10-choice", "Discard staged choice")
                {
                    self.resolve_hd_choice(
                        input,
                        PendingChoice::Type10(pending),
                        ChoiceDecision::Discard,
                        Hd500xSurface::Editor,
                    );
                }
            });
        }
        if let Some(index) = self
            .hd_selected
            .filter(|&index| self.hd_library.file(index).is_some())
            && let Some(input) = self.hd_button(ui, "save-hd-copy", "Save HD file copy…")
        {
            self.save_hd_file(
                ui.ctx(),
                services,
                Some(index),
                Hd500xFileCommand::SaveCopy,
                input,
            );
        }

        ui.separator();
        let scroll = egui::ScrollArea::vertical()
            .max_height(560.0)
            .id_salt("pod-hd-editor-panel")
            .show(ui, |ui| self.hd_editor_panel(ui));
        #[cfg(test)]
        {
            self.hd_scroll_area = Some((scroll.id, scroll.inner_rect, scroll.content_size.y));
        }
        #[cfg(not(test))]
        let _ = scroll;
    }

    #[cfg(test)]
    pub(super) fn discard_next_dirty_hd(&mut self) -> bool {
        let Some(index) = self.hd_library.first_dirty() else {
            return false;
        };
        self.discard_hd_at(index)
    }

    pub(super) fn hd_quit_dialog(&mut self, services: &mut EditorServices<'_>, ui: &mut egui::Ui) {
        let staged = self
            .staged_choices()
            .find(|choice| !services.discard_approved(close_key(*choice)));
        if let Some(PendingChoice::Type8(staged)) = staged {
            let mut apply = None;
            let mut discard = None;
            let mut cancel = None;
            ui.scope(|ui| {
                    ui.label(format!(
                        "{} for H5EP entry {} / FX slot {} is staged but not applied.",
                        staged.choice.label(),
                        staged.file_index,
                        staged.slot.index()
                    ));
                    ui.label("Apply updates only this offline preset value. Discard clears the staged choice.");
                    ui.horizontal(|ui| {
                        let response = ui.button("Apply staged choice");
                        #[cfg(test)]
                        services.prompt_buttons.insert("apply-type8", response.rect);
                        apply = interaction::button_input(&response);
                        let response = ui.button("Keep editing");
                        #[cfg(test)]
                        services.prompt_buttons.insert("cancel", response.rect);
                        cancel = interaction::button_input(&response);
                        let response = ui.button("Discard staged choice");
                        #[cfg(test)]
                        services.prompt_buttons.insert("discard", response.rect);
                        discard = interaction::button_input(&response);
                    });
                });
            self.resolve_hd_close_choice(
                services,
                PendingChoice::Type8(staged),
                cancel,
                apply,
                discard,
            );
            return;
        }
        if let Some(PendingChoice::Type9(staged)) = staged {
            let mut apply = None;
            let mut discard = None;
            let mut cancel = None;
            ui.scope(|ui| {
                    ui.label(format!(
                        "{} for H5EP entry {} / FX slot {} is staged but not applied.",
                        staged.choice.label(),
                        staged.file_index,
                        staged.slot.index()
                    ));
                    ui.label("Apply updates only this offline preset value. Discard clears the staged choice.");
                    ui.horizontal(|ui| {
                        let response = ui.button("Apply staged choice");
                        #[cfg(test)]
                        services.prompt_buttons.insert("apply-type9", response.rect);
                        apply = interaction::button_input(&response);
                        let response = ui.button("Keep editing");
                        #[cfg(test)]
                        services.prompt_buttons.insert("cancel", response.rect);
                        cancel = interaction::button_input(&response);
                        let response = ui.button("Discard staged choice");
                        #[cfg(test)]
                        services.prompt_buttons.insert("discard", response.rect);
                        discard = interaction::button_input(&response);
                    });
                });
            self.resolve_hd_close_choice(
                services,
                PendingChoice::Type9(staged),
                cancel,
                apply,
                discard,
            );
            return;
        }
        if let Some(PendingChoice::Type10(staged)) = staged {
            let mut apply = None;
            let mut discard = None;
            let mut cancel = None;
            ui.scope(|ui| {
                ui.label(format!(
                    "{} for H5EP entry {} / FX slot {} is staged but not applied.",
                    staged.choice.label(),
                    staged.file_index,
                    staged.slot.index()
                ));
                ui.label("Apply changes only the selected offline H5EP value.");
                ui.horizontal(|ui| {
                    let r = ui.button("Apply staged choice");
                    #[cfg(test)]
                    services.prompt_buttons.insert("apply-type10", r.rect);
                    apply = interaction::button_input(&r);
                    let r = ui.button("Keep editing");
                    #[cfg(test)]
                    services.prompt_buttons.insert("cancel", r.rect);
                    cancel = interaction::button_input(&r);
                    let r = ui.button("Discard staged choice");
                    #[cfg(test)]
                    services.prompt_buttons.insert("discard", r.rect);
                    discard = interaction::button_input(&r);
                });
            });
            self.resolve_hd_close_choice(
                services,
                PendingChoice::Type10(staged),
                cancel,
                apply,
                discard,
            );
            return;
        }
        if let Some(PendingChoice::Type11(staged)) = staged {
            let mut apply = None;
            let mut discard = None;
            let mut cancel = None;
            ui.scope(|ui| {
                ui.label(format!(
                    "{} ({}) for H5EP entry {} / FX slot {} is staged but not applied.",
                    staged.choice.label(),
                    staged.control.label(),
                    staged.file_index,
                    staged.slot.index()
                ));
                ui.label("Apply changes only the selected offline H5EP value.");
                ui.horizontal(|ui| {
                    let r = ui.button("Apply staged choice");
                    #[cfg(test)]
                    services.prompt_buttons.insert("apply-type11", r.rect);
                    apply = interaction::button_input(&r);
                    let r = ui.button("Keep editing");
                    #[cfg(test)]
                    services.prompt_buttons.insert("cancel", r.rect);
                    cancel = interaction::button_input(&r);
                    let r = ui.button("Discard staged choice");
                    #[cfg(test)]
                    services.prompt_buttons.insert("discard", r.rect);
                    discard = interaction::button_input(&r);
                });
            });
            self.resolve_hd_close_choice(
                services,
                PendingChoice::Type11(staged),
                cancel,
                apply,
                discard,
            );
            return;
        }
        if let Some(PendingChoice::Type12(staged)) = staged {
            let mut apply = None;
            let mut discard = None;
            let mut cancel = None;
            ui.scope(|ui| {
                ui.label(format!(
                    "{} for H5EP entry {} / FX slot {} is staged but not applied.",
                    staged.choice.label(),
                    staged.file_index,
                    staged.slot.index()
                ));
                ui.label("Apply changes only the selected offline H5EP value.");
                ui.horizontal(|ui| {
                    let r = ui.button("Apply staged choice");
                    #[cfg(test)]
                    services.prompt_buttons.insert("apply-type12", r.rect);
                    apply = interaction::button_input(&r);
                    let r = ui.button("Keep editing");
                    #[cfg(test)]
                    services.prompt_buttons.insert("cancel", r.rect);
                    cancel = interaction::button_input(&r);
                    let r = ui.button("Discard staged choice");
                    #[cfg(test)]
                    services.prompt_buttons.insert("discard", r.rect);
                    discard = interaction::button_input(&r);
                });
            });
            self.resolve_hd_close_choice(
                services,
                PendingChoice::Type12(staged),
                cancel,
                apply,
                discard,
            );
            return;
        }
        if let Some(PendingChoice::Type13(staged)) = staged {
            let mut apply = None;
            let mut discard = None;
            let mut cancel = None;
            ui.scope(|ui| {
                    ui.label(format!("{} for H5EP entry {} / FX slot {} is staged but not applied.", staged.choice.label(), staged.file_index, staged.slot.index()));
                    ui.label("Static-derived neutral choice; Apply changes only this offline H5EP value word.");
                    ui.horizontal(|ui| {
                        let r = ui.button("Apply staged choice");
                        #[cfg(test)] services.prompt_buttons.insert("apply-type13", r.rect);
                        apply = interaction::button_input(&r);
                        let r = ui.button("Keep editing");
                        #[cfg(test)] services.prompt_buttons.insert("cancel", r.rect);
                        cancel = interaction::button_input(&r);
                        let r = ui.button("Discard staged choice");
                        #[cfg(test)] services.prompt_buttons.insert("discard", r.rect);
                        discard = interaction::button_input(&r);
                    });
                });
            self.resolve_hd_close_choice(
                services,
                PendingChoice::Type13(staged),
                cancel,
                apply,
                discard,
            );
            return;
        }
        if let Some(PendingChoice::Type19(staged)) = staged {
            let mut apply = None;
            let mut discard = None;
            let mut cancel = None;
            ui.scope(|ui| {
                    ui.label(format!("{} for H5EP entry {} / FX slot {} is staged but not applied.", staged.choice.label(), staged.file_index, staged.slot.index()));
                    ui.label("Static-derived neutral choice; Apply changes only this offline H5EP value word.");
                    ui.horizontal(|ui| {
                        let r = ui.button("Apply staged choice");
                        #[cfg(test)] services.prompt_buttons.insert("apply-type19", r.rect);
                        apply = interaction::button_input(&r);
                        let r = ui.button("Keep editing");
                        #[cfg(test)] services.prompt_buttons.insert("cancel", r.rect);
                        cancel = interaction::button_input(&r);
                        let r = ui.button("Discard staged choice");
                        #[cfg(test)] services.prompt_buttons.insert("discard", r.rect);
                        discard = interaction::button_input(&r);
                    });
                });
            self.resolve_hd_close_choice(
                services,
                PendingChoice::Type19(staged),
                cancel,
                apply,
                discard,
            );
            return;
        }
        let Some(index) = self.close_file(services) else {
            services.finish_close_if(!self.hd_close_remaining(services));
            return;
        };
        let kind = self
            .hd_library
            .file(index)
            .map(HdEditFile::kind)
            .unwrap_or("HD editor file");
        let remaining = self.hd_library.dirty_count();
        let mut discard = None;
        let mut save_continue = None;
        let mut cancel = None;
        ui.scope(|ui| {
                ui.label(format!(
                    "The selected {kind} has an offline edit that is not saved. {remaining} HD file(s) are unsaved."
                ));
                ui.label("Save writes a new copy only; no device operation is available.");
                ui.horizontal(|ui| {
                    let response = ui.button("Save copy and continue…");
                    #[cfg(test)]
                    services.prompt_buttons.insert("save", response.rect);
                    save_continue = interaction::button_input(&response);
                    let response = ui.button("Keep editing");
                    #[cfg(test)]
                    services.prompt_buttons.insert("cancel", response.rect);
                    cancel = interaction::button_input(&response);
                    let response = ui.button("Discard this edit");
                    #[cfg(test)]
                    services.prompt_buttons.insert("discard", response.rect);
                    discard = interaction::button_input(&response);
                });
            });
        if let Some(input) = cancel {
            self.record_hd(input, Hd500xIntent::KeepEditing, Disposition::Cancelled);
            services.close = CloseResult::Cancelled;
        } else if let Some(input) = save_continue {
            self.save_hd_file(
                ui.ctx(),
                services,
                Some(index),
                Hd500xFileCommand::SaveAndClose,
                input,
            );
        } else if let Some(input) = discard {
            services.defer_discard::<Self>(
                egui::Id::new(("hd-close-file", index)),
                move |editor| {
                    let discarded = editor.discard_hd_at(index);
                    editor.record_hd(
                        input,
                        Hd500xIntent::DiscardUnsaved,
                        if discarded {
                            Disposition::Applied
                        } else {
                            Disposition::Failed
                        },
                    );
                },
            );
            services.finish_close_if(!self.hd_close_remaining(services));
        }
    }

    fn resolve_hd_close_choice(
        &mut self,
        services: &mut EditorServices<'_>,
        pending: PendingChoice,
        cancel: Option<WidgetInput>,
        apply: Option<WidgetInput>,
        discard: Option<WidgetInput>,
    ) {
        if let Some(input) = cancel {
            self.resolve_hd_choice(
                input,
                pending,
                ChoiceDecision::KeepEditing,
                Hd500xSurface::CloseDialog,
            );
            services.close = CloseResult::Cancelled;
        } else if let Some(input) = apply {
            self.resolve_hd_choice(
                input,
                pending,
                ChoiceDecision::Apply,
                Hd500xSurface::CloseDialog,
            );
            services.finish_close_if(!self.hd_close_remaining(services));
        } else if let Some(input) = discard {
            services.defer_discard::<Self>(close_key(pending), move |editor| {
                editor.resolve_hd_choice(
                    input,
                    pending,
                    ChoiceDecision::Discard,
                    Hd500xSurface::CloseDialog,
                );
            });
            services.finish_close_if(!self.hd_close_remaining(services));
        }
    }

    fn hd_button(
        &mut self,
        ui: &mut egui::Ui,
        id: &'static str,
        label: &str,
    ) -> Option<WidgetInput> {
        let response = ui.button(label);
        #[cfg(test)]
        self.hd_buttons.insert(id, response.rect);
        #[cfg(not(test))]
        let _ = id;
        interaction::button_input(&response)
    }
    fn hd_editor_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("POD HD Edit files · offline");
        ui.label(pod_preset::HD_EDITOR_OFFLINE_NOTICE);
        ui.label("Fixed H5EP/H5ES/H5EB framing and selected source-traced type-1 and numeric controls are supported across nine effect models. Auxiliary widgets and all other rows remain opaque; file association does not prove physical target compatibility.");
        ui.label("No device, audio, firmware or driver operation is available here. Copy saves never replace an existing file.");

        let selected_octave_fuzz = self.hd_selected.and_then(|index| {
            self.hd_library.file(index).and_then(|file| match file {
                HdEditFile::H5ep(preset) => preset.effect_model_id(self.hd_effect_slot),
                _ => None,
            })
        }) == Some(
            pod_preset::HdType1Control::OctaveFuzz(pod_preset::OctaveFuzzControl::Drive).model_id(),
        );
        if selected_octave_fuzz {
            let reverb_defaults =
                egui::CollapsingHeader::new("Additional source-derived reverb defaults")
                    .id_salt("hd-octave-fuzz-reverb-defaults")
                    .default_open(self.document.reverb_defaults_open)
                    .show(ui, |ui| {
                        let field = Hd500xField::DefaultModel {
                            group: Hd500xDefaultGroup::Reverb,
                            slot: self.hd_effect_slot as u8,
                        };
                        let menu =
                            egui::ComboBox::from_id_salt("hd-octave-fuzz-reverb-default-target")
                                .selected_text(self.hd_reverb_default_target.label())
                                .show_ui(ui, |ui| {
                                    for target in pod_preset::HdReverbDefault::ALL {
                                        let option = hd_option(
                                            ui,
                                            &mut self.hd_reverb_default_target,
                                            target,
                                            target.label(),
                                        );
                                        #[cfg(test)]
                                        self.hd_buttons
                                            .insert(target.label(), option.response.rect);
                                        self.record_hd_option(
                                            &option,
                                            Hd500xEdit::Select,
                                            field,
                                            |value| Some(Hd500xValue::Model(value.model_id())),
                                        );
                                    }
                                });
                        #[cfg(test)]
                        self.hd_buttons
                            .insert("hd-reverb-default-target", menu.response.rect);
                        self.record_hd_menu(&menu.response, field, menu.inner.is_some());
                        if let Some(input) = self.hd_button(
                            ui,
                            "replace-octave-fuzz-admitted-reverb-default",
                            "Apply selected reverb defaults",
                        ) {
                            let target = self.hd_reverb_default_target;
                            self.replace_hd_model(
                                input,
                                Hd500xDefaultGroup::Reverb,
                                target.model_id(),
                                target.label(),
                                |library, index, slot| {
                                    Session::initial_rig()
                                        .replace_hd_octave_fuzz_with_admitted_reverb_defaults(
                                            library, index, slot, target,
                                        )
                                },
                            );
                        }
                    });
            // The body remains visible during the collapse animation. The header
            // response supplies the activation, while its state is the destination.
            let state = egui::collapsing_header::CollapsingState::load(
                ui.ctx(),
                reverb_defaults.header_response.id,
            );
            #[cfg(test)]
            self.hd_buttons.insert(
                "hd-reverb-defaults-panel",
                reverb_defaults.header_response.rect,
            );
            if let Some(state) = state {
                self.document.reverb_defaults_open = state.is_open();
                self.record_hd_menu(
                    &reverb_defaults.header_response,
                    Hd500xField::ReverbDefaultsPanel,
                    state.is_open(),
                );
            }
            ui.label("Reset five values to Vintage Pre defaults.");
            if let Some(input) = self.hd_button(
                ui,
                "replace-octave-fuzz-vintage-pre",
                "Replace Octave Fuzz with Vintage Pre defaults",
            ) {
                self.replace_hd_model(
                    input,
                    Hd500xDefaultGroup::Fixed,
                    pod_preset::HD_VINTAGE_PRE_MODEL_ID,
                    "Vintage Pre",
                    |library, index, slot| {
                        Session::initial_rig()
                            .replace_hd_octave_fuzz_with_vintage_pre_defaults(library, index, slot)
                    },
                );
            }
            ui.label("Reset five values to Screamer defaults.");
            if let Some(input) = self.hd_button(
                ui,
                "replace-octave-fuzz-screamer",
                "Replace Octave Fuzz with Screamer defaults",
            ) {
                self.replace_hd_model(
                    input,
                    Hd500xDefaultGroup::Fixed,
                    pod_preset::HdType1Control::Screamer(pod_preset::ScreamerControl::Drive)
                        .model_id(),
                    "Screamer",
                    |library, index, slot| {
                        Session::initial_rig()
                            .replace_hd_octave_fuzz_with_screamer_defaults(library, index, slot)
                    },
                );
            }
            ui.label("Reset five values to Sub Octave Fuzz defaults.");
            if let Some(input) = self.hd_button(
                ui,
                "replace-octave-fuzz-sub-octave-fuzz",
                "Replace Octave Fuzz with Sub Octave Fuzz defaults",
            ) {
                self.replace_hd_model(
                    input,
                    Hd500xDefaultGroup::Fixed,
                    pod_preset::HD_SUB_OCTAVE_FUZZ_MODEL_ID,
                    "Sub Octave Fuzz",
                    |library, index, slot| {
                        Session::initial_rig().replace_hd_octave_fuzz_with_sub_octave_fuzz_defaults(
                            library, index, slot,
                        )
                    },
                );
            }
            ui.label("Replace with Noise Gate defaults.");
            if let Some(input) =
                self.hd_button(ui, "replace-octave-fuzz-noise-gate", "Noise Gate defaults")
            {
                self.replace_hd_model(
                    input,
                    Hd500xDefaultGroup::Fixed,
                    pod_preset::HD_NOISE_GATE_MODEL_ID,
                    "Noise Gate",
                    |library, index, slot| {
                        Session::initial_rig()
                            .replace_hd_octave_fuzz_with_noise_gate_defaults(library, index, slot)
                    },
                );
            }
            ui.label("Additional source-derived distortion/fuzz defaults");
            let field = Hd500xField::DefaultModel {
                group: Hd500xDefaultGroup::Distortion,
                slot: self.hd_effect_slot as u8,
            };
            let menu = egui::ComboBox::from_id_salt("hd-octave-fuzz-default-target")
                .selected_text(self.hd_default_target.label())
                .show_ui(ui, |ui| {
                    for target in pod_preset::HdDistortionDefault::ALL {
                        let option =
                            hd_option(ui, &mut self.hd_default_target, target, target.label());
                        self.record_hd_option(&option, Hd500xEdit::Select, field, |value| {
                            Some(Hd500xValue::Model(value.model_id()))
                        });
                    }
                });
            self.record_hd_menu(&menu.response, field, menu.inner.is_some());
            if let Some(input) = self.hd_button(
                ui,
                "replace-octave-fuzz-admitted-default",
                "Apply selected source defaults",
            ) {
                let target = self.hd_default_target;
                self.replace_hd_model(
                    input,
                    Hd500xDefaultGroup::Distortion,
                    target.model_id(),
                    target.label(),
                    |library, index, slot| {
                        Session::initial_rig().replace_hd_octave_fuzz_with_admitted_defaults(
                            library, index, slot, target,
                        )
                    },
                );
            }
            ui.label("Additional source-derived dynamics / FX defaults");
            let field = Hd500xField::DefaultModel {
                group: Hd500xDefaultGroup::Dynamics,
                slot: self.hd_effect_slot as u8,
            };
            let menu = egui::ComboBox::from_id_salt("hd-octave-fuzz-dynamics-default-target")
                .selected_text(self.hd_dynamics_default_target.label())
                .show_ui(ui, |ui| {
                    for target in pod_preset::HdDynamicsDefault::ALL {
                        let option = hd_option(
                            ui,
                            &mut self.hd_dynamics_default_target,
                            target,
                            target.label(),
                        );
                        self.record_hd_option(&option, Hd500xEdit::Select, field, |value| {
                            Some(Hd500xValue::Model(value.model_id()))
                        });
                    }
                });
            self.record_hd_menu(&menu.response, field, menu.inner.is_some());
            if let Some(input) = self.hd_button(
                ui,
                "replace-octave-fuzz-admitted-dynamics-default",
                "Apply selected dynamics / FX defaults",
            ) {
                let target = self.hd_dynamics_default_target;
                self.replace_hd_model(
                    input,
                    Hd500xDefaultGroup::Dynamics,
                    target.model_id(),
                    target.label(),
                    |library, index, slot| {
                        Session::initial_rig()
                            .replace_hd_octave_fuzz_with_admitted_dynamics_defaults(
                                library, index, slot, target,
                            )
                    },
                );
            }
            ui.separator();
        }

        let rows: Vec<_> = (0..self.hd_library.len())
            .filter_map(|index| {
                let file = self.hd_library.file(index)?;
                Some((
                    index,
                    format!(
                        "{index} · {} · {} bytes{}",
                        file.kind(),
                        file.as_bytes().len(),
                        if self.hd_library.is_dirty(index) {
                            " · unsaved"
                        } else {
                            ""
                        },
                    ),
                ))
            })
            .collect();
        for (index, label) in rows {
            let row = ui.selectable_label(self.hd_selected == Some(index), label);
            #[cfg(test)]
            if index == 0 {
                self.hd_buttons.insert("hd-library-first", row.rect);
            }
            if let Some(input) = interaction::button_input(&row) {
                let old = self.hd_selected.and_then(hd_library_index);
                let new = hd_library_index(index);
                // Reselecting resets the FX slot, control selectors and draft values.
                let controls = |editor: &Self| {
                    (
                        editor.hd_effect_slot,
                        editor.hd_control,
                        editor.hd_mapped_control,
                        editor.hd_control_percent,
                        editor.hd_numeric_control,
                        editor.hd_numeric_value,
                    )
                };
                let previous_controls = controls(self);
                let had_staged_choice = self.has_staged_choice();
                self.select_hd_file(index);
                let unchanged =
                    old == new && !had_staged_choice && previous_controls == controls(self);
                self.record_hd(
                    input,
                    hd_edit(Hd500xEdit::Select, Hd500xField::LibraryEntry, old, new),
                    if unchanged {
                        Disposition::NoOp
                    } else {
                        Disposition::Applied
                    },
                );
            }
        }

        let Some(index) = self.hd_selected else {
            return;
        };
        let Some(file) = self.hd_library.file(index).cloned() else {
            self.hd_selected = None;
            return;
        };
        ui.label("The editor-group/file-format association is static evidence; internal context words are not treated as a product ID.");
        match &file {
            HdEditFile::H5ep(preset) => {
                ui.label("Single preset. Source header and unmapped body bytes are preserved.");
                let slider =
                    interaction::configured_slider(ui, &mut self.hd_effect_slot, 0..=7, |slider| {
                        slider.text("Effect slot")
                    });
                #[cfg(test)]
                self.hd_buttons
                    .insert("hd-effect-slot", slider.response.rect);
                self.record_hd_slider(&slider, Hd500xField::EffectSlot, |value| {
                    Hd500xValue::Index(value as u32)
                });
                if slider.response.changed() {
                    self.document.hd_slot_changed(preset);
                }
                self.document.clear_stale_choices(index, preset);
                let model_id = preset
                    .effect_model_id(self.hd_effect_slot)
                    .unwrap_or_default();
                if pod_preset::hd_type8_choice_key(model_id).is_some() {
                    let slot = pod_preset::HdFxSlot::new(self.hd_effect_slot)
                        .expect("the visible FX slot slider is bounded to 0..=7");
                    let field = Hd500xField::Choice {
                        slot: slot.index() as u8,
                        model: model_id,
                        key: pod_preset::hd_type8_choice_key(model_id)
                            .expect("admitted choice model"),
                        choices: Hd500xChoices::Type8,
                    };
                    let value = preset.hd_type8_choice_value(slot);
                    let staged = self.hd_type8_pending.filter(|pending| {
                        pending.file_index == index
                            && pending.slot == slot
                            && pending.model_id == model_id
                    });
                    let mut selected = staged.map(|pending| pending.choice).or(match value {
                        pod_preset::HdType8ChoiceValue::Choice(choice) => Some(choice),
                        _ => None,
                    });
                    let selected_text = staged.map_or_else(
                        || match value {
                            pod_preset::HdType8ChoiceValue::Choice(choice) => {
                                choice.label().to_owned()
                            }
                            pod_preset::HdType8ChoiceValue::UnknownFinite(bits) => {
                                format!("Unknown imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType8ChoiceValue::NonFinite(bits) => {
                                format!("Non-finite imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType8ChoiceValue::Unavailable => {
                                "Unavailable (row or guard not admitted)".to_owned()
                            }
                        },
                        |pending| format!("{} · staged", pending.choice.label()),
                    );
                    ui.label("Recovered type-8 two-choice control");
                    let menu = egui::ComboBox::from_id_salt((
                        "hd-type8-choice",
                        index,
                        self.hd_effect_slot,
                    ))
                    .selected_text(selected_text)
                    .show_ui(ui, |ui| {
                        ui.add_enabled_ui(
                            matches!(
                                value,
                                pod_preset::HdType8ChoiceValue::Choice(_)
                                    | pod_preset::HdType8ChoiceValue::UnknownFinite(_)
                            ),
                            |ui| {
                                for choice in pod_preset::HdType8Choice::ALL {
                                    let option =
                                        hd_option(ui, &mut selected, Some(choice), choice.label());
                                    #[cfg(test)]
                                    self.hd_buttons.insert(
                                        match choice {
                                            pod_preset::HdType8Choice::Choice0 => {
                                                "hd-type8-choice-option-0"
                                            }
                                            pod_preset::HdType8Choice::Choice1 => {
                                                "hd-type8-choice-option-1"
                                            }
                                        },
                                        option.response.rect,
                                    );
                                    self.record_hd_option(
                                        &option,
                                        Hd500xEdit::Stage,
                                        field,
                                        |value| {
                                            value.map(|choice| Hd500xValue::Choice(choice.index()))
                                        },
                                    );
                                    if option.response.changed() {
                                        self.stage_hd_type8_choice(index, slot, model_id, choice);
                                    }
                                }
                            },
                        );
                    });
                    self.record_hd_menu(&menu.response, field, menu.inner.is_some());
                    #[cfg(test)]
                    self.hd_buttons
                        .insert("hd-type8-choice-combo", menu.response.rect);
                    ui.label("Choice labels are neutral. Imported unknown values are preserved until you choose an explicit value.");
                    if matches!(value, pod_preset::HdType8ChoiceValue::NonFinite(_)) {
                        ui.label("A non-finite imported value cannot be replaced by this editor operation.");
                    }
                }
                if pod_preset::hd_type9_choice_key(model_id).is_some() {
                    let slot = pod_preset::HdFxSlot::new(self.hd_effect_slot)
                        .expect("the visible FX slot slider is bounded to 0..=7");
                    let field = Hd500xField::Choice {
                        slot: slot.index() as u8,
                        model: model_id,
                        key: pod_preset::hd_type9_choice_key(model_id)
                            .expect("admitted choice model"),
                        choices: Hd500xChoices::Type9,
                    };
                    let value = preset.hd_type9_choice_value(slot);
                    let staged = self.hd_type9_pending.filter(|pending| {
                        pending.file_index == index
                            && pending.slot == slot
                            && pending.model_id == model_id
                    });
                    let current_choice = match value {
                        pod_preset::HdType9ChoiceValue::Choice(choice) => Some(choice),
                        _ => None,
                    };
                    let mut selected = staged.map(|pending| pending.choice).or(current_choice);
                    let selected_text = staged.map_or_else(
                        || match value {
                            pod_preset::HdType9ChoiceValue::Choice(choice) => {
                                choice.label().to_owned()
                            }
                            pod_preset::HdType9ChoiceValue::UnknownFinite(bits) => {
                                format!("Unknown imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType9ChoiceValue::NonFinite(bits) => {
                                format!("Non-finite imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType9ChoiceValue::Unavailable => {
                                "Unavailable (row or guard not admitted)".to_owned()
                            }
                        },
                        |pending| format!("{} · staged", pending.choice.label()),
                    );
                    ui.label("Recovered type-9 choice");
                    let menu = egui::ComboBox::from_id_salt((
                        "hd-type9-choice",
                        index,
                        self.hd_effect_slot,
                    ))
                    .selected_text(selected_text)
                    .show_ui(ui, |ui| {
                        ui.add_enabled_ui(
                            matches!(
                                value,
                                pod_preset::HdType9ChoiceValue::Choice(_)
                                    | pod_preset::HdType9ChoiceValue::UnknownFinite(_)
                            ),
                            |ui| {
                                for choice in pod_preset::HdType9Choice::ALL {
                                    let option =
                                        hd_option(ui, &mut selected, Some(choice), choice.label());
                                    #[cfg(test)]
                                    self.hd_buttons.insert(
                                        match choice {
                                            pod_preset::HdType9Choice::Choice0 => {
                                                "hd-type9-choice-option-0"
                                            }
                                            pod_preset::HdType9Choice::Choice1 => {
                                                "hd-type9-choice-option-1"
                                            }
                                            pod_preset::HdType9Choice::Choice2 => {
                                                "hd-type9-choice-option-2"
                                            }
                                        },
                                        option.response.rect,
                                    );
                                    self.record_hd_option(
                                        &option,
                                        Hd500xEdit::Stage,
                                        field,
                                        |value| {
                                            value.map(|choice| Hd500xValue::Choice(choice.index()))
                                        },
                                    );
                                    if option.response.changed() {
                                        self.stage_hd_type9_choice(index, slot, model_id, choice);
                                    }
                                }
                            },
                        );
                    });
                    self.record_hd_menu(&menu.response, field, menu.inner.is_some());
                    #[cfg(test)]
                    self.hd_buttons
                        .insert("hd-type9-choice-combo", menu.response.rect);
                    ui.label("Choice labels are neutral. Imported unknown values are preserved until you choose an explicit value.");
                    if matches!(value, pod_preset::HdType9ChoiceValue::NonFinite(_)) {
                        ui.label("A non-finite imported value cannot be replaced by this editor operation.");
                    }
                }
                if pod_preset::hd_type10_choice_key(model_id).is_some() {
                    let slot = pod_preset::HdFxSlot::new(self.hd_effect_slot).unwrap();
                    let field = Hd500xField::Choice {
                        slot: slot.index() as u8,
                        model: model_id,
                        key: pod_preset::hd_type10_choice_key(model_id)
                            .expect("admitted choice model"),
                        choices: Hd500xChoices::Type10,
                    };
                    let value = preset.hd_type10_choice_value(slot);
                    let staged = self.hd_type10_pending.filter(|p| {
                        p.file_index == index && p.slot == slot && p.model_id == model_id
                    });
                    let choice = match value {
                        pod_preset::HdType10ChoiceValue::Choice(c) => Some(c),
                        _ => None,
                    };
                    let mut selected = staged.map(|p| p.choice).or(choice);
                    let label = staged.map_or_else(
                        || match value {
                            pod_preset::HdType10ChoiceValue::Choice(c) => c.label().to_owned(),
                            pod_preset::HdType10ChoiceValue::UnknownFinite(bits) => {
                                format!("Unknown imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType10ChoiceValue::NonFinite(bits) => {
                                format!("Non-finite imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType10ChoiceValue::Unavailable => {
                                "Unavailable (row or guard not admitted)".to_owned()
                            }
                        },
                        |p| format!("{} · staged", p.choice.label()),
                    );
                    ui.label("Recovered type-10 choice");
                    let menu = egui::ComboBox::from_id_salt((
                        "hd-type10-choice",
                        index,
                        self.hd_effect_slot,
                    ))
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.add_enabled_ui(
                            matches!(
                                value,
                                pod_preset::HdType10ChoiceValue::Choice(_)
                                    | pod_preset::HdType10ChoiceValue::UnknownFinite(_)
                            ),
                            |ui| {
                                for choice in pod_preset::HdType10Choice::ALL {
                                    let option =
                                        hd_option(ui, &mut selected, Some(choice), choice.label());
                                    #[cfg(test)]
                                    self.hd_buttons.insert(
                                        if choice.index() == 0 {
                                            "hd-type10-choice-option-0"
                                        } else {
                                            "hd-type10-choice-option-1"
                                        },
                                        option.response.rect,
                                    );
                                    self.record_hd_option(
                                        &option,
                                        Hd500xEdit::Stage,
                                        field,
                                        |value| {
                                            value.map(|choice| Hd500xValue::Choice(choice.index()))
                                        },
                                    );
                                    if option.response.changed() {
                                        self.stage_hd_type10_choice(index, slot, model_id, choice);
                                    }
                                }
                            },
                        );
                    });
                    self.record_hd_menu(&menu.response, field, menu.inner.is_some());
                    #[cfg(test)]
                    self.hd_buttons
                        .insert("hd-type10-choice-combo", menu.response.rect);
                    ui.label("Choice labels are neutral; the selected value is preserved as an opaque float word.");
                    if matches!(value, pod_preset::HdType10ChoiceValue::NonFinite(_)) {
                        ui.label("A non-finite imported value cannot be replaced by this editor operation.");
                    }
                }
                for control in pod_preset::HdType11Control::for_model(model_id) {
                    let control = *control;
                    let slot = pod_preset::HdFxSlot::new(self.hd_effect_slot)
                        .expect("the visible FX slot slider is bounded to 0..=7");
                    let field = Hd500xField::Choice {
                        slot: slot.index() as u8,
                        model: model_id,
                        key: control.key(),
                        choices: Hd500xChoices::Type11,
                    };
                    let value = preset.hd_type11_choice_value(slot, control);
                    let pending_key = (index, slot, control);
                    let staged = self.hd_type11_pending.get(&pending_key).copied();
                    let mut selected = staged.map(|pending| pending.choice).or(match value {
                        pod_preset::HdType11ChoiceValue::Choice(choice) => Some(choice),
                        _ => None,
                    });
                    let selected_text = staged.map_or_else(
                        || match value {
                            pod_preset::HdType11ChoiceValue::Choice(choice) => {
                                choice.label().to_owned()
                            }
                            pod_preset::HdType11ChoiceValue::UnknownFinite(bits) => {
                                format!("Unknown imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType11ChoiceValue::NonFinite(bits) => {
                                format!("Non-finite imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType11ChoiceValue::Unavailable => {
                                "Unavailable (row or guard not admitted)".to_owned()
                            }
                        },
                        |pending| format!("{} · staged", pending.choice.label()),
                    );
                    ui.label(format!("Recovered type-11 menu · {}", control.label()));
                    let menu = egui::ComboBox::from_id_salt((
                        "hd-type11-choice",
                        index,
                        self.hd_effect_slot,
                        control.key(),
                    ))
                    .selected_text(selected_text)
                    .show_ui(ui, |ui| {
                        ui.add_enabled_ui(
                            matches!(
                                value,
                                pod_preset::HdType11ChoiceValue::Choice(_)
                                    | pod_preset::HdType11ChoiceValue::UnknownFinite(_)
                            ),
                            |ui| {
                                for choice in pod_preset::HdType11Choice::ALL {
                                    let option =
                                        hd_option(ui, &mut selected, Some(choice), choice.label());
                                    #[cfg(test)]
                                    self.hd_buttons.insert(
                                        hd_type11_option_button(control, choice),
                                        option.response.rect,
                                    );
                                    self.record_hd_option(
                                        &option,
                                        Hd500xEdit::Stage,
                                        field,
                                        |value| {
                                            value.map(|choice| Hd500xValue::Choice(choice.index()))
                                        },
                                    );
                                    if option.response.changed() {
                                        self.stage_hd_type11_choice(
                                            index, slot, model_id, control, choice,
                                        );
                                    }
                                }
                            },
                        );
                    });
                    self.record_hd_menu(&menu.response, field, menu.inner.is_some());
                    #[cfg(test)]
                    self.hd_buttons
                        .insert(hd_type11_combo_button(control), menu.response.rect);
                    ui.label(
                        "Choice labels are neutral. Each admitted key is staged independently.",
                    );
                    if matches!(value, pod_preset::HdType11ChoiceValue::NonFinite(_)) {
                        ui.label("A non-finite imported value cannot be replaced by this editor operation.");
                    }
                    if let Some(pending) = staged {
                        ui.horizontal(|ui| {
                            if let Some(input) = self.hd_button(
                                ui,
                                hd_type11_apply_button(control),
                                "Apply offline choice",
                            ) {
                                self.resolve_hd_choice(
                                    input,
                                    PendingChoice::Type11(pending),
                                    ChoiceDecision::Apply,
                                    Hd500xSurface::Editor,
                                );
                            }
                            if let Some(input) = self.hd_button(
                                ui,
                                hd_type11_discard_button(control),
                                "Discard staged choice",
                            ) {
                                self.resolve_hd_choice(
                                    input,
                                    PendingChoice::Type11(pending),
                                    ChoiceDecision::Discard,
                                    Hd500xSurface::Editor,
                                );
                            }
                        });
                    }
                }
                for control in pod_preset::HdType12Control::for_model(model_id) {
                    let slot =
                        pod_preset::HdFxSlot::new(self.hd_effect_slot).expect("bounded FX slot");
                    let field = Hd500xField::Choice {
                        slot: slot.index() as u8,
                        model: model_id,
                        key: control.key(),
                        choices: Hd500xChoices::Type12,
                    };
                    let value = preset.hd_type12_choice_value(slot, *control);
                    let pending_key = (index, slot, *control);
                    let staged = self.hd_type12_pending.get(&pending_key).copied();
                    let mut selected = staged.map(|pending| pending.choice).or(match value {
                        pod_preset::HdType12ChoiceValue::Choice(choice) => Some(choice),
                        _ => None,
                    });
                    let selected_text = staged.map_or_else(
                        || match value {
                            pod_preset::HdType12ChoiceValue::Choice(choice) => {
                                choice.label().to_owned()
                            }
                            pod_preset::HdType12ChoiceValue::UnknownFinite(bits) => {
                                format!("Unknown imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType12ChoiceValue::NonFinite(bits) => {
                                format!("Non-finite imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType12ChoiceValue::Unavailable => {
                                "Unavailable (row or guard not admitted)".to_owned()
                            }
                        },
                        |pending| format!("{} · staged", pending.choice.label()),
                    );
                    ui.label("Recovered type-12 menu · neutral Choice0/Choice1");
                    let menu = egui::ComboBox::from_id_salt((
                        "hd-type12-choice",
                        index,
                        self.hd_effect_slot,
                        control.key(),
                    ))
                    .selected_text(selected_text)
                    .show_ui(ui, |ui| {
                        ui.add_enabled_ui(
                            matches!(
                                value,
                                pod_preset::HdType12ChoiceValue::Choice(_)
                                    | pod_preset::HdType12ChoiceValue::UnknownFinite(_)
                            ),
                            |ui| {
                                for choice in pod_preset::HdType12Choice::ALL {
                                    let option =
                                        hd_option(ui, &mut selected, Some(choice), choice.label());
                                    #[cfg(test)]
                                    self.hd_buttons.insert(
                                        hd_type12_option_button(choice),
                                        option.response.rect,
                                    );
                                    self.record_hd_option(
                                        &option,
                                        Hd500xEdit::Stage,
                                        field,
                                        |value| {
                                            value.map(|choice| Hd500xValue::Choice(choice.index()))
                                        },
                                    );
                                    if option.response.changed() {
                                        self.stage_hd_type12_choice(
                                            index, slot, model_id, *control, choice,
                                        );
                                    }
                                }
                            },
                        );
                    });
                    self.record_hd_menu(&menu.response, field, menu.inner.is_some());
                    #[cfg(test)]
                    self.hd_buttons
                        .insert(hd_type12_combo_button(), menu.response.rect);
                    if matches!(value, pod_preset::HdType12ChoiceValue::NonFinite(_)) {
                        ui.label("A non-finite imported value cannot be replaced by this editor operation.");
                    }
                    if let Some(pending) = staged {
                        ui.horizontal(|ui| {
                            if let Some(input) =
                                self.hd_button(ui, hd_type12_apply_button(), "Apply offline choice")
                            {
                                self.resolve_hd_choice(
                                    input,
                                    PendingChoice::Type12(pending),
                                    ChoiceDecision::Apply,
                                    Hd500xSurface::Editor,
                                );
                            }
                            if let Some(input) = self.hd_button(
                                ui,
                                hd_type12_discard_button(),
                                "Discard staged choice",
                            ) {
                                self.resolve_hd_choice(
                                    input,
                                    PendingChoice::Type12(pending),
                                    ChoiceDecision::Discard,
                                    Hd500xSurface::Editor,
                                );
                            }
                        });
                    }
                }
                for control in pod_preset::HdType13Control::for_model(model_id) {
                    let slot =
                        pod_preset::HdFxSlot::new(self.hd_effect_slot).expect("bounded FX slot");
                    let field = Hd500xField::Choice {
                        slot: slot.index() as u8,
                        model: model_id,
                        key: control.key(),
                        choices: Hd500xChoices::Type13,
                    };
                    let value = preset.hd_type13_choice_value(slot, *control);
                    let pending_key = (index, slot, *control);
                    let staged = self.hd_type13_pending.get(&pending_key).copied();
                    let mut selected = staged.map(|pending| pending.choice).or(match value {
                        pod_preset::HdType13ChoiceValue::Choice(choice) => Some(choice),
                        _ => None,
                    });
                    let selected_text = staged.map_or_else(
                        || match value {
                            pod_preset::HdType13ChoiceValue::Choice(choice) => {
                                choice.label().to_owned()
                            }
                            pod_preset::HdType13ChoiceValue::UnknownFinite(bits) => {
                                format!("Unknown imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType13ChoiceValue::NonFinite(bits) => {
                                format!("Non-finite imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType13ChoiceValue::Unavailable => {
                                "Unavailable (row or guard not admitted)".to_owned()
                            }
                        },
                        |pending| format!("{} · staged", pending.choice.label()),
                    );
                    ui.label("Static-derived type-0x0D menu · neutral Choice 0–3");
                    let menu = egui::ComboBox::from_id_salt((
                        "hd-type13-choice",
                        index,
                        self.hd_effect_slot,
                        control.key(),
                    ))
                    .selected_text(selected_text)
                    .show_ui(ui, |ui| {
                        ui.add_enabled_ui(
                            matches!(
                                value,
                                pod_preset::HdType13ChoiceValue::Choice(_)
                                    | pod_preset::HdType13ChoiceValue::UnknownFinite(_)
                            ),
                            |ui| {
                                for choice in pod_preset::HdType13Choice::ALL {
                                    let option =
                                        hd_option(ui, &mut selected, Some(choice), choice.label());
                                    #[cfg(test)]
                                    self.hd_buttons.insert(
                                        hd_type13_option_button(choice),
                                        option.response.rect,
                                    );
                                    self.record_hd_option(
                                        &option,
                                        Hd500xEdit::Stage,
                                        field,
                                        |value| {
                                            value.map(|choice| Hd500xValue::Choice(choice.index()))
                                        },
                                    );
                                    if option.response.changed() {
                                        self.stage_hd_type13_choice(
                                            index, slot, model_id, *control, choice,
                                        );
                                    }
                                }
                            },
                        );
                    });
                    self.record_hd_menu(&menu.response, field, menu.inner.is_some());
                    #[cfg(test)]
                    self.hd_buttons
                        .insert("hd-type13-choice-combo", menu.response.rect);
                    ui.label("Values are the static-derived binary32 words; names, units, and physical mapping remain unknown.");
                    if matches!(value, pod_preset::HdType13ChoiceValue::NonFinite(_)) {
                        ui.label("A non-finite imported value cannot be replaced by this editor operation.");
                    }
                    if let Some(pending) = staged {
                        ui.horizontal(|ui| {
                            if let Some(input) =
                                self.hd_button(ui, hd_type13_apply_button(), "Apply offline choice")
                            {
                                self.resolve_hd_choice(
                                    input,
                                    PendingChoice::Type13(pending),
                                    ChoiceDecision::Apply,
                                    Hd500xSurface::Editor,
                                );
                            }
                            if let Some(input) = self.hd_button(
                                ui,
                                hd_type13_discard_button(),
                                "Discard staged choice",
                            ) {
                                self.resolve_hd_choice(
                                    input,
                                    PendingChoice::Type13(pending),
                                    ChoiceDecision::Discard,
                                    Hd500xSurface::Editor,
                                );
                            }
                        });
                    }
                }
                for control in pod_preset::HdType19Control::for_model(model_id) {
                    let slot =
                        pod_preset::HdFxSlot::new(self.hd_effect_slot).expect("bounded FX slot");
                    let field = Hd500xField::Choice {
                        slot: slot.index() as u8,
                        model: model_id,
                        key: control.key(),
                        choices: Hd500xChoices::Type19,
                    };
                    let value = preset.hd_type19_choice_value(slot, *control);
                    let pending_key = (index, slot, *control);
                    let staged = self.hd_type19_pending.get(&pending_key).copied();
                    let mut selected = staged.map(|pending| pending.choice).or(match value {
                        pod_preset::HdType19ChoiceValue::Choice(choice) => Some(choice),
                        _ => None,
                    });
                    let selected_text = staged.map_or_else(
                        || match value {
                            pod_preset::HdType19ChoiceValue::Choice(choice) => {
                                choice.label().to_owned()
                            }
                            pod_preset::HdType19ChoiceValue::UnknownFinite(bits) => {
                                format!("Unknown imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType19ChoiceValue::NonFinite(bits) => {
                                format!("Non-finite imported value 0x{bits:08x}")
                            }
                            pod_preset::HdType19ChoiceValue::Unavailable => {
                                "Unavailable (row or guard not admitted)".to_owned()
                            }
                        },
                        |pending| format!("{} · staged", pending.choice.label()),
                    );
                    ui.label("Static-derived type-0x13 menu · neutral Choice 0–7");
                    let menu = egui::ComboBox::from_id_salt((
                        "hd-type19-choice",
                        index,
                        self.hd_effect_slot,
                        control.key(),
                    ))
                    .height(400.0)
                    .selected_text(selected_text)
                    .show_ui(ui, |ui| {
                        ui.add_enabled_ui(
                            matches!(
                                value,
                                pod_preset::HdType19ChoiceValue::Choice(_)
                                    | pod_preset::HdType19ChoiceValue::UnknownFinite(_)
                            ),
                            |ui| {
                                for choice in pod_preset::HdType19Choice::ALL {
                                    let option =
                                        hd_option(ui, &mut selected, Some(choice), choice.label());
                                    #[cfg(test)]
                                    self.hd_buttons.insert(
                                        hd_type19_option_button(choice),
                                        option.response.rect,
                                    );
                                    self.record_hd_option(
                                        &option,
                                        Hd500xEdit::Stage,
                                        field,
                                        |value| {
                                            value.map(|choice| Hd500xValue::Choice(choice.index()))
                                        },
                                    );
                                    if option.response.changed() {
                                        self.stage_hd_type19_choice(
                                            index, slot, model_id, *control, choice,
                                        );
                                    }
                                }
                            },
                        );
                    });
                    self.record_hd_menu(&menu.response, field, menu.inner.is_some());
                    #[cfg(test)]
                    self.hd_buttons
                        .insert("hd-type19-choice-combo", menu.response.rect);
                    ui.label("Eight static-derived binary32 candidates; labels, units, and physical mapping remain unknown.");
                    if matches!(value, pod_preset::HdType19ChoiceValue::NonFinite(_)) {
                        ui.label("A non-finite imported value cannot be replaced by this editor operation.");
                    }
                    if let Some(pending) = staged {
                        ui.horizontal(|ui| {
                            if let Some(input) =
                                self.hd_button(ui, hd_type19_apply_button(), "Apply offline choice")
                            {
                                self.resolve_hd_choice(
                                    input,
                                    PendingChoice::Type19(pending),
                                    ChoiceDecision::Apply,
                                    Hd500xSurface::Editor,
                                );
                            }
                            if let Some(input) = self.hd_button(
                                ui,
                                hd_type19_discard_button(),
                                "Discard staged choice",
                            ) {
                                self.resolve_hd_choice(
                                    input,
                                    PendingChoice::Type19(pending),
                                    ChoiceDecision::Discard,
                                    Hd500xSurface::Editor,
                                );
                            }
                        });
                    }
                }
                let has_mapped_type1 = pod_preset::HD_TYPE1_MAPPED_CONTROLS.iter().any(|control| {
                    control.model_id() == model_id
                        && preset
                            .hd_type1_mapped_control_percent(self.hd_effect_slot, *control)
                            .is_some()
                });
                if has_mapped_type1 {
                    let field = Hd500xField::MappedSelector {
                        slot: self.hd_effect_slot as u8,
                    };
                    let menu = egui::ComboBox::from_label("Recovered effect control")
                        .selected_text(format!(
                            "{} {}",
                            self.document.hd_mapped_control.model_label(),
                            self.document.hd_mapped_control.label()
                        ))
                        .show_ui(ui, |ui| {
                            for control in pod_preset::HD_TYPE1_MAPPED_CONTROLS {
                                if control.model_id() != model_id
                                    || preset
                                        .hd_type1_mapped_control_percent(
                                            self.hd_effect_slot,
                                            control,
                                        )
                                        .is_none()
                                {
                                    continue;
                                }
                                let option = hd_option(
                                    ui,
                                    &mut self.document.hd_mapped_control,
                                    control,
                                    format!("{} {}", control.model_label(), control.label()),
                                );
                                self.record_hd_option(
                                    &option,
                                    Hd500xEdit::Select,
                                    field,
                                    |value| {
                                        Some(Hd500xValue::Index(u32::from(hd_catalog_index(
                                            &pod_preset::HD_TYPE1_MAPPED_CONTROLS,
                                            value,
                                        ))))
                                    },
                                );
                                if option.response.changed() {
                                    self.hd_control_percent = preset
                                        .hd_type1_mapped_control_percent(
                                            self.hd_effect_slot,
                                            control,
                                        )
                                        .unwrap_or(0);
                                }
                            }
                        });
                    self.record_hd_menu(&menu.response, field, menu.inner.is_some());
                    let parameter = Hd500xField::Parameter {
                        slot: self.hd_effect_slot as u8,
                        parameter: Hd500xParameter::Mapped(hd_catalog_index(
                            &pod_preset::HD_TYPE1_MAPPED_CONTROLS,
                            self.document.hd_mapped_control,
                        )),
                    };
                    let slider = interaction::configured_slider(
                        ui,
                        &mut self.document.hd_control_percent,
                        0..=100,
                        |slider| {
                            slider.text(format!(
                                "{} {}",
                                self.document.hd_mapped_control.model_label(),
                                self.document.hd_mapped_control.label()
                            ))
                        },
                    );
                    #[cfg(test)]
                    self.hd_buttons
                        .insert("hd-mapped-value", slider.response.rect);
                    self.record_hd_slider(&slider, parameter, Hd500xValue::Percent);
                    if let Some(input) =
                        self.hd_button(ui, "apply-hd-mapped-type1-control", "Apply offline control")
                    {
                        let old = preset
                            .hd_type1_mapped_control_percent(
                                self.hd_effect_slot,
                                self.document.hd_mapped_control,
                            )
                            .map(Hd500xValue::Percent);
                        let new = Some(Hd500xValue::Percent(self.hd_control_percent));
                        let applied = self.apply_hd_mapped_control(index);
                        self.record_hd_mutation(
                            input,
                            hd_edit(Hd500xEdit::Apply, parameter, old, new),
                            index,
                            &file,
                            applied,
                        );
                    }
                } else {
                    let field = Hd500xField::Type1Selector {
                        slot: self.hd_effect_slot as u8,
                    };
                    let menu = egui::ComboBox::from_label("Recovered control")
                        .selected_text(format!(
                            "{} {}",
                            self.document.hd_control.model_label(),
                            self.document.hd_control.label()
                        ))
                        .show_ui(ui, |ui| {
                            for control in pod_preset::HdType1Control::ALL {
                                if control.model_id()
                                    != preset
                                        .effect_model_id(self.hd_effect_slot)
                                        .unwrap_or_default()
                                {
                                    continue;
                                }
                                let option = hd_option(
                                    ui,
                                    &mut self.document.hd_control,
                                    control,
                                    format!("{} {}", control.model_label(), control.label()),
                                );
                                self.record_hd_option(
                                    &option,
                                    Hd500xEdit::Select,
                                    field,
                                    |value| {
                                        Some(Hd500xValue::Index(u32::from(hd_catalog_index(
                                            &pod_preset::HdType1Control::ALL,
                                            value,
                                        ))))
                                    },
                                );
                                if option.response.changed() {
                                    self.hd_control_percent = preset
                                        .hd_type1_control_percent(self.hd_effect_slot, control)
                                        .unwrap_or(0);
                                }
                            }
                        });
                    self.record_hd_menu(&menu.response, field, menu.inner.is_some());
                    if preset
                        .hd_type1_control_percent(self.hd_effect_slot, self.document.hd_control)
                        .is_some()
                    {
                        let parameter = Hd500xField::Parameter {
                            slot: self.hd_effect_slot as u8,
                            parameter: Hd500xParameter::Type1(hd_catalog_index(
                                &pod_preset::HdType1Control::ALL,
                                self.document.hd_control,
                            ) as u8),
                        };
                        let slider = interaction::configured_slider(
                            ui,
                            &mut self.document.hd_control_percent,
                            0..=100,
                            |slider| {
                                slider.text(format!(
                                    "{} {}",
                                    self.document.hd_control.model_label(),
                                    self.document.hd_control.label()
                                ))
                            },
                        );
                        #[cfg(test)]
                        self.hd_buttons
                            .insert("hd-percent-value", slider.response.rect);
                        self.record_hd_slider(&slider, parameter, Hd500xValue::Percent);
                        if let Some(input) =
                            self.hd_button(ui, "apply-hd-drive", "Apply offline control")
                        {
                            let old = preset
                                .hd_type1_control_percent(
                                    self.hd_effect_slot,
                                    self.document.hd_control,
                                )
                                .map(Hd500xValue::Percent);
                            let new = Some(Hd500xValue::Percent(self.hd_control_percent));
                            let applied = self.apply_hd_control(index);
                            self.record_hd_mutation(
                                input,
                                hd_edit(Hd500xEdit::Apply, parameter, old, new),
                                index,
                                &file,
                                applied,
                            );
                        }
                    } else {
                        ui.label(
                            "No matching type-1 control is available; other rows remain unchanged.",
                        );
                    }
                }
                if pod_preset::HD_NUMERIC_CONTROLS.iter().any(|control| {
                    control.model_id()
                        == preset
                            .effect_model_id(self.hd_effect_slot)
                            .unwrap_or_default()
                        && preset
                            .hd_numeric_control_value(self.hd_effect_slot, *control)
                            .is_some()
                }) {
                    let field = Hd500xField::NumericSelector {
                        slot: self.hd_effect_slot as u8,
                    };
                    let menu = egui::ComboBox::from_label("Recovered numeric control")
                        .selected_text(format!(
                            "{} {}",
                            self.document.hd_numeric_control.model_label(),
                            self.document.hd_numeric_control.label()
                        ))
                        .show_ui(ui, |ui| {
                            for control in pod_preset::HD_NUMERIC_CONTROLS {
                                if control.model_id()
                                    != preset
                                        .effect_model_id(self.hd_effect_slot)
                                        .unwrap_or_default()
                                    || preset
                                        .hd_numeric_control_value(self.hd_effect_slot, control)
                                        .is_none()
                                {
                                    continue;
                                }
                                let option = hd_option(
                                    ui,
                                    &mut self.document.hd_numeric_control,
                                    control,
                                    format!("{} {}", control.model_label(), control.label()),
                                );
                                self.record_hd_option(
                                    &option,
                                    Hd500xEdit::Select,
                                    field,
                                    |value| {
                                        Some(Hd500xValue::Index(u32::from(hd_catalog_index(
                                            &pod_preset::HD_NUMERIC_CONTROLS,
                                            value,
                                        ))))
                                    },
                                );
                                if option.response.changed() {
                                    self.hd_numeric_value = preset
                                        .hd_numeric_control_value(self.hd_effect_slot, control)
                                        .unwrap_or(control.min());
                                }
                            }
                        });
                    self.record_hd_menu(&menu.response, field, menu.inner.is_some());
                    ui.label("Editor integer control values; source labels and bounds do not declare physical units.");
                    let parameter = Hd500xField::Parameter {
                        slot: self.hd_effect_slot as u8,
                        parameter: Hd500xParameter::Numeric(hd_catalog_index(
                            &pod_preset::HD_NUMERIC_CONTROLS,
                            self.document.hd_numeric_control,
                        ) as u8),
                    };
                    let slider = interaction::configured_slider(
                        ui,
                        &mut self.document.hd_numeric_value,
                        self.document.hd_numeric_control.min()
                            ..=self.document.hd_numeric_control.max(),
                        |slider| {
                            slider.text(format!(
                                "{} {}",
                                self.document.hd_numeric_control.model_label(),
                                self.document.hd_numeric_control.label()
                            ))
                        },
                    );
                    #[cfg(test)]
                    self.hd_buttons
                        .insert("hd-numeric-value", slider.response.rect);
                    self.record_hd_slider(&slider, parameter, Hd500xValue::Integer);
                    if let Some(input) = self.hd_button(
                        ui,
                        "apply-hd-numeric-control",
                        "Apply offline numeric control",
                    ) {
                        let old = preset
                            .hd_numeric_control_value(
                                self.hd_effect_slot,
                                self.document.hd_numeric_control,
                            )
                            .map(Hd500xValue::Integer);
                        let new = Some(Hd500xValue::Integer(self.hd_numeric_value));
                        let applied = self.apply_hd_numeric_control(index);
                        self.record_hd_mutation(
                            input,
                            hd_edit(Hd500xEdit::Apply, parameter, old, new),
                            index,
                            &file,
                            applied,
                        );
                    }
                }
            }
            HdEditFile::H5es(setlist) => {
                ui.label(format!("One setlist with {0} fixed preset entries. Extracted children become separate library items; the parent remains unchanged.", pod_preset::H5ES_PRESET_COUNT));
                let preset_slider = interaction::configured_slider(
                    ui,
                    &mut self.document.hd_preset_index,
                    0..=63,
                    |slider| slider.text("Preset index"),
                );
                self.record_hd_slider(&preset_slider, Hd500xField::PresetIndex, |value| {
                    Hd500xValue::Index(value as u32)
                });
                if let Some(input) =
                    self.hd_button(ui, "extract-hd-child", "Open child as separate preset")
                {
                    self.extract_hd_child(index, 0, input);
                }
                let _ = setlist;
            }
            HdEditFile::H5eb(bundle) => {
                ui.label(format!("Bundle with {0} fixed setlists × {1} preset entries. Extracted children become separate library items; the parent remains unchanged.", pod_preset::H5EB_SETLIST_COUNT, pod_preset::H5ES_PRESET_COUNT));
                let setlist_slider = interaction::configured_slider(
                    ui,
                    &mut self.hd_setlist_index,
                    0..=7,
                    |slider| slider.text("Setlist index"),
                );
                self.record_hd_slider(&setlist_slider, Hd500xField::SetlistIndex, |value| {
                    Hd500xValue::Index(value as u32)
                });
                let preset_slider = interaction::configured_slider(
                    ui,
                    &mut self.document.hd_preset_index,
                    0..=63,
                    |slider| slider.text("Preset index"),
                );
                self.record_hd_slider(&preset_slider, Hd500xField::PresetIndex, |value| {
                    Hd500xValue::Index(value as u32)
                });
                if let Some(input) =
                    self.hd_button(ui, "extract-hd-child", "Open child as separate preset")
                {
                    self.extract_hd_child(index, self.hd_setlist_index, input);
                }
                let _ = bundle;
            }
        }
        ui.label(&self.hd_message);
    }

    fn replace_hd_model(
        &mut self,
        input: WidgetInput,
        group: Hd500xDefaultGroup,
        target: u32,
        label: &str,
        apply: impl FnOnce(&mut HdEditorLibrary, usize, pod_preset::HdFxSlot) -> Result<(), Rejection>,
    ) {
        let index = self.hd_selected.expect("selected HD file");
        let disposition = match pod_preset::HdFxSlot::new(self.hd_effect_slot) {
            Ok(slot) => match apply(&mut self.document.hd_library, index, slot) {
                Ok(()) => {
                    self.hd_message = format!(
                        "Replaced this offline effect with {label} defaults. Nothing was sent; save a new copy to keep the change."
                    );
                    Disposition::Applied
                }
                Err(error) => {
                    self.hd_message = hd_rejection_text(&error);
                    Disposition::Failed
                }
            },
            Err(error) => {
                self.hd_message = error.detail();
                Disposition::Blocked
            }
        };
        self.record_hd_model_replacement(input, group, target, disposition);
    }

    fn extract_hd_child(&mut self, index: usize, setlist: usize, input: WidgetInput) {
        let intent = Hd500xIntent::ExtractPreset {
            setlist: setlist as u8,
            preset: self.document.hd_preset_index as u8,
        };
        let disposition = match Session::initial_rig().extract_hd_editor_preset(
            &mut self.document.hd_library,
            index,
            setlist,
            self.document.hd_preset_index,
        ) {
            Ok(child) => {
                self.select_hd_file(child.index);
                Disposition::Applied
            }
            Err(error) => {
                self.hd_message = hd_rejection_text(&error);
                Disposition::Failed
            }
        };
        self.record_hd(input, intent, disposition);
    }

    #[cfg(test)]
    pub(super) fn load_hd_editor_file(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
    ) {
        self.open_hd_file(ctx, services, WidgetInput::Other);
    }

    fn open_hd_file(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        input: WidgetInput,
    ) {
        let command = Hd500xFileCommand::Open;
        let operation = self.log_operation();
        record_hd_file(
            &operation,
            input,
            command,
            Hd500xFilePhase::Requested,
            Disposition::Accepted,
        );
        let completion = operation.clone();
        let discarded = operation.clone();
        let started = services.request_picker_with_discard::<Self>(
            ctx,
            crate::editor::PickRequest::OpenTone,
            move |editor, path, _| {
                let operation = completion;
                let Some(path) = path else {
                    record_hd_file(
                        &operation,
                        input,
                        command,
                        Hd500xFilePhase::Picker,
                        Disposition::Cancelled,
                    );
                    editor.hd_message = "Load cancelled. No file was read.".into();
                    return;
                };
                record_hd_file(
                    &operation,
                    input,
                    command,
                    Hd500xFilePhase::Picker,
                    Disposition::Accepted,
                );
                let bytes =
                    pod_preset::read_regular_hd_editor_file(pod_preset::path_facts(&path), || {
                        pod_preset::open_regular_file(&path)
                    });
                let result = bytes.and_then(|bytes| {
                    editor
                        .import_hd_bytes(bytes)
                        .map_err(pod_preset::ToneError::format)
                });
                record_hd_file(
                    &operation,
                    input,
                    command,
                    Hd500xFilePhase::Completed,
                    if result.is_ok() {
                        Disposition::Applied
                    } else {
                        Disposition::Failed
                    },
                );
                operation.finished(result.is_ok());
                if let Err(error) = result {
                    editor.hd_message = error.detail();
                }
            },
            move || {
                record_hd_file(
                    &discarded,
                    input,
                    command,
                    Hd500xFilePhase::Picker,
                    Disposition::Cancelled,
                )
            },
        );
        if !started {
            record_hd_file(
                &operation,
                input,
                command,
                Hd500xFilePhase::Picker,
                Disposition::Blocked,
            );
        }
    }

    #[cfg(test)]
    pub(super) fn write_hd_copy(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        index: usize,
    ) -> bool {
        self.save_hd_file(
            ctx,
            services,
            Some(index),
            Hd500xFileCommand::SaveCopy,
            WidgetInput::Other,
        )
    }

    fn save_hd_file(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        index: Option<usize>,
        command: Hd500xFileCommand,
        input: WidgetInput,
    ) -> bool {
        let closing = matches!(command, Hd500xFileCommand::SaveAndClose);
        let operation = services
            .operation
            .clone()
            .unwrap_or_else(|| self.log_operation());
        let record =
            |phase, disposition| record_hd_file(&operation, input, command, phase, disposition);
        let Some((index, file)) =
            index.and_then(|index| self.hd_library.file(index).map(|file| (index, file)))
        else {
            record(Hd500xFilePhase::Requested, Disposition::Blocked);
            if index.is_some() {
                self.hd_message = "Select an HD Edit file before saving a copy.".into();
            }
            if closing {
                services.close_save(Disposition::Blocked);
            }
            return false;
        };
        record(Hd500xFilePhase::Requested, Disposition::Accepted);
        let suggested = match file {
            HdEditFile::H5es(_) => "hd-edit-setlist.5xs",
            HdEditFile::H5eb(_) => "hd-edit-bundle.5xb",
            _ => "hd-edit-preset.5xe",
        };
        let completed = operation.clone();
        let discarded = operation.clone();
        let request = crate::editor::PickRequest::SaveTone {
            name: suggested.into(),
        };
        let request = if matches!(file, HdEditFile::H5ep(_)) {
            request.editor_save(false)
        } else {
            request
        };
        let started = services.request_picker_with_discard::<Self>(
            ctx,
            request,
            move |editor, path, services| {
                let record = |phase, disposition| {
                    record_hd_file(&completed, input, command, phase, disposition)
                };
                let Some(path) = path else {
                    record(Hd500xFilePhase::Picker, Disposition::Cancelled);
                    editor.hd_message = "Save cancelled. No file was written.".into();
                    if closing {
                        services.close_save(Disposition::Cancelled);
                    }
                    return;
                };
                record(Hd500xFilePhase::Picker, Disposition::Accepted);
                let saved = match editor.document.save_copy_with_replace(
                    index,
                    &path,
                    services.replace_selected_file,
                ) {
                    Ok(()) => {
                        editor.hd_message = format!(
                            "Saved an offline copy to {}. No device operation occurred.",
                            path.display()
                        );
                        true
                    }
                    Err(error) => {
                        editor.hd_message = error;
                        false
                    }
                };
                record(
                    Hd500xFilePhase::Completed,
                    if saved {
                        Disposition::Applied
                    } else {
                        Disposition::Failed
                    },
                );
                completed.finished(saved);
                if closing {
                    services.close_save(if saved {
                        Disposition::Applied
                    } else {
                        Disposition::Failed
                    });
                    if saved {
                        services.finish_close_if(!editor.hd_close_remaining(services));
                    }
                }
            },
            move || {
                record_hd_file(
                    &discarded,
                    input,
                    command,
                    Hd500xFilePhase::Picker,
                    Disposition::Cancelled,
                )
            },
        );
        if !started {
            record(Hd500xFilePhase::Picker, Disposition::Blocked);
            if closing {
                services.close_save(Disposition::Blocked);
            }
        }
        started
    }
}

impl HdEditor {
    fn close_file(&self, services: &EditorServices<'_>) -> Option<usize> {
        (0..self.hd_library.len()).find(|&index| {
            self.hd_library.is_dirty(index)
                && !services.discard_approved(egui::Id::new(("hd-close-file", index)))
        })
    }

    fn hd_close_remaining(&self, services: &EditorServices<'_>) -> bool {
        self.close_file(services).is_some()
            || self
                .staged_choices()
                .any(|choice| !services.discard_approved(close_key(choice)))
    }
}

impl FamilyTab for HdEditor {
    fn show(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        #[cfg(test)]
        self.hd_buttons.clear();
        ui.horizontal_wrapped(|ui| services.show_family_actions(ui, self));
        self.show_hd_panel(services, ui);
    }
    fn pending_changes(&self) -> crate::editor::tabs::PendingChanges {
        self.document.pending_changes()
    }
    fn close_prompt(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        self.hd_quit_dialog(services, ui);
    }
    fn status(&self) -> (&str, Option<&str>) {
        (&self.hd_message, None)
    }
    fn actions(
        &mut self,
        ui: &mut egui::Ui,
        _services: &mut EditorServices<'_>,
    ) -> Option<variax_workbench::session_log::ShellAction> {
        super::shell::toolbar_command(ui, "Save copy…", true)
            .clicked()
            .then_some(variax_workbench::session_log::ShellAction::SaveCopy)
    }
    fn save_copy(&mut self, ctx: &egui::Context, services: &mut EditorServices<'_>) {
        // The shell records the provenance and distinguishes Save from Save As.
        // Both dispatch the same offline copy operation here.
        self.save_hd_file(
            ctx,
            services,
            self.hd_selected,
            Hd500xFileCommand::SaveCopy,
            WidgetInput::Other,
        );
    }
}

pub(super) struct Family;

pub(super) const FAMILY: Family = Family;

impl ProductFamily for Family {
    fn info(&self) -> FamilyInfo {
        FamilyInfo {
            id: "hd500x",
            title: "POD HD500X",
            new_label: "POD HD500X",
            extensions: &["5xe", "5xs", "5xb"],
            ceiling: pod_preset::HD_BUNDLE_BYTES_CEILING as u64,
        }
    }

    fn claims(&self, bytes: &[u8]) -> bool {
        matches!(bytes.get(..4), Some(b"H5EP" | b"H5ES" | b"H5EB"))
    }

    fn open(
        &self,
        _defaults: &EditorDefaults,
        source: TabSource,
    ) -> Result<Box<dyn FamilyTab>, String> {
        let mut editor = HdEditor::new();
        if let TabSource::File(_, bytes) = source {
            editor.import_hd_bytes(bytes)?;
        }
        Ok(Box::new(editor))
    }
}
