use variax_workbench::ui::chrome::DocumentStatus;

use super::diagnostics::{
    self, Command, Disposition, EditorAction, HelpLink, Operation, Position, TextField, WidgetInput,
};
use super::tuning_presets::TuningDialog;
use super::{
    BODY, Color32, FRET_MARKER, GUITAR_SURFACE, Pos2, Rect, SYSTEM, Sense, TUNING, TextureHandle,
    ValueFormat, VariaxEditor, egui,
};
#[cfg(test)]
use super::{EditorDocument, PICKUP1, PICKUP2, PresetFile, Tab, WIRING};
use std::path::Path;
use variax_workbench::shell_inspection::SourceCheckout;
#[cfg(test)]
use variax_workbench::shell_inspection::readable_origin;
use variax_workbench::variax_tuning::{
    MIX, PITCH, STRINGS, TUNINGS, set_shifts, stored_shifts, transpose_shifts, tuning_note,
};
#[cfg(test)]
use variax_workbench::{
    bundle::BundleFile,
    variax_tuning::{DETUNE, set_tuning_values},
};
use variax_workbench::{
    preset::PresetText,
    ui::{
        theme,
        tuning_panel::{TuningEvent, TuningPanel, TuningRow},
    },
};

#[cfg(test)]
const SPREAD: u32 = 0x200012;

pub(in crate::editor) fn milestones(ui: &mut egui::Ui) {
    show_source_checkout(ui);
    ui.separator();
    ui.heading("Complete · Offline Variax 600 editing");
    ui.label(
        "Open a preset, bank or collection, or try the built-in example banks. Edit pickups, \
         controls or tuning, then choose Save or Save As….",
    );
    ui.separator();
    ui.heading("Offline PODxt Live tones");
    ui.label(
        "Open the PODxt Live tab. Bank Down and Bank Up move through the loaded banks, \
         then A, B, C, and D choose a channel. Amp, Stomp, Mod, and Delay open that block. \
         On/Bypass changes only the stored flag for the block you selected. \
         Load tone or bank… opens your files. Save As… writes to the chosen file. \
         Choose Replace to overwrite an eligible tone file. Revert tells you what \
         it will put back before you discard it. Fetch from PODxt Live, Send current bank, \
         and Send all banks stay off.",
    );
    ui.separator();
    ui.heading("Current phase · tone checks are in Device check");
    ui.label(
        "Device check… opens in Simulation. No is the default. Step 2 is offered only after \
         a fresh step 1 pass for one PODxt Live with the POD driver on interface 0 and the \
         Variax driver on interface 1. The Yes button for that step says it sends one \
         Variax identity request. In Simulation the button rehearses the request and nothing \
         is sent. The rehearsal accepts only the Variax 600 answer, keeps listening for the \
         rest of the three seconds, and a second answer does not pass. That one request is \
         the app's. After the driver is given back, Linux's own snd-usb-variax startup can \
         send the same kind of question. That later traffic is Linux, not a second request \
         from this app. Close stops a step before it starts. Once Yes has started, this \
         window cannot cancel the exchange. This computer offers steps 1, 2, and 3. \
         A build without USB still offers only step 1. Step 3 reads the Variax and the \
         PODxt Live. Step 4 stays off.",
    );
    ui.label(
        "Build 20 is this copy. Auto-select control values is on: choosing a humbucker \
         sets the volume and tone to 500 kΩ and 47 nF, and other pickups set 250 kΩ and \
         22 nF. Turning it off leaves those knobs alone, and the choice is remembered. \
         A model name or author uses at most 18 letters, numbers, \
         spaces, and keyboard symbols. A saved name that is longer or uses other characters \
         stays as it is and is marked. Turning a pickup off keeps the other pickup on, and Front \
         draws that pickup on top of the other. On This computer, Device check can try a PODxt Live tone \
         change and put it back, and it can play a saved tone. The try changes treble, mid, \
         one EQ band, and the modulation, delay and reverb switches, then puts the original \
         values back. The stomp is not changed. Play a saved tone switches the PODxt the way \
         the footswitch does, and only when the current tone already matches a saved one. \
         Leaving a change on stays off. Nothing is saved. Back up the Variax still reads all \
         60 presets and tries to put the original preset back. Back up the PODxt Live still \
         reads the stored tones and does not change the current tone on purpose. Backup files \
         are ordinary files you can move or delete. Step 4 stays off. No is still the default.",
    );
    for link in [
        HelpLink::G1Procedure,
        HelpLink::G1Test,
        HelpLink::PhaseTwoReview,
        HelpLink::PhaseThreeReview,
    ] {
        help_link(ui, link);
    }
    ui.separator();
    ui.heading("Later phases · before sound checks and device writes");
    ui.label(
        "These do not block USB recognition, identification or settings reads (delivery reset, \
         2026-11-20).",
    );
    for (link, status) in [
        (
            HelpLink::CompletePresets,
            "Open. Broader matching across models, wiring and tuning is pending.",
        ),
        (
            HelpLink::CustomTunings,
            "Open. Audio checks need reference recordings tracked in #128.",
        ),
        (
            HelpLink::OfflineResults,
            "Open. The write review waits for validation and backups.",
        ),
        (
            HelpLink::CalculationReference,
            "Open. A rounding difference is documented. Further research follows the first rig milestone.",
        ),
    ] {
        help_link(ui, link);
        ui.label(status);
        ui.add_space(4.0);
    }
    ui.label(
        "Leave the guitar and PODxt Live unplugged except when you follow the owner card for \
         the one identity check. Any later hardware test needs your approval.",
    );
    ui.separator();
    ui.heading("Project status and issue closeout");
    ui.label(
        "Maintainers can use the GitHub command-line tool (gh) from a terminal that is already \
         logged in to GitHub to push branches and open pull requests. Close issues after all \
         work is merged and required tests pass. Link the merge and test results on the issue.",
    );
    ui.label(
        "Which work statuses can be verified from this checkout and its locally saved upstream \
         history, and which require the authoritative GitHub project board?",
    );
    ui.label(
        "The README and local Git history show what was tested or merged. GitHub tracks current \
         priorities, assignments, and issue status.",
    );
    ui.horizontal(|ui| {
        help_link(ui, HelpLink::ProjectBoard);
        help_link(ui, HelpLink::Issues);
        help_link(ui, HelpLink::PullRequests);
    });
}

fn help_link(ui: &mut egui::Ui, link: HelpLink) {
    let (label, url) = link.details();
    let response = ui.hyperlink_to(label, url);
    if let Some(input) = variax_workbench::ui::interaction::button_input(&response)
        .or_else(|| response.middle_clicked().then_some(WidgetInput::Pointer))
    {
        diagnostics::action(
            EditorAction::HelpLink { link, input },
            Disposition::Accepted,
        );
    }
}

fn show_source_checkout(ui: &mut egui::Ui) {
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"));
    ui.heading("Git repository used by this build");
    ui.label("Local folder");
    ui.monospace(checkout.display().to_string());
    if !checkout.join(".git").exists() {
        ui.label("The source checkout is unavailable on this computer.");
        return;
    }
    let status_id = ui.id().with("source-checkout-status");
    let refresh = diagnostics::button(
        &ui.button("Refresh repository details"),
        Command::RefreshRepository,
    );
    let status = ui
        .data(|data| data.get_temp::<Option<SourceCheckout>>(status_id))
        .filter(|_| !refresh)
        .unwrap_or_else(|| {
            let status = SourceCheckout::read(checkout);
            ui.data_mut(|data| data.insert_temp(status_id, status.clone()));
            status
        });
    let Some(status) = status else {
        ui.label("The source checkout status could not be read.");
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label("Current branch");
        ui.monospace(status.branch.as_str());
    });
    ui.label("Configured remote (origin)");
    if let Some(origin) = &status.origin {
        ui.monospace(origin.as_str());
    } else {
        ui.weak("No origin found for this folder.");
    }
    if status.commit == "(initial)" {
        ui.label("This checkout has no commits yet.");
    } else {
        ui.label("Last local commit");
        let short_commit = status.commit.get(..7).unwrap_or(&status.commit);
        ui.monospace(short_commit)
            .on_hover_text(status.commit.as_str());
    }
    let file_label = if status.changed_files == 1 {
        "file"
    } else {
        "files"
    };
    ui.label(format!("{} uncommitted {file_label}", status.changed_files));
}

