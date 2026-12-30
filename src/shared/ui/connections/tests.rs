use super::*;
use eframe::egui::{self, Pos2, Rect, vec2};

const POD: Attachment = Attachment {
    device: 1,
    generation: 1,
};
const GUITAR: Attachment = Attachment {
    device: 2,
    generation: 1,
};
const HD: Attachment = Attachment {
    device: 3,
    generation: 1,
};
const OTHER: Attachment = Attachment {
    device: 4,
    generation: 1,
};

fn device(name: &str) -> Device {
    Device {
        name: name.into(),
        artwork: None,
        offline_editor: None,
        upstream: None,
    }
}

fn pod() -> Device {
    Device {
        artwork: Some("shell/podxt-live.png"),
        offline_editor: Some("podxt"),
        ..device("PODxt Live")
    }
}

fn guitar(upstream: Option<Attachment>) -> Device {
    Device {
        upstream,
        artwork: Some("shell/variax.png"),
        offline_editor: Some("variax"),
        ..device("Variax 300/600")
    }
}

fn status(connections: &Connections, attachment: Attachment) -> &Status {
    &connections
        .rows
        .iter()
        .find(|row| row.attachment == attachment)
        .unwrap()
        .status
}

fn started(connections: &mut Connections, attachment: Attachment, total: usize) -> Read {
    connections
        .started(attachment, NonZeroUsize::new(total).unwrap())
        .unwrap()
}

#[test]
fn a_checked_library_survives_temporary_uncertainty_and_refresh_replaces_retained_provenance() {
    let mut connections = Connections::default();
    connections.arrived(GUITAR, guitar(None));
    connections.verified(GUITAR, Verification::Verified);
    connections.library_already_checked(GUITAR);

    connections.presence_uncertain(GUITAR);
    connections.verified(GUITAR, Verification::Verified);
    assert_eq!(
        status(&connections, GUITAR),
        &Status::Complete(LibraryStatus::Checked)
    );

    let replacement = Attachment {
        generation: GUITAR.generation + 1,
        ..GUITAR
    };
    connections.arrived(replacement, guitar(None));
    connections.verified(replacement, Verification::Verified);
    connections.library_retained(replacement);
    connections.retained_library_refreshed(GUITAR);
    assert_eq!(
        status(&connections, replacement),
        &Status::Complete(LibraryStatus::EarlierAttachment)
    );

    connections.retained_library_refreshed(replacement);
    assert_eq!(
        status(&connections, replacement),
        &Status::Complete(LibraryStatus::Checked)
    );
}

#[test]
fn simultaneous_arrivals_keep_transport_waiting_and_use_the_selected_read_totals() {
    let mut connections = Connections::default();
    connections.detection(Detection::Checking);
    connections.arrived(POD, pod());
    connections.arrived(GUITAR, guitar(Some(POD)));
    connections.detection(Detection::Complete);
    assert_eq!(status(&connections, POD), &Status::Checking);
    assert!(
        connections
            .started(POD, NonZeroUsize::new(128).unwrap())
            .is_none()
    );

    for attachment in [POD, GUITAR] {
        connections.verified(attachment, Verification::Verified);
    }
    connections.waiting(GUITAR);
    let read = started(&mut connections, POD, 299);
    connections.progress(read, 128);
    connections.progress(read, 299);
    connections.progress(read, 300);
    connections.progress(read, 127);
    assert!(matches!(
        status(&connections, POD),
        Status::Reading { done: 299, total, .. } if total.get() == 299
    ));
    assert_eq!(status(&connections, GUITAR), &Status::Waiting);

    let now = Instant::now();
    connections.finished(read, Ok(()));
    assert_eq!(connections.advance(now), None);
    let read = started(&mut connections, GUITAR, 32);
    connections.progress(read, 32);
    connections.finished(read, Ok(()));
    assert_eq!(connections.advance(now), Some(COMPLETE_PAUSE));
    assert_eq!(connections.advance(now + COMPLETE_PAUSE), None);
    assert!(!connections.visible);
}

#[test]
fn arrival_at_the_close_deadline_starts_a_new_completion_interval() {
    let mut connections = Connections::default();
    connections.detection(Detection::Complete);
    connections.arrived(POD, pod());
    connections.verified(POD, Verification::Verified);
    let read = started(&mut connections, POD, 128);
    connections.finished(read, Ok(()));
    let now = Instant::now();
    connections.advance(now);

    connections.arrived(HD, device("POD HD500X"));
    connections.verified(HD, Verification::Unsupported);
    assert_eq!(
        connections.advance(now + COMPLETE_PAUSE),
        Some(COMPLETE_PAUSE)
    );
    assert!(connections.visible);
    assert_eq!(connections.rows[0].attachment, POD);
    assert_eq!(connections.rows[1].attachment, HD);
    assert_eq!(connections.advance(now + COMPLETE_PAUSE * 2), None);
    assert!(!connections.visible);

    // A later unsupported-only arrival should stay visible for its action.
    connections.arrived(OTHER, device("Other Line 6 device"));
    connections.verified(OTHER, Verification::Unsupported);
    assert_eq!(connections.advance(now + COMPLETE_PAUSE * 3), None);
    assert!(connections.visible);
}

