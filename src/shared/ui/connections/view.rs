use std::time::Instant;

use eframe::egui::{self, Align2, Color32, Rect, RichText, Stroke, StrokeKind, vec2};

use super::{
    Attachment, BassAction, Connections, Detection, LibraryStatus, ReconnectStatus, Row, Status,
};
use crate::session_log::ConnectionCardState as Card;
use crate::ui::theme;

pub(super) const WINDOW_ID: &str = "device-connections";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    EnterWorkbench,
    EditOffline,
    OpenEditor(Attachment),
    OpenOfflineEditor(&'static str),
    RetryDetection,
    Retry(Attachment),
    RetryPodxtIdentity(Attachment),
    RetryGuitar(Attachment),
    AllowDownload(Attachment),
    SkipDownload(Attachment),
    OpenZadig,
    ShowDriverRestore,
    BassRead(Attachment, BassAction),
}

pub struct HomeRecovery {
    pub attachment: Attachment,
    pub status: Option<String>,
    pub enabled: bool,
}

#[derive(Clone, Copy)]
pub struct HomeFamily {
    pub id: &'static str,
    pub name: &'static str,
    pub editor: &'static str,
    pub artwork: Option<&'static str>,
    pub untested: bool,
}

fn home_family(row: &Row) -> Option<&'static str> {
    if row.device.name == "Variax USB Interface" {
        Some("variax-usb-interface")
    } else {
        row.device.offline_editor
    }
}

fn home_mark(family: Option<&str>) -> &'static str {
    match family {
        Some("podxt") => "PODxt",
        Some("variax" | "variax-usb-interface") => "Variax",
        _ => "HD",
    }
}

fn home_connected(row: &Row) -> bool {
    !row.presence_uncertain
        && matches!(
            row.status,
            Status::Connected
                | Status::Consent(_)
                | Status::Skipped(_)
                | Status::Waiting
                | Status::Reading { .. }
                | Status::Complete(_)
                | Status::Failed(_)
        )
}

/// The single Home card layout; callers supply only artwork and card content.
fn home_card<R>(
    ui: &mut egui::Ui,
    artwork: Option<&'static str>,
    mark: &'static str,
    paint: &mut impl FnMut(&egui::Ui, &'static str, Rect) -> bool,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let card = egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("home-card-content")
                .max_height(170.0)
                .min_scrolled_height(170.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        let (icon, _) =
                            ui.allocate_exact_size(vec2(48.0, 48.0), egui::Sense::hover());
                        if !artwork.is_some_and(|path| paint(ui, path, icon)) {
                            ui.painter().rect_filled(
                                icon,
                                theme::RADIUS_CONTROL,
                                ui.visuals().faint_bg_color,
                            );
                            ui.painter().text(
                                icon.center(),
                                Align2::CENTER_CENTER,
                                mark,
                                egui::FontId::proportional(theme::BODY),
                                theme::TEXT,
                            );
                        }
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width());
                            content(ui)
                        })
                        .inner
                    })
                    .inner
                })
                .inner
        });
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        let id = egui::Id::new("test-home-card-bounds");
        let mut bounds = data.get_temp::<Vec<Rect>>(id).unwrap_or_default();
        bounds.push(card.response.rect);
        data.insert_temp(id, bounds);
    });
    card.inner
}

