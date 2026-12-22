use super::*;
use std::cell::Cell;
use std::rc::Rc;
use std::task::Poll;
use variax_workbench::session_log::{
    Endpoint, Operation, SessionGuard, SessionLog, Severity, SinkState,
};

fn frame(
    app: &mut Workbench,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> Vec<(String, Rect)> {
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1120., 760.))),
            events,
            ..Default::default()
        },
        |ctx| app.render(ctx),
    );
    painted_text(&output)
}

fn click(app: &mut Workbench, ctx: &egui::Context, label: &str) {
    frame(app, ctx, vec![]);
    let labels = frame(app, ctx, vec![]);
    let pos = labels
        .iter()
        .rfind(|(text, _)| text == label)
        .unwrap_or_else(|| panic!("missing {label} in {labels:?}"))
        .1
        .center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(app, ctx, vec![egui::Event::PointerMoved(pos), button(true)]);
    frame(app, ctx, vec![button(false)]);
}

fn open_from_help(app: &mut Workbench, ctx: &egui::Context) {
    click(app, ctx, "Help");
    click(app, ctx, "Help");
    click(app, ctx, "Diagnostics…");
}

fn wait_for_visible(app: &mut Workbench, ctx: &egui::Context, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let labels = frame(app, ctx, vec![]);
        if labels.iter().any(|(text, _)| text.starts_with(expected)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "missing {expected} in {labels:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn with_log(
    app: &mut Workbench,
    folder: PathBuf,
    expected: SinkState,
) -> (SessionLog, SessionGuard) {
    let (log, guard) = SessionLog::open(Some(folder), Severity::Error);
    let deadline = Instant::now() + Duration::from_secs(5);
    while log.status().state == SinkState::Starting {
        assert!(Instant::now() < deadline, "log worker did not start");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(log.status().state, expected);
    app.session_log_panel.use_log(log.clone());
    (log, guard)
}

#[test]
fn help_diagnostics_shows_the_session_and_exports_through_the_shared_picker() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("logs");
    let (log, _guard) = with_log(&mut app, folder.clone(), SinkState::Recording);
    Operation::with_log(&log, Endpoint::Workbench).finished(false);
    let source = log.status().path.unwrap();
    let target = root.path().join("export.jsonl");
    let ready = Rc::new(Cell::new(false));
    let select = ready.clone();
    let selected = target.clone();
    app.dialogs = Box::new(FakeDialogs {
        next_picker: Some(Box::pin(std::future::poll_fn(move |_| {
            if select.get() {
                Poll::Ready(Some(selected.clone()))
            } else {
                Poll::Pending
            }
        }))),
        ..Default::default()
    });

    open_from_help(&mut app, &ctx);
    for expected in [
        "Session log",
        "Recording to the session log.",
        "Minimum level: ERROR",
        &source.to_string_lossy(),
        &folder.to_string_lossy(),
        "Open log folder",
    ] {
        wait_for_visible(&mut app, &ctx, expected);
    }
    click(&mut app, &ctx, "Export session log…");
    assert!(app.picker.is_open());
    assert!(!app.request_picker(&ctx, PickRequest::Folder, PickerAction::OpenFile));
    assert!(!target.exists());
    ready.set(true);
    frame(&mut app, &ctx, vec![]);
    assert!(app.session_log_panel.export_pending());
    wait_for_visible(&mut app, &ctx, "Session log exported to ");
    assert!(!app.picker.is_open());
    let contents = fs::read_to_string(target).unwrap();
    let record: serde_json::Value = serde_json::from_str(&contents).unwrap();
    assert_eq!(record["severity"], "ERROR");
    assert_eq!(record["category"], "operation_finished");
    assert_eq!(contents, fs::read_to_string(source).unwrap());
}

#[test]
fn help_diagnostics_with_no_session_log_keeps_export_disabled() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    open_from_help(&mut app, &ctx);
    wait_for_visible(&mut app, &ctx, "Session logging is inactive.");
    wait_for_visible(&mut app, &ctx, "Minimum level: Unavailable");
    click(&mut app, &ctx, "Export session log…");
    assert!(!app.picker.is_open());
}