#[test]
fn disconnect_at_the_close_deadline_dismisses_after_quick_replug() {
    let mut connections = Connections::default();
    connections.detection(Detection::Complete);
    connections.arrived(POD, pod());
    connections.verified(POD, Verification::Verified);
    let old_read = started(&mut connections, POD, 128);
    connections.finished(old_read, Ok(()));
    let now = Instant::now();
    connections.advance(now);
    connections.disconnected(POD);
    assert!(connections.advance(now + COMPLETE_PAUSE).is_some());
    assert_eq!(status(&connections, POD), &Status::Disconnected);
    assert!(connections.visible);

    let replug = Attachment {
        generation: 2,
        ..POD
    };
    connections.arrived(replug, pod());
    connections.arrived(POD, pod());
    connections.verified(POD, Verification::Unsupported);
    connections.disconnected(POD);
    connections.verified(replug, Verification::Verified);
    let read = started(&mut connections, replug, 299);
    connections.progress(old_read, 99);
    connections.finished(old_read, Err("late failure".into()));
    assert!(matches!(
        status(&connections, replug),
        Status::Reading { done: 0, .. }
    ));
    connections.finished(read, Ok(()));
    let returned_at = now + COMPLETE_PAUSE * 2;
    connections.advance(returned_at);
    connections.advance(returned_at + RECONNECT_PRESENTATION);
    assert!(connections.visible);
    connections.advance(returned_at + RECONNECT_PRESENTATION + COMPLETE_PAUSE);
    assert!(!connections.visible);
    assert_eq!(connections.rows[0].attachment, replug);

    connections.dismiss();
    connections.detection(Detection::Complete);
    connections.arrived(replug, pod());
    assert!(!connections.visible);
    connections.disconnected(replug);
    assert!(connections.visible);
    connections.advance(Instant::now() + RECONNECT_GRACE);
    assert!(connections.visible);
    connections.dismiss();
    let after_dismissal = Attachment {
        generation: 3,
        ..POD
    };
    connections.arrived(after_dismissal, pod());
    assert!(connections.visible);
    assert!(!connections.manual_close);
    assert_eq!(connections.rows.len(), 1);
}

#[test]
fn new_generation_after_auto_close_can_sync_without_an_explicit_disconnect() {
    let mut connections = Connections::default();
    connections.detection(Detection::Complete);
    connections.arrived(POD, pod());
    connections.verified(POD, Verification::Verified);
    let read = started(&mut connections, POD, 128);
    connections.finished(read, Ok(()));
    let now = Instant::now();
    connections.advance(now);
    connections.advance(now + COMPLETE_PAUSE);
    assert!(!connections.visible);

    let replacement = Attachment {
        generation: 2,
        ..POD
    };
    connections.arrived(replacement, pod());
    assert!(connections.visible);
    assert!(!connections.manual_close);
    connections.disconnected(POD);
    assert_eq!(status(&connections, replacement), &Status::Checking);
    connections.verified(replacement, Verification::Verified);
    let read = started(&mut connections, replacement, 299);
    connections.finished(read, Ok(()));
    assert_eq!(
        connections.advance(now + COMPLETE_PAUSE),
        Some(COMPLETE_PAUSE)
    );
    connections.advance(now + COMPLETE_PAUSE * 2);
    assert!(!connections.visible);
}

#[test]
fn upstream_disconnect_leaves_other_transports_and_rejects_old_linked_results() {
    let mut connections = Connections::default();
    connections.arrived(POD, pod());
    connections.arrived(GUITAR, guitar(Some(POD)));
    connections.arrived(OTHER, guitar(None));
    for attachment in [POD, GUITAR, OTHER] {
        connections.verified(attachment, Verification::Verified);
    }
    let linked = started(&mut connections, GUITAR, 32);
    let independent = started(&mut connections, OTHER, 32);
    let new_pod = Attachment {
        generation: 2,
        ..POD
    };
    connections.arrived(new_pod, pod());

    connections.finished(linked, Ok(()));
    assert_eq!(status(&connections, GUITAR), &Status::Disconnected);
    connections.progress(independent, 17);
    assert!(matches!(
        status(&connections, OTHER),
        Status::Reading { done: 17, .. }
    ));
    let new_guitar = Attachment {
        generation: 2,
        ..GUITAR
    };
    connections.arrived(new_guitar, guitar(Some(POD)));
    assert_eq!(connections.rows[1].attachment, GUITAR);
    connections.arrived(new_guitar, guitar(Some(new_pod)));
    assert_eq!(connections.rows[1].attachment, new_guitar);
    assert_eq!(status(&connections, new_guitar), &Status::Checking);
    assert!(connections.manual_close);
}

#[test]
fn failed_read_waits_for_retry_and_ignores_the_previous_attempt() {
    let mut connections = Connections::default();
    connections.detection(Detection::Complete);
    connections.arrived(POD, pod());
    connections.arrived(OTHER, guitar(None));
    connections.verified(POD, Verification::Verified);
    connections.verified(OTHER, Verification::Verified);
    let first = started(&mut connections, POD, 299);
    let unrelated = started(&mut connections, OTHER, 32);
    connections.finished(first, Err("Reader stalled".into()));
    connections.finished(unrelated, Ok(()));
    let now = Instant::now();
    assert_eq!(connections.advance(now), None);
    assert_eq!(
        status(&connections, POD),
        &Status::Failed("Reader stalled".into())
    );
    assert!(
        connections
            .started(POD, NonZeroUsize::new(299).unwrap())
            .is_none()
    );

    assert!(connections.accept_retry(POD));
    assert!(!connections.accept_retry(POD));
    let retry = started(&mut connections, POD, 299);
    connections.progress(first, 128);
    connections.finished(first, Ok(()));
    assert!(matches!(
        status(&connections, POD),
        Status::Reading { done: 0, .. }
    ));
    connections.finished(retry, Ok(()));
    assert_eq!(connections.advance(now), Some(COMPLETE_PAUSE));
}

struct Screen {
    ctx: egui::Context,
    connections: Connections,
    now: Instant,
    artwork: Vec<&'static str>,
    action: Option<Action>,
}

impl Screen {
    fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
            connections: Connections::default(),
            now: Instant::now(),
            artwork: Vec::new(),
            action: None,
        }
    }

    fn draw(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.artwork.clear();
        self.ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1120.0, 760.0))),
                events,
                ..Default::default()
            },
            |ctx| {
                self.action = show(ctx, &mut self.connections, self.now, |_, path, _| {
                    self.artwork.push(path);
                    true
                });
            },
        )
    }

    fn click_text(&mut self, text: &str) {
        let pos = text_shape(&self.draw(vec![]), text).center();
        self.draw(vec![
            egui::Event::PointerMoved(pos),
            pointer(pos, true),
            pointer(pos, false),
        ]);
    }
}