/// Render connected and not-currently-connected supported device cards on Home.
pub fn show_home(
    ui: &mut egui::Ui,
    connections: &Connections,
    recovery: &[HomeRecovery],
    families: &[HomeFamily],
    mut paint: impl FnMut(&egui::Ui, &'static str, Rect) -> bool,
) -> Option<Action> {
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(egui::Id::new("test-home-card-bounds"), Vec::<Rect>::new())
    });
    ui.label(
        RichText::new("Connected devices")
            .size(theme::SECTION)
            .strong(),
    );
    let mut action = None;
    match &connections.detection {
        Detection::Failed(reason) => {
            ui.label("Device check failed");
            ui.label(RichText::new(reason).color(theme::DANGER));
            if ui.add(action_button("Retry")).clicked() {
                action = Some(Action::RetryDetection);
            }
        }
        Detection::Unavailable(reason) => {
            ui.label(reason);
        }
        _ => {}
    }
    for diagnostic in &connections.diagnostics {
        ui.label(RichText::new(diagnostic).color(theme::DANGER));
    }
    let connected: Vec<_> = connections
        .shown_rows()
        .filter(|row| home_connected(row) && home_family(row).is_some())
        .collect();
    if connected.is_empty() && matches!(connections.detection, Detection::Complete) {
        ui.label("No device connected");
    }
    let columns = (((ui.available_width() + theme::SPACE_16) / (240.0 + theme::SPACE_16)) as usize)
        .clamp(1, families.len().max(connected.len()).max(1));
    for chunk in connected.chunks(columns) {
        ui.columns(columns, |columns| {
            for (column, row) in columns.iter_mut().zip(chunk.iter().copied()) {
                let next = column
                    .push_id(("home-connected", row.attachment.device), |ui| {
                        home_card(
                            ui,
                            row.device.artwork,
                            home_mark(home_family(row)),
                            &mut paint,
                            |ui| {
                                ui.strong(&row.device.name);
                                if home_family(row) == Some("variax-usb-interface") {
                                    ui.label("Hardware untested");
                                }
                                let live = ui.add(action_button("Open live editor"));
                                #[cfg(test)]
                                ui.ctx().data_mut(|data| {
                                    data.insert_temp(
                                        egui::Id::new((
                                            "home-live",
                                            row.attachment.device,
                                            row.attachment.generation,
                                        )),
                                        live.id,
                                    )
                                });
                                if live.clicked() {
                                    return Some(Action::OpenEditor(row.attachment));
                                }
                                if let Some(editor) = row.device.offline_editor {
                                    let offline = ui.add(action_button("Open offline editor"));
                                    #[cfg(test)]
                                    ui.ctx().data_mut(|data| {
                                        data.insert_temp(
                                            egui::Id::new((
                                                "home-offline",
                                                row.attachment.device,
                                                row.attachment.generation,
                                            )),
                                            offline.id,
                                        )
                                    });
                                    if offline.clicked() {
                                        return Some(Action::OpenOfflineEditor(editor));
                                    }
                                }
                                row_status(ui, row, false)
                            },
                        )
                    })
                    .inner;
                action = action.or(next);
            }
        });
    }
    ui.add_space(theme::SPACE_8);
    ui.label(
        RichText::new("Supported devices")
            .size(theme::SECTION)
            .strong(),
    );
    let supported: Vec<_> = families
        .iter()
        .filter(|family| {
            !connected
                .iter()
                .any(|row| home_family(row) == Some(family.id))
        })
        .collect();
    for chunk in supported.chunks(columns) {
        ui.columns(columns, |columns| {
            for (column, family) in columns.iter_mut().zip(chunk.iter().copied()) {
                let next = column
                    .push_id(("home-supported", family.id), |ui| {
                        home_card(
                            ui,
                            family.artwork,
                            home_mark(Some(family.id)),
                            &mut paint,
                            |ui| {
                                ui.strong(family.name);
                                if family.untested {
                                    ui.label("Hardware untested");
                                }
                                let pending = connections.shown_rows().find(|row| {
                                    home_family(row) == Some(family.id)
                                        && (row.recovery.is_some()
                                            || row.status != Status::Disconnected)
                                });
                                ui.label(
                                    if let Some(phase) = pending.and_then(Row::reconnect_status) {
                                        phase.label()
                                    } else if pending
                                        .is_some_and(|row| row.status == Status::Starting)
                                    {
                                        "PODxt Live is still starting."
                                    } else if pending.is_some_and(|row| {
                                        !row.presence_uncertain
                                            && matches!(row.status, Status::ReadOnly(_))
                                    }) {
                                        "Read-only device access"
                                    } else if family.id == "variax" && !recovery.is_empty() {
                                        "Guitar disconnected"
                                    } else if pending.is_some() {
                                        "Connection not verified"
                                    } else if matches!(
                                        connections.detection,
                                        Detection::Checking | Detection::Idle
                                    ) {
                                        "Checking for devices…"
                                    } else if matches!(connections.detection, Detection::Failed(_))
                                    {
                                        "Device check failed"
                                    } else if matches!(
                                        connections.detection,
                                        Detection::Unavailable(_)
                                    ) {
                                        "Detection unavailable"
                                    } else {
                                        "Not connected"
                                    },
                                );
                                let offline = ui.add(action_button("Open offline editor"));
                                #[cfg(test)]
                                ui.ctx().data_mut(|data| {
                                    data.insert_temp(
                                        egui::Id::new(("home-supported-offline", family.id)),
                                        offline.id,
                                    )
                                });
                                if offline.clicked() {
                                    return Some(Action::OpenOfflineEditor(family.editor));
                                }
                                if family.id == "variax" {
                                    for retry in recovery {
                                        let response = ui.add_enabled(
                                            retry.enabled,
                                            action_button("Retry guitar connection"),
                                        );
                                        #[cfg(test)]
                                        ui.ctx().data_mut(|data| {
                                            data.insert_temp(
                                                egui::Id::new("test-home-retry-guitar"),
                                                response.id,
                                            );
                                            data.insert_temp(
                                                egui::Id::new("test-retry-guitar-enabled"),
                                                response.enabled(),
                                            );
                                        });
                                        if response.clicked() {
                                            return Some(Action::RetryGuitar(retry.attachment));
                                        }
                                        if let Some(status) = &retry.status {
                                            ui.label(status);
                                        }
                                    }
                                }
                                None
                            },
                        )
                    })
                    .inner;
                action = action.or(next);
            }
        });
    }
    action
}

