//! Alternate-tuning panel from the approved mockups.
//!
//! The table is String, Shift, and Note, with optional Mix and Detune fields.
//! The caller chooses the string order. [`TuningRow::id`] comes back on each
//! event. Lock, Reset, the global ♭ / ♯ pair, and the −12…+12 neck report
//! events only. The caller owns the shifts, the note names, and the shift
//! text. Both layouts draw the semitone scale and strings natively.

use eframe::egui::{
    self, Align2, CornerRadius, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2, vec2,
};

use eframe::egui::emath::GuiRounding;
use eframe::egui::text::{CCursor, CCursorRange};

use crate::session_log::{
    DetuneCents, Disposition, Endpoint, MixFraction, Semitones, SharedWidget, TuningString,
};

use super::interaction::{self, DragValueInput, WidgetInput, button_input};
use super::theme::{
    self, AMBER, BODY, COMPACT, DIM, FOCUS, INK, LINE, MUTED, PANEL, RADIUS_PANEL, TARGET, TEXT,
};

pub const SEMITONE_MIN: i32 = -12;
pub const SEMITONE_MAX: i32 = 12;
/// Inset of the −12 and +12 lines from the neck ends, matching the mockup.
pub const SCALE_INSET: f32 = 18.0;
const NAME_W: f32 = 88.0;
const SHIFT_W: f32 = 148.0;
const NOTE_W: f32 = 40.0;
const MIX_W: f32 = 68.0;
const DETUNE_W: f32 = 106.0;
const TABLE_W: f32 = NAME_W + SHIFT_W + NOTE_W + 16.0;

const SCALE_LABELS: [(i32, &str); 7] = [
    (-12, "−12"),
    (-7, "−7"),
    (-5, "−5"),
    (0, "0"),
    (5, "+5"),
    (7, "+7"),
    (12, "+12"),
];

/// One string, already formatted by the caller.
pub struct TuningRow<'a> {
    /// Returned on events. The family uses its low-to-high string index.
    pub id: usize,
    pub name: &'a str,
    pub shift: i32,
    /// Shown in the shift column, for example `0 semitones`.
    pub shift_label: &'a str,
    pub note: &'a str,
}

/// The optional secondary-string settings for one row. Mix is a fraction
/// from zero to one. Detune is measured in cents. A missing value is shown
/// as unavailable.
pub struct TwelveStringRow {
    pub id: usize,
    pub mix: Option<f32>,
    pub detune: Option<f32>,
}

/// What the user did. A marker drag is [`TuningEvent::DragStarted`], one or
/// more [`TuningEvent::Shift`] values, then [`TuningEvent::DragFinished`],
/// so the caller can keep the whole drag as one undo step. A click on the
/// lane is a single [`TuningEvent::Shift`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TuningEvent {
    Enable,
    Presets,
    Lock(bool),
    Reset,
    FlattenAll,
    SharpenAll,
    DragStarted { id: usize },
    Shift { id: usize, semitones: i32 },
    Mix { id: usize, fraction: f32 },
    Detune { id: usize, cents: f32 },
    DragFinished { id: usize },
}

pub struct TuningPanel<'a> {
    rows: &'a [TuningRow<'a>],
    row_height: f32,
    original_band: bool,
    original_twelve: bool,
    twelve_string: Option<&'a [TwelveStringRow]>,
    enabled: bool,
    interactive: bool,
    lock_enabled: bool,
    locked: bool,
    presets_enabled: bool,
    transpose_enabled: bool,
    reset_enabled: bool,
}