#[test]
fn help_diagnostics_shows_an_unwritable_sink_and_folder_open_error() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("logs");
    fs::write(&folder, b"blocks the log folder").unwrap();
    let (_log, _guard) = with_log(&mut app, folder.clone(), SinkState::Unavailable);

    open_from_help(&mut app, &ctx);
    wait_for_visible(&mut app, &ctx, "Workbench cannot write the session log.");
    wait_for_visible(&mut app, &ctx, &folder.to_string_lossy());
    click(&mut app, &ctx, "Export session log…");
    assert!(!app.picker.is_open());
    click(&mut app, &ctx, "Open log folder");
    wait_for_visible(&mut app, &ctx, "Could not open log folder:");
    assert_eq!(fs::read(folder).unwrap(), b"blocks the log folder");
}

#[test]
fn help_diagnostics_handles_cancel_collision_and_destination_failure() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("logs");
    let (log, guard) = SessionLog::open_lossless_for_test(Some(folder.clone()), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    let existing = root.path().join("existing.jsonl");
    let missing = root.path().join("missing").join("export.jsonl");
    let export = root.path().join("private-export.jsonl");
    fs::write(&existing, b"preserve contents").unwrap();
    app.dialogs = Box::new(FakeDialogs {
        save: [
            None,
            Some(existing.clone()),
            Some(missing.clone()),
            Some(export.clone()),
        ]
        .into(),
        ..Default::default()
    });

    open_from_help(&mut app, &ctx);
    click(&mut app, &ctx, "Export session log…");
    wait_for_visible(&mut app, &ctx, "Session log export canceled.");
    assert!(!app.picker.is_open());
    assert_eq!(root.path().read_dir().unwrap().count(), 2);

    click(&mut app, &ctx, "Export session log…");
    wait_for_visible(&mut app, &ctx, "That file already exists.");
    assert_eq!(fs::read(existing).unwrap(), b"preserve contents");

    click(&mut app, &ctx, "Export session log…");
    wait_for_visible(&mut app, &ctx, "Could not export session log:");
    assert!(!missing.exists());

    click(&mut app, &ctx, "Export session log…");
    wait_for_visible(&mut app, &ctx, "Session log exported to ");
    let snapshot = fs::read_to_string(export).unwrap();

    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = shell_records(&text);
    assert_eq!(records[0]["action"]["id"], "editor_help_menu");
    let records = &records[1..];
    assert_eq!(records[0]["action"]["id"], "help");
    assert_eq!(records[1]["action"]["id"], "diagnostics");
    assert_eq!(records.len(), 13);
    for (records, expected) in [
        (&records[2..4], &["queued", "cancelled"][..]),
        (&records[4..7], &["queued", "accepted", "failed"][..]),
        (&records[7..10], &["queued", "accepted", "failed"][..]),
        (&records[10..13], &["queued", "accepted", "applied"][..]),
    ] {
        for (record, disposition) in records.iter().zip(expected) {
            assert_eq!(record["action"]["id"], "export_session_log");
            assert_eq!(record["operation"], records[0]["operation"]);
            assert_eq!(record["disposition"], *disposition);
        }
    }
    // The worker takes the snapshot before the UI observes its result.
    assert_eq!(shell_records(&snapshot)[1..], records[..12]);
    for private in ["existing.jsonl", "export.jsonl", "That file already exists"] {
        assert!(!text.contains(private));
    }
}

#[cfg(unix)]
#[test]
fn help_diagnostics_folder_open_failure_is_correlated_without_logging_the_path() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("private-log-folder");
    let moved = root.path().join("moved");
    let (log, guard) = SessionLog::open_lossless_for_test(Some(folder.clone()), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    open_from_help(&mut app, &ctx);
    wait_for_visible(&mut app, &ctx, "Recording to the session log.");

    let filename = log.status().path.unwrap().file_name().unwrap().to_owned();
    fs::rename(&folder, &moved).unwrap();
    fs::write(
        &folder,
        b"blocks folder open before launching a file manager",
    )
    .unwrap();
    click(&mut app, &ctx, "Open log folder");
    wait_for_visible(&mut app, &ctx, "Could not open log folder:");
    frame(&mut app, &ctx, vec![]);

    drop(guard);
    let text = fs::read_to_string(moved.join(filename)).unwrap();
    let records = shell_records(&text);
    assert_eq!(records.len(), 5);
    for (event, disposition) in records[3..].iter().zip(["queued", "failed"]) {
        assert_eq!(event["action"]["id"], "open_log_folder");
        assert_eq!(event["operation"], records[3]["operation"]);
        assert_eq!(event["disposition"], disposition);
    }
    assert!(!text.contains("private-log-folder"));
    assert!(!text.contains("not a directory"));
}