enum SlotCommand {
    Select,
    Rename,
    Copy,
    Paste,
    #[cfg(feature = "usb")]
    Device(super::device_sync::Action),
}

impl VariaxEditor {
    #[cfg(test)]
    pub(in crate::editor) fn open_example(&mut self) {
        match example_document() {
            Ok(document) => {
                self.adopt_document(document, None);
                self.drag_origin = None;
                self.clear_text_drafts();
                self.tab = Tab::Pickups;
                self.status = "Opened the built-in example banks.".into();
                self.error = None;
            }
            Err(error) => self.error = Some(format!("Example banks: {error}")),
        }
    }

    pub(super) fn guitar_header(
        &mut self,
        ui: &mut egui::Ui,
        available: bool,
    ) -> Option<Operation> {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(9, 4))
            .corner_radius(theme::RADIUS_PANEL)
            .fill(Color32::from_rgb(69, 43, 29))
            .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(116, 78, 48)))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 3.0;
                let import = self.bank_strip(ui, available);
                ui.spacing_mut().interact_size.y = 22.0;
                ui.spacing_mut().button_padding.y = 2.0;
                #[cfg(feature = "usb")]
                let available = available && !self.live_edit.selecting();
                self.model_details(ui, available);
                import
            })
            .inner
    }

    pub(super) fn select_library_position(
        &mut self,
        previous: Option<(usize, usize)>,
        next: Option<(usize, usize)>,
        selection_input: Option<WidgetInput>,
        suffix: &str,
        allow_device_selection: bool,
        selection_trace: &Operation,
    ) -> Disposition {
        if let Some(position) = next
            && previous.is_none()
            && self.document.as_ref().is_some_and(|document| {
                document.has_unassigned_working_buffer() && document.is_dirty()
            })
        {
            let input = selection_input.unwrap_or(WidgetInput::Other);
            selection_trace.variax_editor(
                EditorAction::Selection {
                    old: None,
                    new: position.into(),
                    input,
                },
                Disposition::Queued,
            );
            self.pend(super::GuitarPending::Select(position, input));
            self.pending_trace = Some(selection_trace.clone());
            return Disposition::Queued;
        }
        #[cfg(not(feature = "usb"))]
        let _ = allow_device_selection;
        #[cfg(feature = "usb")]
        let deferred =
            if let (Some(position), Some(input @ (WidgetInput::Pointer | WidgetInput::Keyboard))) =
                (next, selection_input)
                && allow_device_selection
            {
                self.live_select_explicit(position, input, selection_trace.clone())
            } else {
                false
            };
        #[cfg(not(feature = "usb"))]
        let deferred = false;
        let switched = if !deferred
            && next != previous
            && let Some((bank, slot)) = next
            && let Some(document) = &mut self.document
        {
            match document.select(bank, slot) {
                Ok(()) => {
                    let name = document.banks().expect("selected bank")[bank].name.clone();
                    Some(Ok(format!(
                        "Editing {name}{suffix}, slot {} offline.",
                        slot + 1
                    )))
                }
                Err(error) => Some(Err(error)),
            }
        } else {
            None
        };
        let selection_result = match &switched {
            _ if deferred => Disposition::Queued,
            Some(Ok(_)) => Disposition::Applied,
            Some(Err(_)) => Disposition::Failed,
            None => Disposition::NoOp,
        };
        if !deferred
            && let Some(input) = selection_input
            && let Some(position) = next
        {
            selection_trace.variax_editor(
                EditorAction::Selection {
                    old: previous.map(Position::from),
                    new: position.into(),
                    input,
                },
                selection_result,
            );
        }
        match switched {
            Some(Ok(status)) => {
                self.drag_origin = None;
                self.clear_text_drafts();
                self.error = None;
                self.status = status;
                #[cfg(feature = "usb")]
                self.live_selection_followed();
            }
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
        selection_result
    }

    fn bank_strip(&mut self, ui: &mut egui::Ui, available: bool) -> Option<Operation> {
        #[cfg(test)]
        self.bank_slots.clear();
        #[cfg(feature = "usb")]
        let slot_actions_available = available && !self.live_edit.selecting();
        #[cfg(not(feature = "usb"))]
        let slot_actions_available = available;
        let artwork_paths = self
            .document
            .as_ref()
            .and_then(|document| {
                let bank = document
                    .selection()
                    .map(|(bank, _)| bank)
                    .or_else(|| document.selected_bank().map(|(bank, _)| bank))?;
                Some(
                    document.banks()?[bank]
                        .presets()
                        .iter()
                        .map(|preset| preset.model(BODY).and_then(|body| body_thumbnail(body.id)))
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap_or_default();
        let artwork: Vec<_> = artwork_paths
            .into_iter()
            .map(|path| path.and_then(|path| self.texture(ui.ctx(), &path)))
            .collect();
        #[cfg(feature = "usb")]
        let device_commands = {
            use super::device_sync::Action;
            [
                (
                    "Write to device",
                    Action::WriteSelected,
                    self.sync_ready(Action::WriteSelected),
                ),
                (
                    "Read unmodified from device",
                    Action::ReadUnmodified,
                    self.sync_ready(Action::ReadUnmodified),
                ),
            ]
        };
        let document = self
            .document
            .as_ref()
            .expect("guitar header requires a document");
        let guitar_library = self
            .library_origin
            .as_ref()
            .is_some_and(super::LibraryOrigin::is_guitar_library);
        #[cfg(feature = "usb")]
        let current_guitar_library = self.has_current_guitar_library();
        #[cfg(not(feature = "usb"))]
        let current_guitar_library = false;
        let example = cfg!(test) && document.source.as_os_str().is_empty();
        let suffix = if example { " (example)" } else { "" };
        let previous = document.selection();
        let mut next = previous;
        let mut selection_input = None;
        let mut import = None;
        let mut command = None;
        ui.horizontal_wrapped(|ui| {
            if let (Some(banks), Some((bank_index, selected))) = (document.banks(), next) {
                let bank = &banks[bank_index];
                ui.add_enabled_ui(available, |ui| {
                    let mark = if current_guitar_library && document.bank_name_is_unsent(bank_index)
                    {
                        " *"
                    } else {
                        ""
                    };
                    let dropdown = egui::ComboBox::from_id_salt("editing-bank")
                        .selected_text(format!("Editing bank: {}{mark}{suffix}", bank.name))
                        .width(if example { 204.0 } else { 174.0 })
                        .show_ui(ui, |ui| {
                            #[cfg(test)]
                            self.bank_options.clear();
                            if self.preferences_path.is_some() {
                                if let Some(trace) = diagnostics::command_button(
                                    &ui.button("Open library backup…"),
                                    Command::OpenLibraryBackup,
                                ) {
                                    import = Some(trace);
                                    ui.close();
                                }
                                ui.separator();
                            }
                            for (index, title) in
                                variax_workbench::variax_inspection::bank_titles(banks).enumerate()
                            {
                                let count = banks[index].presets().len();
                                let mark = if current_guitar_library
                                    && document.bank_name_is_unsent(index)
                                {
                                    " *"
                                } else {
                                    ""
                                };
                                let response = ui.add_enabled(
                                    count != 0,
                                    egui::Button::selectable(
                                        index == bank_index,
                                        format!("{title}{mark}{suffix}"),
                                    ),
                                );
                                #[cfg(test)]
                                self.bank_options.insert(index, response.rect);
                                if let Some(input) =
                                    variax_workbench::ui::interaction::button_input(&response)
                                {
                                    if index != bank_index {
                                        selection_input = Some(input);
                                        next = Some((index, selected.min(count - 1)));
                                    }
                                    ui.close();
                                }
                            }
                        });
                    #[cfg(test)]
                    {
                        self.bank_dropdown = Some(dropdown.response.rect);
                    }
                    diagnostics::popup_open(&dropdown, Command::OpenBankChoices);
                    dropdown.response.on_hover_text(if example {
                        "These are built-in examples. Use Open to edit a saved bank file."
                    } else {
                        "Choose a bank or folder from this file"
                    });
                    for (index, (preset, thumbnail)) in
                        bank.presets().iter().zip(&artwork).enumerate()
                    {
                        let active = index == selected;
                        let changed = document.slot_is_dirty(bank_index, index);
                        let response = bank_slot(
                            ui,
                            index + 1,
                            preset.name(),
                            thumbnail.as_ref(),
                            active,
                            changed,
                            document.slot_is_unsent(bank_index, index),
                        );
                        #[cfg(test)]
                        self.bank_slots.insert(index, response.rect);
                        if let Some(input) =
                            variax_workbench::ui::interaction::button_input(&response)
                        {
                            selection_input = Some(input);
                            next = Some((bank_index, index));
                        }
                        if response.secondary_clicked() {
                            diagnostics::action(
                                EditorAction::SlotCommand {
                                    command: Command::OpenSlotMenu,
                                    position: (bank_index, index).into(),
                                    previous: previous.map(Position::from),
                                    input: WidgetInput::Pointer,
                                },
                                Disposition::Accepted,
                            );
                        }
                        response.context_menu(|ui| {
                            use variax_workbench::document::SlotBuffer;
                            for (label, action, enabled) in [
                                ("Edit", SlotCommand::Select, available),
                                ("Load", SlotCommand::Select, available),
                                ("Rename", SlotCommand::Rename, slot_actions_available),
                                ("", SlotCommand::Select, false),
                                ("Copy", SlotCommand::Copy, slot_actions_available),
                                (
                                    "Paste",
                                    SlotCommand::Paste,
                                    slot_actions_available
                                        && document
                                            .slot_buffer_label(SlotBuffer::ModelClipboard)
                                            .is_some(),
                                ),
                            ] {
                                if label.is_empty() {
                                    ui.separator();
                                    continue;
                                }
                                let button = ui.add_enabled(enabled, egui::Button::new(label));
                                #[cfg(test)]
                                self.slot_file_buttons.insert(label, button.rect);
                                if let Some(input) =
                                    variax_workbench::ui::interaction::button_input(&button)
                                {
                                    let control = match label {
                                        "Edit" => Command::EditSlot,
                                        "Load" => Command::LoadSlot,
                                        "Rename" => Command::RenameSlot,
                                        "Copy" => Command::CopySlot,
                                        "Paste" => Command::PasteSlot,
                                        _ => unreachable!("known slot menu action"),
                                    };
                                    command = Some(((bank_index, index), action, control, input));
                                    ui.close();
                                }
                            }
                            #[cfg(feature = "usb")]
                            {
                                ui.separator();
                                for (label, action, ready) in device_commands {
                                    if let Some(input) =
                                        variax_workbench::ui::interaction::button_input(
                                            &ui.add_enabled(
                                                slot_actions_available && ready,
                                                egui::Button::new(label),
                                            ),
                                        )
                                    {
                                        let control = if action.writes() {
                                            Command::WriteToDevice
                                        } else {
                                            Command::ReadUnmodified
                                        };
                                        command = Some((
                                            (bank_index, index),
                                            SlotCommand::Device(action),
                                            control,
                                            input,
                                        ));
                                        ui.close();
                                    }
                                }
                            }
                        });
                    }
                });
                DocumentStatus {
                    unsaved: document.is_dirty(),
                    differs_from_device_slot: guitar_library
                        && document.slot_is_unsent(bank_index, selected),
                }
                .show(ui);
            } else {
                if let Some((bank_index, bank)) = document.selected_bank() {
                    let state = if document.working_matches() == Some(0) {
                        "edited"
                    } else {
                        "slot ambiguous"
                    };
                    ui.strong(format!("Editing bank: {} · {state}", bank.name));
                    ui.label("Move the selector to identify a slot.");
                    ui.add_enabled_ui(available, |ui| {
                        for (index, (preset, thumbnail)) in
                            bank.presets().iter().zip(&artwork).enumerate()
                        {
                            let response = bank_slot(
                                ui,
                                index + 1,
                                preset.name(),
                                thumbnail.as_ref(),
                                false,
                                document.slot_is_dirty(bank_index, index),
                                document.slot_is_unsent(bank_index, index),
                            );
                            #[cfg(test)]
                            self.bank_slots.insert(index, response.rect);
                            if let Some(input) =
                                variax_workbench::ui::interaction::button_input(&response)
                            {
                                next = Some((bank_index, index));
                                selection_input = Some(input);
                            }
                        }
                    });
                } else if document.banks().is_some() {
                    ui.strong("Editing working buffer");
                    ui.label("Current bank or slot is unknown. Move the selector to identify it.");
                } else if let Some(path) = &self.source_path
                    && let Some(filename) = path.file_name()
                {
                    ui.strong(format!(
                        "Editing “{}” [{}]",
                        document.preset().name(),
                        filename.to_string_lossy()
                    ));
                } else {
                    ui.strong("Individual preset");
                }
                DocumentStatus {
                    unsaved: document.is_dirty(),
                    differs_from_device_slot: false,
                }
                .show(ui);
            }
        });

        if let Some((position, SlotCommand::Select | SlotCommand::Rename, _, input)) = &command {
            next = Some(*position);
            selection_input = Some(*input);
        }
        let selection_trace = diagnostics::begin();
        let selection_result = self.select_library_position(
            previous,
            next,
            selection_input,
            suffix,
            !matches!(command, Some((_, SlotCommand::Rename, _, _))),
            &selection_trace,
        );
        if let Some((position, command, control, input)) = command {
            use variax_workbench::document::SlotBuffer;
            let outcome = match command {
                SlotCommand::Select => selection_result,
                SlotCommand::Rename => {
                    ui.memory_mut(|memory| {
                        memory.request_focus(egui::Id::new("variax-model-name"))
                    });
                    Disposition::Accepted
                }
                SlotCommand::Copy | SlotCommand::Paste => {
                    let document = self.document.as_mut().expect("open library");
                    let (bank, slot) = document.selection().expect("selected model");
                    let result = document.select(position.0, position.1).and_then(|()| {
                        let operation = if matches!(command, SlotCommand::Copy) {
                            document.copy_to_slot_buffer(SlotBuffer::ModelClipboard)
                        } else if guitar_library {
                            document.paste_into_guitar_position()
                        } else {
                            document.paste_from_slot_buffer(SlotBuffer::ModelClipboard, false)
                        };
                        let restored = document.select(bank, slot);
                        operation.and(restored)
                    });
                    match result {
                        Ok(()) => {
                            self.error = None;
                            if matches!(command, SlotCommand::Copy) {
                                self.status = "Copied model.".into();
                            } else {
                                self.clear_text_drafts();
                                #[cfg(feature = "usb")]
                                if position == (bank, slot) {
                                    self.live_paste_completed();
                                }
                                self.status = "Pasted model.".into();
                            }
                            Disposition::Applied
                        }
                        Err(error) => {
                            self.error = Some(error);
                            Disposition::Failed
                        }
                    }
                }
                #[cfg(feature = "usb")]
                SlotCommand::Device(action) => {
                    let trace = diagnostics::action(
                        EditorAction::SlotCommand {
                            command: control,
                            position: position.into(),
                            previous: previous.map(Position::from),
                            input,
                        },
                        Disposition::Accepted,
                    );
                    self.confirm_position_action(action, position, trace);
                    return import;
                }
            };
            selection_trace.variax_editor(
                EditorAction::SlotCommand {
                    command: control,
                    position: position.into(),
                    previous: previous.map(Position::from),
                    input,
                },
                outcome,
            );
        }
        import
    }

    fn model_details(&mut self, ui: &mut egui::Ui, available: bool) {
        const OUTPUT_TRIM: u32 = 0x200000;
        const TRIM_WIDTH: f32 = 240.0;
        const TRIM_RECOVERY_WIDTH: f32 = 300.0;
        let trim_width = |editor: &Self| {
            if editor
                .float(SYSTEM, OUTPUT_TRIM)
                .is_some_and(|value| !value.is_finite())
            {
                TRIM_RECOVERY_WIDTH
            } else {
                TRIM_WIDTH
            }
        };
        let (model_width, author_width) = if ui.available_width() < 1000.0 {
            (144.0, 100.0)
        } else {
            (168.0, 120.0)
        };
        let document = self
            .document
            .as_ref()
            .expect("model details require a document");
        let editable = available && matches!(document.preset().device_id(), 0x70000 | 0x70004);
        let can_undo = editable && document.can_undo();
        let can_redo = editable && document.can_redo();
        let stored_name = document.preset().name().to_owned();
        let mut name = self
            .name_draft
            .clone()
            .unwrap_or_else(|| stored_name.clone());
        #[cfg(test)]
        self.name_notice.clear();

        let (author, stored_author) = ui
            .horizontal_wrapped(|ui| {
                ui.horizontal(|ui| {
                    ui.add_sized([42.0, 17.0], egui::Label::new("Model"));
                    let response = ui.add_enabled(
                        editable,
                        egui::TextEdit::singleline(&mut name)
                            .id(egui::Id::new("variax-model-name"))
                            .desired_width(model_width)
                            .hint_text("Model name"),
                    );
                    self.limited_text(response, &stored_name, name.clone(), true);
                });
                ui.horizontal(|ui| {
                    ui.label("Author");
                    self.metadata_field(ui, editable, PresetText::Author, author_width);
                });
                let stored_author = self
                    .document
                    .as_ref()
                    .and_then(|document| document.preset().metadata(PresetText::Author).ok())
                    .unwrap_or_default();
                let author = self
                    .author_draft
                    .clone()
                    .unwrap_or_else(|| stored_author.clone());
                ui.horizontal(|ui| {
                    ui.label("Notes");
                    // Leave room after Notes for the history buttons and trim.
                    let notes_width =
                        (ui.available_width() - trim_width(self) - 160.0).clamp(96.0, 240.0);
                    self.metadata_field(ui, editable, PresetText::Notes, notes_width);
                });
                if let Some(trace) = diagnostics::command_button(
                    &ui.add_enabled(can_undo, egui::Button::new("Undo")),
                    Command::Undo,
                ) {
                    Self::with_operation(&trace, || self.undo());
                }
                if let Some(trace) = diagnostics::command_button(
                    &ui.add_enabled(can_redo, egui::Button::new("Redo")),
                    Command::Redo,
                ) {
                    Self::with_operation(&trace, || self.redo());
                }
                if self.can_edit(SYSTEM, Some(OUTPUT_TRIM)) {
                    // Keep the trim control together, including the wider recovery action.
                    ui.allocate_ui_with_layout(
                        egui::vec2(trim_width(self), ui.spacing().interact_size.y),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add_enabled_ui(editable, |ui| {
                                ui.spacing_mut().slider_width = 70.0;
                                self.float_control(
                                    ui,
                                    SYSTEM,
                                    OUTPUT_TRIM,
                                    "Output trim",
                                    ValueFormat::TRIM,
                                );
                            });
                        },
                    );
                }
                (author, stored_author)
            })
            .inner;
        // A long notice gets the header width without widening either text field.
        self.name_flag(ui, "Model", &name, name == stored_name);
        self.name_flag(ui, "Author", &author, author == stored_author);
    }

    fn metadata_field(&mut self, ui: &mut egui::Ui, editable: bool, field: PresetText, width: f32) {
        let stored = match self
            .document
            .as_ref()
            .expect("metadata fields require a document")
            .preset()
            .metadata(field)
        {
            Ok(stored) => stored,
            Err(error) => {
                ui.weak("Unavailable").on_hover_text(error);
                return;
            }
        };
        let mut value = if field == PresetText::Author {
            self.author_draft.clone().unwrap_or_else(|| stored.clone())
        } else {
            stored.clone()
        };
        let widget = match field {
            PresetText::Author => egui::TextEdit::singleline(&mut value),
            PresetText::Notes => egui::TextEdit::multiline(&mut value).desired_rows(1),
        };
        let response = ui.add_enabled(editable, widget.desired_width(width));
        if field == PresetText::Author {
            self.limited_text(response, &stored, value, false);
        } else if response.changed() {
            let outcome = self.apply_change(|preset| preset.set_metadata(field, &value));
            self.record_edit(
                EditorAction::TextEdited {
                    field: TextField::Notes,
                    input: diagnostics::text_input(&response),
                },
                outcome,
            );
        }
    }

    fn name_flag(&mut self, ui: &mut egui::Ui, label: &str, value: &str, already_stored: bool) {
        let limits = self
            .document
            .as_ref()
            .is_some_and(|document| document.preset().limits_legacy_name());
        if !limits {
            return;
        }
        let Some(issue) = variax_workbench::preset::legacy_text_issue(value, already_stored) else {
            return;
        };
        let line = format!("{label}: {issue}");
        ui.add(
            egui::Label::new(
                egui::RichText::new(&line)
                    .small()
                    .color(Color32::from_rgb(214, 168, 72)),
            )
            .wrap(),
        );
        #[cfg(test)]
        self.name_notice.push_str(&line);
    }

    /// Keep an unfinished name or author on screen without writing the file.
    /// A finished 18-character keyboard name is one undo step.
    fn limited_text(&mut self, response: egui::Response, stored: &str, edited: String, name: bool) {
        let field = if name {
            TextField::ModelName
        } else {
            TextField::Author
        };
        let text_edit = EditorAction::TextEdited {
            field,
            input: diagnostics::text_input(&response),
        };
        let limits = self
            .document
            .as_ref()
            .is_some_and(|document| document.preset().limits_legacy_name());
        if !limits {
            if response.changed() && edited != stored {
                let outcome = if name {
                    self.apply_change(|preset| preset.rename(&edited))
                } else {
                    self.apply_change(|preset| preset.set_metadata(PresetText::Author, &edited))
                };
                self.record_edit(text_edit, outcome);
            }
            return;
        }
        #[cfg(feature = "usb")]
        if self.refresh.busy() && !self.file_edit_during_sync() {
            return;
        }
        let invalid = variax_workbench::preset::legacy_text_issue(&edited, false).is_some();
        if !response.changed() {
            if !response.has_focus() && self.clear_one_draft(name) {
                diagnostics::text_cancelled(field, WidgetInput::Other);
            }
            return;
        }
        if self.file_read_blocked() || self.pending.is_some() {
            diagnostics::action(text_edit, Disposition::Blocked);
            return;
        }
        if !invalid {
            self.clear_one_draft(name);
            if edited != stored {
                let outcome = if name {
                    self.apply_change(|preset| preset.rename(&edited))
                } else {
                    self.apply_change(|preset| preset.set_metadata(PresetText::Author, &edited))
                };
                self.record_edit(text_edit, outcome);
            }
        } else if response.lost_focus() {
            self.clear_one_draft(name);
            diagnostics::action(text_edit, Disposition::Cancelled);
        } else if name {
            self.name_draft = Some(edited);
        } else {
            self.author_draft = Some(edited);
        }
    }

    fn clear_one_draft(&mut self, name: bool) -> bool {
        if name {
            self.name_draft.take().is_some()
        } else {
            self.author_draft.take().is_some()
        }
    }

    pub(super) fn has_twelve_string(&self) -> bool {
        self.can_edit(TUNING, Some(MIX))
    }

    #[cfg(test)]
    pub(super) fn test_fretboard(&mut self, ui: &mut egui::Ui, can_edit: bool) {
        let width =
            variax_workbench::ui::editor_layout::twelve_string_column(self.has_twelve_string());
        self.fretboard(ui, can_edit, width, false);
    }

    pub(super) fn fretboard(
        &mut self,
        ui: &mut egui::Ui,
        can_edit: bool,
        twelve_width: f32,
        _compact: bool,
    ) {
        let tuning = self
            .document
            .as_ref()
            .and_then(|d| d.preset().model(TUNING));
        let enabled = tuning.is_some_and(|model| model.enabled);
        let can_edit = can_edit && tuning.is_some() && self.can_edit(TUNING, None);
        let complete_pitch = can_edit && (PITCH..PITCH + 6).all(|id| self.tuning_parameter(id, 0));
        let twelve_string = twelve_width > 0.0;
        // Settle the panel's measured height and clipping on the first frame
        // and when a model adds or removes the secondary-string controls.
        let show_off = tuning.is_some() && !enabled;
        let layout_id = ui.id().with("tuning-panel-layout");
        let remeasure = ui.data_mut(|cache| {
            if cache.get_temp::<bool>(layout_id) == Some(twelve_string) {
                return false;
            }
            cache.insert_temp(layout_id, twelve_string);
            true
        });
        if remeasure {
            ui.ctx().request_discard("measure Variax tuning panel");
        }
        let complete_mix = can_edit && (MIX..MIX + 6).all(|id| self.tuning_parameter(id, 1));
        let offsets =
            std::array::from_fn::<_, 6, _>(|index| self.integer(TUNING, PITCH + index as u32));
        let labels = offsets.map(|offset| {
            offset.map_or("—".into(), |shift| {
                ValueFormat::SEMITONES.display(f64::from(shift))
            })
        });
        let rows = std::array::from_fn::<_, 6, _>(|row| {
            let id = 5 - row;
            TuningRow {
                id,
                name: STRINGS[id].0,
                shift: offsets[id].unwrap_or(0),
                shift_label: &labels[id],
                note: offsets[id]
                    .and_then(|offset| tuning_note(id, offset))
                    .unwrap_or("—"),
            }
        });
        let panel = TuningPanel::new(&rows)
            .enabled(enabled)
            .interactive(can_edit)
            .lock(complete_mix, self.link_tuning_mix)
            .presets_enabled(complete_pitch)
            .transpose_enabled(complete_pitch)
            .reset_enabled(complete_pitch);
        let panel = if twelve_string {
            panel.original_twelve()
        } else {
            panel.original_band()
        };
        #[cfg(test)]
        self.tuning_widgets.clear();
        let output = panel.show(ui);
        if twelve_string {
            self.twelve_string_panel(ui, &output, can_edit, complete_mix);
        }
        if show_off {
            let [r, g, b, _] = theme::PANEL.to_array();
            let dim = Color32::from_rgba_unmultiplied(r, g, b, 96);
            if let (Some(first), Some(last)) = (output.rows.first(), output.rows.last()) {
                let band = Rect::from_min_max(
                    Pos2::new(output.enable.left(), first.lane.top()),
                    Pos2::new(output.neck.right(), last.lane.bottom()),
                );
                ui.painter().rect_filled(band, 0, dim);
            }
        }
        paint_missing_tuning_symbols(ui, output.flat, output.sharp, complete_pitch);
        // Keep room for the controls when Follow supplies an extra notice.
        ui.add_visible(
            show_off,
            egui::Label::new("Alternate tuning is off: these offsets are saved but not played."),
        );
        #[cfg(feature = "usb")]
        {
            let label = self.follow.tuning_label();
            if self.follow.active() || label.is_some() {
                ui.add_visible(
                    label.is_some(),
                    egui::Label::new(
                        egui::RichText::new(label.unwrap_or("Guitar: alternate tuning off")).weak(),
                    ),
                );
            }
        }

        #[cfg(test)]
        {
            self.tuning_toggle = Some(output.enable);
            self.tuning_widgets.insert("Neck", output.neck);
            for (label, rect) in [
                ("Presets", output.presets),
                ("Flat", output.flat),
                ("Sharp", output.sharp),
                ("Lock", output.lock),
                ("Reset", output.reset),
            ] {
                self.tuning_widgets.insert(label, rect);
            }
            if let Some(low) = output.rows.iter().find(|row| row.id == 0) {
                self.tuning_widgets.insert("Low E shift", low.shift_cell);
                self.tuning_widgets.insert("Low E lane", low.lane);
            }
        }
        let presets_clicked = output.events.contains(&TuningEvent::Presets);
        self.tuning_preset_menu(ui, output.presets, complete_pitch, presets_clicked);
        let released = ui.input(|input| {
            input.events.iter().rev().find_map(|event| match event {
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    ..
                } => Some(*pos),
                _ => None,
            })
        });
        let released_shift = released.map(|pointer| output.semitone_at(pointer.x));
        let mut events = output.events.into_iter().peekable();
        while let Some(event) = events.next() {
            match event {
                TuningEvent::Enable => {
                    let outcome = self.apply_change(|preset| preset.set_enabled(TUNING, !enabled));
                    self.record_edit(
                        EditorAction::ModelEnabled {
                            slot: TUNING,
                            old: enabled,
                            new: !enabled,
                            input: WidgetInput::Other,
                        },
                        outcome,
                    );
                }
                TuningEvent::Lock(value) => self.link_tuning_mix = value,
                TuningEvent::Reset => self.change_tuning_offsets(|_| [0; 6], enabled),
                TuningEvent::FlattenAll => {
                    self.change_tuning_offsets(|old| transpose_shifts(old, -1), enabled)
                }
                TuningEvent::SharpenAll => {
                    self.change_tuning_offsets(|old| transpose_shifts(old, 1), enabled)
                }
                TuningEvent::Shift { id, semitones } => {
                    // The shared neck can include a final sample immediately
                    // before DragFinished. Apply the release in one place.
                    let release_sample = released.is_some()
                        && matches!(events.peek(), Some(TuningEvent::DragFinished { id: finished }) if *finished == id);
                    if !release_sample {
                        self.set_string_shift(id, semitones, false);
                    }
                }
                TuningEvent::Mix { .. } | TuningEvent::Detune { .. } => {}
                TuningEvent::DragStarted { id } => {
                    if self.tuning_parameter(PITCH + id as u32, 0)
                        && let Some(document) = &mut self.document
                    {
                        document.begin_gesture();
                        self.neck_edit_trace = Some(diagnostics::begin());
                    }
                }
                TuningEvent::DragFinished { id } => {
                    if can_edit && let Some(semitones) = released_shift {
                        self.set_string_shift(id, semitones, true);
                    }
                    self.neck_edit_trace = None;
                    if let Some(document) = &mut self.document {
                        document.end_gesture();
                    }
                }
                TuningEvent::Presets => {}
            }
        }
    }

    fn set_string_shift(&mut self, string: usize, semitones: i32, release: bool) {
        let id = PITCH + string as u32;
        let old = self.integer(TUNING, id);
        let outcome = if !self.tuning_parameter(id, 0) {
            Disposition::Blocked
        } else if old == Some(semitones) {
            Disposition::NoOp
        } else {
            self.apply_change(|preset| preset.set_parameter(TUNING, id, 0, semitones as u32))
        };
        let trace = self
            .neck_edit_trace
            .clone()
            .unwrap_or_else(diagnostics::begin);
        self.record_preset_edit(
            &trace,
            EditorAction::TuningShift {
                string,
                old,
                new: semitones,
                release,
            },
            outcome,
        );
    }

    fn tuning_preset_menu(
        &mut self,
        ui: &mut egui::Ui,
        anchor: Rect,
        enabled: bool,
        clicked: bool,
    ) {
        use egui::containers::SetOpenCommand;
        let command = if !enabled {
            Some(SetOpenCommand::Bool(false))
        } else {
            clicked.then_some(SetOpenCommand::Toggle)
        };
        egui::Popup::new(
            ui.id().with("tuning-presets"),
            ui.ctx().clone(),
            anchor,
            ui.layer_id(),
        )
        .kind(egui::PopupKind::Menu)
        .open_memory(command)
        .show(|ui| {
            let manage = ui.button("Manage tuning presets…");
            #[cfg(test)]
            self.tuning_widgets
                .insert("Manage tuning presets…", manage.rect);
            if diagnostics::button(&manage, Command::ManageTuningPresets) {
                self.tuning_dialog = Some(TuningDialog::open(self.preferences_path.as_deref()));
                ui.close();
            }
            ui.separator();
            for (name, offsets) in TUNINGS {
                let option = ui.button(name);
                #[cfg(test)]
                self.tuning_widgets.insert(name, option.rect);
                if let Some(input) = variax_workbench::ui::interaction::button_input(&option) {
                    let old = std::array::from_fn(|idx| {
                        self.integer(TUNING, PITCH + idx as u32).unwrap_or(0)
                    });
                    let old_enabled = self
                        .document
                        .as_ref()
                        .and_then(|doc| doc.preset().model(TUNING))
                        .is_some_and(|model| model.enabled);
                    let outcome = self.apply_tuning(offsets, false);
                    self.record_edit(
                        EditorAction::TuningShifts {
                            old,
                            new: offsets,
                            old_enabled,
                            new_enabled: old_enabled,
                            input,
                        },
                        outcome,
                    );
                    ui.close();
                }
            }
        });
    }

    pub(super) fn tuning_parameter(&self, id: u32, kind: u32) -> bool {
        self.can_edit(TUNING, Some(id))
            && self
                .document
                .as_ref()
                .and_then(|document| document.preset().parameter(TUNING, id))
                .is_some_and(|value| value.value_type == kind)
    }

    #[cfg(test)]
    pub(super) fn set_tuning(&mut self, offsets: [i32; 6], enable: bool) {
        self.apply_tuning(offsets, enable);
    }

    pub(super) fn apply_tuning(&mut self, offsets: [i32; 6], enable: bool) -> Disposition {
        self.apply_change(|preset| set_shifts(preset, offsets, enable))
    }

    fn change_tuning_offsets(&mut self, offsets: impl FnOnce([i32; 6]) -> [i32; 6], enabled: bool) {
        let Some(preset) = self
            .document
            .as_ref()
            .and_then(|document| document.selected_preset())
        else {
            return;
        };
        let old = stored_shifts(preset).map(|value| value.unwrap_or(0));
        let new = offsets(old);
        let outcome = self.apply_tuning(new, false);
        self.record_edit(
            EditorAction::TuningShifts {
                old,
                new,
                old_enabled: enabled,
                new_enabled: enabled,
                input: WidgetInput::Other,
            },
            outcome,
        );
    }
}

// Egui's default fonts may omit the two accidental glyphs. Preserve the
// shared buttons and their keyboard targets, and draw the symbols in that case.
fn paint_missing_tuning_symbols(ui: &egui::Ui, flat: Rect, sharp: Rect, enabled: bool) {
    let font = egui::FontId::proportional(18.0);
    for (rect, glyph) in [(flat, '♭'), (sharp, '♯')] {
        if ui.fonts_mut(|fonts| fonts.has_glyph(&font, glyph)) {
            continue;
        }
        let widgets = &ui.visuals().widgets;
        let fill = if enabled && ui.rect_contains_pointer(rect) {
            widgets.hovered.weak_bg_fill
        } else {
            widgets.inactive.weak_bg_fill
        };
        let center = rect.center();
        let painter = ui.painter();
        painter.rect_filled(
            Rect::from_center_size(center, egui::vec2(14.0, 17.0)),
            0,
            fill,
        );
        let stroke = egui::Stroke::new(1.35_f32, if enabled { theme::TEXT } else { theme::DIM });
        let at = |x, y| center + egui::vec2(x, y);
        if glyph == '♭' {
            painter.line_segment([at(-2.0, -6.5), at(-2.0, 5.5)], stroke);
            painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                [at(-2.0, 0.0), at(4.0, -5.0), at(5.5, 0.5), at(-2.0, 5.5)],
                false,
                Color32::TRANSPARENT,
                stroke,
            ));
        } else {
            painter.line_segment([at(-2.0, -5.2), at(-2.0, 6.3)], stroke);
            painter.line_segment([at(2.0, -6.3), at(2.0, 5.2)], stroke);
            painter.line_segment([at(-4.7, -0.8), at(4.7, -3.0)], stroke);
            painter.line_segment([at(-4.7, 3.0), at(4.7, 0.8)], stroke);
        }
    }
}