impl<'a> TuningPanel<'a> {
    pub fn new(rows: &'a [TuningRow<'a>]) -> Self {
        Self {
            rows,
            row_height: TARGET,
            original_band: false,
            original_twelve: false,
            twelve_string: None,
            enabled: false,
            interactive: true,
            lock_enabled: false,
            locked: false,
            presets_enabled: true,
            transpose_enabled: true,
            reset_enabled: true,
        }
    }

    /// Fit the string rows in a short tuning band while keeping the tool buttons full size.
    pub fn compact_rows(mut self) -> Self {
        self.row_height = 26.0;
        self
    }

    /// Use the compact original-style six-string band.
    pub fn original_band(mut self) -> Self {
        self.original_band = true;
        self
    }

    /// Reserve the original compact twelve-string column inside the band.
    pub fn original_twelve(mut self) -> Self {
        self.original_band = true;
        self.original_twelve = true;
        self
    }

    /// Show Mix and Detune in addition to Shift for the given string IDs.
    pub fn twelve_string(mut self, values: &'a [TwelveStringRow]) -> Self {
        self.twelve_string = Some(values);
        self
    }

    /// Alternate tuning is on. Markers stay visible either way.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    /// Lock is enabled only for a twelve-string body with six mix controls.
    pub fn lock(mut self, enabled: bool, locked: bool) -> Self {
        self.lock_enabled = enabled;
        self.locked = locked;
        self
    }

    pub fn presets_enabled(mut self, enabled: bool) -> Self {
        self.presets_enabled = enabled;
        self
    }

    pub fn transpose_enabled(mut self, enabled: bool) -> Self {
        self.transpose_enabled = enabled;
        self
    }

    pub fn reset_enabled(mut self, enabled: bool) -> Self {
        self.reset_enabled = enabled;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> TuningOutput {
        if self.original_band {
            return self.show_original_band(ui);
        }
        let frame = egui::Frame::new()
            .fill(PANEL)
            .stroke(Stroke::new(1.0_f32, LINE))
            .corner_radius(CornerRadius::same(RADIUS_PANEL))
            .inner_margin(Margin::symmetric(12, 8));
        let inner = frame.show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(theme::SPACE_8, 0.0);
            ui.spacing_mut().button_padding = vec2(theme::SPACE_12, theme::SPACE_4);
            ui.spacing_mut().interact_size.y = TARGET;
            ui.horizontal_top(|ui| {
                let table = ui.vertical(|ui| {
                    let extra = if self.twelve_string.is_some() {
                        MIX_W + DETUNE_W + 2.0 * theme::SPACE_8
                    } else {
                        0.0
                    };
                    ui.set_width(TABLE_W + extra);
                    self.table(ui)
                });
                let column_height = table.response.rect.height().max(1.0);
                let (column, _) = ui.allocate_exact_size(
                    vec2(ui.available_width().max(48.0), column_height),
                    Sense::hover(),
                );
                let neck = neck_rect(column, &table.inner.rows, self.row_height);
                let scale = NeckScale::standard(neck);
                let (flat, sharp, flattened, sharpened) =
                    accidentals(ui, &self, neck, table.inner.tools_y);
                paint_neck(
                    ui,
                    scale,
                    table.inner.rows.iter().map(|row| (row.y, row.low)),
                );
                let mut events = table.inner.events;
                if flattened {
                    events.push(TuningEvent::FlattenAll);
                }
                if sharpened {
                    events.push(TuningEvent::SharpenAll);
                }
                let mut rows = Vec::new();
                for row in &table.inner.rows {
                    let lane = Rect::from_center_size(
                        Pos2::new(neck.center().x, row.y),
                        vec2(neck.width(), self.row_height),
                    );
                    if let Some(event) = lane_input(ui, &self, row, scale, lane) {
                        events.extend(event);
                    }
                    rows.push(TuningRowGeom {
                        id: row.id,
                        y: row.y,
                        lane,
                        shift_cell: row.shift_cell,
                        mix_cell: row.mix_cell,
                        detune_cell: row.detune_cell,
                    });
                }
                paint_labels(ui, scale, table.inner.footer_y, COMPACT);
                TablePaint {
                    events,
                    enable: table.inner.enable,
                    presets: table.inner.presets,
                    lock: table.inner.lock,
                    reset: table.inner.reset,
                    flat,
                    sharp,
                    neck,
                    rows,
                }
            })
            .inner
        });
        let painted = inner.inner;
        TuningOutput {
            events: painted.events,
            enable: painted.enable,
            presets: painted.presets,
            lock: painted.lock,
            reset: painted.reset,
            flat: painted.flat,
            sharp: painted.sharp,
            neck: painted.neck,
            rows: painted.rows,
            twelve_band: None,
            scale: NeckScale::standard(painted.neck),
        }
    }
}

pub struct TuningOutput {
    pub events: Vec<TuningEvent>,
    pub enable: Rect,
    pub presets: Rect,
    pub lock: Rect,
    pub reset: Rect,
    pub flat: Rect,
    pub sharp: Rect,
    pub neck: Rect,
    pub rows: Vec<TuningRowGeom>,
    pub twelve_band: Option<super::editor_layout::TuningBandLayout>,
    scale: NeckScale,
}

impl TuningOutput {
    /// Convert a pointer position on this panel to its nearest semitone.
    pub fn semitone_at(&self, x: f32) -> i32 {
        self.scale.semitone_at(x)
    }
}

pub struct TuningRowGeom {
    pub id: usize,
    pub y: f32,
    pub lane: Rect,
    pub shift_cell: Rect,
    pub mix_cell: Option<Rect>,
    pub detune_cell: Option<Rect>,
}

struct LaidRow {
    id: usize,
    y: f32,
    low: bool,
    shift_cell: Rect,
    mix_cell: Option<Rect>,
    detune_cell: Option<Rect>,
}

struct TableInner {
    events: Vec<TuningEvent>,
    enable: Rect,
    presets: Rect,
    lock: Rect,
    reset: Rect,
    tools_y: f32,
    footer_y: f32,
    rows: Vec<LaidRow>,
}

struct TablePaint {
    events: Vec<TuningEvent>,
    enable: Rect,
    presets: Rect,
    lock: Rect,
    reset: Rect,
    flat: Rect,
    sharp: Rect,
    neck: Rect,
    rows: Vec<TuningRowGeom>,
}