fn pointer(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}

fn text_shape(output: &egui::FullOutput, expected: &str) -> Rect {
    find_text(output, expected).unwrap_or_else(|| panic!("missing text: {expected}"))
}

fn find_text(output: &egui::FullOutput, expected: &str) -> Option<Rect> {
    fn find(shape: &egui::Shape, expected: &str) -> Option<Rect> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == expected => {
                Some(text.galley.rect.translate(text.pos.to_vec2()))
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, expected)),
            _ => None,
        }
    }
    output
        .shapes
        .iter()
        .find_map(|shape| find(&shape.shape, expected))
}

fn home_text_count(output: &egui::FullOutput, expected: &str) -> usize {
    fn count(shape: &egui::Shape, expected: &str) -> usize {
        match shape {
            egui::Shape::Text(text) => usize::from(text.galley.text() == expected),
            egui::Shape::Vec(shapes) => shapes.iter().map(|shape| count(shape, expected)).sum(),
            _ => 0,
        }
    }
    output
        .shapes
        .iter()
        .map(|shape| count(&shape.shape, expected))
        .sum()
}

fn render_home(
    connections: &Connections,
    width: f32,
    recovery: &[HomeRecovery],
) -> (egui::FullOutput, Vec<Rect>) {
    let ctx = egui::Context::default();
    let families = [
        HomeFamily {
            id: "podxt",
            name: "PODxt Live",
            editor: "podxt",
            artwork: Some("shell/podxt-live.png"),
            untested: false,
        },
        HomeFamily {
            id: "variax",
            name: "Variax 300/600",
            editor: "variax",
            artwork: Some("shell/variax.png"),
            untested: false,
        },
        HomeFamily {
            id: "variax-usb-interface",
            name: "Variax USB Interface",
            editor: "variax",
            artwork: None,
            untested: true,
        },
        HomeFamily {
            id: "workbench-hd",
            name: "Workbench HD",
            editor: "workbench-hd",
            artwork: Some("workbench-hd/james-tyler-variax.png"),
            untested: false,
        },
    ];
    let draw = || {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1800.0))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    show_home(ui, connections, recovery, &families, |_, _, _| true);
                });
            },
        )
    };
    let _ = draw();
    let output = draw();
    let bounds = ctx.data(|data| {
        data.get_temp(egui::Id::new("test-home-card-bounds"))
            .unwrap()
    });
    (output, bounds)
}

#[test]
fn home_device_cards_move_between_sections_for_four_connection_states() {
    let mut connections = Connections::default();
    connections.detection(Detection::Checking);
    let (checking, _) = render_home(&connections, 1120.0, &[]);
    assert!(home_text_count(&checking, "Checking for devices…") > 0);
    assert_eq!(home_text_count(&checking, "Hardware untested"), 1);
    assert_eq!(home_text_count(&checking, "No device connected"), 0);
    connections.detection(Detection::Failed("fixture failure".into()));
    let (failed, _) = render_home(&connections, 1120.0, &[]);
    assert!(home_text_count(&failed, "Device check failed") > 0);
    assert_eq!(home_text_count(&failed, "No device connected"), 0);
    connections.detection(Detection::Complete);
    let check = |connections: &Connections, live: usize, recovery: &[HomeRecovery]| {
        for width in [550.0, 1120.0] {
            let (output, bounds) = render_home(connections, width, recovery);
            assert_eq!(bounds.len(), 4);
            for card in &bounds[1..] {
                assert!(
                    (card.width() - bounds[0].width()).abs() < 1.0,
                    "unequal card widths: {bounds:?}"
                );
                assert!(
                    (card.height() - bounds[0].height()).abs() < 1.0,
                    "unequal card heights: {bounds:?}"
                );
            }
            assert_eq!(home_text_count(&output, "Open live editor"), live);
            assert_eq!(home_text_count(&output, "Open offline editor"), 4);
            for name in [
                "PODxt Live",
                "Variax 300/600",
                "Variax USB Interface",
                "Workbench HD",
            ] {
                assert_eq!(home_text_count(&output, name), 1, "{name} at width {width}");
            }
            assert_eq!(home_text_count(&output, "Open connected editors"), 0);
            assert_eq!(home_text_count(&output, "Open guitar editor"), 0);
            assert_eq!(
                home_text_count(&output, "Retry guitar connection"),
                recovery.len()
            );
        }
    };
    check(&connections, 0, &[]);
    connections.arrived(POD, pod());
    connections.verified(POD, Verification::Verified);
    check(&connections, 1, &[]);
    connections.arrived(GUITAR, guitar(Some(POD)));
    connections.verified(GUITAR, Verification::Verified);
    check(&connections, 2, &[]);
    let read = started(&mut connections, POD, 128);
    connections.finished(read, Err("Long failure detail ".repeat(30)));
    check(&connections, 2, &[]);
    connections.disconnected(GUITAR);
    check(
        &connections,
        1,
        &[HomeRecovery {
            attachment: POD,
            status: Some("Guitar: driver unbound".into()),
            enabled: true,
        }],
    );
}