fn body_thumbnail(body_id: u32) -> Option<String> {
    // The archived editor shares some body panels but assigns distinct slot artwork.
    let thumbnails = [
        "tele",
        "tele",
        "thinline",
        "strat",
        "lespaul",
        "lespaul",
        "lespaul",
        "juniorsinglecut",
        "lpspecial",
        "firebird",
        "gretsch6120",
        "sparklejet",
        "ric6",
        "ric12",
        "es335",
        "casino",
        "es175",
        "super400",
        "martind28",
        "martind12_28",
        "martin018",
        "guildf212",
        "j200",
        "dobro",
        "sitar",
        "danelectro",
        "banjo",
        "tricone",
    ];
    let index = body_id.checked_sub(0x0310_0000)? as usize;
    thumbnails
        .get(index)
        .map(|name| format!("bodies/buttons/{name}.png"))
}

fn bank_slot(
    ui: &mut egui::Ui,
    position: usize,
    name: &str,
    thumbnail: Option<&TextureHandle>,
    active: bool,
    changed: bool,
    unsent: bool,
) -> egui::Response {
    const ART_WIDTH: f32 = 24.0;
    const SLOT_WIDTH: f32 = 96.0;
    const NAME_PADDING: f32 = 1.0;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(SLOT_WIDTH, theme::TARGET), Sense::click());
    let art = Rect::from_min_size(rect.min, egui::vec2(ART_WIDTH, rect.height()));
    let mut description = format!("Slot {position} · {name}");
    if changed {
        description.push_str(" · differs from the last saved file");
    }
    if unsent {
        description.push_str(" · modified since the library was opened");
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            response.enabled(),
            active,
            &description,
        )
    });
    let visuals = ui.style().interact(&response);
    let painter = ui.painter();
    let fill = if active {
        Color32::from_rgb(60, 39, 18)
    } else {
        Color32::from_rgb(34, 23, 14)
    };
    let stroke = if response.has_focus() || response.hovered() {
        visuals.fg_stroke
    } else if active {
        egui::Stroke::new(1.0_f32, theme::VARIAX)
    } else {
        visuals.bg_stroke
    };
    painter.rect(rect, 5, fill, stroke, egui::StrokeKind::Inside);
    if let Some(texture) = thumbnail {
        let icon = Rect::from_center_size(art.center(), egui::vec2(20.16, 24.0));
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let tint = if active || response.hovered() {
            Color32::WHITE
        } else {
            Color32::from_gray(195)
        };
        painter.image(texture.id(), icon, uv, tint);
        let digits = position.ilog10() + 1;
        let badge = Rect::from_min_size(
            art.min + egui::vec2(1.0, 1.0),
            egui::vec2(6.0 + 6.0 * digits as f32, 13.0),
        );
        painter.rect_filled(
            badge,
            3,
            if active {
                theme::VARIAX
            } else {
                Color32::from_rgb(220, 212, 198)
            },
        );
        painter.text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            position,
            egui::FontId::proportional(10.0),
            GUITAR_SURFACE,
        );
    } else {
        painter.text(
            art.center(),
            egui::Align2::CENTER_CENTER,
            position,
            egui::FontId::proportional(15.0),
            if active {
                theme::VARIAX
            } else {
                visuals.text_color()
            },
        );
    }
    if changed {
        painter.text(
            art.right_bottom() - egui::vec2(0.0, 2.0),
            egui::Align2::RIGHT_BOTTOM,
            "!",
            egui::FontId::proportional(15.0),
            FRET_MARKER,
        );
    }
    let color = visuals.text_color();
    let mut label = egui::text::LayoutJob::simple(
        name.to_owned(),
        egui::FontId::proportional(11.0),
        color,
        SLOT_WIDTH - ART_WIDTH - 2.0 * NAME_PADDING,
    );
    label.wrap.max_rows = 2;
    label.break_on_newline = false;
    let galley = painter.layout_job(label);
    let label_pos = Pos2::new(
        art.right() + NAME_PADDING,
        rect.center().y - galley.size().y / 2.0,
    );
    painter.galley(label_pos, galley, color);
    response.on_hover_text(description)
}