impl TuningPanel<'_> {
    fn enable_label(&self) -> &'static str {
        if self.enabled { "Disable" } else { "Enable" }
    }

    fn show_original_band(&self, ui: &mut egui::Ui) -> TuningOutput {
        use super::editor_layout::tuning_band_layout;
        let mut band = tuning_band_layout(ui.available_rect_before_wrap(), self.original_twelve);
        let snap = |rect: Rect| rect.round_to_pixels(ui.ctx().pixels_per_point());
        band.band = snap(band.band);
        band.enable = snap(band.enable);
        band.presets = snap(band.presets);
        band.flat = snap(band.flat);
        band.sharp = snap(band.sharp);
        band.reset = snap(band.reset);
        band.rows = band.rows.map(snap);
        band.string_labels = band.string_labels.map(snap);
        band.shift_labels = band.shift_labels.map(snap);
        band.note_labels = band.note_labels.map(snap);
        let pixels_per_point = ui.ctx().pixels_per_point();
        band.row_centres = band
            .row_centres
            .map(|y| (y * pixels_per_point).round() / pixels_per_point);
        ui.allocate_exact_size(band.band.size(), Sense::hover());
        let mut events = Vec::new();
        let button = |ui: &mut egui::Ui, rect: Rect, text: &str, enabled: bool, selected: bool| {
            ui.add_enabled_ui(enabled, |ui| {
                ui.spacing_mut().interact_size = Vec2::ZERO;
                ui.spacing_mut().button_padding = Vec2::ZERO;
                ui.put(
                    rect,
                    egui::Button::new(RichText::new(text).size(10.0 * band.scale))
                        .selected(selected),
                )
            })
            .inner
        };
        let enable = button(
            ui,
            band.enable,
            self.enable_label(),
            self.interactive,
            self.enabled,
        );
        if let Some(input) = button_input(&enable) {
            events.push(TuningEvent::Enable);
            record(
                ui,
                SharedWidget::TuningEnable {
                    old: self.enabled,
                    new: !self.enabled,
                },
                input,
            );
        }
        let presets = button(
            ui,
            band.presets,
            "Presets",
            self.interactive && self.presets_enabled,
            false,
        );
        if let Some(input) = button_input(&presets) {
            events.push(TuningEvent::Presets);
            record(ui, SharedWidget::TuningPresets, input);
        }
        let flat = button(
            ui,
            band.flat,
            "",
            self.interactive && self.transpose_enabled,
            false,
        );
        paint_accidental(ui, &flat, band.scale, false);
        if let Some(input) = button_input(&flat) {
            events.push(TuningEvent::FlattenAll);
            record(ui, SharedWidget::TuningFlatten, input);
        }
        let sharp = button(
            ui,
            band.sharp,
            "",
            self.interactive && self.transpose_enabled,
            false,
        );
        paint_accidental(ui, &sharp, band.scale, true);
        if let Some(input) = button_input(&sharp) {
            events.push(TuningEvent::SharpenAll);
            record(ui, SharedWidget::TuningSharpen, input);
        }
        let lock = if self.original_twelve {
            let rect = Rect::from_min_size(
                band.band.min + vec2(0.0, 106.0) * band.scale,
                vec2(30.0, 14.0) * band.scale,
            );
            let response = button(
                ui,
                rect,
                "Lock",
                self.interactive && self.lock_enabled,
                self.locked,
            )
            .on_hover_text("Link all twelve-string mix controls");
            if let Some(input) = button_input(&response) {
                events.push(TuningEvent::Lock(!self.locked));
                record(
                    ui,
                    SharedWidget::TuningMixLock {
                        old: self.locked,
                        new: !self.locked,
                    },
                    input,
                );
            }
            response.rect
        } else {
            Rect::NOTHING
        };
        let reset = button(
            ui,
            band.reset,
            "Reset",
            self.interactive && self.reset_enabled,
            false,
        );
        if let Some(input) = button_input(&reset) {
            events.push(TuningEvent::Reset);
            record(ui, SharedWidget::TuningReset, input);
        }
        let scale = NeckScale {
            rect: band.fretboard,
            factor: band.scale,
        };
        paint_neck(
            ui,
            scale,
            band.row_centres
                .into_iter()
                .enumerate()
                .map(|(i, y)| (y, i >= 4)),
        );
        paint_labels(
            ui,
            scale,
            band.fretboard.bottom() + 5.5 * band.scale,
            8.0 * band.scale,
        );
        let mut rows = Vec::new();
        for (index, row) in self.rows.iter().take(6).enumerate() {
            let font = FontId::proportional(8.0 * band.scale);
            ui.painter().text(
                band.string_labels[index].center(),
                Align2::CENTER_CENTER,
                if self.original_twelve {
                    row.name.rsplit(' ').next().unwrap_or(row.name)
                } else {
                    row.name
                },
                font.clone(),
                TEXT,
            );
            ui.painter().text(
                band.note_labels[index].center(),
                Align2::CENTER_CENTER,
                row.note,
                font,
                TEXT,
            );
            let rect = band.shift_labels[index];
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("shift", row.id))
                    .max_rect(rect),
            );
            child.spacing_mut().interact_size = rect.size();
            child.spacing_mut().button_padding = Vec2::ZERO;
            child.style_mut().override_font_id = Some(FontId::proportional(8.0 * band.scale));
            let shift_text = row.shift.to_string();
            let (shift_cell, value) = value_cell(
                &mut child,
                rect.width(),
                Some(f64::from(row.shift)),
                CellFormat::Shift(&shift_text),
                TuningString::from_index(row.id),
                self.interactive,
            );
            if let Some(value) = value {
                events.push(TuningEvent::Shift {
                    id: row.id,
                    semitones: value as i32,
                });
            }
            let laid = LaidRow {
                id: row.id,
                y: band.row_centres[index],
                low: false,
                shift_cell,
                mix_cell: None,
                detune_cell: None,
            };
            if let Some(input) = lane_input(ui, self, &laid, scale, band.rows[index]) {
                events.extend(input);
            }
            rows.push(TuningRowGeom {
                id: row.id,
                y: laid.y,
                lane: band.rows[index],
                shift_cell,
                mix_cell: None,
                detune_cell: None,
            });
        }
        TuningOutput {
            events,
            enable: enable.rect,
            presets: presets.rect,
            lock,
            reset: reset.rect,
            flat: flat.rect,
            sharp: sharp.rect,
            neck: band.fretboard,
            rows,
            twelve_band: self.original_twelve.then_some(band),
            scale,
        }
    }

    fn table(&self, ui: &mut egui::Ui) -> TableInner {
        let mut events = Vec::new();
        let tools = ui.horizontal(|ui| {
            ui.set_min_height(TARGET);
            let enable = text_button(
                ui,
                self.enable_label(),
                self.interactive,
                self.enabled,
                if self.enabled {
                    "Turn off alternate tuning"
                } else {
                    "Turn on alternate tuning"
                },
            );
            if let Some(input) = button_input(&enable) {
                events.push(TuningEvent::Enable);
                record(
                    ui,
                    SharedWidget::TuningEnable {
                        old: self.enabled,
                        new: !self.enabled,
                    },
                    input,
                );
            }
            let presets = text_button(
                ui,
                "Presets",
                self.interactive && self.presets_enabled,
                false,
                "",
            );
            if let Some(input) = button_input(&presets) {
                events.push(TuningEvent::Presets);
                record(ui, SharedWidget::TuningPresets, input);
            }
            (enable.rect, presets.rect, ui.min_rect().center().y)
        });
        ui.add_space(4.0);
        header(ui, self.twelve_string.is_some());
        let tool_height = ui.spacing().interact_size.y;
        ui.spacing_mut().interact_size.y = self.row_height;
        let mut rows = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            let mut layout = self.string_row(ui, row, &mut events);
            layout.low = index + 2 >= self.rows.len() && self.rows.len() >= 2;
            rows.push(layout);
        }
        ui.spacing_mut().interact_size.y = tool_height;
        ui.add_space(4.0);
        let footer = ui.horizontal(|ui| {
            ui.set_min_height(TARGET);
            let mut locked = self.locked;
            let can_lock = self.interactive && self.lock_enabled;
            let lock = ui
                .add_enabled(can_lock, egui::Checkbox::new(&mut locked, "Lock"))
                .on_hover_text("Link all twelve-string mix controls")
                .on_disabled_hover_text(
                    "Mix lock requires a twelve-string body and six mix controls",
                );
            reveal_on_focus(&lock);
            if can_lock && locked != self.locked {
                events.push(TuningEvent::Lock(locked));
                if let Some(input) = button_input(&lock) {
                    record(
                        ui,
                        SharedWidget::TuningMixLock {
                            old: self.locked,
                            new: locked,
                        },
                        input,
                    );
                }
            }
            let reset = text_button(
                ui,
                "Reset",
                self.interactive && self.reset_enabled,
                false,
                "Return all six strings to standard tuning",
            );
            if let Some(input) = button_input(&reset) {
                events.push(TuningEvent::Reset);
                record(ui, SharedWidget::TuningReset, input);
            }
            (lock.rect, reset.rect, ui.min_rect().center().y)
        });
        TableInner {
            events,
            enable: tools.inner.0,
            presets: tools.inner.1,
            lock: footer.inner.0,
            reset: footer.inner.1,
            tools_y: tools.inner.2,
            footer_y: footer.inner.2,
            rows,
        }
    }

    fn string_row(
        &self,
        ui: &mut egui::Ui,
        row: &TuningRow<'_>,
        events: &mut Vec<TuningEvent>,
    ) -> LaidRow {
        ui.horizontal(|ui| {
            ui.set_min_height(self.row_height);
            cell(ui, NAME_W, row.name);
            let (shift_cell, next_shift) = value_cell(
                ui,
                SHIFT_W,
                Some(f64::from(row.shift)),
                CellFormat::Shift(row.shift_label),
                TuningString::from_index(row.id),
                self.interactive,
            );
            if let Some(value) = next_shift {
                events.push(TuningEvent::Shift {
                    id: row.id,
                    semitones: value as i32,
                });
            }
            cell(ui, NOTE_W, row.note);
            let mut mix_cell = None;
            let mut detune_cell = None;
            if let Some(rows) = self.twelve_string {
                let values = rows.iter().find(|values| values.id == row.id);
                let mix = values.and_then(|values| values.mix).map(f64::from);
                let detune = values.and_then(|values| values.detune).map(f64::from);
                let string = TuningString::from_index(row.id);
                let (rect, value) =
                    value_cell(ui, MIX_W, mix, CellFormat::Mix, string, self.interactive);
                mix_cell = Some(rect);
                if let Some(value) = value {
                    events.push(TuningEvent::Mix {
                        id: row.id,
                        fraction: value as f32,
                    });
                }
                let (rect, value) = value_cell(
                    ui,
                    DETUNE_W,
                    detune,
                    CellFormat::Detune,
                    string,
                    self.interactive,
                );
                detune_cell = Some(rect);
                if let Some(value) = value {
                    events.push(TuningEvent::Detune {
                        id: row.id,
                        cents: value as f32,
                    });
                }
            }
            LaidRow {
                id: row.id,
                y: ui.min_rect().center().y,
                low: false,
                shift_cell,
                mix_cell,
                detune_cell,
            }
        })
        .inner
    }
}