#[test]
fn same_guitar_reconnect_is_calm_and_auto_dismisses_after_verification() {
    fn contains(shape: &egui::Shape, needle: &str) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.text().contains(needle),
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains(shape, needle)),
            _ => false,
        }
    }
    let mut screen = Screen::new();
    screen.connections.detection(Detection::Complete);
    screen.connections.arrived(POD, pod());
    screen.connections.verified(POD, Verification::Verified);
    screen.connections.library_already_checked(POD);
    screen.connections.arrived(GUITAR, guitar(Some(POD)));
    screen.connections.verified(GUITAR, Verification::Verified);
    screen.connections.library_already_checked(GUITAR);
    screen.connections.dismiss();
    screen.connections.disconnected(GUITAR);
    screen.draw(vec![]);
    text_shape(&screen.draw(vec![]), ReconnectStatus::Disconnected.label());
    let returned = Attachment {
        generation: GUITAR.generation + 1,
        ..GUITAR
    };
    screen.connections.arrived(returned, guitar(Some(POD)));
    screen.draw(vec![]);
    let waiting = screen.draw(vec![]);
    text_shape(&waiting, ReconnectStatus::Reconnecting.label());
    assert!(
        !waiting
            .shapes
            .iter()
            .any(|shape| contains(&shape.shape, "unverified")
                || contains(&shape.shape, "Retry")
                || contains(&shape.shape, "Download from guitar"))
    );
    screen
        .connections
        .verified(returned, Verification::Verified);
    screen.connections.same_guitar_reconnected(returned);
    screen.draw(vec![]);
    screen.now += RECONNECT_PRESENTATION;
    let connected = screen.draw(vec![]);
    text_shape(&connected, ReconnectStatus::Connected.label());
    assert!(
        !connected
            .shapes
            .iter()
            .any(|shape| contains(&shape.shape, "unverified")
                || contains(&shape.shape, "Download from guitar"))
    );
    screen.now += COMPLETE_PAUSE + Duration::from_millis(1);
    screen.draw(vec![]);
    assert!(!screen.connections.visible);
}

#[test]
fn startup_no_device_offline_action_and_distinct_detection_errors_render() {
    let mut screen = Screen::new();
    screen.connections.detection(Detection::Checking);
    screen.draw(vec![]);
    text_shape(&screen.draw(vec![]), "Checking for devices…");
    screen.connections.detection(Detection::Complete);
    let output = screen.draw(vec![]);
    text_shape(&output, "No device connected");
    text_shape(&output, "No supported device is connected");
    screen.click_text("Edit offline");
    assert_eq!(screen.action, Some(Action::EditOffline));
    assert!(!screen.connections.visible);

    screen
        .connections
        .detection(Detection::Unavailable("No USB backend".into()));
    let output = screen.draw(vec![]);
    text_shape(&output, "Device detection unavailable");
    text_shape(&output, "No USB backend");
    screen
        .connections
        .detection(Detection::Failed("Permission denied".into()));
    let output = screen.draw(vec![]);
    text_shape(&output, "Device check failed");
    text_shape(&output, "Permission denied");
}

#[test]
fn startup_window_replaces_no_device_status_in_place_on_first_arrival() {
    let mut screen = Screen::new();
    screen.connections.detection(Detection::Complete);
    screen.draw(vec![]);
    text_shape(&screen.draw(vec![]), "No supported device is connected");
    let id = egui::Id::new(view::WINDOW_ID);
    let rect = |screen: &Screen| egui::AreaState::load(&screen.ctx, id).unwrap().rect();
    let initial_corner = rect(&screen).min;
    screen.connections.arrived(POD, pod());
    let output = screen.draw(vec![]);
    text_shape(&output, "PODxt Live");
    text_shape(&output, "Checking connection…");
    assert_eq!(rect(&screen).min, initial_corner);
}

#[test]
fn later_disconnect_reopens_dismissed_window_with_linked_loss() {
    for auto_close in [true, false] {
        let mut screen = Screen::new();
        let c = &mut screen.connections;
        c.detection(Detection::Complete);
        c.arrived(POD, pod());
        c.arrived(GUITAR, guitar(Some(POD)));
        for (attachment, total) in [(POD, 299), (GUITAR, 32)] {
            c.verified(attachment, Verification::Verified);
            let read = started(c, attachment, total);
            c.finished(read, Ok(()));
        }
        screen.draw(vec![]);
        let output = screen.draw(vec![]);
        text_shape(&output, "Model Sync Complete");
        let id = egui::Id::new(view::WINDOW_ID);
        let corner = |screen: &Screen| egui::AreaState::load(&screen.ctx, id).unwrap().rect().min;
        let previous = corner(&screen);

        if auto_close {
            screen.now += COMPLETE_PAUSE;
            screen.draw(vec![]);
        } else {
            screen.click_text("Close");
        }
        assert!(!screen.connections.visible);

        screen.connections.disconnected(POD);
        assert!(screen.connections.visible);
        screen.now = Instant::now() + RECONNECT_GRACE;
        let output = screen.draw(vec![]);
        assert!(screen.connections.visible);
        text_shape(
            &output,
            "Check the cable and reconnect the device to resume editing.",
        );
        text_shape(&output, "PODxt Live");
        text_shape(&output, "Variax 300/600");
        text_shape(&output, "Disconnected");
        for row in screen.connections.shown_rows() {
            assert_eq!(row.status, Status::Disconnected);
        }
        assert_eq!(screen.connections.shown_rows().count(), 2);
        assert_eq!(corner(&screen), previous);
        screen.now += COMPLETE_PAUSE * 2;
        screen.draw(vec![]);
        assert!(screen.connections.visible);
        screen.click_text("Close");

        screen.connections.disconnected(POD);
        screen.connections.disconnected(GUITAR);
        screen.draw(vec![]);
        assert!(!screen.connections.visible);

        let replug = Attachment {
            generation: 2,
            ..POD
        };
        screen.connections.arrived(replug, pod());
        assert!(!screen.connections.manual_close);
        screen.connections.disconnected(POD);
        screen.connections.verified(replug, Verification::Verified);
        let read = started(&mut screen.connections, replug, 299);
        screen.connections.finished(read, Ok(()));
        screen.connections.arrived(
            Attachment {
                generation: 2,
                ..GUITAR
            },
            guitar(Some(replug)),
        );
        let fresh_guitar = Attachment {
            generation: 2,
            ..GUITAR
        };
        screen
            .connections
            .verified(fresh_guitar, Verification::Verified);
        screen.connections.library_restored(fresh_guitar);
        screen.draw(vec![]);
        screen.now += RECONNECT_PRESENTATION;
        text_shape(&screen.draw(vec![]), ReconnectStatus::Connected.label());
        screen.now += COMPLETE_PAUSE;
        screen.draw(vec![]);
        assert!(!screen.connections.visible);
    }
}