/// Fill the viewport before the shell mounts the workspace.
pub fn show_startup(
    ctx: &egui::Context,
    connections: &mut Connections,
    now: Instant,
    supported: &[(&str, &str)],
    mut paint_artwork: impl FnMut(&egui::Ui, &'static str, Rect) -> bool,
) -> Option<Action> {
    let was_visible = connections.visible;
    if let Some(delay) = connections.advance(now) {
        ctx.request_repaint_after(delay);
    }
    let complete = was_visible && !connections.visible;
    egui::CentralPanel::default()
        .show(ctx, |ui| {
            let width = ui.available_width().clamp(0.0, 490.0);
            ui.add_space((ui.available_height() * 0.12).min(80.0));
            ui.vertical_centered(|ui| {
                ui.heading(RichText::new("Variax Workbench").size(theme::TITLE));
                ui.label(RichText::new("Device connections").size(theme::SECTION));
                ui.add_space(theme::SPACE_16);
                let height = (ui.available_height() - theme::TARGET - theme::SPACE_16).max(32.0);
                ui.allocate_ui_with_layout(
                    vec2(width, height + theme::TARGET + theme::SPACE_16),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        let action = egui::ScrollArea::vertical()
                            .id_salt("connection-rows")
                            .max_height(height)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                let action =
                                    show_connecting(ui, connections, &mut paint_artwork, true);
                                show_supported(ui, connections, supported, false);
                                action
                            })
                            .inner;
                        ui.add_space(theme::SPACE_8);
                        let offline = ui.add(action_button("Edit offline")).clicked();
                        if offline {
                            Some(Action::EditOffline)
                        } else {
                            action
                        }
                    },
                )
                .inner
            })
            .inner
        })
        .inner
        .or(complete.then_some(Action::EnterWorkbench))
}