fn header(ui: &mut egui::Ui, twelve_string: bool) {
    ui.horizontal(|ui| {
        ui.set_min_height(18.0);
        let number_columns = [(MIX_W, "Mix"), (DETUNE_W, "Detune")];
        let extra = if twelve_string {
            number_columns.as_slice()
        } else {
            &[]
        };
        for (width, label) in [(NAME_W, "String"), (SHIFT_W, "Shift"), (NOTE_W, "Note")]
            .into_iter()
            .chain(extra.iter().copied())
        {
            let (rect, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
            ui.painter().text(
                rect.left_center(),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(COMPACT),
                DIM,
            );
        }
    });
}

#[derive(Clone, Copy)]
enum CellFormat<'a> {
    Shift(&'a str),
    Mix,
    Detune,
}

impl CellFormat<'_> {
    fn widget(self, string: TuningString, old: f64, new: f64) -> Option<SharedWidget> {
        Some(match self {
            Self::Shift(_) => SharedWidget::TuningShiftField {
                string,
                old: Semitones::new(old as i32),
                new: Semitones::new(new as i32)?,
            },
            Self::Mix => SharedWidget::TuningMix {
                string,
                old: MixFraction::new(old as f32),
                new: MixFraction::new(new as f32)?,
            },
            Self::Detune => SharedWidget::TuningDetune {
                string,
                old: DetuneCents::new(old as f32),
                new: DetuneCents::new(new as f32)?,
            },
        })
    }

    fn range(self) -> std::ops::RangeInclusive<f64> {
        match self {
            Self::Shift(_) => f64::from(SEMITONE_MIN)..=f64::from(SEMITONE_MAX),
            Self::Mix => 0.0..=1.0,
            Self::Detune => -100.0..=100.0,
        }
    }

    fn label(self, value: f64, editing: bool) -> String {
        match self {
            Self::Shift(label) if !editing => label.to_owned(),
            Self::Shift(_) => {
                let sign = if value > 0.0 { "+" } else { "" };
                format!("{sign}{value:.0} semitones")
            }
            Self::Mix => format!("{:.0}%", ((value as f32).clamp(0.0, 1.0) * 100.0).trunc()),
            Self::Detune => {
                let decimals = if editing { 2 } else { 0 };
                let scale = if editing { 100.0 } else { 1.0 };
                let rounded = (value * scale).round() / scale + 0.0;
                let sign = if rounded > 0.0 { "+" } else { "" };
                format!("{sign}{rounded:.decimals$} cents")
            }
        }
    }

    fn parse(self, text: &str, stored: f64) -> Option<f64> {
        let text = text.trim();
        if text == self.label(stored, true) {
            return None;
        }
        let unit = match self {
            Self::Shift(_) => "semitones",
            Self::Mix => "%",
            Self::Detune => "cents",
        };
        let value: f64 = text
            .strip_suffix(unit)
            .unwrap_or(text)
            .trim()
            .replace('−', "-")
            .parse()
            .ok()?;
        if !value.is_finite() {
            return None;
        }
        Some(match self {
            Self::Shift(_) => value.round(),
            Self::Mix => value / 100.0,
            Self::Detune => value,
        })
    }
}