#[test]
fn movable_connection_window_offers_the_closed_guitar_editor() {
    let mut screen = Screen::new();
    let connections = &mut screen.connections;
    connections.detection(Detection::Complete);
    connections.arrived(GUITAR, guitar(None));
    connections.verified(GUITAR, Verification::Verified);
    let read = started(connections, GUITAR, 32);
    connections.finished(read, Ok(()));
    connections.set_guitar_editor_offers(&[GUITAR]);

    screen.draw(vec![]);
    screen.now += COMPLETE_PAUSE * 2;
    screen.click_text("Open guitar editor");
    assert_eq!(screen.action, Some(Action::OpenEditor(GUITAR)));

    screen.connections.set_guitar_editor_offers(&[]);
    screen.draw(vec![]);
    screen.now += COMPLETE_PAUSE;
    screen.draw(vec![]);
    assert!(!screen.connections.visible);
}

#[test]
fn window_keeps_its_dragged_position_and_draws_progress_error_and_offline_rows() {
    let mut screen = Screen::new();
    let c = &mut screen.connections;
    c.detection(Detection::Checking);
    c.arrived(POD, pod());
    c.arrived(GUITAR, guitar(Some(POD)));
    c.detection(Detection::Complete);
    c.verified(POD, Verification::Verified);
    c.verified(GUITAR, Verification::Verified);
    c.waiting(GUITAR);
    let read = started(c, POD, 299);
    c.progress(read, 65);

    screen.draw(vec![]);
    let output = screen.draw(vec![]);
    text_shape(&output, "Model Sync 65 of 299");
    text_shape(&output, "Waiting to sync");
    let title = text_shape(&output, "Device connections").center();
    let id = egui::Id::new(view::WINDOW_ID);
    let rect = |screen: &Screen| egui::AreaState::load(&screen.ctx, id).unwrap().rect();
    assert!(rect(&screen).center().distance(egui::pos2(560.0, 380.0)) < 2.0);
    screen.draw(vec![egui::Event::PointerMoved(title), pointer(title, true)]);
    let dragged = title + vec2(-140.0, 50.0);
    screen.connections.progress(read, 128);
    let output = screen.draw(vec![egui::Event::PointerMoved(dragged)]);
    text_shape(&output, "Model Sync 128 of 299");
    screen.draw(vec![pointer(dragged, false)]);
    assert!(
        (rect(&screen).center() - egui::pos2(560.0, 380.0) - vec2(-140.0, 50.0)).length() < 2.0
    );

    let previous = rect(&screen).min;
    let c = &mut screen.connections;
    c.arrived(
        HD,
        Device {
            offline_editor: Some("hd500x"),
            ..device("POD HD500X")
        },
    );
    c.verified(HD, Verification::Unsupported);
    c.finished(read, Err("Read timed out".into()));
    let guitar_read = started(c, GUITAR, 32);
    c.progress(guitar_read, 1);
    let output = screen.draw(vec![]);
    let failed = text_shape(&output, "Sync failed");
    let progress = text_shape(&output, "Model Sync 1 of 32");
    let unsupported = text_shape(&output, "POD HD500X Connected");
    assert!(failed.top() < progress.top() && progress.top() < unsupported.top());
    text_shape(&output, "Live connection not supported");
    assert_eq!(screen.artwork, ["shell/podxt-live.png", "shell/variax.png"]);
    assert_eq!(rect(&screen).min, previous);
    screen.click_text("Retry");
    assert_eq!(screen.action, Some(Action::Retry(POD)));
    assert!(screen.connections.accept_retry(POD));

    screen.connections.disconnected(POD);
    text_shape(&screen.draw(vec![]), "Disconnected");
    let replug = Attachment {
        generation: 2,
        ..POD
    };
    screen.connections.arrived(replug, pod());
    screen.connections.verified(replug, Verification::Verified);
    let fresh = started(&mut screen.connections, replug, 299);
    screen.connections.finished(fresh, Ok(()));
    screen.connections.finished(guitar_read, Ok(()));
    screen.now += COMPLETE_PAUSE * 2;
    let output = screen.draw(vec![]);
    text_shape(&output, "Model Sync Complete");
    assert_eq!(rect(&screen).min, previous);
    screen.click_text("Close");
    assert!(!screen.connections.visible);
}

#[test]
fn slow_pod_start_shows_calm_retry_without_unverified_warning() {
    let mut screen = Screen::new();
    screen.connections.detection(Detection::Complete);
    screen.connections.arrived(POD, pod());
    screen
        .connections
        .verified(POD, Verification::StartingWithRetry);
    screen.draw(vec![]);
    let output = screen.draw(vec![]);
    text_shape(&output, "PODxt Live is still starting.");
    text_shape(&output, "Retry");
    assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().contains("unverified"))));
    screen.click_text("Retry");
    assert_eq!(screen.action, Some(Action::RetryPodxtIdentity(POD)));
}

