//! Shared geometry for the Variax editor body, inspector, and tuning band.
//!
//! Sizes are logical points. They do not depend on pixels per point.
//! [`body_canvas::fitted_stage`] supplies the one scale. This module does not
//! move pickup inches, change hit testing, or paint the shell.
//!
//! [`bottom_band_regions`] is the full-width layout contract for #280.
//! The editor supplies the clipped workspace below the family header. Body,
//! inspector and tuning children use their returned rects as layout and clip
//! bounds. The inspector and tuning content can scroll independently.
//!
//! [`editor_regions`] also provides the side-by-side and stacked arrangement.

use eframe::egui::{Pos2, Rect, Vec2, vec2};

use super::body_canvas::fitted_stage;

/// Compact Workbench tuning-strip geometry, in logical points.
///
/// The status is outside the band; row rectangles overlay the fretboard diagram.
#[derive(Clone, Debug, PartialEq)]
pub struct TuningBandLayout {
    pub scale: f32,
    pub band: Rect,
    pub enable: Rect,
    pub presets: Rect,
    pub flat: Rect,
    pub sharp: Rect,
    pub fretboard: Rect,
    /// String, marker, and control row centres.
    pub row_centres: [f32; 6],
    pub rows: [Rect; 6],
    pub string_labels: [Rect; 6],
    pub shift_labels: [Rect; 6],
    pub note_labels: [Rect; 6],
    pub reset: Rect,
    pub twelve_string: Option<Rect>,
    pub twelve_rows: Option<[Rect; 6]>,
    pub status: Rect,
}

/// Fit the diagram and its controls together to the available region.
pub fn tuning_band_layout(available: Rect, twelve_string: bool) -> TuningBandLayout {
    let available = finite_workspace(available);
    const WIDTH: f32 = 829.0;
    const HEIGHT: f32 = 140.0;
    let fit = (available.width() / WIDTH).min(available.height() / HEIGHT);
    // Round inward so the last edge remains within the available rect.
    let scale = fit * (1.0 - f32::EPSILON * 4.0);
    let rect = |x: f32, y: f32, w: f32, h: f32| {
        Rect::from_min_size(available.min + vec2(x, y) * scale, vec2(w, h) * scale)
    };
    let row_top = [37.0, 48.0, 59.0, 70.0, 81.0, 92.0];
    TuningBandLayout {
        scale,
        band: rect(0.0, 0.0, WIDTH, 122.0),
        enable: rect(12.0, 7.0, 74.0, 20.0),
        presets: rect(109.0, 7.0, 69.0, 20.0),
        flat: rect(443.0, 7.0, 26.0, 25.0),
        sharp: rect(473.0, 7.0, 25.0, 24.0),
        fretboard: rect(119.0, 33.0, 708.0, 76.0),
        row_centres: row_top.map(|y| available.top() + (y + 5.0) * scale),
        rows: row_top.map(|y| rect(119.0, y, 708.0, 10.0)),
        string_labels: std::array::from_fn(|i| {
            if twelve_string {
                rect(69.0, row_top[i], 16.0, 10.0)
            } else {
                rect(40.0, row_top[i], 45.0, 10.0)
            }
        }),
        shift_labels: std::array::from_fn(|i| rect(85.0, row_top[i], 18.0, 10.0)),
        note_labels: std::array::from_fn(|i| rect(103.0, row_top[i], 16.0, 10.0)),
        reset: rect(84.0, 110.0, 35.0, 11.0),
        twelve_string: twelve_string.then(|| rect(0.0, 37.0, 69.0, 85.0)),
        twelve_rows: twelve_string
            .then(|| std::array::from_fn(|i| rect(0.0, row_top[i], 69.0, 10.0))),
        status: rect(13.0, 124.0, 735.0, 16.0),
    }
}