fn shortcut(app: &mut Workbench, ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) {
    for pressed in [true, false] {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1120., 760.))),
                modifiers,
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
    }
}

pub(in crate::editor) fn shell_records(log: &str) -> Vec<serde_json::Value> {
    log.lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|record| record["control"] == "shell_command")
        .collect()
}

#[test]
fn home_open_and_shortcut_log_picker_admission_cancel_and_failure_without_private_data() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    let private_path = root.path().join("private-guitar-preset-320.vwm");
    let ready = Rc::new(Cell::new(false));
    let select = ready.clone();
    app.dialogs = Box::new(FakeDialogs {
        next_picker: Some(Box::pin(std::future::poll_fn(move |_| {
            if select.get() {
                Poll::Ready(None)
            } else {
                Poll::Pending
            }
        }))),
        open: [Some(private_path.clone())].into(),
        ..Default::default()
    });

    click(&mut app, &ctx, "Open file…");
    assert!(app.picker.is_open());
    shortcut(&mut app, &ctx, egui::Key::O, egui::Modifiers::COMMAND);
    assert!(app.picker.is_open());
    ready.set(true);
    frame(&mut app, &ctx, vec![]);
    assert!(!app.picker.is_open());
    assert!(app.shell_error.is_none());
    shortcut(&mut app, &ctx, egui::Key::O, egui::Modifiers::COMMAND);
    assert!(!app.picker.is_open());
    assert!(
        app.shell_error
            .as_ref()
            .unwrap()
            .contains("private-guitar-preset-320")
    );

    frame(
        &mut app,
        &ctx,
        vec![egui::Event::Text("private-key-input-320".into())],
    );
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(app.tabs.entries.is_empty());
    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = shell_records(&text);
    assert_eq!(records.len(), 5, "{text}");
    for (record, (input, disposition)) in records.iter().zip([
        ("button", "queued"),
        ("shortcut", "blocked"),
        ("button", "cancelled"),
        ("shortcut", "queued"),
        ("shortcut", "failed"),
    ]) {
        assert_eq!(record["category"], "ui");
        assert_eq!(record["severity"], "TRACE");
        assert_eq!(record["action"]["kind"], "shell_command");
        assert_eq!(record["action"]["id"], "open_file");
        assert_eq!(record["action"]["input"], input);
        assert_eq!(record["disposition"], disposition);
        assert_eq!(record["endpoint"], "workbench");
        assert!(record["operation"].is_u64());
    }
    assert_eq!(records[0]["operation"], records[2]["operation"]);
    assert_eq!(records[3]["operation"], records[4]["operation"]);
    assert_ne!(records[0]["operation"], records[3]["operation"]);
    assert!(!text.contains("private-guitar-preset-320"));
    assert!(!text.contains("private-key-input-320"));
    assert!(!text.contains("\"category\":\"transport\""));
}

#[test]
fn variax_tab_save_as_keeps_the_typed_shell_log_and_redacts_the_document() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    app.new_tab(registry::LEGACY_STARTUP);
    app.dialogs = Box::new(FakeDialogs {
        save: [None].into(),
        ..Default::default()
    });
    click(&mut app, &ctx, "Save As…");
    frame(&mut app, &ctx, vec![]);
    assert!(!app.picker.is_open());
    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = shell_records(&text);
    let save: Vec<_> = records
        .iter()
        .filter(|record| record["action"]["id"] == "save_as")
        .collect();
    assert_eq!(save.len(), 2, "{text}");
    for (record, disposition) in save.iter().zip(["queued", "cancelled"]) {
        assert_eq!(record["action"]["input"], "button");
        assert_eq!(record["endpoint"], "variax");
        assert_eq!(record["disposition"], disposition);
    }
    assert_eq!(save[0]["operation"], save[1]["operation"]);
    assert!(!text.contains("category\":\"transport"));
}