#[test]
fn unverified_and_unsupported_rows_can_offer_offline_editing_without_reading() {
    let mut screen = Screen::new();
    let c = &mut screen.connections;
    c.detection(Detection::Complete);
    c.arrived(
        HD,
        Device {
            offline_editor: Some("hd500x"),
            ..device("POD HD500X")
        },
    );
    c.verified(HD, Verification::Unsupported);
    c.arrived(POD, pod());
    c.verified(POD, Verification::Unsupported);
    c.arrived(GUITAR, guitar(None));
    c.verified(
        GUITAR,
        Verification::UnverifiedFirmware("Firmware 3.09".into()),
    );
    assert!(c.started(GUITAR, NonZeroUsize::new(32).unwrap()).is_none());

    screen.draw(vec![]);
    let output = screen.draw(vec![]);
    text_shape(&output, "POD HD500X Connected");
    text_shape(&output, "PODxt Live Connected");
    text_shape(&output, "Unverified firmware");
    text_shape(&output, "Firmware 3.09");
    assert_eq!(screen.artwork, ["shell/podxt-live.png", "shell/variax.png"]);
    screen.click_text("Open offline editor");
    assert_eq!(screen.action, Some(Action::OpenOfflineEditor("hd500x")));
}

#[test]
fn startup_advances_only_after_all_supported_reads_finish_and_completion_is_visible() {
    let ctx = egui::Context::default();
    let mut connections = Connections::default();
    connections.detection(Detection::Checking);
    connections.arrived(POD, pod());
    connections.arrived(GUITAR, guitar(Some(POD)));
    connections.detection(Detection::Complete);
    for attachment in [POD, GUITAR] {
        connections.verified(attachment, Verification::Verified);
    }
    let pod_read = started(&mut connections, POD, 128);
    let guitar_read = started(&mut connections, GUITAR, 60);
    let now = Instant::now();
    let mut action = None;
    let mut draw = |connections: &mut Connections, at| {
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            action = show_startup(ctx, connections, at, &[], |_, _, _| false);
        });
        action
    };
    connections.finished(pod_read, Ok(()));
    connections.progress(guitar_read, 60);
    assert_eq!(draw(&mut connections, now), None);
    connections.finished(guitar_read, Ok(()));
    assert_eq!(draw(&mut connections, now), None);
    assert_eq!(
        draw(&mut connections, now + COMPLETE_PAUSE),
        Some(Action::EnterWorkbench)
    );
}

#[test]
fn hidden_background_progress_auto_closes_after_checked_success() {
    let mut connections = Connections::default();
    connections.detection(Detection::Complete);
    connections.arrived(POD, pod());
    connections.verified(POD, Verification::Verified);
    let read = started(&mut connections, POD, 128);
    connections.continue_in_background();
    connections.hidden = true;
    assert!(connections.progress_hidden());

    let now = Instant::now();
    connections.progress(read, 128);
    assert_eq!(connections.advance(now), None);
    assert!(connections.progress_hidden());
    connections.finished(read, Ok(()));
    assert_eq!(connections.advance(now), Some(COMPLETE_PAUSE));
    assert_eq!(connections.advance(now + COMPLETE_PAUSE), None);
    assert!(!connections.progress_hidden());
    assert!(!connections.visible);
}

#[test]
fn hidden_background_progress_surfaces_failure_and_disconnect() {
    for disconnected in [false, true] {
        let mut connections = Connections::default();
        connections.detection(Detection::Complete);
        connections.arrived(POD, pod());
        connections.verified(POD, Verification::Verified);
        let read = started(&mut connections, POD, 128);
        connections.continue_in_background();
        connections.hidden = true;

        if disconnected {
            connections.disconnected(POD);
            connections.finished(read, Ok(()));
            assert_eq!(status(&connections, POD), &Status::Disconnected);
        } else {
            connections.finished(read, Err("Checked release failed".into()));
            assert_eq!(
                status(&connections, POD),
                &Status::Failed("Checked release failed".into())
            );
        }

        assert!(!connections.progress_hidden());
        assert_eq!(connections.advance(Instant::now() + COMPLETE_PAUSE), None);
        assert!(connections.visible);
    }
}

#[test]
fn same_attachment_download_recovery_preserves_generation_and_rejects_old_results() {
    let mut connections = Connections::default();
    connections.detection(Detection::Complete);
    connections.arrived(POD, pod());
    connections.verified(POD, Verification::Verified);
    let first = started(&mut connections, POD, 128);
    assert!(!connections.request_download(POD));
    connections.finished(first, Ok(()));

    connections.presence_uncertain(POD);
    assert!(!connections.is_complete(POD));
    assert!(!connections.request_download(POD));
    connections.verified(POD, Verification::Verified);
    assert!(connections.is_complete(POD));

    assert!(connections.request_download(POD));
    let next = started(&mut connections, POD, 128);
    assert_ne!(first, next);
    connections.finished(first, Err("late result".into()));
    assert!(matches!(status(&connections, POD), Status::Reading { read, .. } if *read == next));
    assert!(connections.rows[0].recovery.is_none());
    connections.finished(next, Ok(()));
    assert!(connections.is_complete(POD));
}