/// Family twelve-string column (`twelve_string::WIDTH`).
pub const TWELVE_STRING_COLUMN: f32 = 204.0;
/// String, Shift, and Note table inside the tuning frame (`88 + 148 + 40 + 16`).
pub const TUNING_TABLE_WIDTH: f32 = 292.0;
/// Tuning frame side margins (`12 + 12`) and the gap before the neck (`8`).
pub const TUNING_CHROME_WIDTH: f32 = 32.0;
/// Preferred narrowest semitone neck, in points.
pub const NECK_MIN: f32 = 220.0;
/// Widest semitone neck. A wider page does not stretch the scale past this.
pub const NECK_MAX: f32 = 420.0;
/// Gap between the body well and the inspector column.
pub const COLUMN_GAP: f32 = 16.0;
/// Design height of the six-string tuning block.
pub const TUNING_BLOCK_HEIGHT: f32 = 300.0;
/// Share of a stacked page given to the scrolling tuning band.
///
/// The body keeps the rest. An even split of the short twelve-string workspace
/// (944×297 under a 960×680 window) fitted the 426×412 photo to 145×141.
const STACK_TUNING_SHARE: f32 = 0.38;
/// Room for the tuning block and the two alternate-tuning notices below it.
pub const BOTTOM_TUNING_HEIGHT: f32 = 340.0;
/// Keep the inspector header and several rows usable above the tuning card.
const MIN_UPPER_ROW_HEIGHT: f32 = 120.0;
/// Inspector keeps at least this much width when the page can spare it.
pub const INSPECTOR_MIN_WIDTH: f32 = 320.0;
/// Side-by-side layout is used only when the body can keep this scale.
pub const SIDE_MIN_SCALE: f32 = 0.75;
/// Default shell window. The editor test reserves chrome below this.
pub const LAPTOP_WINDOW: Vec2 = vec2(1120.0, 760.0);
/// One-line footer. The merged shell stores this as its first-frame height.
pub const SHELL_FOOTER_HEIGHT: f32 = 29.0;
/// Title row plus the wrapped command row at the laptop width.
pub const SHELL_HEADER_ALLOWANCE: f32 = 96.0;
/// Bank strip, model row, and the export line under the wood header.
pub const GUITAR_HEADER_ALLOWANCE: f32 = 108.0;

/// Body, inspector, and tuning rects inside one workspace.
///
/// The origin is the workspace origin. Every size is in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorRegions {
    /// Fitted photo. One scale, the same aspect as the requested art.
    pub body_art: Vec2,
    /// Well for the body canvas. Same size as [`Self::body_art`].
    pub body: Rect,
    /// Inspector column to the right of the body.
    pub inspector: Rect,
    /// Tuning band, including the twelve-string column when that width is set.
    pub tuning: Rect,
    /// Zero when the twelve-string section is unavailable.
    pub twelve_string_width: f32,
}

/// Width reserved for Mix and Detune. Zero collapses the unavailable section.
pub fn twelve_string_column(available: bool) -> f32 {
    if available { TWELVE_STRING_COLUMN } else { 0.0 }
}

/// Preferred outer width of the tuning band: `(minimum, maximum)`.
///
/// The minimum is the table, the frame, [`NECK_MIN`], and the twelve-string
/// column when `twelve_string` is set. A page narrower than the minimum keeps
/// the table and lets the neck shrink; see [`contained_tuning_width`].
pub fn tuning_width_bounds(twelve_string: bool) -> (f32, f32) {
    let fixed = twelve_string_column(twelve_string) + TUNING_TABLE_WIDTH + TUNING_CHROME_WIDTH;
    (fixed + NECK_MIN, fixed + NECK_MAX)
}

/// Tuning width for a row that is `available_width` points wide.
///
/// The result is never wider than the neck cap, and never wider than the row.
pub fn contained_tuning_width(available_width: f32, twelve_string: bool) -> f32 {
    let available = finite_extent(available_width);
    let (_, preferred_max) = tuning_width_bounds(twelve_string);
    available.min(preferred_max)
}

/// Workspace under the guitar header at [`LAPTOP_WINDOW`].
///
/// Header and footer allowances match the merged shell. The guitar-header
/// allowance is the wood bank row plus the export line.
pub fn laptop_workspace() -> Rect {
    let height =
        LAPTOP_WINDOW.y - SHELL_HEADER_ALLOWANCE - SHELL_FOOTER_HEIGHT - GUITAR_HEADER_ALLOWANCE;
    Rect::from_min_size(Pos2::ZERO, vec2(LAPTOP_WINDOW.x, height))
}

/// Lay out the body and inspector above a full-width, bottom-aligned tuning band.
///
/// Fit the body at no more than its native art size. Give tuning room for
/// the six strings and their controls, with scrolling when the workspace is
/// too short. The twelve-string column uses space inside the same band.
pub fn bottom_band_regions(workspace: Rect, art: Vec2, twelve_string: bool) -> EditorRegions {
    let workspace = finite_workspace(workspace);
    let gap = COLUMN_GAP.min(workspace.height() * 0.25);
    let usable_height = workspace.height() - gap;
    let upper_minimum = MIN_UPPER_ROW_HEIGHT.min(usable_height * 0.5);
    let available = Rect::from_min_size(
        workspace.min,
        vec2(workspace.width(), usable_height - upper_minimum),
    );
    let band = tuning_band_layout(available, twelve_string);
    let desired_height = band.status.bottom() - available.top() + 24.0;
    let tuning_height = desired_height.min(usable_height - upper_minimum);
    let tuning = Rect::from_min_max(
        Pos2::new(workspace.left(), workspace.bottom() - tuning_height),
        workspace.max,
    );
    let top = Rect::from_min_max(
        workspace.min,
        Pos2::new(workspace.right(), tuning.top() - gap),
    );
    let art = finite_art(art);
    let (body, inspector) = body_and_inspector(top, art, art);
    EditorRegions {
        body_art: body.size(),
        body,
        inspector,
        tuning,
        twelve_string_width: twelve_string_column(twelve_string),
    }
}