#[cfg(test)]
fn example_document() -> Result<EditorDocument, String> {
    fn chunk(output: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        output.extend(tag);
        output.extend((data.len() as u32).to_be_bytes());
        output.extend(data);
        if !data.len().is_multiple_of(2) {
            output.push(0);
        }
    }

    let mut base = PresetFile::parse(
        include_bytes!("../../../../tests/fixtures/synthetic-host-preset.vwm").to_vec(),
    )?;
    base.select_model(PICKUP1, 0x03110004)?;
    base.select_model(PICKUP2, 0x03110003)?;
    for (slot, id, value) in [
        (PICKUP1, 0x200000, 1.8_f32),
        (PICKUP1, 0x200001, 8.7),
        (PICKUP1, 0x200003, 1.3),
        (PICKUP2, 0x200000, 3.88),
        (PICKUP2, 0x200003, 1.4),
        (WIRING, 0x200002, 470.0),
        (WIRING, 0x200003, 0.011),
        (SYSTEM, 0x200000, 0.0),
    ] {
        base.set_parameter(slot, id, 1, value.to_bits())?;
    }
    base.set_parameter(WIRING, 0x200001, 0, 1)?;
    set_tuning_values(&mut base, PITCH, 0, [0; 6])?;

    let mut bundle = b"L6BA".to_vec();
    chunk(&mut bundle, b"HEAD", &1u32.to_be_bytes());
    let bodies = [
        [
            ("T-Model example", 1),
            ("Spank example", 3),
            ("Lester example", 4),
            ("R-Billy example", 10),
            ("Twelve-string example", 13),
        ],
        [
            ("Spank neck example", 3),
            ("Lester Goldtop example", 5),
            ("T-Model Custom example", 0),
            ("Spank Drop D example", 3),
            ("Lester Custom example", 6),
        ],
    ];
    for (name, models) in ["Custom 1", "Custom 2"].into_iter().zip(bodies) {
        let mut bank = b"BANK".to_vec();
        let mut info = vec![0; 68];
        info[..4].copy_from_slice(&1u32.to_be_bytes());
        for (unit, dest) in name.encode_utf16().zip(info[4..].as_chunks_mut::<2>().0) {
            *dest = unit.to_be_bytes();
        }
        chunk(&mut bank, b"BINF", &info);
        for (model, body) in models {
            let mut preset = base.clone();
            preset.set_stored_name(model)?;
            preset.select_model(BODY, 0x03100000 + body)?;
            if body == 13 {
                set_tuning_values(&mut preset, DETUNE, 1, [0; 6])?;
                set_tuning_values(&mut preset, MIX, 1, [0.5_f32.to_bits(); 6])?;
                preset.set_parameter(TUNING, SPREAD, 1, 0)?;
            }
            if model == "Spank Drop D example" {
                set_tuning_values(&mut preset, PITCH, 0, [(-2_i32) as u32, 0, 0, 0, 0, 0])?;
                preset.set_enabled(TUNING, true)?;
            }
            bank.extend(preset.as_bytes());
        }
        chunk(&mut bundle, b"LIST", &bank);
    }
    let mut bytes = Vec::new();
    chunk(&mut bytes, b"FORM", &bundle);
    // The bundled examples have no source file.
    let mut document = EditorDocument::from_bundle(BundleFile::parse(bytes)?, Default::default())?;
    document.select(0, 1)?;
    Ok(document)
}