fn value_cell(
    ui: &mut egui::Ui,
    width: f32,
    stored: Option<f64>,
    format: CellFormat<'_>,
    string: Option<TuningString>,
    interactive: bool,
) -> (Rect, Option<f64>) {
    let height = ui.spacing().interact_size.y;
    let Some(stored) = stored.filter(|value| value.is_finite()) else {
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            "—",
            FontId::proportional(COMPACT),
            DIM,
        );
        return (rect, None);
    };
    let interactive = interactive && ui.is_enabled();
    let mut value = stored;
    let range = format.range();
    let (response, input) = ui
        .allocate_ui_with_layout(
            vec2(width, height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().interact_size = vec2(width, height);
                ui.spacing_mut().button_padding.x = if width < 40.0 { 0.0 } else { 8.0 };
                ui.style_mut().drag_value_text_style = egui::TextStyle::Body;
                let id = ui.next_auto_id();
                let editing = interactive && ui.memory(|memory| memory.has_focus(id));
                let provenance = DragValueInput::capture(ui, id);
                let speed = match format {
                    CellFormat::Mix => 0.01,
                    _ => 1.0,
                };
                let response = ui.add_enabled(
                    interactive,
                    egui::DragValue::new(&mut value)
                        .range(range.clone())
                        .speed(speed)
                        .clamp_existing_to_range(false)
                        .custom_formatter(move |value, _| format.label(value, editing))
                        .custom_parser(move |text| format.parse(text, stored))
                        .update_while_editing(false),
                );
                // DragValue selects the compact label on click. Extend that
                // selection to the longer text shown on entry.
                if matches!(format, CellFormat::Detune | CellFormat::Shift(_))
                    && !editing
                    && response.has_focus()
                    && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), response.id)
                {
                    let end = CCursor::new(format.label(stored, true).chars().count());
                    state
                        .cursor
                        .set_char_range(Some(CCursorRange::two(CCursor::new(0), end)));
                    egui::TextEdit::store_state(ui.ctx(), response.id, state);
                }
                let input = provenance.classify(&response);
                (response, input)
            },
        )
        .inner;
    reveal_on_focus(&response);
    let changed = if interactive && value != stored {
        let value = value.clamp(*range.start(), *range.end());
        let value = match format {
            CellFormat::Shift(_) => value.round(),
            _ => f64::from(value as f32),
        };
        (value != stored).then_some(value)
    } else {
        None
    };
    if let Some(string) = string
        && let Some(value) = changed
        && let Some(widget) = format.widget(string, stored, value)
    {
        record(ui, widget, input);
    }
    (response.rect, changed)
}