#[test]
fn visible_connection_cards_record_status_changes_and_keep_details_private() {
    use crate::session_log::{Endpoint, Operation, SessionLog, Severity};
    use serde_json::{Value, json};

    let folder = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(folder.path().into()), Severity::Trace);
    let mut screen = Screen::new();
    let c = &mut screen.connections;
    c.arrived(POD, pod());
    c.arrived(GUITAR, guitar(Some(POD)));
    c.detection(Detection::Complete);
    c.verified(POD, Verification::Verified);
    c.verified(GUITAR, Verification::Verified);
    let pod_read = started(c, POD, 128);
    let guitar_read = started(c, GUITAR, 60);
    let pod_sync = Operation::with_log(&log, Endpoint::Podxt);
    let guitar_sync = Operation::with_log(&log, Endpoint::Variax);
    c.observe_sync_status(pod_read, &pod_sync);
    c.observe_sync_status(guitar_read, &guitar_sync);
    c.progress(pod_read, 11);
    c.progress(guitar_read, 8);
    c.presence_uncertain(GUITAR);

    screen.draw(vec![]);
    for _ in 0..3 {
        let output = screen.draw(vec![]);
        text_shape(&output, "Model Sync 11 of 128");
        text_shape(&output, "Connection temporarily unverified");
    }

    // A hidden intermediate update is never shown or written.
    screen.connections.progress(pod_read, 22);
    screen.connections.finished(pod_read, Ok(()));
    screen.connections.verified(GUITAR, Verification::Verified);
    let output = screen.draw(vec![]);
    text_shape(&output, "Model Sync Complete");
    text_shape(&output, "Model Sync 8 of 60");

    screen
        .connections
        .finished(guitar_read, Err("PRIVATE-FAILURE-DETAIL".into()));
    let output = screen.draw(vec![]);
    text_shape(&output, "Sync failed");
    text_shape(&output, "PRIVATE-FAILURE-DETAIL");
    screen.draw(vec![]);

    drop(guard);
    let contents = std::fs::read_to_string(log.status().path.unwrap()).unwrap();
    assert!(!contents.contains("PRIVATE-FAILURE-DETAIL"));
    assert!(!contents.contains("PODxt Live"));
    let records: Vec<Value> = contents
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["category"] == "connection_card")
        .collect();
    assert_eq!(records.len(), 5);
    for (row, (attachment, operation, status)) in records.iter().zip([
        (POD, &pod_sync, "sync_progress"),
        (GUITAR, &guitar_sync, "presence_unverified"),
        (POD, &pod_sync, "sync_complete"),
        (GUITAR, &guitar_sync, "sync_progress"),
        (GUITAR, &guitar_sync, "sync_failed"),
    ]) {
        assert_eq!(row["card"], attachment.device);
        assert_eq!(row["generation"], attachment.generation);
        assert_eq!(row["operation"], json!(operation.id()));
        assert_eq!(row["status"], status);
    }
    assert_eq!(records[0]["done"], 11);
    assert_eq!(records[0]["total"], 128);
    assert_eq!(records[1]["upstream_card"], POD.device);
    assert!(records[1].get("done").is_none());
    assert_eq!(records[3]["done"], 8);
    assert_eq!(records[4]["severity"], "INFO");
}

#[test]
fn guitar_reverification_keeps_current_progress_and_clears_a_stale_failure() {
    for fail_during_uncertainty in [false, true] {
        let mut connections = Connections::default();
        connections.arrived(POD, pod());
        connections.verified(POD, Verification::Verified);
        connections.arrived(GUITAR, guitar(Some(POD)));
        connections.verified(GUITAR, Verification::Verified);
        let read = started(&mut connections, GUITAR, 60);
        if fail_during_uncertainty {
            connections.presence_uncertain(GUITAR);
        }
        connections.finished(read, Err("old guitar download failure".into()));
        if !fail_during_uncertainty {
            // A repeated positive snapshot alone does not dismiss a current failure.
            connections.verified(GUITAR, Verification::Verified);
            assert!(matches!(status(&connections, GUITAR), Status::Failed(_)));
            connections.presence_uncertain(GUITAR);
        }
        connections.verified(GUITAR, Verification::Verified);
        assert_eq!(status(&connections, GUITAR), &Status::Connected);
        assert!(!connections.accept_retry(GUITAR));

        assert!(connections.request_download(GUITAR));
        connections.presence_uncertain(GUITAR);
        connections.verified(GUITAR, Verification::Verified);
        assert_eq!(status(&connections, GUITAR), &Status::Waiting);
        let read = started(&mut connections, GUITAR, 60);
        connections.finished(read, Ok(()));
        connections.presence_uncertain(GUITAR);
        connections.verified(GUITAR, Verification::Verified);
        assert!(connections.is_complete(GUITAR));
    }
}

#[test]
fn reconnect_keeps_the_window_open_for_identity_or_sync_errors() {
    for identity_mismatch in [true, false] {
        let mut screen = Screen::new();
        let c = &mut screen.connections;
        c.detection(Detection::Complete);
        c.arrived(POD, pod());
        c.arrived(GUITAR, guitar(Some(POD)));
        for attachment in [POD, GUITAR] {
            c.verified(attachment, Verification::Verified);
            c.library_restored(attachment);
        }
        c.dismiss();
        c.disconnected(POD);
        let new_pod = Attachment {
            generation: 2,
            ..POD
        };
        let new_guitar = Attachment {
            generation: 2,
            ..GUITAR
        };
        c.arrived(new_pod, pod());
        c.verified(new_pod, Verification::Verified);
        c.library_restored(new_pod);
        c.arrived(new_guitar, guitar(Some(new_pod)));
        c.verified(new_guitar, Verification::Verified);
        assert!(c.visible);
        if identity_mismatch {
            c.library_retained(new_guitar);
        } else {
            let read = started(c, new_guitar, 60);
            c.finished(
                read,
                Err("Check the cable and retry the guitar download.".into()),
            );
        }
        screen.draw(vec![]);
        let output = screen.draw(vec![]);
        text_shape(&output, "Device connections");
        if identity_mismatch {
            text_shape(
                &output,
                "Earlier session library · source guitar unverified",
            );
            text_shape(
                &output,
                "To read the current guitar, choose Download from guitar… in Guitar actions.",
            );
        } else {
            text_shape(&output, "Sync failed");
            text_shape(&output, "Retry");
        }
        for label in [
            "PODxt Live Connected",
            "Session library reused",
            "Reconnected after disconnect",
        ] {
            assert_eq!(home_text_count(&output, label), 0, "{label}");
        }
    }
}