#[test]
fn in_editor_shortcuts_keep_the_tab_and_record_open_and_save_as_picker_cancellation() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    app.new_tab(registry::LEGACY_STARTUP);
    let tab = app.tabs.active;
    app.dialogs = Box::new(FakeDialogs {
        open: [None].into(),
        save: [None, None].into(),
        ..Default::default()
    });

    frame(&mut app, &ctx, vec![]);
    shortcut(&mut app, &ctx, egui::Key::O, egui::Modifiers::COMMAND);
    shortcut(&mut app, &ctx, egui::Key::S, egui::Modifiers::COMMAND);
    shortcut(
        &mut app,
        &ctx,
        egui::Key::S,
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
    );
    assert_eq!(app.tabs.active, tab);
    assert_eq!(app.tabs.entries.len(), 1);
    assert!(!app.picker.is_open());
    assert!(!app.tabs.entries[0].editor.dirty());
    frame(&mut app, &ctx, vec![]);

    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = shell_records(&text);
    assert_eq!(records.len(), 6, "{text}");
    let (pairs, remainder) = records.as_chunks::<2>();
    assert!(remainder.is_empty());
    for (pair, id) in pairs.iter().zip(["open_in_editor", "save", "save_as"]) {
        for (record, disposition) in pair.iter().zip(["queued", "cancelled"]) {
            assert_eq!(record["action"]["id"], id);
            assert_eq!(record["action"]["input"], "shortcut");
            assert_eq!(record["disposition"], disposition);
            assert_eq!(record["endpoint"], "variax");
        }
        assert_eq!(pair[0]["operation"], pair[1]["operation"]);
    }
    let family: Vec<_> = text
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|row| {
            row["control"] == "variax_editor"
                && matches!(
                    row["action"]["id"].as_str(),
                    Some("picker_admission" | "picker_result")
                )
        })
        .collect();
    assert_eq!(family.len(), 6, "{text}");
    let (family_pairs, remainder) = family.as_chunks::<2>();
    assert!(remainder.is_empty());
    for ((family, shell), command) in
        family_pairs
            .iter()
            .zip(pairs)
            .zip(["open_file", "save_as", "save_as"])
    {
        for ((family, shell), disposition) in
            family.iter().zip(shell).zip(["accepted", "cancelled"])
        {
            assert_eq!(family["operation"], shell["operation"]);
            assert_eq!(family["action"]["command"], command);
            assert_eq!(family["disposition"], disposition);
        }
    }
    assert_ne!(records[0]["operation"], records[2]["operation"]);
    assert!(!text.contains("\"category\":\"transport\""));
}

#[test]
fn discarded_editor_open_completes_the_family_operation_without_reading_the_path() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    app.new_tab(&super::super::podxt_panel::FAMILY);
    let tab = app.tabs.active.unwrap();

    let path = root.path().join("PRIVATE-tab-picker.l6t");
    let ready = Rc::new(Cell::new(false));
    let select = ready.clone();
    app.dialogs = Box::new(FakeDialogs {
        next_picker: Some(Box::pin(std::future::poll_fn(move |_| {
            if select.get() {
                Poll::Ready(Some(path.clone()))
            } else {
                Poll::Pending
            }
        }))),
        ..Default::default()
    });
    frame(&mut app, &ctx, vec![]);
    shortcut(&mut app, &ctx, egui::Key::O, egui::Modifiers::COMMAND);
    assert!(app.picker.is_open());
    app.tabs.close(tab);
    ready.set(true);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    assert!(!app.picker.is_open());
    assert!(app.shell_error.is_none());
    assert!(app.tabs.entries.is_empty());

    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let shell = shell_records(&text);
    assert_eq!(shell.len(), 2, "{text}");
    assert_eq!(shell[0]["action"]["id"], "open_in_editor");
    assert_eq!(shell[0]["disposition"], "queued");
    assert_eq!(shell[1]["disposition"], "cancelled");
    let family: Vec<_> = text
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|row| row["control"] == "podxt_command")
        .collect();
    assert_eq!(family.len(), 2, "{text}");
    assert_eq!(family[0]["disposition"], "queued");
    assert_eq!(family[1]["disposition"], "cancelled");
    for row in shell.iter().chain(&family) {
        assert_eq!(row["operation"], shell[0]["operation"]);
    }
    assert!(!text.contains("PRIVATE-tab-picker"));
}

struct DraftCloseFixture {
    draft: Rc<Cell<bool>>,
    label: &'static str,
}

