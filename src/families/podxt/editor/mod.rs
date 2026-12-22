use super::*;
use variax_workbench::HistoryAction;
use variax_workbench::{pod_preset::Library, session_log::Disposition, ui::chrome};

mod diagnostics;
#[cfg(feature = "usb")]
mod edit_buffer;
#[cfg(all(feature = "usb", not(test)))]
mod live_panel;
#[cfg(all(feature = "usb", test))]
pub(in crate::editor) mod live_panel;
#[cfg(feature = "usb")]
mod patch_transfer;
use diagnostics::{PodxtAction, PodxtClick};
use variax_workbench::ui::controls::MenuCommand;

mod locker;
mod parameter_panel;
mod stage;
use parameter_panel::ParameterPanel;

#[cfg(test)]
mod test_fixtures;
#[cfg(test)]
pub(super) mod tests;

const EMPTY_SWAP_BUFFER: &str = "The swap buffer is empty.";

#[derive(Clone, Copy)]
enum PodMembershipAction {
    Duplicate,
    Remove,
    MoveUp,
    MoveDown,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PendingStompHarmony {
    Harmony1M335(pod_preset::StompHarmony1M335Selection),
    Harmony1457(pod_preset::StompHarmony1457Selection),
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PendingDelayEdit {
    Note(pod_preset::DelayNoteChoice),
    TimeMs(f32),
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PendingModEdit {
    Note(pod_preset::ModNoteChoice),
    SpeedHz(f32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PendingPodEqReset {
    document_generation: u64,
    index: usize,
    context: Vec<u8>,
}

fn suggested_tone_name(name: &str) -> String {
    variax_workbench::document::patch_filename(name, "l6t")
}

fn rejection_text(rejection: &Rejection) -> String {
    match rejection {
        Rejection::Format { detail } => detail.clone(),
        Rejection::CrossFamily { .. } => {
            "that file is a Variax tone, not a PODxt Live preset".into()
        }
        Rejection::Unsupported { .. } => "this profile cannot open a PODxt Live tone".into(),
        Rejection::Locked { .. } => "that operation stays locked".into(),
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
use test_fixtures::{sample_amp_effects_tone, sample_pod_bundle, sample_stomp_model_tone};

#[cfg(test)]
fn sample_drive_pod_tone() -> Vec<u8> {
    sample_amp_effects_tone(b"L6AS")
}

/// Pedalboard order for the PODxt Live tab. Amp, then Stomp, then Mod, then Delay.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum PodBlock {
    Amp,
    Stomp,
    Mod,
    Delay,
}

impl PodBlock {
    const ALL: [PodBlock; 4] = [
        PodBlock::Amp,
        PodBlock::Stomp,
        PodBlock::Mod,
        PodBlock::Delay,
    ];

    const fn label(self) -> &'static str {
        match self {
            PodBlock::Amp => "Amp",
            PodBlock::Stomp => "Stomp",
            PodBlock::Mod => "Mod",
            PodBlock::Delay => "Delay",
        }
    }

    const fn enable(self) -> pod_preset::PodModelEnable {
        match self {
            PodBlock::Amp => pod_preset::PodModelEnable::Amp,
            PodBlock::Stomp => pod_preset::PodModelEnable::Stomp,
            PodBlock::Mod => pod_preset::PodModelEnable::Mod,
            PodBlock::Delay => pod_preset::PodModelEnable::Delay,
        }
    }
}

pub(super) struct PodxtEditor {
    #[cfg(feature = "usb")]
    live: live_panel::LivePanel,
    #[cfg(feature = "usb")]
    edit_buffer: edit_buffer::EditorTransfers,
    #[cfg(feature = "usb")]
    targeted_transfers: patch_transfer::TargetedTransfers,
    locker: locker::LockerWindow,
    parameter_panel: ParameterPanel,
    stage: stage::Stage,
    #[cfg(test)]
    table_view_in_test: bool,
    pub(super) pod_library: Library,
    pub(super) pod_bundle: Option<pod_preset::PodBundleLibrary>,
    pub(super) pod_selected: Option<usize>,
    /// Bank shown by Bank Down / Bank Up. Channel clicks keep this in sync.
    pod_bank: usize,
    /// Block whose settings the pedalboard is showing. Switching it does not
    /// discard edits on another block.
    pod_block: PodBlock,
    pod_revert_confirm: bool,
    pod_cab_pending: Option<(usize, pod_preset::PodCabModelChoice)>,
    pod_cab_pending_origin: Option<(u64, usize, Vec<u8>)>,
    #[cfg(test)]
    pod_delay_model_pending: Option<(usize, pod_preset::PodDelayModelChoice)>,
    #[cfg(test)]
    pod_mod_model_pending: Option<(usize, pod_preset::PodModModelChoice)>,
    #[cfg(test)]
    pod_stomp_model_pending: Option<(usize, pod_preset::PodStompModelChoice)>,
    #[cfg(test)]
    pod_reverb_model_pending: Option<(usize, pod_preset::PodReverbModelChoice)>,
    pod_amp_model_pending: Option<(usize, u32, pod_preset::PodAmpModelChoice)>,
    pod_eq_reset_pending: Option<PendingPodEqReset>,
    pod_document_generation: u64,
    #[cfg(test)]
    pod_harmony_pending: Option<(usize, pod_preset::StompHarmonyControl, PendingStompHarmony)>,
    #[cfg(test)]
    pod_delay_pending: Option<(usize, PendingDelayEdit)>,
    #[cfg(test)]
    pod_mod_pending: Option<(usize, PendingModEdit)>,
    pub(super) pod_name: String,
    pod_message: String,
    #[cfg(test)]
    pod_buttons: HashMap<&'static str, Rect>,
    #[cfg(test)]
    pod_rows: HashMap<usize, Rect>,
    #[cfg(test)]
    pod_cab_combo: Option<Rect>,
    #[cfg(test)]
    pod_cab_options: HashMap<u32, Rect>,
    #[cfg(test)]
    pod_drive_slider: Option<Rect>,
    #[cfg(test)]
    pod_stomp_sliders: HashMap<pod_preset::StompControl, Rect>,
    #[cfg(test)]
    pod_whammy_knob_sliders: HashMap<pod_preset::StompWhammyKnob, Rect>,
    #[cfg(test)]
    pod_eq_frequency_sliders: HashMap<pod_preset::PodxtEqBand, Rect>,
    #[cfg(test)]
    pod_eq_gain_sliders: HashMap<pod_preset::PodxtEqBand, Rect>,
    #[cfg(test)]
    pod_model_enable_checks: HashMap<pod_preset::PodModelEnable, Rect>,
    #[cfg(test)]
    pod_model_enable_menu: Option<Rect>,
    #[cfg(test)]
    pod_mod_sliders: HashMap<pod_preset::ModControl, Rect>,
    #[cfg(test)]
    pod_reverb_sliders: HashMap<pod_preset::ReverbControl, Rect>,
    #[cfg(test)]
    pod_delay_sliders: HashMap<pod_preset::DelayControl, Rect>,
    #[cfg(test)]
    pod_delay_note_options: HashMap<pod_preset::DelayNoteChoice, Rect>,
    #[cfg(test)]
    pod_delay_model_combo: Option<Rect>,
    #[cfg(test)]
    pod_delay_model_options: HashMap<u32, Rect>,
    #[cfg(test)]
    pod_mod_model_combo: Option<Rect>,
    #[cfg(test)]
    pod_mod_model_options: HashMap<u32, Rect>,
    #[cfg(test)]
    pod_stomp_model_combo: Option<Rect>,
    #[cfg(test)]
    pod_stomp_model_options: HashMap<u32, Rect>,
    #[cfg(test)]
    pod_reverb_model_combo: Option<Rect>,
    #[cfg(test)]
    pod_reverb_model_options: HashMap<u32, Rect>,
    #[cfg(test)]
    pod_amp_model_combo: Option<Rect>,
    #[cfg(test)]
    pod_amp_model_options: HashMap<u32, Rect>,
    #[cfg(test)]
    pod_mod_note_options: HashMap<pod_preset::ModNoteChoice, Rect>,
    #[cfg(test)]
    pod_delay_time_slider: Option<Rect>,
    #[cfg(test)]
    pod_mod_speed_slider: Option<Rect>,
    #[cfg(test)]
    pod_delay_heads_choices: HashMap<pod_preset::DelayHeadsSelection, Rect>,
    #[cfg(test)]
    pod_delay_bits_choices: HashMap<pod_preset::DelayBitsSelection, Rect>,
    #[cfg(test)]
    pod_stomp_wave_choices: HashMap<pod_preset::StompWaveSelection, Rect>,
    #[cfg(test)]
    pod_harmony1_choices: HashMap<pod_preset::StompHarmony1M335Selection, Rect>,
    #[cfg(test)]
    pod_harmony2_choices: HashMap<pod_preset::StompHarmony1457Selection, Rect>,
    #[cfg(test)]
    pod_visible: String,
}

impl PodxtEditor {
    fn new() -> Self {
        Self {
            #[cfg(feature = "usb")]
            live: live_panel::LivePanel::default(),
            locker: locker::LockerWindow::default(),
            #[cfg(feature = "usb")]
            edit_buffer: edit_buffer::EditorTransfers::default(),
            #[cfg(feature = "usb")]
            targeted_transfers: patch_transfer::TargetedTransfers::default(),
            parameter_panel: ParameterPanel::default(),
            stage: stage::Stage::default(),
            #[cfg(test)]
            table_view_in_test: false,
            pod_library: Library::default(),
            pod_bundle: None,
            pod_selected: None,
            pod_bank: 0,
            pod_block: PodBlock::Amp,
            pod_revert_confirm: false,
            pod_cab_pending: None,
            pod_cab_pending_origin: None,
            #[cfg(test)]
            pod_delay_model_pending: None,
            #[cfg(test)]
            pod_mod_model_pending: None,
            #[cfg(test)]
            pod_stomp_model_pending: None,
            #[cfg(test)]
            pod_reverb_model_pending: None,
            pod_amp_model_pending: None,
            pod_eq_reset_pending: None,
            pod_document_generation: 0,
            #[cfg(test)]
            pod_harmony_pending: None,
            #[cfg(test)]
            pod_delay_pending: None,
            #[cfg(test)]
            pod_mod_pending: None,
            pod_name: String::new(),
            pod_message: String::new(),
            #[cfg(test)]
            pod_buttons: HashMap::new(),
            #[cfg(test)]
            pod_rows: HashMap::new(),
            #[cfg(test)]
            pod_cab_combo: None,
            #[cfg(test)]
            pod_cab_options: HashMap::new(),
            #[cfg(test)]
            pod_drive_slider: None,
            #[cfg(test)]
            pod_stomp_sliders: HashMap::new(),
            #[cfg(test)]
            pod_whammy_knob_sliders: HashMap::new(),
            #[cfg(test)]
            pod_eq_frequency_sliders: HashMap::new(),
            #[cfg(test)]
            pod_eq_gain_sliders: HashMap::new(),
            #[cfg(test)]
            pod_model_enable_checks: HashMap::new(),
            #[cfg(test)]
            pod_model_enable_menu: None,
            #[cfg(test)]
            pod_mod_sliders: HashMap::new(),
            #[cfg(test)]
            pod_reverb_sliders: HashMap::new(),
            #[cfg(test)]
            pod_delay_sliders: HashMap::new(),
            #[cfg(test)]
            pod_delay_note_options: HashMap::new(),
            #[cfg(test)]
            pod_delay_model_combo: None,
            #[cfg(test)]
            pod_delay_model_options: HashMap::new(),
            #[cfg(test)]
            pod_mod_model_combo: None,
            #[cfg(test)]
            pod_mod_model_options: HashMap::new(),
            #[cfg(test)]
            pod_stomp_model_combo: None,
            #[cfg(test)]
            pod_stomp_model_options: HashMap::new(),
            #[cfg(test)]
            pod_reverb_model_combo: None,
            #[cfg(test)]
            pod_reverb_model_options: HashMap::new(),
            #[cfg(test)]
            pod_amp_model_combo: None,
            #[cfg(test)]
            pod_amp_model_options: HashMap::new(),
            #[cfg(test)]
            pod_mod_note_options: HashMap::new(),
            #[cfg(test)]
            pod_delay_time_slider: None,
            #[cfg(test)]
            pod_mod_speed_slider: None,
            #[cfg(test)]
            pod_delay_heads_choices: HashMap::new(),
            #[cfg(test)]
            pod_delay_bits_choices: HashMap::new(),
            #[cfg(test)]
            pod_stomp_wave_choices: HashMap::new(),
            #[cfg(test)]
            pod_harmony1_choices: HashMap::new(),
            #[cfg(test)]
            pod_harmony2_choices: HashMap::new(),
            #[cfg(test)]
            pod_visible: String::new(),
        }
    }

    pub(super) fn pod_dirty(&self) -> bool {
        pod_preset::podxt_draft_dirty(&self.pod_library, self.pod_bundle.as_ref())
    }

    fn pod_has_staged_amp_choice(&self) -> bool {
        self.pod_amp_model_pending.is_some()
    }

    pub(super) fn pod_has_staged_edit(&self) -> bool {
        self.pod_has_staged_amp_choice() || self.pod_eq_reset_pending.is_some()
    }

    pub(super) fn invalidate_stale_eq_reset_stage(&mut self) {
        let Some(pending) = self.pod_eq_reset_pending.as_ref() else {
            return;
        };
        let current = self
            .pod_library
            .tone(pending.index)
            .and_then(|tone| tone.podxt_eq_reset_context().ok());
        if pending.document_generation != self.pod_document_generation
            || current.as_ref() != Some(&pending.context)
        {
            self.pod_eq_reset_pending = None;
            self.pod_message =
                "Discarded a stale EQ reset because its entry or target EQ changed.".into();
        }
    }

    fn close_tone(&self, services: &EditorServices<'_>) -> Option<usize> {
        if self.pod_bundle.is_some() && services.discard_approved(egui::Id::new("pod-close-bank")) {
            return None;
        }
        (0..self.pod_library.len()).find(|&index| {
            self.pod_library.is_dirty(index)
                && !services.discard_approved(egui::Id::new(("pod-close-tone", index)))
        })
    }

    fn close_amp_choice(&self, services: &EditorServices<'_>) -> bool {
        let Some((index, origin, _)) = self.pod_amp_model_pending else {
            return false;
        };
        if services.discard_approved(egui::Id::new("pod-close-amp")) {
            return false;
        }
        // A confirmed file discard may invalidate an amp choice rooted in the
        // edited tone. Check its future baseline without changing the draft.
        if services.discard_approved(egui::Id::new("pod-close-bank"))
            && let Some(mut saved) = self.pod_bundle.clone()
        {
            return saved.revert().is_ok()
                && saved
                    .entry_location(index)
                    .and_then(|(bank, slot)| saved.tone(bank, slot).ok())
                    .and_then(|tone| tone.amp_model_id())
                    == Some(origin);
        }
        if services.discard_approved(egui::Id::new(("pod-close-tone", index))) {
            return self.pod_library.saved_amp_model(index) == Some(origin);
        }
        true
    }

    fn unsaved_library_browser(
        &self,
        services: &EditorServices<'_>,
    ) -> Option<&locker::browser::Browser> {
        self.locker.files.browsers().find(|browser| {
            browser.dirty()
                && !services
                    .discard_approved(egui::Id::new(("pod-close-library-browser", browser.id)))
        })
    }

    fn pod_close_remaining(&self, services: &EditorServices<'_>) -> bool {
        if self.unsaved_library_browser(services).is_some() {
            return true;
        }
        #[cfg(feature = "usb")]
        if (self.live.locker_dirty()
            && !services.discard_approved(egui::Id::new("pod-close-locker")))
            || (self.live.has_staged_edits()
                && !services.discard_approved(egui::Id::new("pod-close-staged")))
            || (self.live.draft_counts() != (0, 0)
                && !services.discard_approved(egui::Id::new("pod-close-drafts")))
        {
            return true;
        }
        (self.pod_eq_reset_pending.is_some()
            && !services.discard_approved(egui::Id::new("pod-close-eq")))
            || self.close_amp_choice(services)
            || (self
                .pod_bundle
                .as_ref()
                .is_some_and(pod_preset::PodBundleLibrary::is_dirty)
                && !services.discard_approved(egui::Id::new("pod-close-bank")))
            || self.close_tone(services).is_some()
    }

    #[cfg(feature = "usb")]
    fn unsaved_channel_items(&self) -> Vec<String> {
        self.live
            .draft_items(false)
            .into_iter()
            .map(|(slot, name)| format!("{} {name}", slot.slot_name()))
            .chain(
                self.live.draft_items(true).into_iter().map(|(slot, name)| {
                    format!("{} {name} (previous connection)", slot.slot_name())
                }),
            )
            .collect()
    }

    pub(super) fn pod_quit_dialog(&mut self, services: &mut EditorServices<'_>, ui: &mut egui::Ui) {
        if self.has_close_filename_prompt() {
            self.stage_filename_controls(ui, services);
            return;
        }
        if let Some(index) = self
            .close_tone(services)
            .filter(|_| self.pod_bundle.is_none())
        {
            self.pod_tone_close_dialog(index, services, ui);
            return;
        }
        #[cfg(feature = "usb")]
        if self.live.locker_dirty() && !services.discard_approved(egui::Id::new("pod-close-locker"))
        {
            ui.label("Closing discards these staged Tone Locker edits.");
            egui::ScrollArea::vertical()
                .max_height(180.0)
                .show(ui, |ui| {
                    for (slot, name) in self.live.locker_modified_items() {
                        ui.label(format!("{} {name}", slot.slot_name()));
                    }
                });
            let buttons = chrome::close_buttons(
                ui,
                Some("Save is unavailable for staged Tone Locker device changes."),
            );
            if buttons
                .keep_editing
                .podxt_cancelled(PodxtAction::KeepEditingOnClose)
            {
                services.close = CloseResult::Cancelled;
            }
            #[cfg(test)]
            services
                .prompt_buttons
                .insert("pod-close-discard-locker", buttons.discard.rect);
            if let Some(log) = buttons
                .discard
                .podxt_command(PodxtAction::DiscardLockerChangesOnClose)
            {
                services.defer_discard::<Self>(egui::Id::new("pod-close-locker"), move |editor| {
                    editor.live.discard_locker();
                    log.result(true);
                });
                services.finish_close_if(!self.pod_close_remaining(services));
            }
            return;
        }
        if let Some(browser) = self.unsaved_library_browser(services) {
            let id = browser.id;
            let collection = browser.library.is_collection();
            ui.label(variax_workbench::document::bundle_close_message(collection));
            let buttons = chrome::close_buttons(ui, None);
            if let Some(log) = buttons.save.podxt_command(PodxtAction::SaveLibraryCopy)
                && let Some(browser) = self.locker.files.browser_mut(id)
            {
                browser.save(ui.ctx(), services, log, true);
            }
            if buttons
                .keep_editing
                .podxt_cancelled(PodxtAction::KeepEditingOnClose)
            {
                services.close = CloseResult::Cancelled;
            }
            if let Some(log) = buttons
                .discard
                .podxt_command(PodxtAction::DiscardLibraryOnTabClose)
            {
                services.defer_discard::<Self>(
                    egui::Id::new(("pod-close-library-browser", id)),
                    move |editor| {
                        editor.locker.files.remove_browser(id);
                        log.result(true);
                    },
                );
                services.finish_close_if(!self.pod_close_remaining(services));
            }
            return;
        }
        #[cfg(feature = "usb")]
        if self.live.has_staged_edits()
            && !services.discard_approved(egui::Id::new("pod-close-staged"))
        {
            ui.label("Closing discards the staged edits to the PODxt tone.");
            let buttons =
                chrome::close_buttons(ui, Some("Save is unavailable for staged PODxt tone edits."));
            if buttons
                .keep_editing
                .podxt_cancelled(PodxtAction::KeepEditingOnClose)
            {
                services.close = CloseResult::Cancelled;
            }
            #[cfg(test)]
            services
                .prompt_buttons
                .insert("pod-close-discard-staged", buttons.discard.rect);
            if let Some(log) = buttons
                .discard
                .podxt_command(PodxtAction::DiscardStagedEditsOnClose)
            {
                services.defer_discard::<Self>(egui::Id::new("pod-close-staged"), move |editor| {
                    editor.live.discard_staged();
                    log.result(true);
                });
                services.finish_close_if(!self.pod_close_remaining(services));
            }
            return;
        }
        if self.pod_eq_reset_pending.is_some()
            && !services.discard_approved(egui::Id::new("pod-close-eq"))
        {
            self.pod_eq_reset_quit_dialog(services, ui);
            return;
        }
        if self.pod_bundle.is_some()
            && self.pod_dirty()
            && !services.discard_approved(egui::Id::new("pod-close-bank"))
        {
            self.pod_bundle_quit_dialog(services, ui);
            return;
        }
        if self.close_amp_choice(services) {
            self.pod_amp_quit_dialog(services, ui);
            return;
        }
        #[cfg(feature = "usb")]
        {
            let drafts = self.unsaved_channel_items();
            if !drafts.is_empty() && !services.discard_approved(egui::Id::new("pod-close-drafts")) {
                ui.label("Closing discards these unsaved PODxt channel edits.");
                egui::ScrollArea::vertical()
                    .max_height(180.0)
                    .show(ui, |ui| {
                        for item in drafts {
                            ui.label(item);
                        }
                    });
                let buttons = chrome::close_buttons(
                    ui,
                    Some(
                        "Live channel edits cannot be saved to a file here. Store them on the POD before closing to keep them.",
                    ),
                );
                if buttons
                    .keep_editing
                    .podxt_cancelled(PodxtAction::KeepEditingOnClose)
                {
                    services.close = CloseResult::Cancelled;
                }
                if buttons
                    .discard
                    .podxt_clicked(PodxtAction::DiscardDraftsOnClose)
                {
                    services.defer_discard::<Self>(egui::Id::new("pod-close-drafts"), |editor| {
                        editor.live.discard_drafts()
                    });
                    services.close = CloseResult::Ready;
                }
                return;
            }
        }
        services.finish_close_if(!self.pod_close_remaining(services));
    }

    fn pod_tone_close_dialog(
        &mut self,
        index: usize,
        services: &mut EditorServices<'_>,
        ui: &mut egui::Ui,
    ) {
        let filename = self.stage.path.as_deref().and_then(Path::file_name);
        ui.label(variax_workbench::document::ask_save_message(
            filename, "Tone",
        ));
        let buttons = Self::pod_file_close_buttons(services, ui);
        let cancel = buttons
            .keep_editing
            .podxt_cancelled(PodxtAction::KeepEditingOnClose);
        let save_continue = diagnostics::click_input(&buttons.save);
        let discard = buttons
            .discard
            .podxt_command(PodxtAction::DiscardToneOnClose);
        if cancel {
            services.close = CloseResult::Cancelled;
        } else if let Some(input) = save_continue {
            let log = diagnostics::CommandLog::begin(ui.ctx(), PodxtAction::SaveToneAndClose)
                .with_input(input.into());
            self.choose_stage_save(services, log, stage::StageSave::Close(index), ui.ctx());
        } else if let Some(log) = discard {
            services.defer_discard::<Self>(
                egui::Id::new(("pod-close-tone", index)),
                move |editor| {
                    log.result(editor.discard_pod_at(index));
                },
            );
            services.finish_close_if(!self.pod_close_remaining(services));
        }
    }

    fn pod_amp_quit_dialog(&mut self, services: &mut EditorServices<'_>, ui: &mut egui::Ui) {
        let Some((index, origin_id, choice)) = self.pod_amp_model_pending else {
            services.finish_close_if(!self.pod_close_remaining(services));
            return;
        };
        let current_id = self
            .pod_library
            .tone(index)
            .and_then(pod_preset::PodTone::amp_model_id);
        if current_id != Some(origin_id) {
            self.pod_amp_model_pending = None;
            services.finish_close_if(!self.pod_close_remaining(services));
            return;
        }

        ui.label(format!(
            "Save applies the staged AMP {:08x} choice to tone {} before continuing.",
            choice.model_id(),
            index + 1
        ));
        let buttons = chrome::close_buttons(ui, None);
        #[cfg(test)]
        {
            services
                .prompt_buttons
                .insert("amp-apply", buttons.save.rect);
            services
                .prompt_buttons
                .insert("amp-discard", buttons.discard.rect);
            services
                .prompt_buttons
                .insert("amp-keep-editing", buttons.keep_editing.rect);
        }
        let apply = buttons
            .save
            .podxt_command(PodxtAction::ApplyPendingAmpOnClose);
        let discard = buttons
            .discard
            .podxt_command(PodxtAction::DiscardPendingAmpOnClose);
        let keep_editing = buttons
            .keep_editing
            .podxt_cancelled(PodxtAction::KeepEditingOnClose);

        if let Some(log) = apply {
            self.pod_selected = Some(index);
            let applied = self.apply_pod_amp_model_choice(choice, Some(origin_id));
            log.result(applied);
            if applied {
                self.pod_amp_model_pending = None;
                services.reconsider_discard(egui::Id::new("pod-close-bank"));
                services.reconsider_discard(egui::Id::new(("pod-close-tone", index)));
                self.continue_staged_pod_quit(services);
            }
        } else if let Some(log) = discard {
            services.defer_discard::<Self>(egui::Id::new("pod-close-amp"), move |editor| {
                editor.pod_amp_model_pending = None;
                log.result(true);
            });
            self.continue_staged_pod_quit(services);
        } else if keep_editing {
            services.close = CloseResult::Cancelled;
        }
    }

    fn pod_eq_reset_quit_dialog(&mut self, services: &mut EditorServices<'_>, ui: &mut egui::Ui) {
        let Some(pending) = self.pod_eq_reset_pending.clone() else {
            self.continue_staged_pod_quit(services);
            return;
        };
        let current_context = self
            .pod_library
            .tone(pending.index)
            .and_then(|tone| tone.podxt_eq_reset_context().ok());
        if pending.document_generation != self.pod_document_generation
            || current_context.as_ref() != Some(&pending.context)
        {
            self.pod_eq_reset_pending = None;
            self.pod_message = "Discarded a stale EQ reset because its target EQ changed.".into();
            self.continue_staged_pod_quit(services);
            return;
        }
        ui.label(format!(
            "Save applies the staged four-band EQ reset to tone {} before continuing.",
            pending.index + 1
        ));
        let buttons = chrome::close_buttons(ui, None);
        #[cfg(test)]
        {
            services
                .prompt_buttons
                .insert("eq-reset-quit-apply", buttons.save.rect);
            services
                .prompt_buttons
                .insert("eq-reset-quit-discard", buttons.discard.rect);
            services
                .prompt_buttons
                .insert("eq-reset-quit-keep", buttons.keep_editing.rect);
        }
        let apply = buttons
            .save
            .podxt_command(PodxtAction::ApplyPendingEqResetOnClose);
        let discard = buttons
            .discard
            .podxt_command(PodxtAction::DiscardPendingEqResetOnClose);
        let keep_editing = buttons
            .keep_editing
            .podxt_cancelled(PodxtAction::KeepEditingOnClose);
        if let Some(log) = apply {
            self.pod_selected = Some(pending.index);
            let applied = self.apply_pod_eq_reset(Some(&pending));
            log.result(applied);
            if applied {
                self.pod_eq_reset_pending = None;
                self.continue_staged_pod_quit(services);
            }
        } else if let Some(log) = discard {
            services.defer_discard::<Self>(egui::Id::new("pod-close-eq"), move |editor| {
                editor.pod_eq_reset_pending = None;
                log.result(true);
            });
            self.continue_staged_pod_quit(services);
        } else if keep_editing {
            services.close = CloseResult::Cancelled;
        }
    }

    fn continue_staged_pod_quit(&mut self, services: &mut EditorServices<'_>) {
        services.finish_close_if(!self.pod_close_remaining(services));
    }

    fn pod_file_close_buttons(
        services: &mut EditorServices<'_>,
        ui: &mut egui::Ui,
    ) -> chrome::CloseButtons {
        let buttons = chrome::close_buttons(ui, None);
        #[cfg(test)]
        {
            services.prompt_buttons.insert("save", buttons.save.rect);
            services
                .prompt_buttons
                .insert("cancel", buttons.keep_editing.rect);
            services
                .prompt_buttons
                .insert("discard", buttons.discard.rect);
        }
        #[cfg(not(test))]
        let _ = services;
        buttons
    }

    fn pod_bundle_quit_dialog(&mut self, services: &mut EditorServices<'_>, ui: &mut egui::Ui) {
        let collection = self
            .pod_bundle
            .as_ref()
            .is_some_and(pod_preset::PodBundleLibrary::is_collection);
        ui.label(variax_workbench::document::bundle_close_message(collection));
        let buttons = Self::pod_file_close_buttons(services, ui);
        let cancel = buttons
            .keep_editing
            .podxt_cancelled(PodxtAction::KeepEditingOnClose);
        let save_continue = diagnostics::click_input(&buttons.save);
        let discard = buttons
            .discard
            .podxt_command(PodxtAction::DiscardBankOnClose);
        if cancel {
            services.close = CloseResult::Cancelled;
        } else if let Some(input) = save_continue {
            let index = self.pod_library.first_dirty().unwrap_or(0);
            let log = diagnostics::CommandLog::begin(ui.ctx(), PodxtAction::SaveBankAndClose)
                .with_input(input.into());
            let saved = if let (Some(path), Some(bundle)) = (&self.stage.path, &mut self.pod_bundle)
            {
                let result =
                    pod_preset::save_open_podxt_draft_bundle(&mut self.pod_library, bundle, path);
                let outcome = match result {
                    Ok(()) => {
                        self.pod_message = format!("Saved {}", path.display());
                        Disposition::Applied
                    }
                    Err(error) => {
                        self.pod_message = error.detail();
                        Disposition::Failed
                    }
                };
                log.record(outcome);
                outcome
            } else {
                self.queue_pod_copy(
                    ui.ctx(),
                    services,
                    Some(index),
                    false,
                    Some(log),
                    |editor, services, saved| {
                        services.close_save(saved);
                        if saved == Disposition::Applied {
                            services.finish_close_if(!editor.pod_close_remaining(services));
                        } else {
                            if saved == Disposition::Failed {
                                editor.pod_message =
                                    variax_workbench::document::ask_save_write_error(
                                        &editor.pod_message,
                                    );
                            }
                            services.close = CloseResult::Cancelled;
                        }
                    },
                );
                return;
            };
            services.close_save(saved);
            if saved == Disposition::Applied {
                services.finish_close_if(!self.pod_close_remaining(services));
            } else {
                if saved == Disposition::Failed {
                    self.pod_message =
                        variax_workbench::document::ask_save_write_error(&self.pod_message);
                }
                services.close = CloseResult::Cancelled;
            }
        } else if let Some(log) = discard {
            services.defer_discard::<Self>(egui::Id::new("pod-close-bank"), move |editor| {
                log.result(editor.discard_next_dirty_pod());
            });
            services.finish_close_if(!self.pod_close_remaining(services));
        }
    }

    pub(super) fn discard_next_dirty_pod(&mut self) -> bool {
        if let Some(bundle) = &mut self.pod_bundle {
            return match bundle
                .revert()
                .and_then(|()| self.refresh_pod_library_from_bundle())
            {
                Ok(()) => {
                    let staged_amp = self.pod_amp_model_pending;
                    self.refresh_selected_pod_name();
                    self.restore_staged_amp_if_origin_matches(staged_amp);
                    self.pod_message = "Discarded unsaved bank edits. Nothing was sent.".into();
                    true
                }
                Err(error) => {
                    self.pod_message = error.detail();
                    false
                }
            };
        }
        self.pod_library
            .first_dirty()
            .is_some_and(|index| self.discard_pod_at(index))
    }

    fn discard_pod_at(&mut self, index: usize) -> bool {
        match self.pod_library.revert_unsaved(index) {
            Ok(()) => {
                self.parameter_panel.history.clear_tone_history(index);
                let staged_amp = self.pod_amp_model_pending;
                self.refresh_selected_pod_name();
                self.restore_staged_amp_if_origin_matches(staged_amp);
                self.pod_message =
                    "Discarded the unsaved edits for one tone. Nothing was sent.".into();
                true
            }
            Err(error) => {
                self.pod_message = error.detail();
                false
            }
        }
    }

    fn restore_staged_amp_if_origin_matches(
        &mut self,
        staged_amp: Option<(usize, u32, pod_preset::PodAmpModelChoice)>,
    ) {
        let Some((index, origin_id, _)) = staged_amp else {
            return;
        };
        if self
            .pod_library
            .tone(index)
            .and_then(pod_preset::PodTone::amp_model_id)
            == Some(origin_id)
        {
            self.pod_amp_model_pending = staged_amp;
        }
    }

    fn refresh_selected_pod_name(&mut self) {
        self.pod_cab_pending = None;
        self.pod_cab_pending_origin = None;
        #[cfg(test)]
        {
            self.pod_delay_model_pending = None;
        }
        #[cfg(test)]
        {
            self.pod_mod_model_pending = None;
        }
        #[cfg(test)]
        {
            self.pod_stomp_model_pending = None;
        }
        #[cfg(test)]
        {
            self.pod_reverb_model_pending = None;
        }
        self.pod_amp_model_pending = None;
        #[cfg(test)]
        {
            self.pod_harmony_pending = None;
        }
        #[cfg(test)]
        {
            self.pod_delay_pending = None;
        }
        #[cfg(test)]
        {
            self.pod_mod_pending = None;
        }
        match (self.pod_selected, self.pod_library.len()) {
            (Some(_), 0) => {
                self.pod_selected = None;
                self.pod_name.clear();
            }
            (Some(index), len) if index >= len => {
                let selected = len - 1;
                self.pod_selected = Some(selected);
                self.pod_name = self
                    .pod_library
                    .tone(selected)
                    .map_or_else(String::new, |tone| tone.name().to_owned());
            }
            (Some(index), _) => {
                self.pod_name = self
                    .pod_library
                    .tone(index)
                    .map_or_else(String::new, |tone| tone.name().to_owned());
            }
            (None, _) => self.pod_name.clear(),
        }
    }

    // Retain the former widgets for the existing compatibility regression suite.
    fn legacy_control_widgets(&self) -> bool {
        #[cfg(test)]
        {
            !self.table_view_in_test
        }
        #[cfg(not(test))]
        {
            false
        }
    }

    pub(super) fn pod_window(&mut self, services: &mut EditorServices<'_>, ui: &mut egui::Ui) {
        #[cfg(test)]
        {
            self.pod_rows.clear();
            self.pod_cab_combo = None;
            self.pod_cab_options.clear();
            self.pod_drive_slider = None;
            self.pod_stomp_sliders.clear();
            self.pod_whammy_knob_sliders.clear();
            self.pod_eq_frequency_sliders.clear();
            self.pod_eq_gain_sliders.clear();
            self.pod_model_enable_checks.clear();
            self.pod_model_enable_menu = None;
            self.pod_mod_sliders.clear();
            self.pod_reverb_sliders.clear();
            self.pod_delay_sliders.clear();
            self.pod_delay_note_options.clear();
            self.pod_delay_time_slider = None;
            self.pod_mod_note_options.clear();
            self.pod_mod_speed_slider = None;
            self.pod_delay_heads_choices.clear();
            self.pod_delay_bits_choices.clear();
            self.pod_stomp_wave_choices.clear();
            self.pod_harmony1_choices.clear();
            self.pod_harmony2_choices.clear();
            self.pod_stomp_model_combo = None;
            self.pod_stomp_model_options.clear();
            self.pod_reverb_model_combo = None;
            self.pod_reverb_model_options.clear();
            self.pod_amp_model_combo = None;
            self.pod_amp_model_options.clear();
        }
        ui.scope(|ui| {
                #[cfg(test)]
                {
                    self.pod_drive_slider = None;
                }
                ui.label(pod_preset::OFFLINE_BANNER);
                ui.label(pod_preset::NOT_GUITAR);
                ui.label(pod_preset::NOT_SENT);
                if self.legacy_control_widgets() { ui.label(pod_preset::PAYLOADS_NOT_DECODED); }
                // Keep the editor status on one line, with the full text on hover.
                ui.add(egui::Label::new(&self.pod_message).truncate())
                    .on_hover_text(&self.pod_message);
                ui.separator();
                // Keep the pedalboard widget IDs independent of the editor controls.
                ui.push_id("pod-pedalboard", |ui| {
                    self.pod_pedalboard(ui);
                });
                ui.separator();
                #[cfg(test)]
                if self.legacy_control_widgets() {
                    self.legacy_reverb_widgets(ui);
                }
                let membership_selection = self.pod_selected.and_then(|index| {
                    self.pod_bundle.as_ref().and_then(|bundle| {
                        let (bank, preset) = bundle.entry_location(index)?;
                        let folder_editable = bundle.membership_editable(bank);
                        let fixed_bank_editable = bundle.fixed_bank_reorder_editable(bank);
                        (folder_editable || fixed_bank_editable).then_some((
                            bank,
                            preset,
                            bundle.preset_count(bank)?,
                            folder_editable,
                        ))
                    })
                });
                let mut membership_action = None;
                ui.horizontal(|ui| {
                    if self.pod_button(ui, "load-pod", "Load tone or bank…") {
                        self.load_pod_tone(ui.ctx(), services);
                    }
                    if self.pod_button(ui, "apply-pod-name", "Apply name") {
                        self.apply_pod_name();
                    }
                    if self.pod_button(ui, "save-pod", "Save copy…") {
                        self.save_copy(ui.ctx(), services);
                    }
                    if self.pod_button_enabled(ui, "revert-pod", self.pod_revert_label(), self.pod_can_revert()) {
                        self.pod_revert_confirm = true;
                    }
                    if let Some((bank, preset, count, folder_editable)) = membership_selection {
                        if folder_editable {
                            if self.pod_button(ui, "pod-duplicate-entry", "Duplicate") {
                                membership_action =
                                    Some((PodMembershipAction::Duplicate, bank, preset));
                            }
                            if self.pod_button(ui, "pod-remove-entry", "Remove") {
                                membership_action =
                                    Some((PodMembershipAction::Remove, bank, preset));
                            }
                        }
                        if self.pod_button_enabled(
                            ui,
                            "pod-move-entry-up",
                            "Move up",
                            preset > 0,
                        ) {
                            membership_action = Some((PodMembershipAction::MoveUp, bank, preset));
                        }
                        if self.pod_button_enabled(
                            ui,
                            "pod-move-entry-down",
                            "Move down",
                            preset + 1 < count,
                        ) {
                            membership_action =
                                Some((PodMembershipAction::MoveDown, bank, preset));
                        }
                        let slot_kind = if folder_editable { "Folder" } else { "Fixed bank" };
                        ui.label(format!("{slot_kind} slot {} of {count}", preset + 1));
                    }
                    if self.legacy_control_widgets() && let Some(index) = self.pod_selected {
                        let _response = ui.menu_button("Model flags…", |ui| {
                            self.model_enable_menu(ui, index);
                        });
                        #[cfg(test)]
                        {
                            self.pod_model_enable_menu = Some(_response.response.rect);
                        }
                    }
                });
                if let Some((action, bank, preset)) = membership_action {
                    self.apply_pod_membership_action(action, bank, preset);
                }
                let rows: Vec<_> = (0..self.pod_library.len())
                    .filter_map(|index| {
                        let tone = self.pod_library.tone(index)?;
                        let bank = self
                            .pod_bundle
                            .as_ref()
                            .and_then(|bundle| {
                                bundle.entry_location(index).and_then(|(bank, preset)| {
                                bundle
                                    .bank_name(bank)
                                    .map(|name| format!("bank {name} preset {preset} · "))
                                })
                            })
                            .unwrap_or_default();
                        Some((
                            index,
                            if self.legacy_control_widgets() { format!(
                                "{bank}{index} {} {} amp {} stomp {} cab {}",
                                tone.container().tag(),
                                tone.name(),
                                pod_preset::PodTone::model_label(tone.amp_model_id()),
                                pod_preset::PodTone::model_label(tone.stomp_model_id()),
                                pod_preset::PodTone::model_label(tone.cab_model_id()),
                            ) } else { format!("{bank}{}", tone.name()) },
                            tone.name().to_owned(),
                        ))
                    })
                    .collect();
                let legacy = self.legacy_control_widgets();
                let mut render_rows = |ui: &mut egui::Ui| {
                    for (index, label, _) in rows.iter() {
                        let response = ui.selectable_label(self.pod_selected == Some(*index), label);
                        #[cfg(test)]
                        self.pod_rows.insert(*index, response.rect);
                        if response.clicked() {
                            self.select_pod_index(*index);
                        }
                    }
                };
                if legacy {
                    render_rows(ui);
                } else if rows.len() > 1 {
                    ui.collapsing("Tones", render_rows)
                        .header_response
                        .podxt_clicked(PodxtAction::ToggleFileTones);
                }
                #[cfg(test)]
                if self.legacy_control_widgets() {
                    self.legacy_parameter_widgets(ui);
                }
                #[cfg(test)]
                {
                    let selected = self.pod_selected.and_then(|index| {
                        self.pod_library.tone(index).map(|tone| {
                            format!(
                                "\n{} {} amp {} cab {} undecoded {}\n{}",
                                tone.container().tag(),
                                tone.name(),
                                pod_preset::PodTone::model_label(tone.amp_model_id()),
                                pod_preset::PodTone::model_label(tone.cab_model_id()),
                                tone.undecoded_slots(),
                                tone.control_lines().join("\n"),
                            )
                        })
                    });
                    self.pod_visible = format!(
                        "{}\n{}\n{}\n{}\n{}",
                        pod_preset::OFFLINE_BANNER,
                        pod_preset::NOT_GUITAR,
                        pod_preset::NOT_SENT,
                        pod_preset::PAYLOADS_NOT_DECODED,
                        self.pod_message,
                    );
                    if let Some(selected) = selected {
                        self.pod_visible.push_str(&selected);
                    }
                    let scope = self.pod_revert_scope();
                    self.pod_visible.push('\n');
                    self.pod_visible.push_str(&scope);
                    self.pod_visible.push_str(
                        "\nFetch needs gate G5. Sending a bank needs the reviewed write and store workflow.",
                    );
                }

            });
    }

    #[cfg(test)]
    fn legacy_reverb_widgets(&mut self, ui: &mut egui::Ui) {
        ui.scope(|ui| {
                let reverb_model_state = self.pod_selected.and_then(|index| {
                    self.pod_library.tone(index).and_then(|tone| {
                        (tone.container() == pod_preset::ContainerKind::L6pa).then(|| {
                            let ids: Vec<_> = tone.models().iter()
                                .filter(|model| matches!(model.slot, pod_preset::REVERB_SLOT | pod_preset::REVERB_FALLBACK_SLOT))
                                .map(|model| model.model_id).collect();
                            (!ids.is_empty()).then_some((index, ids.first().copied(), ids.len()))
                        }).flatten()
                    })
                });
                if let Some((index, current, slot_count)) = reverb_model_state {
                    if slot_count == 1 && current.and_then(pod_preset::PodReverbModelChoice::from_model_id).is_some() {
                        let mut selected = self.pod_reverb_model_pending.filter(|(i, _)| *i == index).map(|(_, choice)| Some(choice))
                            .or_else(|| current.and_then(pod_preset::PodReverbModelChoice::from_model_id).map(Some)).unwrap_or(None);
                        let selected_text = selected.map(pod_preset::PodReverbModelChoice::numeric_label)
                            .unwrap_or_else(|| "Select model".into());
                        let mut changed = None;
                        let combo = ui.horizontal(|ui| {
                            ui.label(format!("Reverb ID · current {:08x}", current.unwrap()));
                            let combo = egui::ComboBox::from_id_salt("pod-reverb-model-choice").selected_text(selected_text).show_ui(ui, |ui| {
                                for id in pod_preset::PodReverbModelChoice::MODEL_IDS {
                                    let choice = pod_preset::PodReverbModelChoice::from_model_id(id).expect("listed Reverb model id is admitted");
                                    let response = ui.selectable_value(&mut selected, Some(choice), format!("{id:08x}"));
                                    #[cfg(test)] self.pod_reverb_model_options.insert(id, response.rect);
                                    if response.changed() { changed = Some(choice); }
                                }
                            });
                            combo.response.rect
                        });
                        #[cfg(test)] { self.pod_reverb_model_combo = Some(combo.inner); }
                        #[cfg(not(test))] let _ = combo;
                        if let Some(choice) = changed { self.pod_reverb_model_pending = Some((index, choice)); }
                        if let Some((pending_index, choice)) = self.pod_reverb_model_pending.filter(|(i, _)| *i == index) {
                            ui.horizontal(|ui| {
                                ui.label(format!("Pending {} (not applied)", choice.numeric_label()));
                                let apply = ui.button("Apply Reverb model");
                                #[cfg(test)] self.pod_buttons.insert("pod-reverb-model-apply", apply.rect);
                                if apply.clicked() {
                                    match self.apply_pod_reverb_model_choice(pending_index, choice) {
                                        Ok(changed) => {
                                            if changed { self.pod_reverb_model_pending = None; }
                                            self.pod_message = if changed { "Applied the Reverb model ID offline; stored parameters were retained. Nothing was sent.".into() } else { "The Reverb model ID already matched; no bytes or staging changed.".into() };
                                        }
                                        Err(error) => self.pod_message = error.detail(),
                                    }
                                }
                                let discard = ui.button("Discard");
                                #[cfg(test)] self.pod_buttons.insert("pod-reverb-model-discard", discard.rect);
                                if discard.clicked() { self.pod_reverb_model_pending = None; }
                            });
                        }
                    } else {
                        ui.label(format!("Reverb ID · current {} (uneditable: requires one recognized primary or fallback model)", current.map_or_else(|| "unavailable".into(), |id| format!("{id:08x}"))));
                    }
                }
        });
    }

    #[cfg(test)]
    fn legacy_parameter_widgets(&mut self, ui: &mut egui::Ui) {
        ui.scope(|ui| {
                let amp_choice_state = self.pod_selected.and_then(|index| {
                    self.pod_library.tone(index).and_then(|tone| {
                        if tone.container() != pod_preset::ContainerKind::L6pa {
                            return None;
                        }
                        Some((index, tone.amp_model_id()))
                    })
                });
                if let Some((index, current)) = amp_choice_state {
                    let current_id = current.unwrap_or_default();
                    if self
                        .pod_amp_model_pending
                        .is_some_and(|(pending_index, origin_id, _)| {
                            pending_index == index && current != Some(origin_id)
                        })
                    {
                        self.pod_amp_model_pending = None;
                    }
                    let known_current = current == Some(0x0002_0000)
                        || pod_preset::AMP_CONTROL_MODEL_IDS.contains(&current_id);
                    let mut selected = self.pod_amp_model_pending
                        .filter(|(pending_index, origin_id, _)| {
                            *pending_index == index && current == Some(*origin_id)
                        })
                        .map(|(_, _, choice)| Some(choice))
                        .or_else(|| current.and_then(pod_preset::PodAmpModelChoice::from_model_id).map(Some))
                        .unwrap_or(None);
                    let selected_text = selected.map_or_else(
                        || format!("{current_id:08x} (current only)"),
                        |choice| format!("{:08x}", choice.model_id()),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!(
                            "AMP model ID (offline; parameters retained, no reset) · current {}",
                            current.map_or_else(|| "unavailable".to_owned(), |id| format!("0x{id:08x}"))
                        ));
                        for (id, choice, label) in [
                            ("pod-amp-no-amp", pod_preset::PodAmpModelChoice::NoAmp, "Apply No Amp · 00020000"),
                            ("pod-amp-line6-clean", pod_preset::PodAmpModelChoice::Line6Clean, "Apply Line 6 Clean · 00020001"),
                        ] {
                            if self.pod_button(ui, id, label) {
                                self.pod_selected = Some(index);
                                if self.apply_pod_amp_model_choice(choice, None) {
                                    self.pod_amp_model_pending = None;
                                }
                            }
                        }
                    });
                    if known_current {
                        let mut changed = None;
                        let combo = egui::ComboBox::from_id_salt("pod-amp-model-choice")
                            .selected_text(selected_text)
                            .show_ui(ui, |ui| {
                                for choice in pod_preset::PODXT_AMP_MODEL_CHOICES {
                                    let id = choice.model_id();
                                    let response = ui.selectable_value(&mut selected, Some(choice), format!("{id:08x}"));
                                    #[cfg(test)] self.pod_amp_model_options.insert(id, response.rect);
                                    if response.changed() { changed = Some(choice); }
                                }
                            });
                        #[cfg(test)] { self.pod_amp_model_combo = Some(combo.response.rect); }
                        #[cfg(not(test))] let _ = combo;
                        if let Some(choice) = changed
                            && let Some(origin_id) = current
                        {
                            self.pod_amp_model_pending = Some((index, origin_id, choice));
                        }
                        if let Some((pending_index, origin_id, choice)) = self.pod_amp_model_pending.filter(|(pending_index, origin_id, _)| *pending_index == index && current == Some(*origin_id)) {
                            ui.horizontal(|ui| {
                                ui.label(format!("Pending AMP {:08x} (not applied)", choice.model_id()));
                                let apply = ui.button("Apply AMP model");
                                #[cfg(test)] self.pod_buttons.insert("pod-amp-model-apply", apply.rect);
                                if apply.clicked() {
                                    self.pod_selected = Some(pending_index);
                                    if self.apply_pod_amp_model_choice(choice, Some(origin_id)) {
                                        self.pod_amp_model_pending = None;
                                    }
                                }
                                let discard = ui.button("Discard");
                                #[cfg(test)] self.pod_buttons.insert("pod-amp-model-discard", discard.rect);
                                if discard.clicked() { self.pod_amp_model_pending = None; }
                            });
                        }
                    }
                }
                let cab_state = self.pod_selected.and_then(|index| self.pod_library.tone(index).and_then(|tone| {
                    (matches!(tone.container(), pod_preset::ContainerKind::L6as | pod_preset::ContainerKind::L6pa)
                        && tone.cab_edit_model_id().is_some())
                        .then_some((index, tone.container(), tone.cab_edit_model_id(), tone.cab_edit_class(), tone.mic_choice(), tone.cab_mic_editable()))
                }));
                if let Some((index, container, cab_id, class, mic, editable)) = cab_state {
                    let fallback = pod_preset::PodCabModelChoice::from_model_id(
                        pod_preset::PODXT_CAB_MODEL_IDS[0],
                    )
                    .expect("source CAB allowlist is nonempty");
                    ui.label(format!("CAB (offline) · current {} · MIC class {}", cab_id.map_or_else(|| "unavailable".into(), |id| format!("{id:08x}")), match class { Some(pod_preset::PodCabClass::Bass) => "bass", Some(pod_preset::PodCabClass::Other) => "standard", None => "unknown" }));
                    if editable {
                    let mut selected_cab = self
                        .pod_cab_pending
                        .filter(|(pending_index, _)| *pending_index == index)
                        .map(|(_, choice)| choice)
                        .or_else(|| cab_id.and_then(pod_preset::PodCabModelChoice::from_model_id))
                        .unwrap_or(fallback);
                    let original_choice = selected_cab;
                    let mut choice_changed = false;
                    ui.horizontal(|ui| {
                        #[cfg(test)]
                        let mut option_rects = Vec::new();
                        let _combo = egui::ComboBox::from_id_salt("pod-cab-choice")
                            .selected_text(selected_cab.numeric_label())
                            .show_ui(ui, |ui| {
                                for id in pod_preset::PODXT_CAB_MODEL_IDS {
                                    if let Some(choice) = pod_preset::PodCabModelChoice::from_model_id(id) {
                                        let _response = ui.selectable_value(&mut selected_cab, choice, format!("CAB {id:08x}"));
                                        choice_changed |= _response.changed();
                                        #[cfg(test)]
                                        option_rects.push((id, _response.rect));
                                    }
                                }
                            });
                        #[cfg(test)]
                        {
                            self.pod_cab_combo = Some(_combo.response.rect);
                            self.pod_cab_options.extend(option_rects);
                        }
                        if choice_changed && selected_cab != original_choice {
                            self.pod_cab_pending = Some((index, selected_cab));
                            self.pod_cab_pending_origin = self.pod_library.tone(index).map(|tone| (
                                self.pod_document_generation,
                                index,
                                tone.as_bytes().to_vec(),
                            ));
                        }
                        if self.pod_cab_pending.is_none_or(|(pending_index, _)| pending_index != index) {
                            self.pod_cab_pending = Some((index, selected_cab));
                        }
                        if self.pod_cab_pending_origin.is_none() {
                            self.pod_cab_pending_origin = self.pod_library.tone(index).map(|tone| (
                                self.pod_document_generation,
                                index,
                                tone.as_bytes().to_vec(),
                            ));
                        }
                        if self.pod_button(ui, "pod-cab-apply", "Apply CAB") {
                            self.pod_selected = Some(index);
                            self.apply_pod_cab_model_choice(selected_cab);
                        }
                        let discard = self.pod_button(ui, "pod-cab-discard", "Discard");
                        if discard {
                            self.pod_cab_pending = None;
                            self.pod_cab_pending_origin = None;
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("MIC current {}", mic.map_or_else(|| "unknown".into(), |m| m.value().to_string())));
                        for value in 0..=3 {
                            let id = ["pod-mic-0", "pod-mic-1", "pod-mic-2", "pod-mic-3"][value as usize];
                            if self.pod_button(ui, id, &format!("Apply MIC {value}")) {
                                self.pod_selected = Some(index);
                                if let Some(choice) = pod_preset::PodMicChoice::from_value(value) { self.apply_pod_mic_choice(choice); }
                            }
                        }
                    });
                    } else if container == pod_preset::ContainerKind::L6pa {
                        ui.label("CAB/MIC editing is unavailable because this L6PA tone fails strict offline admission.");
                    }
                }
                ui.horizontal(|ui| {
                    ui.label("PINF name");
                    ui.text_edit_singleline(&mut self.pod_name);
                });
                let controls = self
                    .pod_selected
                    .and_then(|index| self.pod_library.tone(index))
                    .map(|tone| {
                        pod_preset::AmpControl::ALL
                            .into_iter()
                            .filter_map(|control| {
                                tone.amp_control_fraction(control)
                                    .ok()
                                    .map(|value| (control, value))
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if !controls.is_empty() {
                    ui.small(pod_preset::AMP_CONTROL_SCALE_LABEL);
                }
                for (control, mut value) in controls {
                    ui.horizontal(|ui| {
                        ui.label(control.label());
                        let response = ui
                            .add(egui::Slider::new(&mut value, 0.0..=1.0).show_value(true))
                            .on_hover_text(pod_preset::AMP_CONTROL_SCALE_LABEL);
                        #[cfg(test)]
                        if control == pod_preset::AmpControl::Drive {
                            self.pod_drive_slider = Some(response.rect);
                        }
                        if response.changed()
                            && let Some(index) = self.pod_selected
                        {
                            match self.edit_pod_tone(index, |tone| {
                                tone.set_amp_control_fraction(control, value)
                            }) {
                                Ok(()) => {
                                    self.pod_message = format!(
                                        "Applied Amp {} host-scale value {value}. Nothing was sent.",
                                        control.label()
                                    )
                                }
                                Err(error) => self.pod_message = error.detail(),
                            }
                        }
                    });
                }
                let stomp_controls = self
                    .pod_selected
                    .and_then(|index| self.pod_library.tone(index))
                    .map(|tone| {
                        pod_preset::StompControl::ALL
                            .into_iter()
                            .filter_map(|control| {
                                tone.stomp_control_fraction(control)
                                    .ok()
                                    .map(|value| (control, value))
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if !stomp_controls.is_empty() {
                    ui.small(pod_preset::STOMP_CONTROL_SCALE_LABEL);
                }
                for (control, mut value) in stomp_controls {
                    ui.horizontal(|ui| {
                        ui.label(format!("Stomp {}", control.label()));
                        let response = ui
                            .add(egui::Slider::new(&mut value, 0.0..=1.0).show_value(true))
                            .on_hover_text(pod_preset::STOMP_CONTROL_SCALE_LABEL);
                        #[cfg(test)]
                        {
                            self.pod_stomp_sliders.insert(control, response.rect);
                        }
                        if response.changed()
                            && let Some(index) = self.pod_selected
                        {
                            match self.edit_pod_tone(index, |tone| {
                                tone.set_stomp_control_fraction(control, value)
                            }) {
                                Ok(()) => {
                                    self.pod_message = format!(
                                        "Applied Stomp {} host-scale value {value}. Nothing was sent.",
                                        control.label()
                                    )
                                }
                                Err(error) => self.pod_message = error.detail(),
                            }
                        }
                    });
                }
                let whammy_knob_positions = self
                    .pod_selected
                    .and_then(|index| self.pod_library.tone(index).map(|tone| (index, tone)))
                    .map(|(index, tone)| {
                        pod_preset::StompWhammyKnob::ALL
                            .into_iter()
                            .filter_map(|control| {
                                tone.stomp_whammy_knob_position(control)
                                    .ok()
                                    .map(|position| (index, control, position))
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if !whammy_knob_positions.is_empty() {
                    ui.small(
                        "Line6Edit normalized knob position 0–1; source-quantized, not device-validated",
                    );
                }
                for (index, control, mut position) in whammy_knob_positions {
                    ui.horizontal(|ui| {
                        ui.label(format!("Stomp Whammy {} knob position", control.label()));
                        if let Some(label) = pod_preset::whammy_interval_display(position) {
                            ui.label(format!("Line6Edit: {label}"));
                        }
                        let output = variax_workbench::ui::interaction::configured_slider(ui, &mut position, 0.0..=1.0, |slider| slider.show_value(true));
                        let response = output.response.on_hover_text("Normalized Line6Edit knob position; source quantization is applied. No physical units or device acceptance are claimed.");
                        #[cfg(test)]
                        self.pod_whammy_knob_sliders.insert(control, response.rect);
                        if let Some(change) = output.change {
                            let result = self.edit_pod_tone(index, |tone| tone.set_stomp_whammy_knob_position(control, position));
                            use variax_workbench::session_log::{Disposition, PodxtEditValue, WidgetInput};
                            let input = match change.input { WidgetInput::Pointer => diagnostics::PodxtInput::Pointer, WidgetInput::Keyboard => diagnostics::PodxtInput::Keyboard, WidgetInput::Other => diagnostics::PodxtInput::Other };
                            let id = match control { pod_preset::StompWhammyKnob::Heel => diagnostics::PodxtFileControl::StompWhammyHeel, pod_preset::StompWhammyKnob::Toe => diagnostics::PodxtFileControl::StompWhammyToe };
                            let stored = self.pod_library.tone(index).and_then(|tone| tone.stomp_whammy_knob_position(control).ok());
                            let disposition = if result.is_err() { Disposition::Failed } else if stored == Some(change.old) { Disposition::NoOp } else { Disposition::Applied };
                            diagnostics::operation(ui.ctx()).podxt_file_control(id, diagnostics::PodxtGesture::Dial(input), Some(PodxtEditValue::Float32(change.old)), PodxtEditValue::Float32(if result.is_err() { change.new } else { stored.unwrap_or(change.new) }), disposition);
                            match result {
                                Ok(()) => {
                                    self.pod_message = format!(
                                        "Applied Stomp Whammy {} knob position. Source quantization applied. Nothing was sent.",
                                        control.label()
                                    )
                                }
                                Err(error) => self.pod_message = error.detail(),
                            }
                        }
                    });
                }
                let eq_bands = self
                    .pod_selected
                    .and_then(|index| self.pod_library.tone(index).map(|tone| (index, tone)))
                    .map(|(index, tone)| {
                        pod_preset::PodxtEqBand::ALL
                            .into_iter()
                            .filter_map(|band| {
                                tone.podxt_eq_band_display_values(band)
                                    .ok()
                                    .map(|(frequency, gain)| (index, band, frequency, gain))
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if !eq_bands.is_empty() {
                    ui.small("PODxt four-band EQ graph values from Line6Edit 3.06; offline edit only. No device acceptance or audio behavior is claimed.");
                }
                for (index, band, mut frequency, mut gain) in eq_bands {
                    let table = match band {
                        pod_preset::PodxtEqBand::One => (50.0, 690.0),
                        pod_preset::PodxtEqBand::Two => (50.0, 6050.0),
                        pod_preset::PodxtEqBand::Three => (100.0, 11300.0),
                        pod_preset::PodxtEqBand::Four => (500.0, 9300.0),
                    };
                    ui.label(format!("EQ band {}", match band { pod_preset::PodxtEqBand::One => 1, pod_preset::PodxtEqBand::Two => 2, pod_preset::PodxtEqBand::Three => 3, pod_preset::PodxtEqBand::Four => 4 }));
                    ui.horizontal(|ui| {
                        let frequency_response = ui.add(egui::Slider::new(&mut frequency, table.0..=table.1).text("Frequency").suffix(" Hz"));
                        #[cfg(test)]
                        self.pod_eq_frequency_sliders.insert(band, frequency_response.rect);
                        let gain_response = ui.add(egui::Slider::new(&mut gain, -12.8..=12.6).text("Gain").suffix(" dB"));
                        #[cfg(test)]
                        self.pod_eq_gain_sliders.insert(band, gain_response.rect);
                        if frequency_response.changed() || gain_response.changed() {
                            match self.edit_pod_tone(index, |tone| tone.set_podxt_eq_band(band, frequency, gain)) {
                                Ok(()) => self.pod_message = format!("Applied EQ band {} graph edit. Nothing was sent.", match band { pod_preset::PodxtEqBand::One => 1, pod_preset::PodxtEqBand::Two => 2, pod_preset::PodxtEqBand::Three => 3, pod_preset::PodxtEqBand::Four => 4 }),
                                Err(error) => self.pod_message = error.detail(),
                            }
                        }
                    });
                }
                let eq_reset_target = self.pod_selected.and_then(|index| {
                    self.pod_library
                        .tone(index)
                        .and_then(|tone| tone.podxt_eq_reset_context().ok())
                        .map(|context| (index, context))
                });
                if let Some((index, context)) = eq_reset_target {
                    if let Some(pending) = self.pod_eq_reset_pending.clone() {
                        if pending.document_generation == self.pod_document_generation
                            && pending.index == index
                            && pending.context == context
                        {
                            ui.horizontal(|ui| {
                                ui.label("Four-band EQ reset staged · offline only");
                                if self.pod_button(ui, "pod-eq-reset-apply", "Apply reset")
                                    && self.apply_pod_eq_reset(Some(&pending))
                                {
                                    self.pod_eq_reset_pending = None;
                                }
                                if self.pod_button(ui, "pod-eq-reset-discard", "Discard") {
                                    self.pod_eq_reset_pending = None;
                                    self.pod_message = "Discarded the staged EQ reset. No bytes changed.".into();
                                }
                            });
                        } else {
                            ui.label(format!(
                                "EQ reset staged for tone {}. Select it to apply or discard.",
                                pending.index + 1
                            ));
                        }
                    } else if self.pod_button(
                        ui,
                        "pod-eq-reset-stage",
                        "Stage four-band EQ reset",
                    ) {
                        self.pod_eq_reset_pending = Some(PendingPodEqReset {
                            document_generation: self.pod_document_generation,
                            index,
                            context,
                        });
                        self.pod_message = "Staged the four-band EQ reset. No bytes changed; nothing will be sent.".into();
                    }
                }
                if let Some(pending) = self.pod_eq_reset_pending.as_ref()
                    && self.pod_selected != Some(pending.index)
                {
                    ui.small(format!(
                        "An EQ reset is staged for tone {}. Select that tone to apply or discard it.",
                        pending.index + 1
                    ));
                }
                let stomp_wave = self
                    .pod_selected
                    .and_then(|index| self.pod_library.tone(index))
                    .and_then(|tone| tone.stomp_wave_selection().ok());
                if let Some(current) = stomp_wave {
                    let previous = match current {
                        pod_preset::StompWaveValue::Known(choice) => Some(choice),
                        pod_preset::StompWaveValue::Unknown { .. } => None,
                    };
                    let display = match current {
                        pod_preset::StompWaveValue::Known(choice) => pod_preset::StompWaveDisplay::Unique(choice),
                        pod_preset::StompWaveValue::Unknown { raw_bits } => pod_preset::StompWaveSelection::display_for_bits(raw_bits),
                    };
                    let mut selected = None;
                    let mut selected_input = None;
                    let selected_text = match current {
                        pod_preset::StompWaveValue::Known(choice) => choice.label().to_owned(),
                        pod_preset::StompWaveValue::Unknown { raw_bits } => {
                            let prefix = if display == pod_preset::StompWaveDisplay::Ambiguous { "Ambiguous SYNWAVE" } else { "Unknown float" };
                            format!("{prefix} 0x{raw_bits:08x}")
                        }
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Stomp Wave");
                        if matches!(current, pod_preset::StompWaveValue::Unknown { .. }) {
                            ui.small(selected_text);
                        }
                        for choice in pod_preset::StompWaveSelection::ALL {
                            let _response = ui.selectable_label(display == pod_preset::StompWaveDisplay::Unique(choice), choice.label());
                            if let Some(input) = diagnostics::click_input(&_response) {
                                selected = Some(choice);
                                selected_input = Some(input);
                            }
                            #[cfg(test)]
                            self.pod_stomp_wave_choices.insert(choice, _response.rect);
                        }
                    });
                    if let (Some(index), Some(choice)) = (self.pod_selected, selected)
                        && Some(choice) != previous
                    {
                        let result = self.edit_pod_tone(index, |tone| {
                            tone.set_stomp_wave_selection(choice)
                        });
                        use variax_workbench::session_log::{Disposition, PodxtEditValue};
                        diagnostics::operation(ui.ctx()).podxt_file_control(
                            diagnostics::PodxtFileControl::StompWave,
                            diagnostics::PodxtGesture::Choice(selected_input.unwrap_or(diagnostics::PodxtInput::Other)),
                            previous.map(|value| PodxtEditValue::Float32(f32::from_bits(value.float_bits()))),
                            PodxtEditValue::Float32(f32::from_bits(choice.float_bits())),
                            if result.is_ok() { Disposition::Applied } else { Disposition::Failed },
                        );
                        match result {
                            Ok(()) => {
                                self.pod_message = format!(
                                    "Applied Stomp Wave {} selection. Nothing was sent.",
                                    choice.label()
                                )
                            }
                            Err(error) => self.pod_message = error.detail(),
                        }
                    }
                }
                let harmony1 = self.pod_selected.and_then(|index| self.pod_library.tone(index))
                    .and_then(|tone| tone.stomp_harmony_1m335_selection().ok());
                if let Some(current) = harmony1 {
                    let display = match current { pod_preset::StompHarmonyValue::Known(choice) => pod_preset::StompHarmonyDisplay::Unique(choice), pod_preset::StompHarmonyValue::Unknown { raw_bits } => pod_preset::StompHarmony1M335Selection::display_for_bits(raw_bits) };
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Stomp Harmony (-1/Maj3/5)");
                        match current { pod_preset::StompHarmonyValue::Known(choice) => { ui.small(choice.label()); }, pod_preset::StompHarmonyValue::Unknown { raw_bits } => { let prefix = if display == pod_preset::StompHarmonyDisplay::Ambiguous { "Ambiguous harmony" } else { "Unknown float" }; ui.small(format!("{prefix} 0x{raw_bits:08x}")); } }
                        for choice in pod_preset::StompHarmony1M335Selection::ALL {
                            let previous = match self.pod_harmony_pending { Some((index, pod_preset::StompHarmonyControl::Harmony1M335, PendingStompHarmony::Harmony1M335(choice))) if Some(index) == self.pod_selected => Some(choice), _ => match current { pod_preset::StompHarmonyValue::Known(choice) => Some(choice), _ => None } };
                            let shown = previous.map(pod_preset::StompHarmonyDisplay::Unique).unwrap_or(display);
                            let _response = ui.selectable_label(shown == pod_preset::StompHarmonyDisplay::Unique(choice), choice.label());
                            #[cfg(test)] self.pod_harmony1_choices.insert(choice, _response.rect);
                            if let Some(input) = diagnostics::click_input(&_response) && Some(choice) != previous && let Some(index) = self.pod_selected {
                                self.pod_harmony_pending = Some((index, pod_preset::StompHarmonyControl::Harmony1M335, PendingStompHarmony::Harmony1M335(choice)));
                                use variax_workbench::session_log::{Disposition, PodxtEditScope, PodxtEditValue};
                                diagnostics::operation(ui.ctx()).podxt_extended_control(diagnostics::PodxtFileControl::StompHarmony1M335, PodxtEditScope::File, diagnostics::PodxtGesture::Choice(input), previous.map(|value| PodxtEditValue::Float32(f32::from_bits(value.float_bits()))), PodxtEditValue::Float32(f32::from_bits(choice.float_bits())), Disposition::Accepted);
                            }
                        }
                    });
                    if let Some((index, pod_preset::StompHarmonyControl::Harmony1M335, PendingStompHarmony::Harmony1M335(choice))) = self.pod_harmony_pending.filter(|(index, _, _)| Some(*index) == self.pod_selected) {
                        ui.label(format!("Pending {} (not applied)", choice.label()));
                        let apply = self.pod_button_response(ui, "pod-harmony1-apply", "Apply Harmony 1", true);
                        if let Some(input) = diagnostics::click_input(&apply) {
                            let result = self.apply_pod_stomp_harmony(index, pod_preset::StompHarmonySelection::Harmony1M335(choice));
                            use variax_workbench::session_log::{Disposition, PodxtEditValue};
                            let old = match current { pod_preset::StompHarmonyValue::Known(value) => Some(PodxtEditValue::Float32(f32::from_bits(value.float_bits()))), _ => None };
                            diagnostics::operation(ui.ctx()).podxt_file_control(diagnostics::PodxtFileControl::StompHarmony1M335, diagnostics::PodxtGesture::Choice(input), old, PodxtEditValue::Float32(f32::from_bits(choice.float_bits())), if result.is_err() { Disposition::Failed } else if matches!(current, pod_preset::StompHarmonyValue::Known(value) if value == choice) { Disposition::NoOp } else { Disposition::Applied });
                            match result {
                                Ok(()) => { self.pod_harmony_pending = None; self.pod_message = format!("Applied Stomp HARMONY_1M335 {}. Nothing was sent.", choice.label()); }
                                Err(error) => self.pod_message = error.detail(),
                            }
                        }
                    }
                }
                let harmony2 = self.pod_selected.and_then(|index| self.pod_library.tone(index))
                    .and_then(|tone| tone.stomp_harmony_1457_selection().ok());
                if let Some(current) = harmony2 {
                    let display = match current { pod_preset::StompHarmonyValue::Known(choice) => pod_preset::StompHarmonyDisplay::Unique(choice), pod_preset::StompHarmonyValue::Unknown { raw_bits } => pod_preset::StompHarmony1457Selection::display_for_bits(raw_bits) };
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Stomp Harmony (-1/2/4/7)");
                        match current { pod_preset::StompHarmonyValue::Known(choice) => { ui.small(choice.label()); }, pod_preset::StompHarmonyValue::Unknown { raw_bits } => { let prefix = if display == pod_preset::StompHarmonyDisplay::Ambiguous { "Ambiguous harmony" } else { "Unknown float" }; ui.small(format!("{prefix} 0x{raw_bits:08x}")); } }
                        for choice in pod_preset::StompHarmony1457Selection::ALL {
                            let previous = match self.pod_harmony_pending { Some((index, pod_preset::StompHarmonyControl::Harmony1457, PendingStompHarmony::Harmony1457(choice))) if Some(index) == self.pod_selected => Some(choice), _ => match current { pod_preset::StompHarmonyValue::Known(choice) => Some(choice), _ => None } };
                            let shown = previous.map(pod_preset::StompHarmonyDisplay::Unique).unwrap_or(display);
                            let _response = ui.selectable_label(shown == pod_preset::StompHarmonyDisplay::Unique(choice), choice.label());
                            #[cfg(test)] self.pod_harmony2_choices.insert(choice, _response.rect);
                            if let Some(input) = diagnostics::click_input(&_response) && Some(choice) != previous && let Some(index) = self.pod_selected {
                                self.pod_harmony_pending = Some((index, pod_preset::StompHarmonyControl::Harmony1457, PendingStompHarmony::Harmony1457(choice)));
                                use variax_workbench::session_log::{Disposition, PodxtEditScope, PodxtEditValue};
                                diagnostics::operation(ui.ctx()).podxt_extended_control(diagnostics::PodxtFileControl::StompHarmony1457, PodxtEditScope::File, diagnostics::PodxtGesture::Choice(input), previous.map(|value| PodxtEditValue::Float32(f32::from_bits(value.float_bits()))), PodxtEditValue::Float32(f32::from_bits(choice.float_bits())), Disposition::Accepted);
                            }
                        }
                    });
                    if let Some((index, pod_preset::StompHarmonyControl::Harmony1457, PendingStompHarmony::Harmony1457(choice))) = self.pod_harmony_pending.filter(|(index, _, _)| Some(*index) == self.pod_selected) {
                        ui.label(format!("Pending {} (not applied)", choice.label()));
                        let apply = self.pod_button_response(ui, "pod-harmony2-apply", "Apply Harmony 2", true);
                        if let Some(input) = diagnostics::click_input(&apply) {
                            let result = self.apply_pod_stomp_harmony(index, pod_preset::StompHarmonySelection::Harmony1457(choice));
                            use variax_workbench::session_log::{Disposition, PodxtEditValue};
                            let old = match current { pod_preset::StompHarmonyValue::Known(value) => Some(PodxtEditValue::Float32(f32::from_bits(value.float_bits()))), _ => None };
                            diagnostics::operation(ui.ctx()).podxt_file_control(diagnostics::PodxtFileControl::StompHarmony1457, diagnostics::PodxtGesture::Choice(input), old, PodxtEditValue::Float32(f32::from_bits(choice.float_bits())), if result.is_err() { Disposition::Failed } else if matches!(current, pod_preset::StompHarmonyValue::Known(value) if value == choice) { Disposition::NoOp } else { Disposition::Applied });
                            match result {
                                Ok(()) => { self.pod_harmony_pending = None; self.pod_message = format!("Applied Stomp HARMONY_1457 {}. Nothing was sent.", choice.label()); }
                                Err(error) => self.pod_message = error.detail(),
                            }
                        }
                    }
                }
                let mod_controls = self
                    .pod_selected
                    .and_then(|index| self.pod_library.tone(index))
                    .map(|tone| {
                        pod_preset::ModControl::ALL
                            .into_iter()
                            .filter_map(|control| {
                                tone.mod_control_fraction(control)
                                    .ok()
                                    .map(|value| (control, value))
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if !mod_controls.is_empty() {
                    ui.small(pod_preset::MOD_CONTROL_SCALE_LABEL);
                }
                for (control, mut value) in mod_controls {
                    ui.horizontal(|ui| {
                        ui.label(format!("Mod {}", control.label()));
                        let response = ui
                            .add(egui::Slider::new(&mut value, 0.0..=1.0).show_value(true))
                            .on_hover_text(pod_preset::MOD_CONTROL_SCALE_LABEL);
                        #[cfg(test)]
                        {
                            self.pod_mod_sliders.insert(control, response.rect);
                        }
                        if response.changed()
                            && let Some(index) = self.pod_selected
                        {
                            match self.edit_pod_tone(index, |tone| {
                                tone.set_mod_control_fraction(control, value)
                            }) {
                                Ok(()) => {
                                    self.pod_message = format!(
                                        "Applied Mod {} host-scale value {value}. Nothing was sent.",
                                        control.label()
                                    )
                                }
                                Err(error) => self.pod_message = error.detail(),
                            }
                        }
                    });
                }
                let reverb_controls = self
                    .pod_selected
                    .and_then(|index| self.pod_library.tone(index))
                    .map(|tone| {
                        pod_preset::ReverbControl::ALL
                            .into_iter()
                            .filter_map(|control| {
                                tone.reverb_control_fraction(control)
                                    .ok()
                                    .map(|value| (control, value))
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if !reverb_controls.is_empty() {
                    ui.small(pod_preset::REVERB_CONTROL_SCALE_LABEL);
                }
                for (control, mut value) in reverb_controls {
                    ui.horizontal(|ui| {
                        ui.label(format!("Reverb {}", control.label()));
                        let response = ui
                            .add(egui::Slider::new(&mut value, 0.0..=1.0).show_value(true))
                            .on_hover_text(pod_preset::REVERB_CONTROL_SCALE_LABEL);
                        #[cfg(test)]
                        {
                            self.pod_reverb_sliders.insert(control, response.rect);
                        }
                        if response.changed()
                            && let Some(index) = self.pod_selected
                        {
                            match self.edit_pod_tone(index, |tone| {
                                tone.set_reverb_control_fraction(control, value)
                            }) {
                                Ok(()) => {
                                    self.pod_message = format!(
                                        "Applied Reverb {} host-scale value {value}. Nothing was sent.",
                                        control.label()
                                    )
                                }
                                Err(error) => self.pod_message = error.detail(),
                            }
                        }
                    });
                }
                let delay_controls = self
                    .pod_selected
                    .and_then(|index| self.pod_library.tone(index))
                    .map(|tone| {
                        pod_preset::DelayControl::ALL
                            .into_iter()
                            .filter_map(|control| {
                                tone.delay_control_fraction(control)
                                    .ok()
                                    .map(|value| (control, value))
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if !delay_controls.is_empty() {
                    ui.small(pod_preset::DELAY_CONTROL_SCALE_LABEL);
                }
                for (control, mut value) in delay_controls {
                    ui.horizontal(|ui| {
                        ui.label(format!("Delay {}", control.label()));
                        let response = ui
                            .add(egui::Slider::new(&mut value, 0.0..=1.0).show_value(true))
                            .on_hover_text(pod_preset::DELAY_CONTROL_SCALE_LABEL);
                        #[cfg(test)]
                        {
                            self.pod_delay_sliders.insert(control, response.rect);
                        }
                        if response.changed()
                            && let Some(index) = self.pod_selected
                        {
                            match self.edit_pod_tone(index, |tone| {
                                tone.set_delay_control_fraction(control, value)
                            }) {
                                Ok(()) => {
                                    self.pod_message = format!(
                                        "Applied Delay {} host-scale value {value}. Nothing was sent.",
                                        control.label()
                                    )
                                }
                                Err(error) => self.pod_message = error.detail(),
                            }
                        }
                    });
                }
                let delay_note_state = self.pod_selected.and_then(|index| {
                    self.pod_library.tone(index).map(|tone| {
                        (index, tone.delay_note_value(), tone.delay_time_ms())
                    })
                });
                let delay_model_state = self.pod_selected.and_then(|index| {
                    let tone = self.pod_library.tone(index)?;
                    (tone.container() == pod_preset::ContainerKind::L6pa)
                        .then(|| (index, tone.editable_delay_model_id()))
                });
                let stomp_model_state = self.pod_selected.and_then(|index| {
                    self.pod_library.tone(index).and_then(|tone| {
                        (tone.container() == pod_preset::ContainerKind::L6pa).then(|| {
                            let matches: Vec<_> = tone.models().iter()
                                .filter(|model| model.slot == pod_preset::STOMP_SLOT)
                                .map(|model| model.model_id)
                                .collect();
                            (index, matches.first().copied(), matches.len())
                        })
                    })
                });
                if let Some((index, current, slot_count)) = stomp_model_state {
                    let mut selected = self.pod_stomp_model_pending
                        .filter(|(pending_index, _)| *pending_index == index)
                        .map(|(_, choice)| Some(choice))
                        .or_else(|| current.and_then(pod_preset::PodStompModelChoice::from_model_id).map(Some))
                        .unwrap_or(None);
                    let selected_text = selected
                        .map(pod_preset::PodStompModelChoice::numeric_label)
                        .unwrap_or_else(|| current.map_or_else(|| "Select model".into(), |id| format!("{id:08x} (current only)")));
                    ui.separator();
                    let current_text = current.map_or_else(|| "unavailable".into(), |id| {
                        if pod_preset::STOMP_CONTROL_MODEL_IDS.contains(&id) {
                            format!("{id:08x}{}", if pod_preset::PodStompModelChoice::from_model_id(id).is_some() { "" } else { " (Pack 4 gated; preserved)" })
                        } else { format!("{id:08x} (unknown; preserved)" ) }
                    });
                    ui.label(format!("Stomp model ID (offline; parameters retained, no reset) · current {current_text}"));
                    if slot_count == 1 {
                        let mut changed = None;
                        let combo = egui::ComboBox::from_id_salt("pod-stomp-model-choice")
                            .selected_text(selected_text)
                            .show_ui(ui, |ui| {
                                for id in pod_preset::PodStompModelChoice::MODEL_IDS {
                                    let choice = pod_preset::PodStompModelChoice::from_model_id(id)
                                        .expect("listed Stomp model id is admitted");
                                    let response = ui.selectable_value(&mut selected, Some(choice), format!("{id:08x}"));
                                    #[cfg(test)] self.pod_stomp_model_options.insert(id, response.rect);
                                    if response.changed() { changed = Some(choice); }
                                }
                            });
                        #[cfg(test)] { self.pod_stomp_model_combo = Some(combo.response.rect); }
                        #[cfg(not(test))] let _ = combo;
                        if let Some(choice) = changed { self.pod_stomp_model_pending = Some((index, choice)); }
                        if let Some((pending_index, choice)) = self.pod_stomp_model_pending.filter(|(pending_index, _)| *pending_index == index) {
                            ui.horizontal(|ui| {
                                ui.label(format!("Pending {} (not applied)", choice.numeric_label()));
                                let apply = ui.button("Apply Stomp model");
                                #[cfg(test)] self.pod_buttons.insert("pod-stomp-model-apply", apply.rect);
                                if apply.clicked() {
                                    match self.apply_pod_stomp_model_choice(pending_index, choice) {
                                        Ok(changed) => {
                                            if changed { self.pod_stomp_model_pending = None; }
                                            self.pod_message = if changed { "Applied the Stomp model ID offline; stored parameters were retained. Nothing was sent.".into() } else { "The Stomp model ID already matched; no bytes or staging changed.".into() };
                                        }
                                        Err(error) => self.pod_message = error.detail(),
                                    }
                                }
                                let discard = ui.button("Discard");
                                #[cfg(test)] self.pod_buttons.insert("pod-stomp-model-discard", discard.rect);
                                if discard.clicked() { self.pod_stomp_model_pending = None; }
                            });
                        }
                    } else {
                        ui.small("Stomp model selection requires exactly one existing Stomp slot; no slot will be created.");
                    }
                }
                if let Some((index, Ok(current))) = delay_model_state {
                    let mut selected = self.pod_delay_model_pending
                        .filter(|(i, _)| *i == index)
                        .map(|(_, choice)| choice)
                        .or_else(|| pod_preset::PodDelayModelChoice::from_model_id(current));
                    let selected_text = selected
                        .map(pod_preset::PodDelayModelChoice::numeric_label)
                        .unwrap_or_else(|| format!("{current:08x} (outside choices)"));
                    ui.separator();
                    ui.label(format!("Delay model ID (offline; stored parameters are retained, no reset) · current {current:08x}"));
                    let mut changed = None;
                    let _combo = egui::ComboBox::from_id_salt("pod-delay-model-choice")
                        .selected_text(selected_text)
                        .show_ui(ui, |ui| {
                            for id in pod_preset::PodDelayModelChoice::MODEL_IDS {
                                let choice = pod_preset::PodDelayModelChoice::from_model_id(id)
                                    .expect("listed Delay model id is admitted");
                                let response = ui.selectable_value(&mut selected, Some(choice), format!("{id:08x}"));
                                #[cfg(test)] { self.pod_delay_model_options.insert(id, response.rect); }
                                if response.changed() { changed = Some(choice); }
                            }
                        });
                    #[cfg(test)] { self.pod_delay_model_combo = Some(_combo.response.rect); }
                    if let Some(choice) = changed { self.pod_delay_model_pending = Some((index, choice)); }
                    if let Some((pending_index, choice)) = self.pod_delay_model_pending.filter(|(i, _)| *i == index) {
                        ui.horizontal(|ui| {
                            ui.label(format!("Pending {} (parameters retained)", choice.numeric_label()));
                            let response = ui.button("Apply Delay model");
                            #[cfg(test)] { self.pod_buttons.insert("pod-delay-model-apply", response.rect); }
                            if response.clicked() {
                                match self.apply_pod_delay_model_choice(pending_index, choice) {
                                    Ok(()) => { self.pod_delay_model_pending = None; self.pod_message = "Applied the Delay model ID offline; stored parameters were retained. Nothing was sent.".into(); }
                                    Err(error) => self.pod_message = error.detail(),
                                }
                            }
                            let discard = ui.button("Discard");
                            #[cfg(test)] { self.pod_buttons.insert("pod-delay-model-discard", discard.rect); }
                            if discard.clicked() { self.pod_delay_model_pending = None; }
                        });
                    }
                } else if let Some((_, Err(error))) = delay_model_state {
                    ui.separator();
                    ui.label(format!("Delay model unavailable. {}", error.detail()));
                }
                if let Some((index, note_result, time_result)) = delay_note_state {
                    ui.separator();
                    ui.label("Delay NOTE / TIME");
                    match note_result {
                        Ok(value) => {
                            let selected_current = match value {
                                pod_preset::DelayNoteValue::Known(choice) => Some(choice),
                                pod_preset::DelayNoteValue::Unknown { .. } => None,
                            };
                            let selected_pending = match self.pod_delay_pending {
                                Some((pending_index, PendingDelayEdit::Note(choice))) if pending_index == index => Some(choice),
                                _ => selected_current,
                            };
                            let selected_label = match value {
                                pod_preset::DelayNoteValue::Known(choice) => choice.label().to_owned(),
                                pod_preset::DelayNoteValue::Unknown { raw_bits } => format!("Unknown NOTE {raw_bits}"),
                            };
                            ui.label(format!("Stored: {selected_label}"));
                            let mut selected = selected_pending;
                            let mut changed = None;
                            ui.horizontal_wrapped(|ui| {
                                for choice in pod_preset::DelayNoteChoice::ALL {
                                    let response = ui.selectable_value(&mut selected, Some(choice), choice.label());
                                    #[cfg(test)]
                                    self.pod_delay_note_options.insert(choice, response.rect);
                                    if response.clicked() { changed = Some(choice); }
                                }
                            });
                            if let Some(choice) = changed {
                                self.pod_delay_pending = Some((index, PendingDelayEdit::Note(choice)));
                            }
                        }
                        Err(error) => { ui.small(format!("Delay NOTE unavailable: {}", error.detail())); }
                    }
                    match time_result {
                        Ok(current_ms) => {
                            let pending_ms = match self.pod_delay_pending {
                                Some((pending_index, PendingDelayEdit::TimeMs(value))) if pending_index == index => value,
                                _ => current_ms,
                            };
                            let mut value = pending_ms;
                            ui.horizontal(|ui| {
                                ui.label("TIME (ms)");
                                let response = ui.add(egui::Slider::new(&mut value, 20.0..=2000.0).show_value(true));
                                #[cfg(test)] { self.pod_delay_time_slider = Some(response.rect); }
                                if response.changed() {
                                    self.pod_delay_pending = Some((index, PendingDelayEdit::TimeMs(value)));
                                }
                            });
                        }
                        Err(error) => { ui.small(format!("Delay TIME unavailable: {}", error.detail())); }
                    }
                    if let Some((pending_index, edit)) = self.pod_delay_pending.filter(|(pending_index, _)| *pending_index == index) {
                        let (label, button) = match edit {
                            PendingDelayEdit::Note(choice) => (format!("{} (not applied)", choice.label()), "Apply Delay NOTE"),
                            PendingDelayEdit::TimeMs(value) => (format!("{value:.3} ms (not applied)"), "Apply Delay TIME"),
                        };
                        ui.horizontal(|ui| {
                            ui.label(format!("Pending {label}"));
                            let response = ui.button(button);
                            #[cfg(test)] { self.pod_buttons.insert("pod-delay-apply", response.rect); }
                            if response.clicked() {
                                match self.apply_pod_delay_edit(pending_index, edit) {
                                    Ok(()) => {
                                        #[cfg(test)]
                                        {
                                            self.pod_delay_pending = None;
                                        }
                                        self.pod_message = "Applied the staged Delay NOTE/TIME edit offline. Nothing was sent.".into();
                                    }
                                    Err(error) => self.pod_message = error.detail(),
                                }
                            }
                            let discard = ui.button("Discard");
                            #[cfg(test)]
                            self.pod_buttons
                                .insert("pod-delay-discard", discard.rect);
                            if discard.clicked() { self.pod_delay_pending = None; }
                        });
                    }
                }
                let mod_model_state = self.pod_selected.and_then(|index| {
                    let tone = self.pod_library.tone(index)?;
                    (tone.container() == pod_preset::ContainerKind::L6pa)
                        .then(|| (index, tone.editable_mod_model_id()))
                });
                if let Some((index, Ok(current))) = mod_model_state {
                    let mut selected = self
                        .pod_mod_model_pending
                        .filter(|(pending_index, _)| *pending_index == index)
                        .map(|(_, choice)| choice)
                        .or_else(|| pod_preset::PodModModelChoice::from_model_id(current));
                    let selected_text = selected
                        .map(pod_preset::PodModModelChoice::numeric_label)
                        .unwrap_or_else(|| format!("{current:08x} (outside choices)"));
                    ui.separator();
                    ui.label(format!(
                        "Mod model ID (offline; parameters retained, no reset) · current {current:08x}"
                    ));
                    let mut changed = None;
                    let combo = egui::ComboBox::from_id_salt("pod-mod-model-choice")
                        .selected_text(selected_text)
                        .show_ui(ui, |ui| {
                            for id in pod_preset::PodModModelChoice::MODEL_IDS {
                                let choice = pod_preset::PodModModelChoice::from_model_id(id)
                                    .expect("listed Mod model id is admitted");
                                let response = ui.selectable_value(
                                    &mut selected,
                                    Some(choice),
                                    format!("{id:08x}"),
                                );
                                #[cfg(test)]
                                self.pod_mod_model_options.insert(id, response.rect);
                                if response.changed() {
                                    changed = Some(choice);
                                }
                            }
                        });
                    #[cfg(test)]
                    {
                        self.pod_mod_model_combo = Some(combo.response.rect);
                    }
                    #[cfg(not(test))]
                    let _ = combo;
                    if let Some(choice) = changed {
                        self.pod_mod_model_pending = Some((index, choice));
                    }
                    if let Some((pending_index, choice)) = self
                        .pod_mod_model_pending
                        .filter(|(pending_index, _)| *pending_index == index)
                    {
                        ui.horizontal(|ui| {
                            ui.label(format!(
                                "Pending {} (parameters retained)",
                                choice.numeric_label()
                            ));
                            let apply = ui.button("Apply Mod model");
                            #[cfg(test)]
                            self.pod_buttons.insert("pod-mod-model-apply", apply.rect);
                            if apply.clicked() {
                                match self.apply_pod_mod_model_choice(pending_index, choice) {
                                    Ok(()) => {
                                        #[cfg(test)]
                                        {
                                            self.pod_mod_model_pending = None;
                                        }
                                        self.pod_message = "Applied the Mod model ID offline; stored parameters were retained. Nothing was sent.".into();
                                    }
                                    Err(error) => self.pod_message = error.detail(),
                                }
                            }
                            let discard = ui.button("Discard");
                            #[cfg(test)]
                            self.pod_buttons.insert("pod-mod-model-discard", discard.rect);
                            if discard.clicked() {
                                #[cfg(test)]
                                {
                                    self.pod_mod_model_pending = None;
                                }
                            }
                        });
                    }
                } else if let Some((_, Err(error))) = mod_model_state {
                    ui.separator();
                    ui.label(format!("Mod model unavailable. {}", error.detail()));
                }
                let mod_state = self.pod_selected.and_then(|index| {
                    self.pod_library.tone(index).map(|tone| {
                        (index, tone.mod_note_value(), tone.mod_speed_hz())
                    })
                });
                if let Some((index, note_result, speed_result)) = mod_state {
                    ui.separator();
                    ui.label("Mod NOTE / SPEED");
                    match note_result {
                        Ok(value) => {
                            let current = match value {
                                pod_preset::ModNoteValue::Known(choice) => Some(choice),
                                pod_preset::ModNoteValue::Unknown { .. } => None,
                            };
                            let pending = match self.pod_mod_pending {
                                Some((pending_index, PendingModEdit::Note(choice))) if pending_index == index => Some(choice),
                                _ => current,
                            };
                            let label = match value {
                                pod_preset::ModNoteValue::Known(choice) => choice.label().to_owned(),
                                pod_preset::ModNoteValue::Unknown { raw_bits } => format!("Unknown NOTE {raw_bits}"),
                            };
                            ui.label(format!("Stored: {label}"));
                            let mut selected = pending;
                            let mut changed = None;
                            ui.horizontal_wrapped(|ui| {
                                for choice in pod_preset::DelayNoteChoice::ALL {
                                    let response = ui.selectable_value(&mut selected, Some(choice), choice.label());
                                    #[cfg(test)]
                                    self.pod_mod_note_options.insert(choice, response.rect);
                                    if response.clicked() { changed = Some(choice); }
                                }
                            });
                            if let Some(choice) = changed {
                                self.pod_mod_pending = Some((index, PendingModEdit::Note(choice)));
                            }
                        }
                        Err(error) => { ui.small(format!("Mod NOTE unavailable: {}", error.detail())); }
                    }
                    match speed_result {
                        Ok(current_hz) => {
                            let pending_hz = match self.pod_mod_pending {
                                Some((pending_index, PendingModEdit::SpeedHz(value))) if pending_index == index => value,
                                _ => current_hz,
                            };
                            let mut value = pending_hz;
                            ui.horizontal(|ui| {
                                ui.label("SPEED (Hz)");
                                let response = ui.add(egui::Slider::new(&mut value, 0.1..=15.0).show_value(true));
                                #[cfg(test)] { self.pod_mod_speed_slider = Some(response.rect); }
                                if response.changed() {
                                    self.pod_mod_pending = Some((index, PendingModEdit::SpeedHz(value)));
                                }
                            });
                        }
                        Err(error) => { ui.small(format!("Mod SPEED unavailable: {}", error.detail())); }
                    }
                    if let Some((pending_index, edit)) = self.pod_mod_pending.filter(|(pending_index, _)| *pending_index == index) {
                        let (label, button) = match edit {
                            PendingModEdit::Note(choice) => (format!("{} (not applied)", choice.label()), "Apply Mod NOTE"),
                            PendingModEdit::SpeedHz(value) => (format!("{value:.3} Hz (not applied)"), "Apply Mod SPEED"),
                        };
                        ui.horizontal(|ui| {
                            ui.label(format!("Pending {label}"));
                            let apply = ui.button(button);
                            #[cfg(test)]
                            self.pod_buttons.insert("pod-mod-apply", apply.rect);
                            if apply.clicked() {
                                match self.apply_pod_mod_edit(pending_index, edit) {
                                    Ok(()) => {
                                        #[cfg(test)]
                                        {
                                            self.pod_mod_pending = None;
                                        }
                                        self.pod_message = "Applied the staged Mod NOTE/SPEED edit offline. Nothing was sent.".into();
                                    }
                                    Err(error) => self.pod_message = error.detail(),
                                }
                            }
                            let discard = ui.button("Discard");
                            #[cfg(test)]
                            self.pod_buttons.insert("pod-mod-discard", discard.rect);
                            if discard.clicked() { self.pod_mod_pending = None; }
                        });
                    }
                }
                let delay_heads = self
                    .pod_selected
                    .and_then(|index| self.pod_library.tone(index))
                    .and_then(|tone| tone.delay_heads_selection().ok());
                if let Some(current) = delay_heads {
                    let previous = match current {
                        pod_preset::DelayAssociationValue::Known(choice) => Some(choice),
                        pod_preset::DelayAssociationValue::Unknown { .. } => None,
                    };
                    let display = match current {
                        pod_preset::DelayAssociationValue::Known(choice) => pod_preset::DelayHeadsDisplay::Unique(choice),
                        pod_preset::DelayAssociationValue::Unknown { raw_bits } =>
                            pod_preset::DelayHeadsSelection::display_for_bits(raw_bits),
                    };
                    let mut selected = None;
                    let mut selected_input = None;
                    let selected_text = match current {
                        pod_preset::DelayAssociationValue::Known(choice) => {
                            choice.label().to_owned()
                        }
                        pod_preset::DelayAssociationValue::Unknown { raw_bits } => {
                            let prefix = if display == pod_preset::DelayHeadsDisplay::Ambiguous { "Ambiguous HEADS" } else { "Unknown float" };
                            format!("{prefix} 0x{raw_bits:08x}")
                        }
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Delay Heads");
                        if matches!(current, pod_preset::DelayAssociationValue::Unknown { .. }) {
                            ui.small(selected_text);
                        }
                        for choice in pod_preset::DelayHeadsSelection::ALL {
                            let _choice_response = ui.selectable_label(display == pod_preset::DelayHeadsDisplay::Unique(choice), choice.label());
                            if let Some(input) = diagnostics::click_input(&_choice_response) {
                                selected = Some(choice);
                                selected_input = Some(input);
                            }
                            #[cfg(test)]
                            self.pod_delay_heads_choices
                                .insert(choice, _choice_response.rect);
                        }
                    });
                    if let (Some(index), Some(choice)) = (self.pod_selected, selected)
                        && Some(choice) != previous
                    {
                        let result = self.edit_pod_tone(index, |tone| {
                            tone.set_delay_heads_selection(choice)
                        });
                        use variax_workbench::session_log::{Disposition, PodxtEditValue};
                        diagnostics::operation(ui.ctx()).podxt_file_control(
                            diagnostics::PodxtFileControl::DelayHeads,
                            diagnostics::PodxtGesture::Choice(selected_input.unwrap_or(diagnostics::PodxtInput::Other)),
                            previous.map(|value| PodxtEditValue::Float32(f32::from_bits(value.float_bits()))),
                            PodxtEditValue::Float32(f32::from_bits(choice.float_bits())),
                            if result.is_ok() { Disposition::Applied } else { Disposition::Failed },
                        );
                        match result {
                            Ok(()) => {
                                self.pod_message = format!(
                                    "Applied Delay Heads {} selection. Nothing was sent.",
                                    choice.label()
                                )
                            }
                            Err(error) => self.pod_message = error.detail(),
                        }
                    }
                }
                let delay_bits = self
                    .pod_selected
                    .and_then(|index| self.pod_library.tone(index))
                    .and_then(|tone| tone.delay_bits_selection().ok());
                if let Some(current) = delay_bits {
                    let previous = match current {
                        pod_preset::DelayAssociationValue::Known(choice) => Some(choice),
                        pod_preset::DelayAssociationValue::Unknown { .. } => None,
                    };
                    let display = match current {
                        pod_preset::DelayAssociationValue::Known(choice) => pod_preset::DelayBitsDisplay::Unique(choice),
                        pod_preset::DelayAssociationValue::Unknown { raw_bits } => pod_preset::DelayBitsSelection::display_for_bits(raw_bits),
                    };
                    let mut selected = None;
                    let mut selected_input = None;
                    let selected_text = match current {
                        pod_preset::DelayAssociationValue::Known(choice) => {
                            choice.label().to_owned()
                        }
                        pod_preset::DelayAssociationValue::Unknown { raw_bits } => {
                            let prefix = if display == pod_preset::DelayBitsDisplay::Ambiguous { "Ambiguous BITS" } else { "Unknown float" };
                            format!("{prefix} 0x{raw_bits:08x}")
                        }
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Delay Bits");
                        if matches!(current, pod_preset::DelayAssociationValue::Unknown { .. }) {
                            ui.small(selected_text);
                        }
                        for choice in pod_preset::DelayBitsSelection::ALL {
                            let _choice_response = ui.selectable_label(display == pod_preset::DelayBitsDisplay::Unique(choice), choice.label());
                            if let Some(input) = diagnostics::click_input(&_choice_response) {
                                selected = Some(choice);
                                selected_input = Some(input);
                            }
                            #[cfg(test)]
                            self.pod_delay_bits_choices.insert(choice, _choice_response.rect);
                        }
                    });
                    if let (Some(index), Some(choice)) = (self.pod_selected, selected)
                        && Some(choice) != previous
                    {
                        let result = self.edit_pod_tone(index, |tone| {
                            tone.set_delay_bits_selection(choice)
                        });
                        use variax_workbench::session_log::{Disposition, PodxtEditValue};
                        diagnostics::operation(ui.ctx()).podxt_file_control(
                            diagnostics::PodxtFileControl::DelayBits,
                            diagnostics::PodxtGesture::Choice(selected_input.unwrap_or(diagnostics::PodxtInput::Other)),
                            previous.map(|value| PodxtEditValue::Float32(f32::from_bits(value.float_bits()))),
                            PodxtEditValue::Float32(f32::from_bits(choice.float_bits())),
                            if result.is_ok() { Disposition::Applied } else { Disposition::Failed },
                        );
                        match result {
                            Ok(()) => {
                                self.pod_message = format!(
                                    "Applied Delay Bits {} selection. Nothing was sent.",
                                    choice.label()
                                )
                            }
                            Err(error) => self.pod_message = error.detail(),
                        }
                    }
                }
                let detail = self.pod_selected.and_then(|index| {
                    self.pod_library.tone(index).map(|tone| {
                        format!(
                            "Selected {} version {:08x}. {} slots have no GPXT role. {} parameter records have no known range. {} parameter chunks stay opaque.\n{}",
                            tone.container().tag(),
                            tone.device_version(),
                            tone.undecoded_slots(),
                            tone.recorded_parameter_chunks(),
                            tone.undecoded_parameter_chunks(),
                            tone.control_lines().join("\n"),
                        )
                    })
                });
                if let Some(detail) = detail {
                    ui.label(detail);
                }
        });
    }

    fn pod_bank_count(&self) -> usize {
        if let Some(bundle) = &self.pod_bundle {
            bundle.bank_count()
        } else if !self.pod_library.is_empty() {
            1
        } else {
            0
        }
    }

    fn pod_channel_count(&self, bank: usize) -> usize {
        if let Some(bundle) = &self.pod_bundle {
            bundle.preset_count(bank).unwrap_or(0)
        } else if bank == 0 {
            self.pod_library.len()
        } else {
            0
        }
    }

    fn pod_flat_index(&self, bank: usize, channel: usize) -> Option<usize> {
        if let Some(bundle) = &self.pod_bundle {
            bundle.entry_index(bank, channel)
        } else if bank == 0 && channel < self.pod_library.len() {
            Some(channel)
        } else {
            None
        }
    }

    fn pod_selected_channel(&self) -> Option<usize> {
        let index = self.pod_selected?;
        if let Some(bundle) = &self.pod_bundle {
            bundle.entry_location(index).map(|(_, preset)| preset)
        } else {
            Some(index)
        }
    }

    fn log_discarded_text(
        &mut self,
        ctx: &egui::Context,
        input: diagnostics::PodxtCommandInput,
        discard_metadata: bool,
    ) {
        self.record_discarded_text(&diagnostics::operation(ctx), input, discard_metadata);
    }

    fn record_discarded_text(
        &mut self,
        operation: &variax_workbench::session_log::Operation,
        input: diagnostics::PodxtCommandInput,
        discard_metadata: bool,
    ) {
        let name_changed = self
            .pod_selected
            .and_then(|index| self.pod_library.tone(index))
            .is_some_and(|tone| self.pod_name != tone.name());
        let metadata_changed = discard_metadata && self.parameter_panel.take_dirty_metadata();
        if name_changed || metadata_changed {
            operation.podxt_command(PodxtAction::DiscardTextDraft, input, Disposition::Applied);
        }
    }

    fn select_pod_index(&mut self, index: usize) {
        if self.pod_bundle.is_some()
            && let Err(error) = self.pod_library.prepare_editor_tone(index)
        {
            self.pod_message = error.detail();
            return;
        }
        if self.pod_selected != Some(index) {
            self.pod_cab_pending = None;
            #[cfg(test)]
            {
                self.pod_delay_model_pending = None;
            }
            #[cfg(test)]
            {
                self.pod_mod_model_pending = None;
            }
            #[cfg(test)]
            {
                self.pod_stomp_model_pending = None;
            }
            #[cfg(test)]
            {
                self.pod_reverb_model_pending = None;
            }
            self.pod_amp_model_pending = None;
            #[cfg(test)]
            {
                self.pod_harmony_pending = None;
            }
            #[cfg(test)]
            {
                self.pod_delay_pending = None;
            }
            #[cfg(test)]
            {
                self.pod_mod_pending = None;
            }
        }
        self.pod_selected = Some(index);
        if let Some(tone) = self.pod_library.tone(index) {
            self.pod_name = tone.name().to_owned();
        }
        if let Some((bank, _)) = self
            .pod_bundle
            .as_ref()
            .and_then(|bundle| bundle.entry_location(index))
        {
            self.pod_bank = bank;
        } else {
            self.pod_bank = 0;
        }
    }

    fn show_pod_channel(&mut self, bank: usize, channel: usize) {
        let Some(index) = self.pod_flat_index(bank, channel) else {
            return;
        };
        self.select_pod_index(index);
    }

    fn pod_has_staged_choice(&self) -> bool {
        let staged = self.pod_cab_pending.is_some()
            || self.pod_amp_model_pending.is_some()
            || self.pod_eq_reset_pending.is_some();
        #[cfg(not(test))]
        {
            staged
        }
        #[cfg(test)]
        {
            staged
                || self.pod_delay_model_pending.is_some()
                || self.pod_mod_model_pending.is_some()
                || self.pod_stomp_model_pending.is_some()
                || self.pod_reverb_model_pending.is_some()
                || self.pod_harmony_pending.is_some()
                || self.pod_delay_pending.is_some()
                || self.pod_mod_pending.is_some()
        }
    }

    fn pod_can_revert(&self) -> bool {
        self.pod_dirty() || self.pod_has_staged_choice()
    }

    fn pod_revert_label(&self) -> &'static str {
        if self.pod_bundle.is_some() {
            "Restore imported library…"
        } else {
            "Restore file tone…"
        }
    }

    fn pod_revert_scope(&self) -> String {
        let stored = if self
            .pod_bundle
            .as_ref()
            .is_some_and(pod_preset::PodBundleLibrary::is_dirty)
        {
            let banks = self
                .pod_bundle
                .as_ref()
                .map(pod_preset::PodBundleLibrary::bank_count)
                .unwrap_or(0);
            format!("Restore all {banks} loaded banks to the imported copy.")
        } else if self.pod_library.any_dirty() {
            format!(
                "Restore {} tone(s) to their original file settings.",
                self.pod_library.dirty_count()
            )
        } else {
            "There are no applied file edits to restore.".to_owned()
        };
        let staged = if self.pod_has_staged_choice() {
            " Staged model choices that are not applied yet are dropped."
        } else {
            ""
        };
        format!("{stored}{staged} Save copy… writes a new file and leaves the original untouched.")
    }

    fn clear_pod_stages(&mut self) {
        self.pod_cab_pending = None;
        self.pod_cab_pending_origin = None;
        #[cfg(test)]
        {
            self.pod_delay_model_pending = None;
        }
        #[cfg(test)]
        {
            self.pod_mod_model_pending = None;
        }
        #[cfg(test)]
        {
            self.pod_stomp_model_pending = None;
        }
        #[cfg(test)]
        {
            self.pod_reverb_model_pending = None;
        }
        self.pod_amp_model_pending = None;
        self.pod_eq_reset_pending = None;
        #[cfg(test)]
        {
            self.pod_harmony_pending = None;
        }
        #[cfg(test)]
        {
            self.pod_delay_pending = None;
        }
        #[cfg(test)]
        {
            self.pod_mod_pending = None;
        }
    }

    fn revert_pod_edits(&mut self) -> bool {
        self.pod_revert_confirm = false;
        let staged_amp = self.pod_amp_model_pending;
        if let Err(error) =
            pod_preset::revert_podxt_draft(&mut self.pod_library, self.pod_bundle.as_mut())
        {
            self.pod_message = error.detail();
            return false;
        }
        if self.pod_bundle.is_some()
            && let Some(index) = self.pod_selected
            && let Err(error) = self.pod_library.prepare_editor_tone(index)
        {
            self.pod_message = error.detail();
            return false;
        }
        self.clear_pod_stages();
        self.parameter_panel.clear_history();
        self.refresh_selected_pod_name();
        self.restore_staged_amp_if_origin_matches(staged_amp);
        if self.pod_amp_model_pending.is_some() {
            self.pod_message =
                "Reverted stored edits. The staged Amp choice still matches this tone and was kept."
                    .into();
        } else {
            self.pod_message = "Reverted unsaved PODxt Live edits. Nothing was sent.".into();
        }
        true
    }

    fn pod_block_state_label(&self, block: PodBlock) -> String {
        let Some(index) = self.pod_selected else {
            return format!("{} · no tone", block.label());
        };
        let Some(tone) = self.pod_library.tone(index) else {
            return format!("{} · no tone", block.label());
        };
        match tone.model_enable_state(block.enable()) {
            Ok(pod_preset::ModelEnableState::Canonical(true)) => {
                format!("{} · On", block.label())
            }
            Ok(pod_preset::ModelEnableState::Canonical(false)) => {
                format!("{} · Bypassed", block.label())
            }
            Ok(pod_preset::ModelEnableState::NonCanonical { .. }) => {
                format!("{} · unavailable", block.label())
            }
            Err(_) => format!("{} · no model", block.label()),
        }
    }

    #[cfg(test)]
    fn pod_block_model_line(&self, block: PodBlock) -> String {
        let Some(index) = self.pod_selected else {
            return "Load a tone to see this block.".to_owned();
        };
        let Some(tone) = self.pod_library.tone(index) else {
            return "The selected tone is no longer in the bank.".to_owned();
        };
        let model_id = match block {
            PodBlock::Amp => tone.amp_model_id(),
            PodBlock::Stomp => tone.stomp_model_id(),
            PodBlock::Mod => tone.mod_model_id(),
            PodBlock::Delay => tone.delay_model_id(),
        };
        let Some(model_id) = model_id else {
            return format!(
                "This tone has no {} model record. No model or parameters were added.",
                block.label()
            );
        };
        let pending = match block {
            PodBlock::Amp => self
                .pod_amp_model_pending
                .filter(|(pending_index, _, _)| *pending_index == index)
                .map(|(_, _, choice)| choice.model_id()),
            PodBlock::Stomp => self
                .pod_stomp_model_pending
                .filter(|(pending_index, _)| *pending_index == index)
                .map(|(_, choice)| choice.model_id()),
            PodBlock::Mod => self
                .pod_mod_model_pending
                .filter(|(pending_index, _)| *pending_index == index)
                .map(|(_, choice)| choice.model_id()),
            PodBlock::Delay => self
                .pod_delay_model_pending
                .filter(|(pending_index, _)| *pending_index == index)
                .map(|(_, choice)| choice.model_id()),
        };
        let staged = pending.map_or(String::new(), |id| {
            format!(" Staged model {id:08x} is not applied yet.")
        });
        format!("Model {model_id:08x}.{staged}")
    }

    #[cfg(test)]
    fn pod_block_controls_line(&self, block: PodBlock) -> String {
        let Some(tone) = self
            .pod_selected
            .and_then(|index| self.pod_library.tone(index))
        else {
            return String::new();
        };
        let labels: Vec<&str> = match block {
            PodBlock::Amp => pod_preset::AmpControl::ALL
                .into_iter()
                .filter(|control| tone.amp_control_fraction(*control).is_ok())
                .map(|control| control.label())
                .collect(),
            PodBlock::Stomp => pod_preset::StompControl::ALL
                .into_iter()
                .filter(|control| tone.stomp_control_fraction(*control).is_ok())
                .map(|control| control.label())
                .collect(),
            PodBlock::Mod => pod_preset::ModControl::ALL
                .into_iter()
                .filter(|control| tone.mod_control_fraction(*control).is_ok())
                .map(|control| control.label())
                .collect(),
            PodBlock::Delay => pod_preset::DelayControl::ALL
                .into_iter()
                .filter(|control| tone.delay_control_fraction(*control).is_ok())
                .map(|control| control.label())
                .collect(),
        };
        if labels.is_empty() {
            format!(
                "No supported {} controls are stored in this tone.",
                block.label()
            )
        } else {
            format!("Controls in this tone: {}.", labels.join(", "))
        }
    }

    fn toggle_pod_block_bypass(&mut self) {
        let Some(index) = self.pod_selected else {
            self.pod_message = "Select a channel before changing On or Bypass.".into();
            return;
        };
        let block = self.pod_block;
        let control = block.enable();
        let state = self
            .pod_library
            .tone(index)
            .ok_or_else(|| pod_preset::ToneError::format("POD selection is out of range"))
            .and_then(|tone| tone.model_enable_state(control));
        let Ok(pod_preset::ModelEnableState::Canonical(enabled)) = state else {
            self.pod_message = format!("{} On/Bypass is unavailable for this tone.", block.label());
            return;
        };
        let result = if self.legacy_control_widgets() {
            self.edit_pod_tone(index, |tone| tone.set_model_enabled(control, !enabled))
        } else {
            let key = match block {
                PodBlock::Amp => "AMP_ENABLE",
                PodBlock::Stomp => "STOMP_ENABLE",
                PodBlock::Mod => "MOD_ENABLE",
                PodBlock::Delay => "DELAY_ENABLE",
            };
            self.table_edit(index, |tone| {
                tone.set_table_parameter(key, u32::from(!enabled))?;
                Ok(Default::default())
            })
        };
        match result {
            Ok(()) => {
                self.pod_message = format!(
                    "{} is now {}. The model, its settings, and the other blocks were kept. Nothing was sent.",
                    block.label(),
                    if enabled { "bypassed" } else { "on" }
                );
            }
            Err(error) => self.pod_message = error.detail(),
        }
    }

    fn pod_pedalboard(&mut self, ui: &mut egui::Ui) {
        if let Some(index) = self.pod_selected
            && let Some((bank, _)) = self
                .pod_bundle
                .as_ref()
                .and_then(|bundle| bundle.entry_location(index))
        {
            self.pod_bank = bank;
        }
        let banks = self.pod_bank_count();
        if self.pod_bank >= banks {
            self.pod_bank = banks.saturating_sub(1);
        }
        let bank_name = self
            .pod_bundle
            .as_ref()
            .and_then(|bundle| bundle.bank_name(self.pod_bank))
            .unwrap_or("");
        let bank_label = if banks == 0 {
            "No bank loaded".to_owned()
        } else if self.pod_bundle.is_none() {
            "Current tone".to_owned()
        } else if bank_name.is_empty() {
            format!("Bank {} of {banks}", self.pod_bank + 1)
        } else {
            format!("Bank {} of {banks}: {bank_name}", self.pod_bank + 1)
        };
        ui.horizontal(|ui| {
            if self.pod_button_enabled(ui, "pod-bank-down", "Bank Down", self.pod_bank > 0) {
                let channel = self.pod_selected_channel().unwrap_or(0);
                let count = self.pod_channel_count(self.pod_bank - 1);
                let channel = channel.min(count.saturating_sub(1));
                self.show_pod_channel(self.pod_bank - 1, channel);
            }
            ui.label(bank_label);
            if self.pod_button_enabled(
                ui,
                "pod-bank-up",
                "Bank Up",
                banks > 0 && self.pod_bank + 1 < banks,
            ) {
                let channel = self.pod_selected_channel().unwrap_or(0);
                let count = self.pod_channel_count(self.pod_bank + 1);
                let channel = channel.min(count.saturating_sub(1));
                self.show_pod_channel(self.pod_bank + 1, channel);
            }
        });
        let channels = self.pod_channel_count(self.pod_bank);
        let selected_channel = self.pod_selected_channel();
        ui.horizontal(|ui| {
            for channel in 0..4 {
                let letter = ["A", "B", "C", "D"][channel];
                let available = channel < channels;
                let selected = available && selected_channel == Some(channel);
                let response =
                    ui.add_enabled(available, egui::Button::new(letter).selected(selected));
                #[cfg(test)]
                self.pod_buttons.insert(
                    match channel {
                        0 => "pod-channel-a",
                        1 => "pod-channel-b",
                        2 => "pod-channel-c",
                        _ => "pod-channel-d",
                    },
                    response.rect,
                );
                if response.clicked() {
                    self.show_pod_channel(self.pod_bank, channel);
                }
            }
            if let Some(index) = self.pod_selected
                && let Some(tone) = self.pod_library.tone(index)
            {
                let letter = selected_channel
                    .filter(|channel| *channel < 4)
                    .map(|channel| ["A", "B", "C", "D"][channel])
                    .unwrap_or("—");
                let dirty = if self.pod_library.is_dirty(index) {
                    " · unsaved changes"
                } else {
                    ""
                };
                ui.label(format!("Channel {letter} · {}{dirty}", tone.name()));
            } else {
                ui.label("No channel selected");
            }
        });
        ui.horizontal_wrapped(|ui| {
            for block in PodBlock::ALL {
                let selected = self.pod_block == block;
                let response =
                    ui.add(egui::Button::new(self.pod_block_state_label(block)).selected(selected));
                #[cfg(test)]
                self.pod_buttons.insert(
                    match block {
                        PodBlock::Amp => "pod-block-amp",
                        PodBlock::Stomp => "pod-block-stomp",
                        PodBlock::Mod => "pod-block-mod",
                        PodBlock::Delay => "pod-block-delay",
                    },
                    response.rect,
                );
                if response.clicked() {
                    self.pod_block = block;
                }
            }
            let can_toggle = self.pod_selected.is_some_and(|index| {
                self.pod_library.tone(index).is_some_and(|tone| {
                    matches!(
                        tone.model_enable_state(self.pod_block.enable()),
                        Ok(pod_preset::ModelEnableState::Canonical(_))
                    )
                })
            });
            if self.pod_button_enabled(ui, "pod-block-bypass", "On / Bypass", can_toggle) {
                self.toggle_pod_block_bypass();
            }
        });
        #[cfg(test)]
        if self.legacy_control_widgets() {
            ui.small(self.pod_block_model_line(self.pod_block));
            ui.small(self.pod_block_controls_line(self.pod_block));
        }
        let enable_note =
            self.pod_selected.and_then(|index| {
                self.pod_library.tone(index).and_then(|tone| {
                match tone.model_enable_state(self.pod_block.enable()) {
                    Ok(pod_preset::ModelEnableState::Canonical(_)) => None,
                    Ok(pod_preset::ModelEnableState::NonCanonical {
                        raw: _,
                        source_interpretation,
                    }) => Some(format!(
                        "On/Bypass is unavailable. Stored flag reads as {} and cannot be edited.",
                        if source_interpretation { "on" } else { "bypassed" }
                    )),
                    Err(error) => Some(format!("On/Bypass is unavailable. {}", error.detail())),
                }
            })
            });
        if let Some(note) = enable_note {
            ui.small(note);
        }
        if self.pod_revert_confirm {
            ui.small(self.pod_revert_scope());
            ui.horizontal(|ui| {
                ui.label("Discard those edits?");
                if self.pod_button(ui, "revert-pod-confirm", "Discard those edits") {
                    self.revert_pod_edits();
                }
                if self.pod_button(ui, "revert-pod-cancel", "Cancel") {
                    self.pod_revert_confirm = false;
                }
            });
        }
        ui.horizontal(|ui| {
            #[cfg(feature = "usb")]
            let show_offline_fetch = !self.live.visible();
            #[cfg(not(feature = "usb"))]
            let show_offline_fetch = true;
            if show_offline_fetch {
                let _fetch =
                    self.pod_button_enabled(ui, "fetch-pod", "Fetch from PODxt Live", false);
            }
            let _send_bank = self.pod_button_enabled(ui, "send-bank", "Send current bank", false);
            let _send_all = self.pod_button_enabled(ui, "send-all", "Send all banks", false);
            ui.small(
                "Fetch needs gate G5. Sending a bank needs the reviewed write and store workflow.",
            );
        });
    }

    fn pod_button(&mut self, ui: &mut egui::Ui, id: &'static str, label: &str) -> bool {
        self.pod_button_response(ui, id, label, true).clicked()
    }

    fn pod_button_response(
        &mut self,
        ui: &mut egui::Ui,
        id: &'static str,
        label: &str,
        enabled: bool,
    ) -> egui::Response {
        let response = ui.add_enabled(enabled, egui::Button::new(label));
        #[cfg(test)]
        self.pod_buttons.insert(id, response.rect);
        #[cfg(not(test))]
        let _ = id;
        response
    }

    fn pod_button_enabled(
        &mut self,
        ui: &mut egui::Ui,
        id: &'static str,
        label: &str,
        enabled: bool,
    ) -> bool {
        self.pod_button_response(ui, id, label, enabled).clicked()
    }

    fn model_enable_menu(&mut self, ui: &mut egui::Ui, index: usize) {
        ui.label("Stored model flags only; no bypass, audio, or device effect is claimed.");
        for control in [
            pod_preset::PodModelEnable::Amp,
            pod_preset::PodModelEnable::Eq,
        ] {
            let state = self
                .pod_library
                .tone(index)
                .ok_or_else(|| pod_preset::ToneError::format("POD selection is out of range"))
                .and_then(|tone| tone.model_enable_state(control));
            match state {
                Ok(pod_preset::ModelEnableState::Canonical(mut enabled)) => {
                    let label = format!("{} enabled (stored flag)", control.label());
                    let response = ui.checkbox(&mut enabled, label);
                    #[cfg(test)]
                    self.pod_model_enable_checks.insert(control, response.rect);
                    if response.changed() {
                        match self
                            .edit_pod_tone(index, |tone| tone.set_model_enabled(control, enabled))
                        {
                            Ok(()) => {
                                self.pod_message = format!(
                                    "Applied {} stored enable flag. Nothing was sent.",
                                    control.label()
                                )
                            }
                            Err(error) => self.pod_message = error.detail(),
                        }
                    }
                }
                Ok(pod_preset::ModelEnableState::NonCanonical {
                    raw,
                    source_interpretation,
                }) => {
                    ui.label(format!(
                        "{} edit unavailable: MINF byte 0x{raw:02x} is noncanonical (Line6Edit reads it as {}). Preserved unchanged.",
                        control.label(),
                        if source_interpretation { "enabled" } else { "disabled" }
                    ));
                }
                Err(error) => {
                    ui.label(format!(
                        "{} edit unavailable: {}",
                        control.label(),
                        error.detail()
                    ));
                }
            }
        }
    }

    fn edit_pod_tone(
        &mut self,
        index: usize,
        edit: impl FnOnce(&mut pod_preset::PodTone) -> Result<(), pod_preset::ToneError>,
    ) -> Result<(), pod_preset::ToneError> {
        if let Some(bundle) = &mut self.pod_bundle {
            bundle.edit_entry(index, edit)?;
            let (bank, preset) = bundle
                .entry_location(index)
                .ok_or_else(|| pod_preset::ToneError::format("POD selection is out of range"))?;
            let bytes = bundle.tone(bank, preset)?.as_bytes().to_vec();
            self.pod_library.replace(index, bytes)
        } else {
            let mut tone =
                self.pod_library.tone(index).cloned().ok_or_else(|| {
                    pod_preset::ToneError::format("POD selection is out of range")
                })?;
            edit(&mut tone)?;
            self.pod_library.replace(index, tone.into_bytes())
        }
    }

    fn replace_pod_tone(
        &mut self,
        index: usize,
        bytes: Vec<u8>,
    ) -> Result<(), pod_preset::ToneError> {
        let prior = self.pod_library.tone(index).cloned();
        pod_preset::replace_podxt_draft_tone(
            &mut self.pod_library,
            &mut self.pod_bundle,
            index,
            bytes,
        )?;
        if let Some(before) = &prior
            && self
                .pod_library
                .tone(index)
                .is_some_and(|tone| tone != before)
        {
            self.parameter_panel
                .history
                .record_replacement(index, before);
        }
        self.pod_tone_replaced(index, prior.as_ref());
        Ok(())
    }

    fn pod_tone_replaced(&mut self, index: usize, prior: Option<&pod_preset::PodTone>) {
        let old_eq_context = prior.and_then(|tone| tone.podxt_eq_reset_context().ok());
        let old_amp_id = prior.and_then(pod_preset::PodTone::amp_model_id);
        let new_amp_id = self
            .pod_library
            .tone(index)
            .and_then(pod_preset::PodTone::amp_model_id);
        self.pod_document_generation = self.pod_document_generation.wrapping_add(1);
        if self
            .pod_cab_pending
            .is_some_and(|(pending_index, _)| pending_index == index)
        {
            self.pod_cab_pending = None;
            self.pod_cab_pending_origin = None;
        }
        let new_eq_context = self
            .pod_library
            .tone(index)
            .and_then(|tone| tone.podxt_eq_reset_context().ok());
        if old_eq_context != new_eq_context
            && self
                .pod_eq_reset_pending
                .as_ref()
                .is_some_and(|pending| pending.index == index)
        {
            self.pod_eq_reset_pending = None;
            self.pod_message = "Discarded a staged EQ reset because its target EQ changed.".into();
        }
        if old_amp_id != new_amp_id
            && self
                .pod_amp_model_pending
                .is_some_and(|(pending_index, _, _)| pending_index == index)
        {
            self.pod_amp_model_pending = None;
        }
    }

    fn apply_pod_eq_reset(&mut self, expected: Option<&PendingPodEqReset>) -> bool {
        let Some(index) = self.pod_selected else {
            self.pod_message = "Select a tone before applying an EQ reset.".into();
            return false;
        };
        let Some(current) = self
            .pod_library
            .tone(index)
            .map(|tone| tone.as_bytes().to_vec())
        else {
            self.pod_message = "Select a tone before applying an EQ reset.".into();
            return false;
        };
        let current_context = self
            .pod_library
            .tone(index)
            .and_then(|tone| tone.podxt_eq_reset_context().ok());
        if expected.is_some_and(|pending| {
            pending.document_generation != self.pod_document_generation
                || pending.index != index
                || current_context.as_deref() != Some(pending.context.as_slice())
        }) {
            self.pod_eq_reset_pending = None;
            self.pod_message = "Discarded a stale EQ reset because its target EQ changed.".into();
            return false;
        }
        let replacement = match Session::initial_rig().reset_pod_eq(RoleKind::Pod, &current) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.pod_message = rejection_text(&error);
                return false;
            }
        };
        match self.replace_pod_tone(index, replacement) {
            Ok(()) => {
                self.pod_message =
                    "Applied the four-band EQ reset to the offline tone. Nothing was sent.".into();
                true
            }
            Err(error) => {
                self.pod_message = error.detail();
                false
            }
        }
    }

    #[cfg(test)]
    fn apply_pod_stomp_harmony(
        &mut self,
        index: usize,
        selection: pod_preset::StompHarmonySelection,
    ) -> Result<(), pod_preset::ToneError> {
        let current = self
            .pod_library
            .tone(index)
            .ok_or_else(|| pod_preset::ToneError::format("POD selection is out of range"))?
            .as_bytes()
            .to_vec();
        let replacement = Session::initial_rig()
            .set_pod_stomp_harmony_selection(RoleKind::Pod, &current, selection)
            .map_err(|error| pod_preset::ToneError::format(rejection_text(&error)))?;
        self.replace_pod_tone(index, replacement)
    }

    #[cfg(test)]
    fn apply_pod_delay_edit(
        &mut self,
        index: usize,
        edit: PendingDelayEdit,
    ) -> Result<(), pod_preset::ToneError> {
        let current = self
            .pod_library
            .tone(index)
            .ok_or_else(|| pod_preset::ToneError::format("POD selection is out of range"))?
            .as_bytes()
            .to_vec();
        let session = Session::initial_rig();
        let replacement = match edit {
            PendingDelayEdit::Note(choice) => {
                session.set_pod_delay_note_choice(RoleKind::Pod, &current, choice)
            }
            PendingDelayEdit::TimeMs(milliseconds) => {
                session.set_pod_delay_time_ms(RoleKind::Pod, &current, milliseconds)
            }
        }
        .map_err(|error| pod_preset::ToneError::format(rejection_text(&error)))?;
        self.replace_pod_tone(index, replacement)
    }

    #[cfg(test)]
    fn apply_pod_mod_edit(
        &mut self,
        index: usize,
        edit: PendingModEdit,
    ) -> Result<(), pod_preset::ToneError> {
        let current = self
            .pod_library
            .tone(index)
            .ok_or_else(|| pod_preset::ToneError::format("POD selection is out of range"))?
            .as_bytes()
            .to_vec();
        let session = Session::initial_rig();
        let replacement = match edit {
            PendingModEdit::Note(choice) => {
                session.set_pod_mod_note_choice(RoleKind::Pod, &current, choice)
            }
            PendingModEdit::SpeedHz(hz) => {
                session.set_pod_mod_speed_hz(RoleKind::Pod, &current, hz)
            }
        }
        .map_err(|error| pod_preset::ToneError::format(rejection_text(&error)))?;
        self.replace_pod_tone(index, replacement)
    }

    fn load_pod_bundle_bytes(&mut self, bytes: Vec<u8>) -> Result<(), pod_preset::ToneError> {
        if self.pod_dirty() {
            return Err(pod_preset::ToneError::format(
                "save or discard POD edits before loading a bank",
            ));
        }
        let bundle = pod_preset::PodBundleLibrary::parse(bytes)?;
        let mut library = pod_preset::podxt_bundle_tones(&bundle)?;
        if !library.is_empty() {
            library.prepare_editor_tone(0)?;
        }
        self.pod_library = library;
        self.pod_bundle = Some(bundle);
        self.parameter_panel.clear_history();
        self.parameter_panel
            .history
            .open_bundle(self.pod_bundle.as_ref());
        self.pod_document_generation = self.pod_document_generation.wrapping_add(1);
        self.pod_selected = Some(0);
        self.pod_eq_reset_pending = None;
        self.pod_cab_pending = None;
        #[cfg(test)]
        {
            self.pod_harmony_pending = None;
        }
        self.refresh_selected_pod_name();
        Ok(())
    }

    fn refresh_pod_library_from_bundle(&mut self) -> Result<(), pod_preset::ToneError> {
        let mut library = self
            .pod_bundle
            .as_ref()
            .map(pod_preset::podxt_bundle_tones)
            .transpose()?
            .unwrap_or_default();
        if let Some(index) = self.pod_selected.filter(|&index| index < library.len()) {
            library.prepare_editor_tone(index)?;
        }
        self.pod_library = library;
        self.parameter_panel.clear_history();
        self.pod_cab_pending = None;
        #[cfg(test)]
        {
            self.pod_harmony_pending = None;
        }
        Ok(())
    }

    fn apply_empty_bank_action(&mut self, add: bool) -> Disposition {
        let Some(mut candidate) = self.pod_bundle.clone() else {
            return Disposition::Blocked;
        };
        let result = if add {
            candidate.add_empty_bank("New Bank")
        } else {
            candidate.delete_empty_bank(self.pod_bank)
        };
        match result {
            Ok(()) => {
                self.pod_bank = if add {
                    candidate.bank_count() - 1
                } else {
                    self.pod_bank.min(candidate.bank_count() - 1)
                };
                self.pod_bundle = Some(candidate);
                if add {
                    self.pod_selected = None;
                } else {
                    self.show_pod_channel(self.pod_bank, 0);
                }
                self.pod_message = if add {
                    "Added an empty bank."
                } else {
                    "Deleted the empty bank."
                }
                .into();
                Disposition::Applied
            }
            Err(error) => {
                self.pod_message = error.detail();
                Disposition::Failed
            }
        }
    }

    fn apply_pod_membership_action(
        &mut self,
        action: PodMembershipAction,
        bank: usize,
        preset: usize,
    ) -> Disposition {
        let Some(mut candidate) = self.pod_bundle.clone() else {
            return Disposition::Blocked;
        };
        let folder_editable = candidate.membership_editable(bank);
        let result = match action {
            PodMembershipAction::Duplicate => candidate.duplicate_entry(bank, preset),
            PodMembershipAction::Remove => candidate.remove_entry(bank, preset),
            PodMembershipAction::MoveUp if preset > 0 => {
                candidate.move_entry(bank, preset, preset - 1)
            }
            PodMembershipAction::MoveDown => candidate.move_entry(bank, preset, preset + 1),
            PodMembershipAction::MoveUp => return Disposition::Blocked,
        }
        .and_then(|selected| {
            let mut library = pod_preset::podxt_bundle_tones(&candidate)?;
            if selected < library.len() {
                library.prepare_editor_tone(selected)?;
            }
            Ok((selected, library))
        });
        match result {
            Ok((selected, library)) => {
                self.pod_bundle = Some(candidate);
                self.parameter_panel.clear_history();
                self.pod_library = library;
                self.pod_selected = Some(selected);
                self.pod_eq_reset_pending = None;
                self.refresh_selected_pod_name();
                self.pod_message = match action {
                    PodMembershipAction::Duplicate => {
                        "Duplicated the existing tone bytes in this folder. Nothing was sent."
                            .into()
                    }
                    PodMembershipAction::Remove => {
                        "Removed the selected tone from this folder. Nothing was sent.".into()
                    }
                    PodMembershipAction::MoveUp | PodMembershipAction::MoveDown => {
                        if folder_editable {
                            "Reordered tones in this folder. Nothing was sent.".into()
                        } else {
                            "Reordered tones in this fixed bank. Nothing was sent.".into()
                        }
                    }
                };
                Disposition::Applied
            }
            Err(error) => {
                self.pod_message = error.detail();
                Disposition::Failed
            }
        }
    }

    pub(super) fn load_pod_tone(&mut self, ctx: &egui::Context, services: &mut EditorServices<'_>) {
        services.request_picker_with_discard::<Self>(
            ctx,
            crate::editor::PickRequest::OpenTone,
            |editor, path, _| {
                if let Some(path) = path {
                    editor.open_stage_file(&path);
                } else {
                    editor.pod_message = "Load cancelled. No file was read.".into();
                }
            },
            || {},
        );
    }

    fn open_stage_file(&mut self, path: &Path) {
        match pod_preset::read_podxt_file(path) {
            Ok(bytes) => self.import_pod_document(bytes),
            Err(error) => self.pod_message = error.detail(),
        }
    }

    fn import_pod_document(&mut self, bytes: Vec<u8>) {
        if matches!(bytes.get(8..12), Some(b"L6BA" | b"L6CO")) {
            match self.load_pod_bundle_bytes(bytes) {
                Ok(()) => {
                    let (banks, tones) = self
                        .pod_bundle
                        .as_ref()
                        .map_or((0, 0), |bundle| (bundle.bank_count(), bundle.entry_count()));
                    self.pod_message = format!(
                        "Loaded PODxt Live collection with {banks} banks and {tones} tones. Offline edits only; nothing was sent."
                    );
                }
                Err(error) => self.pod_message = error.detail(),
            }
        } else {
            self.import_individual_pod_tone(bytes);
        }
    }

    fn import_individual_pod_tone(&mut self, bytes: Vec<u8>) {
        if self.pod_bundle.is_some() && self.pod_dirty() {
            self.pod_message =
                "Save or discard bank edits before loading an individual tone.".into();
            return;
        }
        match Session::initial_rig().open_pod_preset(RoleKind::Pod, &bytes) {
            Ok(summary) => {
                let replaces_bundle_document = self.pod_bundle.is_some();
                let mut candidate_library = if replaces_bundle_document {
                    Library::default()
                } else {
                    self.pod_library.clone()
                };
                match candidate_library.import_bytes(bytes) {
                    Ok(index) => {
                        self.pod_library = candidate_library;
                        if replaces_bundle_document {
                            self.parameter_panel.clear_history();
                            self.pod_bundle = None;
                            self.pod_document_generation =
                                self.pod_document_generation.wrapping_add(1);
                            self.pod_eq_reset_pending = None;
                            self.pod_cab_pending = None;
                            #[cfg(test)]
                            {
                                self.pod_harmony_pending = None;
                            }
                        }
                        self.pod_selected = Some(index);
                        self.pod_cab_pending = None;
                        #[cfg(test)]
                        {
                            self.pod_delay_model_pending = None;
                        }
                        #[cfg(test)]
                        {
                            self.pod_mod_model_pending = None;
                        }
                        #[cfg(test)]
                        {
                            self.pod_stomp_model_pending = None;
                        }
                        #[cfg(test)]
                        {
                            self.pod_reverb_model_pending = None;
                        }
                        self.pod_amp_model_pending = None;
                        #[cfg(test)]
                        {
                            self.pod_delay_pending = None;
                        }
                        #[cfg(test)]
                        {
                            self.pod_mod_pending = None;
                        }
                        #[cfg(test)]
                        {
                            self.pod_harmony_pending = None;
                        }
                        self.pod_name = summary.name.clone();
                        self.pod_message = if self.legacy_control_widgets() {
                            format!(
                                "Loaded {} for PODxt Live {:08x}. {}",
                                summary.container,
                                summary.device_id,
                                pod_preset::PAYLOADS_NOT_DECODED
                            )
                        } else {
                            format!("Loaded {} for PODxt Live.", summary.name)
                        };
                    }
                    Err(error) => self.pod_message = error.detail(),
                }
            }
            Err(error) => self.pod_message = rejection_text(&error),
        }
    }

    pub(super) fn apply_pod_name(&mut self) -> Disposition {
        let Some(index) = self.pod_selected else {
            self.pod_message = "Select a tone before renaming it.".into();
            return Disposition::Blocked;
        };
        if !self.legacy_control_widgets() {
            let name = self.pod_name.clone();
            let generation = self.pod_document_generation;
            return match self.table_edit(index, |tone| {
                tone.rename(&name)?;
                Ok(Default::default())
            }) {
                Ok(()) if self.pod_document_generation == generation => Disposition::NoOp,
                Ok(()) => Disposition::Applied,
                Err(error) => {
                    self.pod_message = error.detail();
                    Disposition::Failed
                }
            };
        }
        let Some(current) = self
            .pod_library
            .tone(index)
            .map(|tone| tone.as_bytes().to_vec())
        else {
            self.pod_message = "Select a tone before renaming it.".into();
            return Disposition::Blocked;
        };
        match Session::initial_rig().rename_pod_preset(RoleKind::Pod, &current, &self.pod_name) {
            Ok(bytes) => match self.replace_pod_tone(index, bytes) {
                Ok(()) => {
                    self.pod_message = format!(
                        "Renamed the in-memory tone to {}. Nothing was sent.",
                        self.pod_name
                    );
                    Disposition::Applied
                }
                Err(error) => {
                    self.pod_message = error.detail();
                    Disposition::Failed
                }
            },
            Err(error) => {
                self.pod_message = rejection_text(&error);
                Disposition::Failed
            }
        }
    }

    fn apply_pod_amp_model_choice(
        &mut self,
        choice: pod_preset::PodAmpModelChoice,
        expected_current_id: Option<u32>,
    ) -> bool {
        let Some(index) = self.pod_selected else {
            self.pod_message = "Select a tone before applying an AMP model.".into();
            return false;
        };
        let Some(current) = self
            .pod_library
            .tone(index)
            .map(|tone| tone.as_bytes().to_vec())
        else {
            self.pod_message = "Select a tone before applying an AMP model.".into();
            return false;
        };
        let current_id = self
            .pod_library
            .tone(index)
            .and_then(pod_preset::PodTone::amp_model_id);
        if expected_current_id.is_some_and(|expected| current_id != Some(expected)) {
            self.pod_amp_model_pending = None;
            self.pod_message =
                "Discarded a stale AMP choice because the stored model changed.".into();
            return false;
        }
        match Session::initial_rig().set_pod_amp_model_choice(RoleKind::Pod, &current, choice) {
            Ok(bytes) => match self.replace_pod_tone(index, bytes) {
                Ok(()) => {
                    self.pod_message = format!(
                        "Applied AMP model {} (0x{:08x}) to the offline tone. Nothing was sent.",
                        choice.label(),
                        choice.model_id()
                    );
                    true
                }
                Err(error) => {
                    self.pod_message = error.detail();
                    false
                }
            },
            Err(error) => {
                self.pod_message = rejection_text(&error);
                false
            }
        }
    }

    #[cfg(test)]
    fn apply_pod_delay_model_choice(
        &mut self,
        index: usize,
        choice: pod_preset::PodDelayModelChoice,
    ) -> Result<(), pod_preset::ToneError> {
        let slot_ids = [pod_preset::DELAY_SLOT, 0x0005_0004];
        let before = self
            .pod_library
            .tone(index)
            .and_then(|tone| {
                tone.models()
                    .iter()
                    .find(|model| slot_ids.contains(&model.slot))
            })
            .map(|model| model.model_id);
        self.edit_pod_tone(index, |tone| tone.set_delay_model_choice(choice))?;
        let after = self
            .pod_library
            .tone(index)
            .and_then(|tone| {
                tone.models()
                    .iter()
                    .find(|model| slot_ids.contains(&model.slot))
            })
            .map(|model| model.model_id);
        if before != after {
            #[cfg(test)]
            {
                self.pod_delay_pending = None;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    fn apply_pod_mod_model_choice(
        &mut self,
        index: usize,
        choice: pod_preset::PodModModelChoice,
    ) -> Result<(), pod_preset::ToneError> {
        let slots = [pod_preset::MOD_SLOT, 0x0005_0003];
        let before = self
            .pod_library
            .tone(index)
            .and_then(|tone| {
                tone.models()
                    .iter()
                    .find(|model| slots.contains(&model.slot))
            })
            .map(|model| model.model_id);
        let bytes = self
            .pod_library
            .tone(index)
            .ok_or_else(|| pod_preset::ToneError::format("POD selection is out of range"))?
            .as_bytes()
            .to_vec();
        let replacement = Session::initial_rig()
            .set_pod_mod_model_choice(RoleKind::Pod, &bytes, choice)
            .map_err(|error| pod_preset::ToneError::format(rejection_text(&error)))?;
        self.replace_pod_tone(index, replacement)?;
        let after = self
            .pod_library
            .tone(index)
            .and_then(|tone| {
                tone.models()
                    .iter()
                    .find(|model| slots.contains(&model.slot))
            })
            .map(|model| model.model_id);
        if before != after {
            #[cfg(test)]
            {
                self.pod_mod_pending = None;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    fn apply_pod_stomp_model_choice(
        &mut self,
        index: usize,
        choice: pod_preset::PodStompModelChoice,
    ) -> Result<bool, pod_preset::ToneError> {
        let current = self
            .pod_library
            .tone(index)
            .ok_or_else(|| pod_preset::ToneError::format("POD selection is out of range"))?
            .as_bytes()
            .to_vec();
        let replacement = Session::initial_rig()
            .set_pod_stomp_model_choice(RoleKind::Pod, &current, choice)
            .map_err(|error| pod_preset::ToneError::format(rejection_text(&error)))?;
        if replacement == current {
            return Ok(false);
        }
        self.replace_pod_tone(index, replacement)?;
        if self
            .pod_harmony_pending
            .is_some_and(|(pending_index, _, _)| pending_index == index)
        {
            #[cfg(test)]
            {
                self.pod_harmony_pending = None;
            }
        }
        Ok(true)
    }

    #[cfg(test)]
    fn apply_pod_reverb_model_choice(
        &mut self,
        index: usize,
        choice: pod_preset::PodReverbModelChoice,
    ) -> Result<bool, pod_preset::ToneError> {
        let current = self
            .pod_library
            .tone(index)
            .ok_or_else(|| pod_preset::ToneError::format("POD selection is out of range"))?
            .as_bytes()
            .to_vec();
        let replacement = Session::initial_rig()
            .set_pod_reverb_model_choice(RoleKind::Pod, &current, choice)
            .map_err(|error| pod_preset::ToneError::format(rejection_text(&error)))?;
        if replacement == current {
            return Ok(false);
        }
        self.replace_pod_tone(index, replacement)?;
        Ok(true)
    }

    #[cfg(test)]
    fn apply_pod_cab_model_choice(&mut self, choice: pod_preset::PodCabModelChoice) {
        let Some(index) = self.pod_selected else {
            return;
        };
        let Some(current) = self
            .pod_library
            .tone(index)
            .map(|tone| tone.as_bytes().to_vec())
        else {
            return;
        };
        let Some((generation, pending_index, original)) = self.pod_cab_pending_origin.take() else {
            self.pod_message =
                "Discarded the staged CAB choice because its original tone state is unavailable."
                    .into();
            self.pod_cab_pending = None;
            return;
        };
        if generation != self.pod_document_generation
            || pending_index != index
            || current != original
        {
            self.pod_message = "Discarded the staged CAB choice because its tone changed or selection became stale.".into();
            self.pod_cab_pending = None;
            return;
        }
        match Session::initial_rig().set_pod_cab_model_choice(RoleKind::Pod, &current, choice) {
            Ok(bytes) => match self.replace_pod_tone(index, bytes) {
                Ok(()) => {
                    self.pod_message = format!(
                        "Applied CAB {}. MIC value was preserved; nothing was sent.",
                        choice.numeric_label()
                    )
                }
                Err(error) => self.pod_message = error.detail(),
            },
            Err(error) => self.pod_message = rejection_text(&error),
        }
    }

    #[cfg(test)]
    fn apply_pod_mic_choice(&mut self, choice: pod_preset::PodMicChoice) {
        let Some(index) = self.pod_selected else {
            return;
        };
        let Some(current) = self
            .pod_library
            .tone(index)
            .map(|tone| tone.as_bytes().to_vec())
        else {
            return;
        };
        match Session::initial_rig().set_pod_mic_choice(RoleKind::Pod, &current, choice) {
            Ok(bytes) => match self.replace_pod_tone(index, bytes) {
                Ok(()) => {
                    self.pod_message = format!("Applied MIC {}. Nothing was sent.", choice.value())
                }
                Err(error) => self.pod_message = error.detail(),
            },
            Err(error) => self.pod_message = rejection_text(&error),
        }
    }

    fn logged_pod_copy(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        index: Option<usize>,
        action: PodxtAction,
    ) {
        let log = diagnostics::CommandLog::for_file_command(ctx, services, action);
        self.queue_pod_copy(ctx, services, index, false, Some(log), |_, _, _| {});
    }

    fn queue_pod_copy(
        &mut self,
        ctx: &egui::Context,
        services: &mut EditorServices<'_>,
        index: Option<usize>,
        adopt: bool,
        log: Option<diagnostics::CommandLog>,
        complete: impl FnOnce(&mut Self, &mut EditorServices<'_>, Disposition) + 'static,
    ) {
        let name = if let Some(bundle) = &self.pod_bundle {
            if bundle.as_bytes().get(8..12) == Some(b"L6CO") {
                Some("PODxt Live Collection.l6c".into())
            } else {
                Some("PODxt Live Bundle.l6b".into())
            }
        } else {
            index
                .and_then(|index| self.pod_library.tone(index))
                .map(|tone| suggested_tone_name(tone.name()))
        };
        let Some((index, name)) = index.zip(name) else {
            self.pod_message = "Select a tone before saving a copy.".into();
            if let Some(log) = &log {
                log.record(Disposition::Blocked);
            }
            complete(self, services, Disposition::Blocked);
            return;
        };
        if services.picker.is_open() {
            if let Some(log) = &log {
                log.record(Disposition::Blocked);
            }
            complete(self, services, Disposition::Blocked);
            return;
        }
        if let Some(log) = &log {
            log.record(Disposition::Accepted);
        }
        let discarded = log.clone();
        let is_bundle = self.pod_bundle.is_some();
        let request = crate::editor::PickRequest::SaveTone { name };
        let request = if is_bundle {
            request
        } else {
            request.editor_save(false)
        };
        services.request_picker_with_discard::<Self>(
            ctx,
            request,
            move |editor, path, services| {
                let outcome = if let Some(path) = path {
                    match pod_preset::save_podxt_draft_copy_with_replace(
                        &mut editor.pod_library,
                        editor.pod_bundle.as_mut(),
                        index,
                        &path,
                        services.replace_selected_file,
                    ) {
                        Ok(()) => {
                            if adopt {
                                editor.stage.path = Some(path.clone());
                            }
                            let kind = if is_bundle {
                                "bank/collection copy"
                            } else {
                                "copy"
                            };
                            editor.pod_message =
                                format!("Saved {kind} at {}. Nothing was sent.", path.display());
                            Disposition::Applied
                        }
                        Err(error) => {
                            editor.pod_message = error.detail();
                            Disposition::Failed
                        }
                    }
                } else {
                    editor.pod_message = "Save cancelled. No file was written.".into();
                    Disposition::Cancelled
                };
                if let Some(log) = &log {
                    log.record(outcome);
                }
                complete(editor, services, outcome);
            },
            move || {
                if let Some(log) = discarded {
                    log.record(Disposition::Cancelled);
                }
            },
        );
    }
}

impl PodxtEditor {
    fn show_new_documents(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        ui.horizontal_wrapped(|ui| {
            if let Some(log) = ui.button("New tone").podxt_command(PodxtAction::NewTone) {
                match pod_preset::PodTone::new_podxt_tone_with_author(
                    "Default Tone",
                    &self.general_author(),
                ) {
                    Ok(tone) => self.open_created_document(tone.into_bytes(), log),
                    Err(error) => {
                        log.result(false);
                        self.pod_message = error.detail();
                    }
                }
            }
            if let Some(log) = ui
                .button("New collection")
                .podxt_command(PodxtAction::NewLibraryCollection)
            {
                self.locker.set_visible(true);
                self.locker.files.open_library(None, log);
            }
            for (label, fixed, command) in [
                ("New bundle", true, PodxtAction::NewBundle),
                ("New starter collection", false, PodxtAction::NewCollection),
            ] {
                if let Some(log) = ui.button(label).podxt_command(command) {
                    match pod_preset::new_podxt_bundle_with_author(fixed, &self.general_author()) {
                        Ok(bundle) => self.open_created_document(bundle.as_bytes().to_vec(), log),
                        Err(error) => {
                            log.result(false);
                            self.pod_message = error.detail();
                        }
                    }
                }
            }
            let selected_tone = self
                .pod_selected
                .is_some_and(|index| self.pod_library.tone(index).is_some());
            if let Some(log) = self
                .pod_button_response(
                    ui,
                    "export-file-tone-list",
                    "Export file tone list",
                    self.pod_bundle.is_some() || selected_tone,
                )
                .podxt_command(PodxtAction::ExportFileToneList)
            {
                // The picker may finish after selection changes. Capture the
                // active file and its applied edits when the action starts.
                let bundle = self.pod_bundle.clone();
                let tone = if bundle.is_none() {
                    self.pod_selected
                        .and_then(|index| self.pod_library.tone(index))
                        .cloned()
                } else {
                    None
                };
                diagnostics::pick_with_log(
                    services,
                    ui.ctx(),
                    log,
                    PickRequest::SaveWorkbenchFile {
                        name: "PODxt Tones.html".into(),
                        extension: "html".into(),
                    },
                    move |editor, path, _, log| {
                        let result = match (bundle, tone) {
                            (Some(bundle), _) => bundle.save_html(&path),
                            (None, Some(tone)) => tone.save_html(&path),
                            (None, None) => {
                                Err(pod_preset::ToneError::format("No PODxt file selected"))
                            }
                        };
                        log.result(result.is_ok());
                        editor.pod_message = match result {
                            Ok(()) => "Exported tone list.".into(),
                            Err(error) => error.detail(),
                        };
                    },
                );
            }
        });
    }

    #[cfg(feature = "usb")]
    pub(in crate::editor) fn device_check_panel(
        &mut self,
        ui: &mut egui::Ui,
        services: &mut EditorServices<'_>,
    ) {
        self.live.device_check_panel(ui, services);
    }
}

impl FamilyTab for PodxtEditor {
    fn sync_library_empty(&self) -> bool {
        #[cfg(feature = "usb")]
        {
            self.live.connected()
                && !self.live.has_session_library()
                && !self.show_file_during_sync()
        }
        #[cfg(not(feature = "usb"))]
        {
            false
        }
    }
    fn sync_labels(&self) -> Option<tabs::SyncLabels> {
        Some(tabs::SyncLabels {
            resource: "PODxt Live",
            library: "library",
            cancel: "Cancel library read",
        })
    }
    fn show_file_during_sync(&self) -> bool {
        self.stage.path.is_some() || self.pod_dirty() || self.pod_has_staged_edit()
    }
    #[cfg(feature = "usb")]
    fn local_sync_phase(&self) -> Option<crate::editor::shell::sync_presentation::Phase> {
        self.live.local_sync_phase()
    }
    #[cfg(feature = "usb")]
    fn cancel_local_sync(&mut self) {
        self.live.cancel_local_sync();
    }
    #[cfg(feature = "usb")]
    fn local_sync_cleanup_failed(&self) -> bool {
        self.live.local_sync_cleanup_failed()
    }
    #[cfg(feature = "usb")]
    fn observe_sync_pending(&mut self, pending: bool) {
        self.live.observe_sync_pending(pending);
    }
    fn general_preferences_changed(&mut self) {
        self.load_general_preferences();
    }
    fn editor_window(&mut self, ctx: &egui::Context, window: tabs::EditorWindow) -> bool {
        match window {
            tabs::EditorWindow::Editor => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
            tabs::EditorWindow::ShowLibrarian => self.locker.set_visible(true),
            tabs::EditorWindow::HideLibrarian => self.locker.set_visible(false),
        }
        true
    }

    fn show(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        if self.legacy_control_widgets() {
            self.pod_window(services, ui);
        } else {
            egui::ScrollArea::vertical()
                .id_salt("podxt-stage")
                .show(ui, |ui| {
                    self.show_stage(ui, services);
                });
            let document_pending = self.stage_has_pending_document();
            if let Some(document) = self.locker.show(
                ui,
                services,
                #[cfg(feature = "usb")]
                &mut self.live,
                self.stage.backup.as_ref(),
                #[cfg(feature = "usb")]
                self.pod_selected
                    .and_then(|index| self.pod_library.tone(index)),
                document_pending,
            ) {
                let focus_editor = document.raises_editor();
                self.open_locker_document(
                    document,
                    #[cfg(feature = "usb")]
                    ui.ctx(),
                );
                if focus_editor || self.stage_has_pending_document() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
        }
    }
    fn document_name(&self) -> Option<String> {
        Some(
            self.pod_selected
                .and_then(|index| self.pod_library.tone(index))
                .map(|tone| tone.name().to_owned())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| "Untitled tone".into()),
        )
    }
    fn source_path(&self) -> Option<&Path> {
        self.stage.path.as_deref()
    }
    fn local_prompt(&mut self, ctx: &egui::Context, services: &mut EditorServices<'_>) {
        self.stage_document_prompt(ctx, services);
        #[cfg(feature = "usb")]
        {
            self.edit_buffer_prompt(ctx, services);
            self.patch_transfer_prompt(ctx);
        }
    }
    fn blocking_prompt(&self) -> bool {
        self.stage_has_pending_document() || {
            #[cfg(feature = "usb")]
            {
                self.edit_buffer.pending() || self.targeted_transfers.pending()
            }
            #[cfg(not(feature = "usb"))]
            {
                false
            }
        }
    }
    fn history_available(&self, action: HistoryAction) -> bool {
        if self.stage_is_current() {
            #[cfg(feature = "usb")]
            return self.live.history_available(action);
            #[cfg(not(feature = "usb"))]
            return false;
        }
        self.file_history_available(action)
    }

    fn history_while_busy(&self, action: HistoryAction) -> bool {
        #[cfg(feature = "usb")]
        {
            (self.stage_is_current() && self.live.pending_direct_undo_available(action))
                || (!self.stage_is_current()
                    && self.stage.path.is_some()
                    && self.live.file_edit_during_sync())
        }
        #[cfg(not(feature = "usb"))]
        {
            let _ = action;
            false
        }
    }

    fn run_history(
        &mut self,
        action: HistoryAction,
        trace: &variax_workbench::session_log::Operation,
    ) {
        if self.stage_is_current() {
            #[cfg(feature = "usb")]
            self.live.restore_history(
                action,
                &diagnostics::CommandLog {
                    operation: trace.clone(),
                    action: PodxtAction::stage_history(action),
                    input: None,
                },
            );
        } else {
            let disposition = self.restore_file_history(action);
            trace.podxt_action(PodxtAction::file_history(action), disposition);
        }
    }
    fn pending_changes(&self) -> tabs::PendingChanges {
        let mut pending =
            pod_preset::podxt_pending_file_changes(&self.pod_library, self.pod_bundle.as_ref());
        if self
            .locker
            .files
            .browser
            .as_ref()
            .is_some_and(|browser| browser.dirty())
        {
            pending.push("Tone Locker library edits".into());
        }
        if self.pod_has_staged_amp_choice() {
            pending.push("Staged offline amp choice".into());
        }
        if self.pod_eq_reset_pending.is_some() {
            pending.push("Staged offline EQ reset".into());
        }
        #[cfg(feature = "usb")]
        {
            if self.live.has_staged_edits() {
                pending.push("Staged PODxt working-buffer controls".into());
            }
            pending.extend(self.unsaved_channel_items());
            pending.extend(
                self.live
                    .locker_modified_items()
                    .map(|(slot, name)| format!("{} {name} (Tone Locker)", slot.slot_name())),
            );
        }
        pending
    }
    fn close_prompt_title(&self, _services: &EditorServices<'_>) -> &'static str {
        if self.has_close_filename_prompt() {
            return "Rename?";
        }
        #[cfg(feature = "usb")]
        if self.live.locker_dirty() && !self.pod_dirty() {
            return "Are you sure?";
        }
        if self.pod_bundle.is_some()
            || self
                .locker
                .files
                .browser
                .as_ref()
                .is_some_and(|browser| browser.dirty())
                && !self.pod_dirty()
        {
            "Are you sure?"
        } else {
            "Save Changes?"
        }
    }
    fn close_prompt(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        self.pod_quit_dialog(services, ui);
    }
    #[cfg(feature = "usb")]
    fn poll_close(&mut self) -> std::task::Poll<tabs::CloseRelease> {
        self.live.poll_close()
    }

    fn status(&self) -> (&str, Option<&str>) {
        #[cfg(feature = "usb")]
        if let Some(status) = self.live.waiting_status() {
            return (status, None);
        }
        #[cfg(feature = "usb")]
        if self.stage_is_current() {
            return (self.live.stage_footer(), None);
        }
        (&self.pod_message, None)
    }
    fn begin_close(&mut self) {
        #[cfg(feature = "usb")]
        {
            if let Some(packs) = self.live.known_installed_packs() {
                self.remember_known_packs(packs);
            }
            self.live.discard_private_text();
            self.live.begin_close();
        }
        if let Some(log) = self.stage.text_draft_log.take() {
            self.record_discarded_text(&log, diagnostics::PodxtCommandInput::Other, true);
        }
    }

    fn save_copy(&mut self, ctx: &egui::Context, services: &mut EditorServices<'_>) {
        self.logged_pod_copy(ctx, services, self.pod_selected, PodxtAction::SaveCopy);
    }
    fn observe_device(&mut self, device: Option<&tabs::DeviceTab>) {
        self.stage.observe(device);
        #[cfg(feature = "usb")]
        {
            if let Some(packs) = self.live.packs_before_device_change(device) {
                self.remember_known_packs(packs);
            }
            if self.live.set_device(device) {
                if self.pod_dirty()
                    || self.pod_has_staged_edit()
                    || self.stage_has_pending_document()
                {
                    self.live.enter_edit();
                } else {
                    self.stage.view_current = true;
                }
            } else if !self.live.connected() && !self.live.has_staged_edits() {
                self.stage.view_current = false;
            }
        }
    }
    #[cfg(feature = "usb")]
    fn busy(&self) -> bool {
        self.live.busy()
    }
    #[cfg(feature = "usb")]
    fn busy_for_close(&self) -> bool {
        self.live.busy_for_close()
    }
    #[cfg(feature = "usb")]
    fn menu_busy(&self) -> bool {
        self.live.menu_busy()
    }
    #[cfg(feature = "usb")]
    fn file_menu_busy(&self) -> bool {
        self.live.menu_busy()
            && !(self.stage.path.is_some()
                && !self.stage_is_current()
                && self.live.file_edit_during_sync())
    }
    #[cfg(feature = "usb")]
    fn wait_for_live_send(&mut self) -> bool {
        self.live.wait_for_live_send()
    }
    #[cfg(feature = "usb")]
    fn shows_operation_progress(&self) -> bool {
        self.live.shows_operation_progress()
    }
    #[cfg(feature = "usb")]
    fn cancel_operation(&mut self) {
        self.live.cancel();
    }
    #[cfg(feature = "usb")]
    fn connection_sync_admission(&self, _consent: bool) -> tabs::SyncAdmission {
        self.live.connection_sync_admission()
    }
    #[cfg(feature = "usb")]
    fn has_session_library(&self) -> bool {
        self.live.has_session_library()
    }
    #[cfg(feature = "usb")]
    fn start_connection_sync(
        &mut self,
        ctx: &egui::Context,
        trace: &variax_workbench::session_log::Operation,
    ) -> Result<(), String> {
        self.live.start_connection_sync(ctx, trace)
    }
    #[cfg(feature = "usb")]
    fn connection_sync_update(&mut self) -> Option<tabs::SyncUpdate> {
        self.live.connection_sync_update()
    }
    #[cfg(feature = "usb")]
    fn cancel_connection_sync(&mut self) {
        if self.live.cancel_connection_sync() {
            self.cancel_initial_refresh_decision();
        }
    }
    fn poll(&mut self, _ctx: &egui::Context) {
        let pointer_released = !_ctx.input(|input| input.pointer.any_down());
        if pointer_released {
            self.finish_file_history_gesture();
        }
        #[cfg(feature = "usb")]
        {
            let was_live = self.live.live_editing;
            let before = self.live.playing_channel();
            self.live.poll(_ctx);
            self.discard_lost_initial_refresh();
            if let Some(program) = self.live.take_initial_program() {
                self.initial_refresh_reveal(program, _ctx);
            }
            if pointer_released {
                self.live.finish_history_gesture();
            }
            self.poll_patch_transfer();
            self.poll_edit_buffer(_ctx);
            let reveal = self.live.take_playing_reveal();
            let reveal = reveal && !self.keep_file_after_initial_refresh();
            if reveal {
                self.live.activate_refreshed_playing(_ctx);
            }
            if self.live.live_editing
                && (reveal || !was_live || before != self.live.playing_channel())
            {
                self.stage.reveal_playing_channel();
            }
        }
        self.invalidate_stale_eq_reset_stage();
    }
}

pub(super) struct Family;

pub(super) const FAMILY: Family = Family;

impl ProductFamily for Family {
    fn info(&self) -> FamilyInfo {
        FamilyInfo {
            id: "podxt",
            title: "PODxt Live",
            new_label: "PODxt Live",
            extensions: &["l6t", "tone", "l6a", "l6s", "vwb", "l6c"],
            ceiling: pod_preset::BUNDLE_BYTES_CEILING,
        }
    }

    fn claims(&self, bytes: &[u8]) -> bool {
        if matches!(bytes.get(8..12), Some(b"L6BA" | b"L6CO")) {
            pod_preset::PodBundleLibrary::parse(bytes.to_vec())
                .is_ok_and(|bundle| bundle.entry_count() > 0)
        } else {
            pod_preset::PodTone::import_editor_tone(bytes.to_vec()).is_ok()
        }
    }

    fn open(
        &self,
        defaults: &EditorDefaults,
        source: TabSource,
    ) -> Result<Box<dyn FamilyTab>, String> {
        let mut editor = PodxtEditor::new();
        editor.initialize_stage(defaults.preferences.clone());
        #[cfg(feature = "usb")]
        editor
            .live
            .initialize_tuner(defaults.preferences.as_deref());
        if let TabSource::File(path, bytes) = source {
            editor.open_stage_startup_file(path, bytes)?;
        }
        Ok(Box::new(editor))
    }
}
