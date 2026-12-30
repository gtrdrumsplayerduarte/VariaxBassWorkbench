//! Variax Bass read controls shared by the connection cards and Home.

use crate::{cli_device::bass, ui::theme};
use eframe::egui::{self, RichText};
use line6_devices::family::variax::bass::{BassSlot, Read};

/// Current read state of one connected Variax Bass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BassReads {
    /// A new read can start now.
    pub enabled: bool,
    /// A read of this bass is running, and whether it was asked to stop.
    pub running: Option<Stopping>,
    /// The outcome of the last read of this bass.
    pub result: Option<Result<String, String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopping(pub bool);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BassReadAction {
    Read(Read),
    Cancel,
}

/// The three approved reads. A read whose switch is closed stays disabled.
pub fn bass_read_controls(ui: &mut egui::Ui, enabled: bool) -> Option<BassReadAction> {
    let mut chosen = None;
    let mut read_button = |ui: &mut egui::Ui, label: &str, read: Read| {
        if ui
            .add_enabled(
                enabled && bass::available(read),
                super::view::action_button(label),
            )
            .clicked()
        {
            chosen = Some(BassReadAction::Read(read));
        }
    };
    ui.horizontal_wrapped(|ui| {
        read_button(ui, "Read active buffer…", Read::Current);
        ui.menu_button("Read one slot…", |ui| {
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for slot in BassSlot::all_stored() {
                        read_button(ui, &slot.to_string(), Read::Slot(slot));
                    }
                });
        });
        read_button(ui, "Read all slots…", Read::AllSlots);
    });
    if !bass::any_available() {
        ui.label("Variax Bass reads are unavailable in this build.");
    }
    chosen
}

/// Progress of a running read with its Cancel button.
pub fn bass_read_progress(ui: &mut egui::Ui, stopping: Stopping) -> Option<BassReadAction> {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label("Reading Variax Bass…");
    });
    ui.add_enabled(!stopping.0, super::view::action_button("Cancel bass read"))
        .clicked()
        .then_some(BassReadAction::Cancel)
}

pub(super) fn card(ui: &mut egui::Ui, reads: &BassReads) -> Option<BassReadAction> {
    let mut chosen = bass_read_controls(ui, reads.enabled);
    if let Some(stopping) = reads.running {
        chosen = chosen.or(bass_read_progress(ui, stopping));
    }
    match &reads.result {
        Some(Ok(message)) => {
            ui.label(message);
        }
        Some(Err(error)) => {
            ui.label(RichText::new(error).color(theme::DANGER));
        }
        None => {}
    }
    chosen
}