impl FamilyTab for DraftCloseFixture {
    fn show(&mut self, _: &mut egui::Ui, _: &mut EditorServices<'_>) {}

    fn document_name(&self) -> Option<String> {
        Some(
            if self.label.contains("Variax") {
                "Guitar file"
            } else {
                "POD file"
            }
            .into(),
        )
    }

    fn pending_changes(&self) -> tabs::PendingChanges {
        self.draft
            .get()
            .then(|| self.label.into())
            .into_iter()
            .collect()
    }

    fn close_prompt(&mut self, ui: &mut egui::Ui, services: &mut EditorServices<'_>) {
        ui.scope(|ui| {
            if ui.button("Fail the test save").clicked() {
                services.close_save(Disposition::Failed);
            }
            if ui.button("Discard the test draft").clicked() {
                services.defer_discard::<Self>(egui::Id::new("draft"), |editor| {
                    editor.draft.set(false);
                });
                services.close = CloseResult::Ready;
            }
            if ui.button("Keep the test draft").clicked() {
                services.close = CloseResult::Cancelled;
            }
        });
    }

    fn status(&self) -> (&str, Option<&str>) {
        ("", None)
    }

    fn save_copy(&mut self, _: &egui::Context, _: &mut EditorServices<'_>) {}
}

#[test]
fn shared_close_lists_tab_items_and_logs_failed_save_and_cancel_without_discarding() {
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    ctx.style_mut(|style| style.animation_time = 0.0);
    let folder = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(folder.path().to_path_buf()), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    let guitar_draft = Rc::new(Cell::new(true));
    let pod_draft = Rc::new(Cell::new(true));
    let guitar_label = "PRIVATE Variax draft";
    let pod_label = "PRIVATE PODxt draft";
    app.new_tab(registry::LEGACY_STARTUP);
    app.tabs.entries[0].editor = Box::new(DraftCloseFixture {
        draft: guitar_draft.clone(),
        label: guitar_label,
    });
    app.new_tab(
        registry::FAMILIES
            .iter()
            .copied()
            .find(|family| family.info().id == "podxt")
            .unwrap(),
    );
    app.tabs.entries[1].editor = Box::new(DraftCloseFixture {
        draft: pod_draft.clone(),
        label: pod_label,
    });
    let guitar = app.tabs.entries[0].id;
    let pod = app.tabs.entries[1].id;

    let expect_items = |app: &mut Workbench, both: bool| {
        frame(app, &ctx, vec![]);
        let labels = frame(app, &ctx, vec![]);
        assert!(labels.iter().any(|(text, _)| text.contains(guitar_label)));
        assert_eq!(
            labels.iter().any(|(text, _)| text.contains(pod_label)),
            both
        );
        let count = if both { 2 } else { 1 };
        assert!(labels.iter().any(
            |(text, _)| text == &format!("Now resolving (1 of {count}): Offline · Guitar file")
        ));
        assert_eq!(
            labels
                .iter()
                .any(|(text, _)| text == "Also unsaved (2 of 2): Offline · POD file"),
            both
        );
    };
    app.close_tab(guitar, &ctx);
    expect_items(&mut app, false);
    click(&mut app, &ctx, "Fail the test save");
    expect_items(&mut app, false);
    assert_eq!(app.closing_tab, Some(guitar));
    click(&mut app, &ctx, "Keep the test draft");

    app.request_close(&ctx);
    expect_items(&mut app, true);
    click(&mut app, &ctx, "Discard the test draft");
    assert_eq!(app.closing_tab, Some(pod));
    let labels = frame(&mut app, &ctx, vec![]);
    assert!(
        labels
            .iter()
            .any(|(text, _)| text == "Now resolving (2 of 2): Offline · POD file")
    );
    assert!(guitar_draft.get());
    click(&mut app, &ctx, "Keep the test draft");
    assert!(guitar_draft.get() && pod_draft.get());
    assert_eq!(app.tabs.entries.len(), 2);
    assert!(!app.permit_close && app.close_request.is_none());

    drop(guard);
    let log_text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    assert!(!log_text.contains(guitar_label) && !log_text.contains(pod_label));
    let rows = log_text
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    let shell_ops = shell_records(&log_text);
    let quit = shell_ops
        .iter()
        .find(|row| row["action"]["id"] == "quit")
        .unwrap();
    let close = shell_ops
        .iter()
        .find(|row| row["action"]["id"] == "close_tab")
        .unwrap();
    for (operation, id, tab, outcome) in [
        (close, "save_close", guitar, "failed"),
        (quit, "close_affected_tab", guitar, "accepted"),
        (quit, "close_affected_tab", pod, "accepted"),
        (quit, "discard_close", guitar, "accepted"),
        (quit, "discard_close", guitar, "cancelled"),
        (quit, "cancel_close", pod, "cancelled"),
    ] {
        assert!(
            rows.iter().any(|row| {
                row["parent_operation"] == operation["operation"]
                    && row["action"]["id"] == id
                    && row["action"]["tab"] == tab
                    && row["disposition"] == outcome
            }),
            "missing {id}, tab {tab}, outcome {outcome}"
        );
    }
    assert!(!rows.iter().any(|row| row["category"] == "transport"));
}

struct CheckedCloseFixture {
    ready: Rc<Cell<bool>>,
    failed: bool,
}

impl FamilyTab for CheckedCloseFixture {
    fn show(&mut self, _: &mut egui::Ui, _: &mut EditorServices<'_>) {}
    fn pending_changes(&self) -> tabs::PendingChanges {
        Vec::new()
    }
    fn close_prompt(&mut self, _: &mut egui::Ui, _: &mut EditorServices<'_>) {}
    fn poll_close(&mut self) -> Poll<tabs::CloseRelease> {
        if !self.ready.get() {
            return Poll::Pending;
        }
        Poll::Ready(tabs::CloseRelease::Checked(if self.failed {
            Err("PRIVATE checked release error".into())
        } else {
            Ok(())
        }))
    }
    fn status(&self) -> (&str, Option<&str>) {
        ("", None)
    }
    fn save_copy(&mut self, _: &egui::Context, _: &mut EditorServices<'_>) {}
}

#[test]
fn shell_close_tab_and_queued_quit_correlate_each_checked_family_release_once() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    let ready = Rc::new(Cell::new(false));
    app.new_tab(registry::LEGACY_STARTUP);
    let variax = app.tabs.active.unwrap();
    app.tabs.entries[0].editor = Box::new(CheckedCloseFixture {
        ready: ready.clone(),
        failed: true,
    });
    app.new_tab(&super::super::podxt_panel::FAMILY);
    app.tabs.entries[1].editor = Box::new(CheckedCloseFixture {
        ready: Rc::new(Cell::new(true)),
        failed: false,
    });
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let pos = ctx.data(|data| {
        data.get_temp::<Rect>(egui::Id::new(("test-close-tab", variax)))
            .unwrap()
            .center()
    });
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(
        &mut app,
        &ctx,
        vec![egui::Event::PointerMoved(pos), pointer(true)],
    );
    frame(&mut app, &ctx, vec![pointer(false)]);
    assert!(app.tabs.index(variax).is_some());
    shortcut(&mut app, &ctx, egui::Key::Q, egui::Modifiers::CTRL);
    assert!(!app.permit_close);
    ready.set(true);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    assert!(app.tabs.index(variax).is_none());
    assert!(app.permit_close);

    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let shell = shell_records(&text);
    let action = |id: &str| {
        shell
            .iter()
            .filter(|row| row["action"]["id"] == id)
            .collect::<Vec<_>>()
    };
    let close = action("close_tab");
    let quit = action("quit");
    for (pair, admission, terminal) in
        [(&close, "accepted", "failed"), (&quit, "queued", "applied")]
    {
        assert_eq!(pair.len(), 2, "{text}");
        assert_eq!(pair[0]["disposition"], admission);
        assert_eq!(pair[1]["disposition"], terminal);
        assert_eq!(pair[0]["operation"], pair[1]["operation"]);
    }
    let releases: Vec<_> = text
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|row| row["category"] == "checked_release")
        .collect();
    assert_eq!(releases.len(), 2, "{text}");
    assert_eq!(releases[0]["parent_operation"], close[0]["operation"]);
    assert_eq!(releases[0]["endpoint"], "variax");
    assert_eq!(releases[0]["success"], false);
    assert_eq!(releases[1]["parent_operation"], quit[0]["operation"]);
    assert_eq!(releases[1]["endpoint"], "podxt");
    assert_eq!(releases[1]["success"], true);
    assert!(!text.contains("PRIVATE checked release error"));
}

#[test]
fn deferred_variax_open_keeps_the_shell_operation_when_its_picker_is_discarded() {
    let ctx = egui::Context::default();
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    app.new_tab(registry::LEGACY_STARTUP);
    let tab = app.tabs.active.unwrap();
    guitar_editor(&mut app, tab, "PRIVATE edit");
    assert!(app.tabs.entries[0].editor.dirty());

    let path = root.path().join("PRIVATE-deferred.vwm");
    let ready = Rc::new(Cell::new(false));
    let select = ready.clone();
    app.dialogs = Box::new(FakeDialogs {
        next_picker: Some(Box::pin(std::future::poll_fn(move |_| {
            if select.get() {
                Poll::Ready(Some(path.clone()))
            } else {
                Poll::Pending
            }
        }))),
        ..Default::default()
    });
    frame(&mut app, &ctx, vec![]);
    shortcut(&mut app, &ctx, egui::Key::O, egui::Modifiers::COMMAND);
    assert!(app.picker.is_open());
    assert!(!app.has_prompt());
    app.tabs.close(tab);
    frame(&mut app, &ctx, vec![]);
    assert!(app.picker.is_open(), "the native picker keeps its slot");
    ready.set(true);
    frame(&mut app, &ctx, vec![]);
    assert!(!app.picker.is_open());
    assert!(app.tabs.entries.is_empty());

    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let shell = shell_records(&text);
    assert_eq!(shell.len(), 2, "{text}");
    assert_eq!(shell[0]["action"]["id"], "open_in_editor");
    assert_eq!(shell[0]["disposition"], "queued");
    assert_eq!(shell[1]["action"]["id"], "open_in_editor");
    assert_eq!(shell[1]["disposition"], "cancelled");
    assert_eq!(shell[0]["operation"], shell[1]["operation"]);
    let family: Vec<_> = text
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|row| row["control"] == "variax_editor" && row["action"]["command"] == "open_file")
        .collect();
    assert_eq!(family.len(), 2, "{text}");
    for (row, action, outcome) in [
        (&family[0], "picker_admission", "accepted"),
        (&family[1], "picker_result", "cancelled"),
    ] {
        assert_eq!(row["operation"], shell[0]["operation"]);
        assert_eq!(row["action"]["id"], action);
        assert_eq!(row["disposition"], outcome);
    }
    assert!(!text.contains("PRIVATE"));
}

#[test]
fn workbench_hd_device_info_actions_are_logged_without_identity_data() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    app.new_tab(&workbench_hd_panel::FAMILY);
    click(&mut app, &ctx, "Device Info…");
    click(&mut app, &ctx, "Rescan");
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, "Close");
    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = shell_records(&text);
    for id in [
        "open_wb2_device_info",
        "rescan_wb2_device_info",
        "close_wb2_device_info",
    ] {
        assert!(
            records.iter().any(|record| record["action"]["id"] == id),
            "missing {id}: {text}"
        );
    }
    assert!(!text.contains("2.23"));
    assert!(!text.contains("JTV-69"));
    assert!(!text.contains("\"category\":\"transport\""));
}