fn record(ui: &egui::Ui, widget: SharedWidget, input: WidgetInput) {
    interaction::record(
        ui.ctx(),
        Endpoint::Variax,
        widget,
        input,
        Disposition::Accepted,
    );
}

fn cell(ui: &mut egui::Ui, width: f32, text: &str) {
    let (rect, _) =
        ui.allocate_exact_size(vec2(width, ui.spacing().interact_size.y), Sense::hover());
    ui.painter().text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(COMPACT),
        TEXT,
    );
}

fn text_button(
    ui: &mut egui::Ui,
    label: &str,
    enabled: bool,
    selected: bool,
    tip: &str,
) -> egui::Response {
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).size(BODY))
            .min_size(vec2(TARGET, TARGET))
            .selected(selected),
    );
    reveal_on_focus(&response);
    if tip.is_empty() {
        response
    } else {
        response.on_hover_text(tip).on_disabled_hover_text(tip)
    }
}

fn reveal_on_focus(response: &egui::Response) {
    // A pointer click can also enter a value cell. Keep its scroll position.
    if response.gained_focus()
        && !response.interact_rect.contains_rect(response.rect)
        && !response.clicked_by(egui::PointerButton::Primary)
    {
        response.scroll_to_me_animation(
            Some(egui::Align::Center),
            egui::style::ScrollAnimation::none(),
        );
    }
}

#[derive(Clone, Copy)]
struct NeckScale {
    rect: Rect,
    factor: f32,
}

impl NeckScale {
    fn standard(rect: Rect) -> Self {
        Self { rect, factor: 1.0 }
    }

    fn span(self) -> (f32, f32) {
        let inset = SCALE_INSET * self.factor;
        (
            self.rect.left() + inset,
            (self.rect.width() - 2.0 * inset).max(1.0),
        )
    }

    fn x(self, semitone: i32) -> f32 {
        let semitone = semitone.clamp(SEMITONE_MIN, SEMITONE_MAX);
        let (left, width) = self.span();
        left + width * (semitone - SEMITONE_MIN) as f32 / (SEMITONE_MAX - SEMITONE_MIN) as f32
    }

    fn semitone_at(self, x: f32) -> i32 {
        if !x.is_finite() {
            return 0;
        }
        let (left, width) = self.span();
        let t = (x - left) / width * (SEMITONE_MAX - SEMITONE_MIN) as f32 + SEMITONE_MIN as f32;
        t.round().clamp(SEMITONE_MIN as f32, SEMITONE_MAX as f32) as i32
    }
}