/// Render after draining discovery and read events. A Retry action is a
/// request to the caller and does not start or authorize a library read.
pub fn show(
    ctx: &egui::Context,
    connections: &mut Connections,
    now: Instant,
    paint_artwork: impl FnMut(&egui::Ui, &'static str, Rect) -> bool,
) -> Option<Action> {
    show_observing_close(ctx, connections, now, paint_artwork, || {})
}

/// Render progress and notify the caller when the enabled Close button is activated.
pub fn show_observing_close(
    ctx: &egui::Context,
    connections: &mut Connections,
    now: Instant,
    mut paint_artwork: impl FnMut(&egui::Ui, &'static str, Rect) -> bool,
    on_close: impl FnOnce(),
) -> Option<Action> {
    let was_hidden = connections.progress_hidden();
    if let Some(delay) = connections.advance(now) {
        ctx.request_repaint_after(delay);
    }
    if was_hidden && !connections.visible {
        ctx.request_repaint();
    }
    if !connections.visible || connections.hidden {
        return None;
    }

    let id = egui::Id::new(WINDOW_ID);
    let screen = ctx.content_rect();
    let width = (screen.width() - 64.0).clamp(128.0, 440.0);
    let max_rows_height = (screen.height() - 148.0).clamp(48.0, 356.0);
    let first_layout = !ctx.data(|data| data.get_temp::<bool>(id.with("placed")).unwrap_or(false));
    let mut window = egui::Window::new("Device connections")
        .id(id)
        .default_size(vec2(width, max_rows_height + 48.0))
        .resizable(false)
        .collapsible(false)
        .fade_in(false);
    if first_layout {
        // Center using the measured size. After the sizing pass, pin the
        // top-left corner so a changed row height cannot shift the title bar.
        window = window
            .pivot(Align2::CENTER_CENTER)
            .default_pos(screen.center());
    } else if let Some(top_left) =
        ctx.data_mut(|data| data.remove_temp::<egui::Pos2>(id.with("initial-corner")))
    {
        window = window.current_pos(top_left);
    }

    let rendered = window.show(ctx, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = theme::SPACE_8;
        let action = show_progress_rows(ui, connections, max_rows_height, &mut paint_artwork);
        ui.separator();
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), theme::TARGET),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                let busy = connections.detection == Detection::Checking
                    || connections.shown_rows().any(|row| {
                        matches!(
                            row.status,
                            Status::Checking | Status::Waiting | Status::Reading { .. }
                        )
                    });
                let mut close = false;
                if busy && connections.background {
                    if ui.add(action_button("Hide progress")).clicked() {
                        connections.hidden = true;
                        ctx.request_repaint();
                    }
                } else {
                    close = ui.add_enabled(!busy, action_button("Close")).clicked();
                }
                (action, close)
            },
        )
        .inner
    })?;

    if first_layout {
        // The first area pass is invisible and only measures the window.
        let top_left = rendered.response.rect.min;
        ctx.data_mut(|data| {
            data.insert_temp(id.with("placed"), true);
            data.insert_temp(id.with("initial-corner"), top_left);
        });
        ctx.request_repaint();
    }
    let (action, close) = rendered.inner?;
    if close || action == Some(Action::EditOffline) {
        connections.dismiss();
    }
    if close {
        on_close();
    }
    action
}

