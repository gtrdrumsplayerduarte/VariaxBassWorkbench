//! Variax Bass read and write controls shared by the connection cards and Home.

use crate::{
    cli_device::bass::{self, Write},
    ui::theme,
};
use eframe::egui::{self, RichText};
use line6_devices::family::variax::bass::{BassSlot, LivePart, Read};

/// Current read or write state of one connected Variax Bass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BassReads {
    /// A new read or write can start now.
    pub enabled: bool,
    /// This model and firmware may use the write paths open in this build.
    pub writable: bool,
    /// What is running on this bass.
    pub running: Option<BassProgress>,
    /// The outcome of the last read or write of this bass.
    pub result: Option<Result<String, String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BassProgress {
    /// A read, and whether it was asked to stop.
    Reading { stopping: bool },
    /// A write. It is short and must finish.
    Writing,
}

impl BassProgress {
    pub fn label(self) -> &'static str {
        match self {
            Self::Reading { .. } => "Reading Variax Bass…",
            Self::Writing => "Writing to Variax Bass. Keep it connected…",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BassAction {
    Read(Read),
    Write(Write),
    Cancel,
}

/// The three approved reads. A read whose switch is closed stays disabled.
/// `writable` adds the writes, each disabled while its switch is closed.
pub fn bass_read_controls(ui: &mut egui::Ui, enabled: bool, writable: bool) -> Option<BassAction> {
    let mut chosen = None;
    let mut read_button = |ui: &mut egui::Ui, label: &str, read: Read| {
        if ui
            .add_enabled(
                enabled && bass::available(read),
                super::view::action_button(label),
            )
            .clicked()
        {
            chosen = Some(BassAction::Read(read));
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
    if writable {
        chosen = write_controls(ui, enabled)
            .map(BassAction::Write)
            .or(chosen);
    }
    if !bass::any_available() {
        ui.label("Variax Bass reads are unavailable in this build.");
    }
    chosen
}

fn write_controls(ui: &mut egui::Ui, enabled: bool) -> Option<Write> {
    let mut chosen = None;
    let mut write_button = |ui: &mut egui::Ui, label: &str, write: Write| {
        if ui
            .add_enabled(
                enabled && write.available(),
                super::view::action_button(label),
            )
            .clicked()
        {
            chosen = Some(write);
        }
    };
    ui.horizontal_wrapped(|ui| {
        ui.menu_button("Store in a slot…", |ui| {
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for slot in BassSlot::all_stored().filter(|slot| !slot.is_factory()) {
                        write_button(ui, &slot.to_string(), Write::Store(slot));
                    }
                });
        });
        ui.menu_button("Send to active sound…", |ui| {
            for part in LivePart::ALL {
                let label = match part {
                    LivePart::Filters => "Pickup filters",
                    LivePart::Levels => "String levels",
                    LivePart::Enables => "Block enables",
                };
                write_button(ui, label, Write::Live(part));
            }
        });
    });
    chosen
}

/// Progress of a running read with its Cancel button, or of a write.
pub fn bass_read_progress(ui: &mut egui::Ui, progress: BassProgress) -> Option<BassAction> {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(progress.label());
    });
    let BassProgress::Reading { stopping } = progress else {
        return None;
    };
    ui.add_enabled(!stopping, super::view::action_button("Cancel bass read"))
        .clicked()
        .then_some(BassAction::Cancel)
}

pub(super) fn card(ui: &mut egui::Ui, reads: &BassReads) -> Option<BassAction> {
    let mut chosen = bass_read_controls(ui, reads.enabled, reads.writable);
    if let Some(progress) = reads.running {
        chosen = chosen.or(bass_read_progress(ui, progress));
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