/// Horizontal center of one semitone on the standard diagram.
pub fn scale_x(neck: Rect, semitone: i32) -> f32 {
    NeckScale::standard(neck).x(semitone)
}

/// Nearest semitone on the standard diagram, clamped to −12…+12.
pub fn semitone_at(neck: Rect, x: f32) -> i32 {
    NeckScale::standard(neck).semitone_at(x)
}

/// The 14px marker, with a 32px hit target so it meets the control size.
pub fn marker_center(neck: Rect, row_y: f32, semitone: i32) -> Pos2 {
    Pos2::new(scale_x(neck, semitone), row_y)
}

pub fn marker_hit(pointer: Pos2, center: Pos2) -> bool {
    pointer.is_finite() && center.is_finite() && pointer.distance(center) <= TARGET * 0.5
}

fn neck_rect(column: Rect, rows: &[LaidRow], row_height: f32) -> Rect {
    let Some(first) = rows.first() else {
        return Rect::from_min_size(
            Pos2::new(column.left(), column.top() + TARGET),
            Vec2::new(column.width(), (column.height() - TARGET).max(TARGET)),
        );
    };
    let last = rows.last().unwrap_or(first);
    Rect::from_min_max(
        Pos2::new(column.left(), first.y - row_height * 0.5),
        Pos2::new(column.right(), last.y + row_height * 0.5),
    )
}

fn accidentals(
    ui: &mut egui::Ui,
    panel: &TuningPanel<'_>,
    neck: Rect,
    tools_y: f32,
) -> (Rect, Rect, bool, bool) {
    let enabled = panel.interactive && panel.transpose_enabled;
    let zero = scale_x(neck, 0);
    let flat = place_symbol(
        ui,
        Rect::from_center_size(Pos2::new(zero - 20.0, tools_y), Vec2::splat(TARGET)),
        "♭",
        enabled,
        "Lower every string by one semitone",
    );
    let sharp = place_symbol(
        ui,
        Rect::from_center_size(Pos2::new(zero + 20.0, tools_y), Vec2::splat(TARGET)),
        "♯",
        enabled,
        "Raise every string by one semitone",
    );
    let flat_input = button_input(&flat);
    let sharp_input = button_input(&sharp);
    if let Some(input) = flat_input {
        record(ui, SharedWidget::TuningFlatten, input);
    }
    if let Some(input) = sharp_input {
        record(ui, SharedWidget::TuningSharpen, input);
    }
    (
        flat.rect,
        sharp.rect,
        flat_input.is_some(),
        sharp_input.is_some(),
    )
}

fn place_symbol(
    ui: &mut egui::Ui,
    rect: Rect,
    label: &str,
    enabled: bool,
    tip: &str,
) -> egui::Response {
    let mut builder = egui::UiBuilder::new().id_salt(label).max_rect(rect).layout(
        egui::Layout::centered_and_justified(egui::Direction::TopDown),
    );
    if !enabled {
        builder = builder.disabled();
    }
    let response = ui
        .new_child(builder)
        .add_sized(
            rect.size(),
            egui::Button::new(RichText::new(label).size(18.0)).min_size(rect.size()),
        )
        .on_hover_text(tip)
        .on_disabled_hover_text(tip);
    reveal_on_focus(&response);
    response
}

// Draw the accidentals with the same strokes at every band scale.
fn paint_accidental(ui: &egui::Ui, response: &egui::Response, scale: f32, sharp: bool) {
    let label = if sharp {
        "Raise every string by one semitone"
    } else {
        "Lower every string by one semitone"
    };
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
    response
        .clone()
        .on_hover_text(label)
        .on_disabled_hover_text(label);
    let color = if response.enabled() {
        ui.style().interact(response).text_color()
    } else {
        DIM
    };
    let stroke = Stroke::new(1.35 * scale, color);
    let at = |x, y| response.rect.center() + vec2(x, y) * scale;
    let painter = ui.painter();
    if sharp {
        painter.line_segment([at(-2.0, -5.2), at(-2.0, 6.3)], stroke);
        painter.line_segment([at(2.0, -6.3), at(2.0, 5.2)], stroke);
        painter.line_segment([at(-4.7, -0.8), at(4.7, -3.0)], stroke);
        painter.line_segment([at(-4.7, 3.0), at(4.7, 0.8)], stroke);
    } else {
        painter.line_segment([at(-2.0, -6.5), at(-2.0, 5.5)], stroke);
        painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
            [at(-2.0, 0.0), at(4.0, -5.0), at(5.5, 0.5), at(-2.0, 5.5)],
            false,
            egui::Color32::TRANSPARENT,
            stroke,
        ));
    }
}