#[test]
fn workbench_hd_open_and_save_as_use_the_shared_picker_and_log_redacted_results() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let root = tempfile::tempdir().unwrap();
    let (log, guard) =
        SessionLog::open_lossless_for_test(Some(root.path().join("logs")), Severity::Trace);
    app.session_log_panel.use_log(log.clone());
    app.new_tab(&workbench_hd_panel::FAMILY);
    let source = root.path().join("private-hd-source.whd");
    fs::create_dir(root.path().join("backup")).unwrap();
    let collision = root.path().join("backup/private-hd-destination.whd");
    let copy = root.path().join("copy.whd");
    fs::write(&source, EMPTY_PRESET).unwrap();
    fs::write(&collision, b"existing").unwrap();
    app.dialogs = Box::new(FakeDialogs {
        open: [None, Some(source.clone()), Some(source.clone())].into(),
        save: [None, Some(collision.clone()), Some(copy.clone())].into(),
        ..Default::default()
    });

    click(&mut app, &ctx, "Open Bank…");
    assert_eq!(app.tabs.entries.len(), 1);
    click(&mut app, &ctx, "Open Bundle…");
    assert!(app.shell_error.as_ref().unwrap().contains("FORM/WB2B"));
    assert_eq!(app.tabs.entries.len(), 1);
    click(&mut app, &ctx, "Open Preset…");
    assert_eq!(app.tabs.entries.len(), 2);
    assert!(app.shell_error.is_none());
    assert_eq!(
        app.tabs.entries[1].editor.source_path(),
        Some(source.as_path())
    );
    click(&mut app, &ctx, "Save As…");
    assert_eq!(
        app.tabs.entries[1].editor.source_path(),
        Some(source.as_path())
    );
    click(&mut app, &ctx, "Save As…");
    crate::editor::tests::click_prompt(&ctx, &mut app, "replace-existing-file");
    assert!(app.tabs.entries[1].editor.status().1.is_some());
    assert_eq!(
        app.tabs.entries[1].editor.source_path(),
        Some(source.as_path())
    );
    assert_eq!(fs::read(&collision).unwrap(), b"existing");
    click(&mut app, &ctx, "Save As…");
    assert_eq!(
        app.tabs.entries[1].editor.source_path(),
        Some(copy.as_path())
    );
    assert_eq!(fs::read(&copy).unwrap(), EMPTY_PRESET);
    assert_eq!(fs::read(&source).unwrap(), EMPTY_PRESET);
    assert!(app.tabs.entries[1].editor.status().1.is_none());

    drop(guard);
    let text = fs::read_to_string(log.status().path.unwrap()).unwrap();
    let records = shell_records(&text);
    let commands = records
        .iter()
        .filter(|record| record["action"]["id"].as_str().unwrap().contains("wb2"))
        .collect::<Vec<_>>();
    let expected = [
        ("open_wb2_bank", "cancelled"),
        ("open_wb2_bundle", "failed"),
        ("open_wb2_preset", "applied"),
        ("save_wb2_preset_as", "cancelled"),
        ("save_wb2_preset_as", "failed"),
        ("save_wb2_preset_as", "applied"),
    ];
    assert_eq!(commands.len(), expected.len() * 2, "{text}");
    for (pair, (action, outcome)) in commands.as_chunks::<2>().0.iter().zip(expected) {
        assert_eq!(pair[0]["disposition"], "queued");
        assert_eq!(pair[0]["action"]["id"], action);
        assert_eq!(pair[0]["operation"], pair[1]["operation"]);
        assert_eq!(pair[1]["disposition"], outcome);
        if outcome == "failed" {
            assert!(text.lines().any(|line| {
                let row: serde_json::Value = serde_json::from_str(line).unwrap();
                row["operation"] == pair[1]["operation"]
                    && row["category"] == "operation_finished"
                    && row["severity"] == "ERROR"
                    && row["success"] == false
            }));
        }
    }
    assert!(!text.contains("private-hd"));
    assert!(!text.contains("\"category\":\"transport\""));
}