#[cfg(test)]
mod tests {
    use super::super::Workbench;
    use super::*;

    #[test]
    fn checkout_status_counts_renames_and_untracked_files_individually() {
        let status = SourceCheckout::parse_status(concat!(
            "# branch.oid e3e2fbbd1e55f493d1606a841b9e5a1acea646ff\n",
            "# branch.head master\n",
            "1 .M N... 100644 100644 100644 abcdef0 abcdef0 .gitignore\n",
            "2 R. N... 100644 100644 100644 abcdef0 abcdef0 R100 new.rs\told.rs\n",
            "? app/guitar.rs\n",
            "? app/main.rs\n",
            "? \"docs/file with a\\nline break.md\"\n",
        ))
        .unwrap();
        assert_eq!(status.commit, "e3e2fbbd1e55f493d1606a841b9e5a1acea646ff");
        assert_eq!(status.branch, "master");
        assert_eq!(status.changed_files, 5);

        let clean =
            SourceCheckout::parse_status("# branch.oid (initial)\n# branch.head main\n").unwrap();
        assert_eq!(clean.commit, "(initial)");
        assert_eq!(clean.branch, "main");
        assert_eq!(clean.changed_files, 0);
    }

    #[test]
    fn checkout_origin_omits_url_credentials_and_preserves_remote_paths() {
        assert_eq!(
            readable_origin("https://user:secret@example.com:8443/group/repo.git?token=secret#id"),
            "https://example.com:8443/group/repo.git"
        );
        assert_eq!(
            readable_origin("git@example.com:group/repo.git"),
            "git@example.com:group/repo.git"
        );
        assert_eq!(readable_origin("/tmp/repo.git"), "/tmp/repo.git");
    }