/// Show the Connecting section on Home using the current connection cards.
pub fn show_home_connections(
    ui: &mut egui::Ui,
    connections: &Connections,
    mut paint_artwork: impl FnMut(&egui::Ui, &'static str, Rect) -> bool,
) -> Option<Action> {
    show_connecting(ui, connections, &mut paint_artwork, false)
}

fn show_connecting(
    ui: &mut egui::Ui,
    connections: &Connections,
    paint_artwork: &mut impl FnMut(&egui::Ui, &'static str, Rect) -> bool,
    startup: bool,
) -> Option<Action> {
    let title = if startup {
        "Connecting"
    } else {
        "Connected devices"
    };
    ui.label(RichText::new(title).size(theme::SECTION).strong());
    show_rows(ui, connections, paint_artwork, true, startup)
}

/// Show each supported live family that has no current attachment.
pub fn show_supported(
    ui: &mut egui::Ui,
    connections: &Connections,
    supported: &[(&str, &str)],
    compact: bool,
) {
    ui.add_space(theme::SPACE_8);
    let title = if compact {
        "Supported devices"
    } else {
        "Supported"
    };
    ui.label(RichText::new(title).size(theme::SECTION).strong());
    let models = |ui: &mut egui::Ui| {
        for &(family, name) in supported {
            let mut rows = connections
                .shown_rows()
                .filter(|row| row.device.offline_editor == Some(family));
            if rows.clone().any(row_is_connecting) {
                continue;
            }
            ui.label(name);
            if let Some(row) = rows.find(|row| row.status == Status::Disconnected) {
                status_label(ui, row, Card::Disconnected, "Disconnected");
            }
        }
    };
    if compact {
        ui.horizontal_wrapped(models);
    } else {
        models(ui);
    }
}

/// Returns Open Zadig or the opening of the restore guide. The restore guide
/// stays reachable once every connection has WinUSB (#646).
pub(super) fn driver_setup(ui: &mut egui::Ui, setup: &super::DriverSetup) -> Option<Action> {
    ui.label(&setup.summary);
    let mut chosen = None;
    if !setup.steps.is_empty() {
        egui::CollapsingHeader::new("Set up the USB driver")
            .id_salt("windows-driver-setup")
            .default_open(true)
            .show(ui, |ui| {
                ui.label(RichText::new(crate::windows_driver_setup::EFFECT).color(theme::DANGER));
                for (number, step) in setup.steps.iter().enumerate() {
                    ui.label(format!("{}. {step}", number + 1));
                }
                if setup.zadig && ui.button("Open Zadig").clicked() {
                    chosen = Some(Action::OpenZadig);
                }
            });
    }
    if let Some(message) = &setup.message {
        ui.label(message);
    }
    let restore = egui::CollapsingHeader::new("Go back to the Line 6 driver")
        .id_salt("windows-driver-restore")
        .show(ui, |ui| {
            for status in &setup.restore {
                ui.label(status);
            }
            for (number, step) in crate::windows_driver_setup::RESTORE_STEPS
                .iter()
                .enumerate()
            {
                ui.label(format!("{}. {step}", number + 1));
            }
        });
    // Each click on the guide's heading is logged (#646).
    if restore.header_response.clicked() {
        chosen = Some(Action::ShowDriverRestore);
    }
    chosen
}

fn row_is_connecting(row: &Row) -> bool {
    !matches!(row.status, Status::Unsupported | Status::Disconnected)
}

fn show_progress_rows(
    ui: &mut egui::Ui,
    connections: &Connections,
    height: f32,
    paint_artwork: &mut impl FnMut(&egui::Ui, &'static str, Rect) -> bool,
) -> Option<Action> {
    egui::ScrollArea::vertical()
        .id_salt("connection-rows")
        .max_height(height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            show_rows(ui, connections, paint_artwork, false, false)
        })
        .inner
}

fn show_rows(
    ui: &mut egui::Ui,
    connections: &Connections,
    paint_artwork: &mut impl FnMut(&egui::Ui, &'static str, Rect) -> bool,
    grouped: bool,
    startup: bool,
) -> Option<Action> {
    let mut action = detection_summary(ui, connections, grouped);
    for diagnostic in &connections.diagnostics {
        ui.label(RichText::new(diagnostic).color(theme::DANGER));
    }
    for binding in &connections.windows_driver_status {
        ui.label(binding);
    }
    if let Some(setup) = &connections.windows_driver_setup
        && let Some(setup_action) = driver_setup(ui, setup)
    {
        action = Some(setup_action);
    }
    let can_open_editor = startup && !connections.startup_sync_pending();
    let recovery_popup = !grouped
        && !startup
        && connections
            .rows
            .iter()
            .any(|row| row.reconnect_status() == Some(ReconnectStatus::NeedsAttention));
    for row in connections
        .shown_rows()
        .filter(|row| !grouped || row_is_connecting(row))
        .filter(|row| !recovery_popup || !row.recovery_succeeded())
    {
        let row_action = ui
            .push_id(row.attachment.device, |ui| {
                device_row(
                    ui,
                    row,
                    paint_artwork,
                    startup,
                    can_open_editor,
                    recovery_popup,
                )
            })
            .inner;
        action = action.or(row_action);
    }
    action
}

fn detection_summary(
    ui: &mut egui::Ui,
    connections: &Connections,
    grouped: bool,
) -> Option<Action> {
    let (title, details) = match &connections.detection {
        Detection::Idle | Detection::Checking => ("Checking for devices…", None),
        Detection::Unavailable(reason) => ("Device detection unavailable", Some(reason.as_str())),
        Detection::Failed(reason) => ("Device check failed", Some(reason.as_str())),
        Detection::Complete if !connections.shown_rows().any(row_is_connecting) => (
            "No device connected",
            (!grouped).then_some("No supported device is connected"),
        ),
        _ => return None,
    };
    ui.label(RichText::new(title).size(theme::SECTION).strong());
    if let Some(details) = details {
        ui.label(details);
        if grouped
            && matches!(connections.detection, Detection::Failed(_))
            && ui.add(action_button("Retry")).clicked()
        {
            return Some(Action::RetryDetection);
        }
        if !grouped && ui.add(action_button("Edit offline")).clicked() {
            return Some(Action::EditOffline);
        }
    }
    None
}

fn device_row(
    ui: &mut egui::Ui,
    row: &Row,
    paint_artwork: &mut impl FnMut(&egui::Ui, &'static str, Rect) -> bool,
    startup: bool,
    can_open_editor: bool,
    recovery_popup: bool,
) -> Option<Action> {
    let mut draw = |ui: &mut egui::Ui| {
        egui::Frame::group(ui.style())
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let (icon, _) = ui.allocate_exact_size(vec2(48.0, 48.0), egui::Sense::hover());
                    if !row
                        .device
                        .artwork
                        .is_some_and(|path| paint_artwork(ui, path, icon))
                    {
                        neutral_icon(ui, icon);
                    }
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        let connected = !row.presence_uncertain
                            && matches!(
                                row.status,
                                Status::Connected
                                    | Status::ReadOnly(_)
                                    | Status::Unsupported
                                    | Status::Consent(_)
                                    | Status::Skipped(_)
                                    | Status::Waiting
                                    | Status::Reading { .. }
                                    | Status::Complete(_)
                                    | Status::Failed(_)
                            );
                        let title = if connected && !recovery_popup {
                            format!("{} Connected", row.device.name)
                        } else {
                            row.device.name.clone()
                        };
                        ui.label(RichText::new(title).size(theme::BODY).strong());
                        let action = row_status(ui, row, can_open_editor);
                        if row.recovery.is_some_and(|recovery| recovery.alerted)
                            && row.waiting_for_recovery_identity()
                            && !row.recovery_error()
                        {
                            ui.label("Check the cable and reconnect the device to resume editing.");
                        }
                        if !startup
                            && row.offer_guitar_editor
                            && ui.add(action_button("Open guitar editor")).clicked()
                        {
                            return Some(Action::OpenEditor(row.attachment));
                        }
                        action
                    })
                    .inner
                })
                .inner
            })
            .inner
    };
    if !can_open_editor || row.presence_uncertain || !matches!(row.status, Status::Complete(_)) {
        return draw(ui);
    }

    // The card senses pointer clicks behind its controls. Open editor
    // remains the keyboard focus target.
    let card = ui.scope_builder(egui::UiBuilder::new().sense(egui::Sense::CLICK), |ui| {
        ui.style_mut().interaction.selectable_labels = false;
        draw(ui)
    });
    card.inner.or_else(|| {
        card.response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            .then_some(Action::OpenEditor(row.attachment))
    })
}