#[test]
fn workbench_hd_bank_and_bundle_toolbar_actions_round_trip_the_open_files() {
    use variax_workbench::workbench_hd_bank_bundle::{Wb2Bank, Wb2Bundle, Wb2PresetRecord};

    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    app.new_tab(&workbench_hd_panel::FAMILY);
    let root = tempfile::tempdir().unwrap();
    let head = [1; 13];
    let bank = Wb2Bank::new(
        &head,
        std::array::from_fn(|_| Wb2PresetRecord::parse(EMPTY_PRESET).unwrap()),
    )
    .unwrap();
    let bank_bytes = bank.to_bytes().unwrap();
    let bundle_bytes = Wb2Bundle::new(&head, std::array::from_fn(|_| bank.clone()))
        .unwrap()
        .to_bytes()
        .unwrap();

    for (label, extension, bytes) in [("Bank", "bnk", bank_bytes), ("Bundle", "bun", bundle_bytes)]
    {
        let source = root.path().join(format!("source.{extension}"));
        let selection = root.path().join("copy");
        let destination = selection.with_extension(extension);
        fs::write(&source, &bytes).unwrap();
        app.dialogs = Box::new(FakeDialogs {
            open: [Some(source.clone())].into(),
            save: [Some(selection)].into(),
            ..Default::default()
        });

        click(&mut app, &ctx, &format!("Open {label}…"));
        let index = app.tabs.index(app.tabs.active.unwrap()).unwrap();
        assert_eq!(
            app.tabs.entries[index].editor.source_path(),
            Some(source.as_path())
        );
        click(&mut app, &ctx, &format!("Save {label} As…"));
        assert_eq!(
            app.tabs.entries[index].editor.source_path(),
            Some(destination.as_path())
        );
        assert_eq!(fs::read(source).unwrap(), bytes);
        assert_eq!(fs::read(destination).unwrap(), bytes);
    }
}