/// Place the body, the inspector, and the tuning band in `workspace`.
///
/// When the body can stay at [`SIDE_MIN_SCALE`] while the tuning column keeps
/// its preferred minimum, the body uses the full workspace height and the
/// tuning band sits in the right column. Otherwise the tuning band sits along
/// the bottom at a contained width and the body uses the band above it.
pub fn editor_regions(workspace: Rect, art: Vec2, twelve_string: bool) -> EditorRegions {
    let art = finite_art(art);
    let workspace = finite_workspace(workspace);
    side_regions(workspace, art, twelve_string)
        .unwrap_or_else(|| stack_regions(workspace, art, twelve_string))
}

fn side_regions(workspace: Rect, art: Vec2, twelve_string: bool) -> Option<EditorRegions> {
    let (preferred_min, _) = tuning_width_bounds(twelve_string);
    let width = workspace.width();
    let height = workspace.height();
    let max_body_w = width - COLUMN_GAP - preferred_min;
    if max_body_w < 1.0 {
        return None;
    }
    let fitted = fit_inside(art, vec2(max_body_w, height));
    let scale = fitted.x / art.x;
    if !scale.is_finite() || scale < SIDE_MIN_SCALE {
        return None;
    }
    let column_left = workspace.left() + fitted.x + COLUMN_GAP;
    let column_width = workspace.right() - column_left;
    if column_width + 0.5 < preferred_min {
        return None;
    }
    let tune_h = tuning_block_height(height);
    let inspector_h = height - tune_h - COLUMN_GAP;
    if inspector_h < 80.0 {
        return None;
    }
    let body = Rect::from_min_size(workspace.min, fitted);
    let tuning_w = contained_tuning_width(column_width, twelve_string);
    let tuning = Rect::from_min_size(
        Pos2::new(column_left, workspace.bottom() - tune_h),
        vec2(tuning_w, tune_h),
    );
    let inspector = Rect::from_min_max(
        Pos2::new(column_left, workspace.top()),
        Pos2::new(workspace.right(), tuning.top() - COLUMN_GAP),
    );
    Some(EditorRegions {
        body_art: fitted,
        body,
        inspector,
        tuning,
        twelve_string_width: twelve_string_column(twelve_string),
    })
}

fn stack_regions(workspace: Rect, art: Vec2, twelve_string: bool) -> EditorRegions {
    let width = workspace.width();
    let height = workspace.height();
    let (top_h, tune_h) = stacked_heights(height);
    let tuning_w = contained_tuning_width(width, twelve_string);
    let tuning = Rect::from_min_size(
        Pos2::new(workspace.left(), workspace.bottom() - tune_h),
        vec2(tuning_w, tune_h),
    );
    let top = Rect::from_min_size(workspace.min, vec2(width, top_h));
    let (body, inspector) = body_and_inspector(top, art, Vec2::INFINITY);
    EditorRegions {
        body_art: body.size(),
        body,
        inspector,
        tuning,
        twelve_string_width: twelve_string_column(twelve_string),
    }
}

/// Fit the body within the row and reserve the remaining width for the inspector.
pub fn body_and_inspector(top: Rect, art: Vec2, art_limit: Vec2) -> (Rect, Rect) {
    let width = top.width();
    let gap = COLUMN_GAP.min(width * 0.25);
    let inspector_budget = INSPECTOR_MIN_WIDTH.min(width * 0.46);
    let body_budget = width - gap - inspector_budget;
    let fitted = fit_inside(art, vec2(body_budget, top.height()).min(art_limit));
    let body = Rect::from_min_size(top.min, fitted);
    let inspector = Rect::from_min_max(Pos2::new(body.right() + gap, top.top()), top.max);
    (body, inspector)
}

fn tuning_block_height(workspace_height: f32) -> f32 {
    let room = (workspace_height - COLUMN_GAP - 80.0).max(1.0);
    TUNING_BLOCK_HEIGHT.min(room).max(1.0)
}