fn row_status(ui: &mut egui::Ui, row: &Row, can_open_editor: bool) -> Option<Action> {
    if let Some(phase) = row.reconnect_status()
        && phase != ReconnectStatus::NeedsAttention
    {
        let status = match phase {
            ReconnectStatus::Disconnected => Card::Disconnected,
            ReconnectStatus::Connected => Card::Connected,
            _ => Card::Checking,
        };
        status_label(ui, row, status, phase.label());
        if row.recovery_succeeded() {
            return (can_open_editor && ui.add(action_button("Open editor")).clicked())
                .then_some(Action::OpenEditor(row.attachment));
        }
        return None;
    }
    if row.presence_uncertain && row.status != Status::Disconnected {
        status_label(
            ui,
            row,
            Card::PresenceUnverified,
            "Connection temporarily unverified",
        );
        return None;
    }
    match &row.status {
        Status::Checking => status_label(ui, row, Card::Checking, "Checking connection…"),
        Status::Connected => status_label(ui, row, Card::Connected, "Library sync has not started"),
        Status::Starting | Status::Unverified(_) | Status::IdentityBusy => {
            if row.status == Status::Starting {
                status_label(ui, row, Card::Checking, "PODxt Live is still starting.");
            } else if let Status::Unverified(reason) = &row.status {
                status_label(ui, row, Card::IdentityUnverified, "USB identity unverified");
                ui.label(reason);
            } else {
                status_label(
                    ui,
                    row,
                    Card::IdentityBusy,
                    "Another Workbench is using the PODxt Live — close it first.",
                );
            }
            if row.offer_identity_retry && ui.add(action_button("Retry")).clicked() {
                return Some(Action::RetryPodxtIdentity(row.attachment));
            }
            if row.status == Status::Starting {
                return None;
            }
            return offline_editor(ui, row);
        }
        Status::ReadOnly(label) => {
            let writable = row.bass_reads.as_ref().is_some_and(|bass| bass.writable);
            let access = if writable {
                "Read and write device access"
            } else {
                "Read-only device access"
            };
            status_label(ui, row, Card::Connected, access);
            ui.label(label);
            let read = row.bass_reads.as_ref().and_then(|reads| {
                super::bass_reads::card(ui, reads)
                    .map(|action| Action::BassRead(row.attachment, action))
            });
            return offline_editor(ui, row).or(read);
        }
        Status::UnverifiedFirmware(reason) => {
            status_label(
                ui,
                row,
                Card::FirmwareUnverified,
                RichText::new("Unverified firmware").color(theme::AMBER),
            );
            ui.label(reason);
            return offline_editor(ui, row);
        }
        Status::Unsupported => {
            status_label(ui, row, Card::Unsupported, "Live connection not supported");
            return offline_editor(ui, row);
        }
        Status::Consent(prompt) => {
            status_label(ui, row, Card::AwaitingConsent, *prompt);
            return ui
                .horizontal_wrapped(|ui| {
                    let download = ui.add(action_button("Download")).clicked();
                    let skip = ui
                        .add(action_button("Skip"))
                        .on_hover_text("Skip the library download and keep the guitar connected.")
                        .clicked();
                    if download {
                        Some(Action::AllowDownload(row.attachment))
                    } else if skip {
                        Some(Action::SkipDownload(row.attachment))
                    } else {
                        None
                    }
                })
                .inner;
        }
        Status::Skipped(reason) => status_label(ui, row, Card::Skipped, *reason),
        Status::Waiting => return waiting(ui, row),
        Status::Reading { done, total, .. } => {
            if row.wait_reason.is_some() {
                return waiting(ui, row);
            }
            status_label(
                ui,
                row,
                Card::SyncProgress {
                    done: *done,
                    total: total.get(),
                },
                format!("Model Sync {done} of {total}"),
            );
            ui.add(
                egui::ProgressBar::new(*done as f32 / total.get() as f32)
                    .desired_width(ui.available_width())
                    .desired_height(theme::SPACE_8),
            );
            return None;
        }
        Status::Complete(library) => {
            let (status, label) = match library {
                LibraryStatus::Checked => (Card::SyncComplete, "Model Sync Complete"),
                LibraryStatus::Reused => (Card::SessionLibraryReused, ""),
                LibraryStatus::Reconnected => (Card::Connected, ""),
                LibraryStatus::EarlierAttachment => (
                    Card::SessionLibraryReused,
                    "Earlier session library · source guitar unverified",
                ),
            };
            if label.is_empty() {
                record_card_status(ui, row, status, ui.min_rect());
            } else {
                status_label(ui, row, status, label);
            }
            if *library == LibraryStatus::EarlierAttachment {
                ui.label(
                    "To read the current guitar, choose Download from guitar… in Guitar actions.",
                );
            }
            return (can_open_editor && ui.add(action_button("Open editor")).clicked())
                .then_some(Action::OpenEditor(row.attachment));
        }
        Status::Failed(reason) => {
            status_label(
                ui,
                row,
                Card::SyncFailed,
                RichText::new("Sync failed").color(theme::DANGER),
            );
            ui.label(reason);
            return ui
                .add(action_button("Retry"))
                .clicked()
                .then_some(Action::Retry(row.attachment));
        }
        Status::Disconnected => status_label(
            ui,
            row,
            Card::Disconnected,
            ReconnectStatus::Disconnected.label(),
        ),
    };
    None
}