    fn contains_title(shape: &egui::Shape, expected: &str) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.text() == expected,
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains_title(shape, expected)),
            _ => false,
        }
    }

    #[test]
    fn bank_selector_labels_built_in_examples_and_preserves_file_bank_names() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("example.vwb");
        let ctx = egui::Context::default();
        let mut app = Workbench::with_context(&ctx, None, Default::default(), None);
        app.variax_mut()
            .document
            .as_mut()
            .unwrap()
            .save_copy(&path)
            .unwrap();

        for suffix in [" (example)", ""] {
            if suffix.is_empty() {
                app.variax_mut().load(&path);
            }
            for (index, name) in ["Custom 1", "Custom 2"].into_iter().enumerate() {
                let document = app.variax_mut().document.as_mut().unwrap();
                document.select(index, 0).unwrap();
                assert_eq!(document.banks().unwrap()[index].name, name);
                let output = ctx.run(Default::default(), |ctx| {
                    egui::CentralPanel::default()
                        .show(ctx, |ui| app.variax_mut().guitar_header(ui, true));
                });
                let title = format!("Editing bank: {name}{suffix}");
                assert!(
                    output
                        .shapes
                        .iter()
                        .any(|shape| contains_title(&shape.shape, &title)),
                    "expected the bank selector to display {title:?}"
                );
            }
        }
    }

    #[test]
    fn detune_displays_whole_cents_until_the_two_decimal_field_is_focused() {
        let ctx = egui::Context::default();
        let mut app = Workbench::with_context(&ctx, None, Default::default(), None);
        app.variax_mut()
            .document
            .as_mut()
            .unwrap()
            .select(0, 4)
            .unwrap();
        let stored = 12.345_f32;
        app.variax_mut()
            .change(|preset| preset.set_parameter(TUNING, DETUNE, 1, stored.to_bits()));
        let before = app.variax().document.as_ref().unwrap().as_bytes().to_vec();

        let frame = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 680.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .show(ctx, |ui| app.variax_mut().test_fretboard(ui, true));
                },
            )
        };
        let contains = |output: egui::FullOutput, expected| {
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|shape| contains_title(&shape.shape, expected)),
                "missing {expected:?}"
            );
        };
        contains(frame(&mut app, vec![]), "+12");
        let pos = app.variax().tuning_widgets["Low E detune"].center();
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(
            &mut app,
            vec![egui::Event::PointerMoved(pos), pointer(pos, true)],
        );
        let _ = frame(&mut app, vec![pointer(pos, false)]);
        contains(frame(&mut app, vec![]), "+12.35 cents");
        let _ = frame(
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        contains(frame(&mut app, vec![]), "+12");
        assert_eq!(app.variax().document.as_ref().unwrap().as_bytes(), before);
        let output = frame(&mut app, vec![]);
        assert!(
            !output
                .shapes
                .iter()
                .any(|shape| contains_title(&shape.shape, "Spread"))
        );
        let original_spread = app.variax().float(TUNING, SPREAD);
        let pos = app.variax().tuning_widgets["Zero detune"].center();
        let _ = frame(
            &mut app,
            vec![egui::Event::PointerMoved(pos), pointer(pos, true)],
        );
        let _ = frame(&mut app, vec![pointer(pos, false)]);
        assert!((DETUNE..DETUNE + 6).all(|id| app.variax().float(TUNING, id) == Some(0.0)));
        assert_eq!(app.variax().float(TUNING, SPREAD), original_spread);
        app.variax_mut().undo();
        assert_eq!(app.variax().document.as_ref().unwrap().as_bytes(), before);
    }

    #[test]
    fn slot_context_commands_record_the_actual_target_and_result() {
        let (ctx, mut app) = crate::editor::tests::app();
        app.variax_mut().open_example();
        app.variax_mut()
            .document
            .as_mut()
            .unwrap()
            .select(0, 4)
            .unwrap();
        ctx.style_mut(|style| style.animation_time = 0.);
        let capture = diagnostics::TestCapture::open();
        let frame = |app: &mut Workbench, events| {
            diagnostics::with_log(&capture.log, || {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 680.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .show(ctx, |ui| app.variax_mut().guitar_header(ui, true));
                    },
                );
            });
        };
        let click = |app: &mut Workbench, pos, button| {
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Default::default(),
            };
            frame(app, vec![egui::Event::PointerMoved(pos), pointer(true)]);
            frame(app, vec![pointer(false)]);
            frame(app, vec![]);
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        for (slot, command) in [
            (0, "Edit"),
            (1, "Load"),
            (2, "Rename"),
            (2, "Copy"),
            (3, "Paste"),
        ] {
            let pos = app.variax().bank_slots[&slot].center();
            click(&mut app, pos, egui::PointerButton::Secondary);
            let menu = app.variax().slot_file_buttons[command].center();
            click(&mut app, menu, egui::PointerButton::Primary);
        }
        assert_eq!(
            app.variax().document.as_ref().unwrap().selection(),
            Some((0, 2))
        );
        let (_, records) = capture.finish();
        let commands: Vec<_> = records
            .iter()
            .filter(|r| r["action"]["id"] == "slot_command")
            .collect();
        assert_eq!(commands.len(), 10, "{commands:?}");
        for (i, (slot, command, disposition)) in [
            (0, "edit_slot", "applied"),
            (1, "load_slot", "applied"),
            (2, "rename_slot", "accepted"),
            (2, "copy_slot", "applied"),
            (3, "paste_slot", "applied"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(commands[i * 2]["action"]["command"], "open_slot_menu");
            assert_eq!(commands[i * 2]["action"]["position"]["slot"], slot);
            let row = commands[i * 2 + 1];
            assert_eq!(row["action"]["command"], command);
            assert_eq!(row["action"]["position"]["slot"], slot);
            assert_eq!(row["action"]["input"], "pointer");
            assert_eq!(row["disposition"], disposition);
        }
    }

    #[test]
    fn tuning_presets_transpose_reset_and_linked_mix_edit_the_current_slot() {
        fn frame(ctx: &egui::Context, app: &mut Workbench, events: Vec<egui::Event>) {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 680.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .show(ctx, |ui| app.variax_mut().test_fretboard(ui, true))
                        .inner
                },
            );
        }

        fn pointer(pos: Pos2, pressed: bool) -> egui::Event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }
        }

        fn click(ctx: &egui::Context, app: &mut Workbench, name: &str) {
            let pos = app.variax().tuning_widgets[name].center();
            frame(
                ctx,
                app,
                vec![egui::Event::PointerMoved(pos), pointer(pos, true)],
            );
            frame(ctx, app, vec![pointer(pos, false)]);
            frame(ctx, app, vec![]);
        }

        let ctx = egui::Context::default();
        let mut app = Workbench::with_context(&ctx, None, Default::default(), Some("controls"));
        ctx.style_mut(|style| style.animation_time = 0.0);
        let offsets = |app: &Workbench| {
            std::array::from_fn(|i| app.variax().integer(TUNING, PITCH + i as u32).unwrap())
        };
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![]);
        let capture = diagnostics::TestCapture::open();
        variax_workbench::ui::interaction::use_log(&ctx, capture.log.clone());
        let test_log = capture.activate();
        click(&ctx, &mut app, "Presets");
        click(&ctx, &mut app, "Drop D");
        assert_eq!(offsets(&app), [-2, 0, 0, 0, 0, 0]);
        assert!(
            !app.variax()
                .document
                .as_ref()
                .unwrap()
                .preset()
                .model(TUNING)
                .unwrap()
                .enabled
        );
        click(&ctx, &mut app, "Flat");
        assert_eq!(offsets(&app), [-3, -1, -1, -1, -1, -1]);
        click(&ctx, &mut app, "Sharp");
        assert_eq!(offsets(&app), [-2, 0, 0, 0, 0, 0]);
        click(&ctx, &mut app, "Reset");
        assert_eq!(offsets(&app), [0; 6]);
        app.variax_mut().undo();
        assert_eq!(offsets(&app), [-2, 0, 0, 0, 0, 0]);
        click(&ctx, &mut app, "Lock");
        assert!(!app.variax().link_tuning_mix);
        click(&ctx, &mut app, "Low E shift");
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Text("-4 semitones".into())],
        );
        assert_eq!(offsets(&app), [-2, 0, 0, 0, 0, 0]);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(offsets(&app), [-4, 0, 0, 0, 0, 0]);
        app.variax_mut().undo();
        assert_eq!(offsets(&app), [-2, 0, 0, 0, 0, 0]);

        let neck = app.variax().tuning_widgets["Neck"];
        let row_y = app.variax().tuning_widgets["Low E lane"].center().y;
        let marker = |offset| {
            Pos2::new(
                variax_workbench::ui::tuning_panel::scale_x(neck, offset),
                row_y,
            )
        };
        let start = marker(-2);
        let mid = marker(1);
        let final_pos = marker(6);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(start), pointer(start, true)],
        );
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(mid)]);
        assert_eq!(offsets(&app)[0], 1);
        // No intermediate move: the release frame must apply the final marker.
        frame(
            &ctx,
            &mut app,
            vec![
                pointer(final_pos, false),
                egui::Event::PointerMoved(marker(7)),
            ],
        );
        assert_eq!(offsets(&app)[0], 6);
        app.variax_mut().undo();
        assert_eq!(offsets(&app)[0], -2);
        drop(test_log);
        let (_, records) = capture.finish();
        let offset_edits: Vec<_> = records
            .iter()
            .filter(|r| r["action"]["id"] == "tuning_shifts")
            .map(|r| (r["action"]["new"].clone(), r["disposition"].clone()))
            .collect();
        assert_eq!(
            offset_edits,
            [
                (
                    serde_json::json!([-2, 0, 0, 0, 0, 0]),
                    serde_json::json!("applied")
                ),
                (
                    serde_json::json!([-3, -1, -1, -1, -1, -1]),
                    serde_json::json!("applied")
                ),
                (
                    serde_json::json!([-2, 0, 0, 0, 0, 0]),
                    serde_json::json!("applied")
                ),
                (
                    serde_json::json!([0, 0, 0, 0, 0, 0]),
                    serde_json::json!("applied")
                ),
            ]
        );
        let shifts: Vec<_> = records
            .iter()
            .filter(|r| r["action"]["id"] == "tuning_shift")
            .collect();
        let terminal = shifts.last().unwrap();
        assert_eq!(terminal["action"]["string"], 0);
        assert_eq!(terminal["action"]["old"], 1);
        assert_eq!(terminal["action"]["new"], 6);
        assert_eq!(terminal["action"]["release"], true);
        assert_eq!(terminal["disposition"], "applied");
        let shared_release: Vec<_> = records
            .iter()
            .filter(|row| {
                row["action"]["id"] == "tuning_shift_lane"
                    && row["action"]["string"] == "one"
                    && row["action"]["old"] == 1
                    && row["action"]["new"] == 6
            })
            .collect();
        assert_eq!(shared_release.len(), 1);
        assert_eq!(shared_release[0]["action"]["input"], "pointer");
        assert_eq!(shared_release[0]["disposition"], "accepted");
        assert!(
            !records
                .iter()
                .any(|row| row["action"]["id"] == "tuning_shift_lane" && row["action"]["new"] == 7)
        );
        assert_eq!(shifts[shifts.len() - 2]["operation"], terminal["operation"]);

        let document = app.variax_mut().document.as_mut().unwrap();
        document.select(0, 4).unwrap();
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![]);
        click(&ctx, &mut app, "Lock");
        assert!(app.variax().link_tuning_mix);
        let start = app.variax().tuning_widgets["Low E mix"].center();
        let end = start + egui::vec2(18.0, 0.0);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(start), pointer(start, true)],
        );
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(end)]);
        frame(&ctx, &mut app, vec![pointer(end, false)]);
        let changed = app.variax().float(TUNING, MIX).unwrap();
        assert_ne!(changed, 0.5);
        assert!((MIX..MIX + 6).all(|id| app.variax().float(TUNING, id) == Some(changed)));
        let precise_mix = 0.627_f32;
        app.variax_mut()
            .change(|preset| preset.set_parameter(TUNING, MIX, 1, precise_mix.to_bits()));
        let before = app.variax().document.as_ref().unwrap().as_bytes().to_vec();
        frame(&ctx, &mut app, vec![]);
        let enter = || egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        click(&ctx, &mut app, "Low E mix");
        frame(&ctx, &mut app, vec![enter()]);
        assert_eq!(app.variax().document.as_ref().unwrap().as_bytes(), before);

        click(&ctx, &mut app, "Low E mix");
        frame(&ctx, &mut app, vec![egui::Event::Text("75%".into())]);
        assert_eq!(app.variax().document.as_ref().unwrap().as_bytes(), before);
        frame(&ctx, &mut app, vec![enter()]);
        assert!((MIX..MIX + 6).all(|id| app.variax().float(TUNING, id) == Some(0.75)));
        app.variax_mut().undo();
        assert_eq!(app.variax().document.as_ref().unwrap().as_bytes(), before);
        assert_eq!(app.variax().tab, Tab::Controls);
    }
}