fn stacked_heights(height: f32) -> (f32, f32) {
    if height <= COLUMN_GAP + 2.0 {
        let half = (height * 0.5).max(1.0);
        return (half, half);
    }
    let inner = height - COLUMN_GAP;
    let tuning = TUNING_BLOCK_HEIGHT.min(inner * STACK_TUNING_SHARE).max(1.0);
    let top = (inner - tuning).max(1.0);
    (top, tuning)
}

/// `fitted_stage` can land a fraction past the budget. Scale back on that axis.
fn fit_inside(art: Vec2, budget: Vec2) -> Vec2 {
    let fitted = fitted_stage(art, budget);
    let fix = (budget.x / fitted.x).min(budget.y / fitted.y).min(1.0);
    if fix.is_finite() && fix > 0.0 {
        fitted * fix
    } else {
        fitted
    }
}

fn finite_art(art: Vec2) -> Vec2 {
    vec2(finite_extent(art.x), finite_extent(art.y))
}

fn finite_workspace(workspace: Rect) -> Rect {
    let width = finite_extent(workspace.width());
    let height = finite_extent(workspace.height());
    let origin = if workspace.min.x.is_finite() && workspace.min.y.is_finite() {
        workspace.min
    } else {
        Pos2::ZERO
    };
    Rect::from_min_size(origin, vec2(width, height))
}

fn finite_extent(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        1.0
    }
}

#[cfg(test)]
mod tuning_band_tests {
    use super::*;

    #[test]
    fn original_geometry_fits_windows_at_both_pixel_densities() {
        for size in [vec2(1120.0, 760.0), vec2(960.0, 680.0), vec2(1470.0, 866.0)] {
            for pixels_per_point in [1.0, 2.0] {
                for twelve in [false, true] {
                    let viewport = Rect::from_min_size(Pos2::ZERO, size);
                    let layout = tuning_band_layout(viewport, twelve);
                    assert!((layout.band.width() - viewport.width()).abs() < 0.01);
                    assert!(
                        (layout.fretboard.size() - vec2(708.0, 76.0) * layout.scale).length()
                            < 0.01
                    );
                    assert!(viewport.contains_rect(layout.status));
                    assert!(!layout.band.intersects(layout.status));
                    assert!(!layout.flat.intersects(layout.fretboard));
                    assert!(!layout.sharp.intersects(layout.fretboard));
                    for rect in [
                        layout.enable,
                        layout.presets,
                        layout.flat,
                        layout.sharp,
                        layout.fretboard,
                        layout.reset,
                    ]
                    .into_iter()
                    .chain(layout.rows)
                    .chain(layout.string_labels)
                    .chain(layout.shift_labels)
                    .chain(layout.note_labels)
                    .chain(layout.twelve_string)
                    {
                        assert!(layout.band.contains_rect(rect), "{rect:?}");
                        let physical = rect.size() * pixels_per_point;
                        assert!(physical.x.is_finite() && physical.y.is_finite());
                    }
                    if let Some(rows) = layout.twelve_rows {
                        for (row, label) in rows.into_iter().zip(layout.string_labels) {
                            assert!(layout.twelve_string.unwrap().contains_rect(row));
                            assert_eq!(row.center().y, label.center().y);
                            assert!(row.right() <= label.left());
                        }
                    }
                    for pair in layout.string_labels.windows(2) {
                        assert!(
                            ((pair[1].center().y - pair[0].center().y) - 11.0 * layout.scale).abs()
                                < 0.01
                        );
                        assert!(!pair[0].intersects(pair[1]));
                    }
                    for (index, row) in layout.rows.iter().enumerate() {
                        assert!(layout.fretboard.contains_rect(*row));
                        assert!((row.center().y - layout.row_centres[index]).abs() < 0.01);
                        assert_eq!(row.center().y, layout.string_labels[index].center().y);
                        assert_eq!(row.center().y, layout.shift_labels[index].center().y);
                        assert_eq!(row.center().y, layout.note_labels[index].center().y);
                    }
                }
            }
        }
    }

    #[test]
    fn short_viewport_scales_the_entire_strip_uniformly() {
        let available = Rect::from_min_size(Pos2::new(5.0, 7.0), vec2(600.0, 100.0));
        let layout = tuning_band_layout(available, true);
        assert!(layout.scale < 1.0);
        assert!(available.contains_rect(layout.band));
        assert!(available.contains_rect(layout.status));
        assert!(
            (layout.fretboard.width() / layout.fretboard.height() - 708.0 / 76.0).abs() < 0.001
        );
        assert!((layout.enable.height() - 20.0 * layout.scale).abs() < 0.001);
    }
}