fn waiting(ui: &mut egui::Ui, row: &Row) -> Option<Action> {
    let state = Card::Waiting {
        resource_named: row.wait_reason.is_some(),
    };
    if let Some(resource) = row.wait_reason {
        status_label(ui, row, state, format!("Waiting to sync · {resource}"));
    } else {
        status_label(ui, row, state, "Waiting to sync");
    }
    None
}

fn status_label(ui: &mut egui::Ui, row: &Row, status: Card, label: impl Into<egui::WidgetText>) {
    let label = ui.label(label);
    record_card_status(ui, row, status, label.rect);
}

fn record_card_status(ui: &egui::Ui, row: &Row, status: Card, rect: Rect) {
    if ui.is_visible()
        && !ui.is_sizing_pass()
        && !ui.ctx().will_discard()
        && ui.is_rect_visible(rect)
        && row.last_drawn_status.replace(Some(status)) != Some(status)
    {
        row.status_trace.connection_card(
            row.attachment.device,
            row.attachment.generation,
            row.device.upstream.map(|parent| parent.device),
            status,
        );
    }
}

fn offline_editor(ui: &mut egui::Ui, row: &Row) -> Option<Action> {
    let editor = row.device.offline_editor?;
    ui.add(action_button("Open offline editor"))
        .clicked()
        .then_some(Action::OpenOfflineEditor(editor))
}

pub(super) fn action_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(label).min_size(vec2(theme::TARGET, theme::TARGET))
}

fn neutral_icon(ui: &egui::Ui, rect: Rect) {
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS_CONTROL, ui.visuals().faint_bg_color);
    let panel = Rect::from_center_size(rect.center(), vec2(26.0, 16.0));
    painter.rect_stroke(
        panel,
        3.0,
        Stroke::new(1.5_f32, ui.visuals().weak_text_color()),
        StrokeKind::Inside,
    );
    for x in [-6.0, 0.0, 6.0] {
        painter.circle_filled(panel.center() + vec2(x, 0.0), 1.5, Color32::GRAY);
    }
}