#[test]
fn driver_setup_keeps_the_restore_guide_once_every_connection_has_winusb() {
    use super::{DriverSetup, view::driver_setup};
    fn frame(
        ctx: &egui::Context,
        setup: &DriverSetup,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<Action>) {
        let mut action = None;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 900.0))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| action = driver_setup(ui, setup));
            },
        );
        (output, action)
    }
    fn click(ctx: &egui::Context, setup: &DriverSetup, text: &str) -> Option<Action> {
        let pos = text_shape(&frame(ctx, setup, vec![]).0, text).center();
        frame(
            ctx,
            setup,
            vec![
                egui::Event::PointerMoved(pos),
                pointer(pos, true),
                pointer(pos, false),
            ],
        )
        .1
    }
    const RESTORE: &str = "Go back to the Line 6 driver";

    let needed = DriverSetup {
        summary: "WinUSB is still needed for: Variax USB Interface.".into(),
        steps: vec!["1".into()],
        zadig: true,
        restore: Vec::new(),
        message: None,
    };
    let ctx = egui::Context::default();
    assert_eq!(click(&ctx, &needed, "Open Zadig"), Some(Action::OpenZadig));
    assert_eq!(
        click(&ctx, &needed, RESTORE),
        Some(Action::ShowDriverRestore)
    );

    let ready = DriverSetup {
        summary: "Every connection the app uses has the WinUSB driver.".into(),
        steps: Vec::new(),
        zadig: false,
        restore: Vec::new(),
        message: None,
    };
    let ctx = egui::Context::default();
    let (output, _) = frame(&ctx, &ready, vec![]);
    assert_eq!(home_text_count(&output, "Open Zadig"), 0);
    assert_eq!(
        click(&ctx, &ready, RESTORE),
        Some(Action::ShowDriverRestore)
    );
}

#[test]
fn bass_read_card_routes_reads_and_cancel_and_keeps_offline_editing() {
    use super::{BassAction, BassProgress, BassReads};
    use line6_devices::family::variax::bass::Read as BassRead;

    let mut screen = Screen::new();
    let c = &mut screen.connections;
    c.detection(Detection::Complete);
    c.arrived(GUITAR, guitar(None));
    c.verified(GUITAR, Verification::ReadOnly("Reads only.".into()));
    let reads = |enabled, running, result| {
        vec![(
            GUITAR,
            BassReads {
                enabled,
                writable: false,
                running,
                result,
            },
        )]
    };

    c.set_bass_reads(reads(true, None, None));
    screen.draw(vec![]);
    let output = screen.draw(vec![]);
    text_shape(&output, "Read-only device access");
    text_shape(&output, "Open offline editor");
    for (label, read) in [
        ("Read active buffer…", BassRead::Current),
        ("Read all slots…", BassRead::AllSlots),
    ] {
        screen.click_text(label);
        assert_eq!(
            screen.action,
            Some(Action::BassRead(GUITAR, BassAction::Read(read)))
        );
    }

    screen.connections.set_bass_reads(reads(
        false,
        Some(BassProgress::Reading { stopping: false }),
        None,
    ));
    screen.click_text("Read all slots…");
    assert_eq!(screen.action, None, "a second read cannot start");
    screen.click_text("Cancel bass read");
    assert_eq!(
        screen.action,
        Some(Action::BassRead(GUITAR, BassAction::Cancel))
    );
    screen.connections.set_bass_reads(reads(
        false,
        Some(BassProgress::Reading { stopping: true }),
        None,
    ));
    screen.click_text("Cancel bass read");
    assert_eq!(screen.action, None, "one stop request is enough");

    screen.connections.set_bass_reads(reads(
        true,
        None,
        Some(Ok("Saved 48 Variax Bass blocks.".into())),
    ));
    let output = screen.draw(vec![]);
    text_shape(&output, "Saved 48 Variax Bass blocks.");

    screen.connections.set_bass_reads(Vec::new());
    let output = screen.draw(vec![]);
    assert_eq!(home_text_count(&output, "Read all slots…"), 0);
}

#[test]
fn bass_writes_appear_only_for_a_writable_bass_and_need_their_open_switch() {
    use super::{BassAction, BassProgress, BassReads};
    use crate::cli_device::bass::{Write, WritePaths};
    use line6_devices::family::variax::bass::{BassSlot, LivePart};

    const STORE: &str = "Store in a slot…";
    const SEND: &str = "Send to active sound…";
    let mut screen = Screen::new();
    let c = &mut screen.connections;
    c.detection(Detection::Complete);
    c.arrived(GUITAR, guitar(None));
    c.verified(GUITAR, Verification::ReadOnly("Bass.".into()));
    let state = |writable, running: Option<BassProgress>| {
        let reads = BassReads {
            enabled: running.is_none(),
            writable,
            running,
            result: None,
        };
        vec![(GUITAR, reads)]
    };
    let open = |store, live| WritePaths { store, live };

    c.set_bass_reads(state(false, None));
    screen.draw(vec![]);
    let output = screen.draw(vec![]);
    text_shape(&output, "Read-only device access");
    for label in [STORE, SEND] {
        assert!(find_text(&output, label).is_none(), "{label}");
    }

    open(true, true).with(|| {
        screen.connections.set_bass_reads(state(true, None));
        screen.draw(vec![]);
        text_shape(&screen.draw(vec![]), "Read and write device access");
        screen.click_text(STORE);
        screen.click_text("U1 red");
        let slot = BassSlot::stored(0x41).unwrap();
        assert_eq!(
            screen.action,
            Some(Action::BassRead(
                GUITAR,
                BassAction::Write(Write::Store(slot))
            ))
        );
        for (label, part) in [
            ("Pickup filters", LivePart::Filters),
            ("String levels", LivePart::Levels),
            ("Block enables", LivePart::Enables),
        ] {
            screen.click_text(SEND);
            screen.click_text(label);
            assert_eq!(
                screen.action,
                Some(Action::BassRead(
                    GUITAR,
                    BassAction::Write(Write::Live(part))
                ))
            );
        }
    });
    open(true, false).with(|| {
        screen.click_text(SEND);
        screen.click_text("Pickup filters");
        assert_eq!(screen.action, None, "the closed path stays disabled");
    });

    // A running write cannot be cancelled.
    screen
        .connections
        .set_bass_reads(state(true, Some(BassProgress::Writing)));
    let output = screen.draw(vec![]);
    text_shape(&output, BassProgress::Writing.label());
    assert!(find_text(&output, "Cancel bass read").is_none());
}