fn paint_neck(ui: &egui::Ui, scale: NeckScale, strings: impl IntoIterator<Item = (f32, bool)>) {
    let painter = ui.painter();
    for semitone in SEMITONE_MIN..=SEMITONE_MAX {
        let (width, color) = if semitone == 0 {
            (2.0, FOCUS)
        } else {
            (1.0, LINE)
        };
        painter.vline(
            scale.x(semitone),
            scale.rect.y_range(),
            Stroke::new(width * scale.factor, color),
        );
    }
    for (y, low) in strings {
        let width = if low { 2.0 } else { 1.0 };
        painter.hline(
            scale.x(SEMITONE_MIN)..=scale.x(SEMITONE_MAX),
            y,
            Stroke::new(width * scale.factor, MUTED),
        );
    }
}

fn paint_labels(ui: &egui::Ui, scale: NeckScale, footer_y: f32, font_size: f32) {
    let painter = ui.painter();
    for (semitone, label) in SCALE_LABELS {
        painter.text(
            Pos2::new(scale.x(semitone), footer_y),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(font_size),
            if semitone == 0 { FOCUS } else { MUTED },
        );
    }
}

#[derive(Clone, Copy)]
struct LaneDrag {
    last: i32,
}

fn lane_input(
    ui: &mut egui::Ui,
    panel: &TuningPanel<'_>,
    row: &LaidRow,
    scale: NeckScale,
    lane: Rect,
) -> Option<Vec<TuningEvent>> {
    let stored = panel.rows.iter().find(|item| item.id == row.id);
    let current = stored.map(|item| item.shift).unwrap_or(0);
    // Paint the stored shift using the same scale as the frets and hit testing.
    if let Some(item) = stored {
        let painter = ui.painter();
        let radius = if panel.original_band {
            4.0 * scale.factor
        } else {
            7.0
        };
        let center = Pos2::new(scale.x(item.shift), row.y);
        painter.circle(center, radius, AMBER, Stroke::new(2.0 * scale.factor, INK));
        painter.circle_stroke(center, radius + 1.0, Stroke::new(1.0_f32, FOCUS));
    }
    let id = ui.id().with(("tuning-lane", row.id));
    let sense = if panel.interactive {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let response = ui.interact(lane, id, sense).on_hover_text(format!(
        "Drag left or right to shift {}",
        stored.map(|item| item.name).unwrap_or("this string")
    ));
    reveal_on_focus(&response);
    if !panel.interactive {
        if ui.data(|data| data.get_temp::<LaneDrag>(id)).is_some() {
            ui.data_mut(|data| data.remove::<LaneDrag>(id));
            return Some(vec![TuningEvent::DragFinished { id: row.id }]);
        }
        return None;
    }
    let mut events = Vec::new();
    let pointer = response
        .interact_pointer_pos()
        .or_else(|| ui.input(|input| input.pointer.press_origin()));
    if let Some(mut drag) = ui.data(|data| data.get_temp::<LaneDrag>(id)) {
        // Later pointer motion in this frame can move the hover position.
        let sample = if response.drag_stopped_by(egui::PointerButton::Primary) {
            ui.input(|input| {
                input.events.iter().rev().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        ..
                    } => Some(*pos),
                    _ => None,
                })
            })
        } else if response.dragged() {
            pointer
        } else {
            None
        };
        if let Some(pos) = sample {
            push_shift(
                ui,
                &mut events,
                &mut drag,
                row.id,
                scale.semitone_at(pos.x),
                WidgetInput::Pointer,
            );
            ui.data_mut(|data| data.insert_temp(id, drag));
        }
        if response.drag_stopped() || !ui.input(|input| input.pointer.primary_down()) {
            ui.data_mut(|data| data.remove::<LaneDrag>(id));
            events.push(TuningEvent::DragFinished { id: row.id });
        }
        return Some(events).filter(|events| !events.is_empty());
    }
    if response.drag_started() {
        let mut drag = LaneDrag { last: current };
        events.push(TuningEvent::DragStarted { id: row.id });
        if let Some(pos) = pointer {
            push_shift(
                ui,
                &mut events,
                &mut drag,
                row.id,
                scale.semitone_at(pos.x),
                WidgetInput::Pointer,
            );
        }
        ui.data_mut(|data| data.insert_temp(id, drag));
        return Some(events);
    }
    if let Some(input) = button_input(&response)
        && let Some(pos) = pointer
    {
        push_shift(
            ui,
            &mut events,
            &mut LaneDrag { last: current },
            row.id,
            scale.semitone_at(pos.x),
            input,
        );
    }
    Some(events).filter(|events| !events.is_empty())
}

fn push_shift(
    ui: &egui::Ui,
    events: &mut Vec<TuningEvent>,
    drag: &mut LaneDrag,
    id: usize,
    semitones: i32,
    input: WidgetInput,
) {
    if semitones != drag.last {
        if let (Some(string), Some(new)) = (TuningString::from_index(id), Semitones::new(semitones))
        {
            record(
                ui,
                SharedWidget::TuningShiftLane {
                    string,
                    old: Semitones::new(drag.last),
                    new,
                },
                input,
            );
        }
        drag.last = semitones;
        events.push(TuningEvent::Shift { id, semitones });
    }
}
