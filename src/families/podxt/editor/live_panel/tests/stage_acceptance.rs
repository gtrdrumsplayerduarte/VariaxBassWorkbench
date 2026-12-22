mod cached_recall;
#[cfg(target_os = "linux")]
mod ordered_dispatch;

use super::super::edit::tests::{ScriptedAction, ScriptedKind};
use super::*;
use crate::editor::FakeDialogs;
use serde_json::Value as LogRow;
use variax_workbench::session_log::{SessionGuard, SessionLog, Severity};

fn visible_text(frame: &egui::FullOutput, label: &str) -> Option<Pos2> {
    visible_text_positions(frame, label).next()
}

fn visible_text_positions<'a>(
    frame: &'a egui::FullOutput,
    label: &'a str,
) -> impl DoubleEndedIterator<Item = Pos2> + 'a {
    fn find(shape: &egui::epaint::Shape, label: &str) -> Option<Pos2> {
        match shape {
            egui::epaint::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.rect.center().to_vec2())
            }
            egui::epaint::Shape::Vec(shapes) => shapes.iter().find_map(|item| find(item, label)),
            _ => None,
        }
    }
    frame.shapes.iter().filter_map(move |item| {
        let pos = find(&item.shape, label)?;
        item.clip_rect.contains(pos).then_some(pos)
    })
}

fn click_text(ctx: &egui::Context, app: &mut Workbench, label: &str) {
    let frame = render_stage(ctx, app, vec![]);
    let pos = visible_text(&frame, label)
        .unwrap_or_else(|| panic!("no visible {label:?}: {}", stage_frame(ctx, app)));

    click_position(ctx, app, pos);
}

fn click_diagnostic_edit(ctx: &egui::Context, app: &mut Workbench) {
    let frame = render_stage(ctx, app, vec![]);
    let position = visible_text_positions(&frame, "Edit")
        .max_by(|left, right| left.y.total_cmp(&right.y))
        .expect("diagnostic Edit appears below the shell Edit menu");
    click_position(ctx, app, position);
}

fn pointer(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn click_position(ctx: &egui::Context, app: &mut Workbench, pos: Pos2) {
    render_stage(
        ctx,
        app,
        vec![egui::Event::PointerMoved(pos), pointer(pos, true)],
    );
    render_stage(ctx, app, vec![pointer(pos, false)]);
}

fn render_diagnostics(
    ctx: &egui::Context,
    app: &mut Workbench,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 1000.0))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let id = app.tabs.active.expect("PODxt editor tab");
                app.with_tab(id, |entry, services| {
                    let editor = (&mut *entry.editor as &mut dyn std::any::Any)
                        .downcast_mut::<PodxtEditor>()
                        .expect("PODxt editor");
                    editor.device_check_panel(ui, services);
                });
            });
        },
    )
}

fn click_diagnostics(ctx: &egui::Context, app: &mut Workbench, label: &str) {
    let frame = render_diagnostics(ctx, app, vec![]);
    let pos = visible_text(&frame, label).unwrap_or_else(|| panic!("missing {label}"));
    render_diagnostics(
        ctx,
        app,
        vec![egui::Event::PointerMoved(pos), pointer(pos, true)],
    );
    render_diagnostics(ctx, app, vec![pointer(pos, false)]);
    for _ in 0..16 {
        render_diagnostics(ctx, app, vec![]);
    }
}

#[test]
fn diagnostics_contains_distinct_store_preparations_without_device_requests() {
    let ctx = egui::Context::default();
    let (mut app, _) = connected_fixture(&ctx);
    let ordinary = render_stage(&ctx, &mut app, vec![]);
    assert!(visible_text(&ordinary, "Store to POD…").is_none());
    let requests = app.podxt().live.device_requests;
    click_diagnostics(&ctx, &mut app, "PODxt Live diagnostics");
    click_diagnostics(&ctx, &mut app, "Store to POD…");
    let frame = render_diagnostics(&ctx, &mut app, vec![]);
    assert!(visible_text(&frame, "Prepare store…").is_some());
    assert!(visible_text(&frame, "Store original to slot").is_some());
    click_diagnostics(&ctx, &mut app, "Prepare store…");
    click_diagnostics(&ctx, &mut app, "Confirm Store to POD");
    let frame = render_diagnostics(&ctx, &mut app, vec![]);
    assert!(visible_text(&frame, "Store to POD").is_some());
    click_diagnostics(&ctx, &mut app, "Store original to slot");
    click_diagnostics(&ctx, &mut app, "Prepare saved slot…");
    let frame = render_diagnostics(&ctx, &mut app, vec![]);
    assert!(visible_text(&frame, "Store original to slot").is_some());
    assert!(visible_text(&frame, "Store to POD").is_none());
    let slot = Location::tone_from_label("5B").unwrap();
    let mut staged = app.podxt().live.locker_cached_patch(slot).unwrap();
    staged.rename("Keep staged").unwrap();
    app.podxt_mut()
        .live
        .stage_locker_patch(slot, &staged)
        .unwrap();
    click_diagnostics(&ctx, &mut app, "Store to POD…");
    assert!(app.podxt().live.locker_dirty());
    assert_eq!(
        app.podxt().live.locker_cached_patch(slot).unwrap().name(),
        "Keep staged"
    );
    assert_eq!(app.podxt().live.device_requests, requests);
}

fn current_fixture(ctx: &egui::Context) -> (Workbench, Presence) {
    let (mut app, presence) = connected_fixture(ctx);
    let panel = &mut app.podxt_mut().live;
    let first_slot = Location::new(BankKind::Tones, 0).unwrap();
    panel
        .snapshot
        .apply(ReadUpdate::Channel(first_slot), Instant::now());
    let playing = valid_dump("Playing Tone");
    let saved = valid_dump("Saved Channel");

    for (command, script, expected_writes) in [
        (
            ReadCommand::Current,
            VecDeque::from([
                (
                    PodxtRequest::Identity,
                    variax_workbench::identity_stage::bridge_reply(),
                ),
                (PodxtRequest::EditBuffer, playing.raw.clone()),
            ]),
            2,
        ),
        (
            ReadCommand::ToneBank,
            std::iter::once((
                PodxtRequest::Identity,
                variax_workbench::identity_stage::bridge_reply(),
            ))
            .chain(
                Location::all(&[BankKind::Tones])
                    .map(|slot| (PodxtRequest::Stored(slot), saved.raw.clone())),
            )
            .collect(),
            129,
        ),
    ] {
        let held = Cell::new(false);
        let writes = Cell::new(0);
        transaction(
            command,
            &AtomicBool::new(false),
            &AtomicBool::new(false),
            || {
                assert!(!held.replace(true));
                Ok(FakeLock(&held))
            },
            |_, run| {
                run(&mut FakeLink {
                    held: &held,
                    writes: &writes,
                    script,
                    reply: None,
                    time: &Cell::new(Duration::ZERO),
                })
            },
            |update| panel.snapshot.apply(update, Instant::now()),
            None,
        )
        .unwrap();
        assert_eq!(writes.get(), expected_writes);
        assert!(!held.get());
    }
    assert_eq!(panel.snapshot.library_count, Some(128));
    (app, presence)
}

fn local_tone(dir: &std::path::Path) -> PathBuf {
    let path = dir.join("local.l6t");
    let tone = pod_preset::PodTone::new_podxt_tone("Local Document").unwrap();
    std::fs::write(&path, tone.into_bytes()).unwrap();
    path
}

fn rendered(ctx: &egui::Context, app: &mut Workbench, labels: &[&str]) -> String {
    let visible = stage_frame(ctx, app);
    for label in labels {
        assert!(visible.contains(label), "missing {label:?}: {visible}");
    }
    visible
}

fn key_event(key: egui::Key, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn finish_playing_read(ctx: &egui::Context, app: &mut Workbench, requests: usize) {
    assert_eq!(app.podxt().live.device_requests, requests);
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.podxt().busy() {
        assert!(
            Instant::now() < deadline,
            "fake playing-tone read did not finish"
        );
        std::thread::yield_now();
        render_stage(ctx, app, vec![]);
    }
    assert_eq!(
        app.podxt().live.snapshot.tone.as_ref().unwrap().name(),
        "Read Live Tone"
    );
    assert!(!app.podxt().live.editor.needs_refresh());
    assert!(app.podxt().stage_is_current());
}

#[test]
fn playing_tone_read_uses_one_command_for_pointer_recovery_and_keyboard_read() {
    let ctx = egui::Context::default();
    let (mut app, _) = connected_fixture(&ctx);
    let live = &mut app.podxt_mut().live;
    live.initial_refresh = false;
    live.resume_live = false;
    live.editor.use_fake_get();
    assert!(live.editor.needs_refresh());
    let requests = live.device_requests;

    let label = "Read playing tone";
    let visible = rendered(&ctx, &mut app, &[label, "Apply to playing tone"]);
    assert_eq!(visible.lines().filter(|line| *line == label).count(), 1);
    assert!(!visible.contains("Open tone or bank…"));
    click_text(&ctx, &mut app, label);
    assert!(app.podxt().busy());
    assert!(!app.podxt().live.can_refresh_current());
    finish_playing_read(&ctx, &mut app, requests + 1);

    let frame = render_stage(&ctx, &mut app, vec![]);
    let pos = visible_text(&frame, label).expect("visible Read playing tone");
    assert!(
        (0..50).any(|_| {
            render_stage(&ctx, &mut app, vec![key_event(egui::Key::Tab, true)]);
            render_stage(&ctx, &mut app, vec![key_event(egui::Key::Tab, false)]);
            ctx.memory(|m| m.focused())
                .and_then(|id| ctx.read_response(id))
                .is_some_and(|response| response.rect.center().distance(pos) < 3.0)
        }),
        "Read playing tone is keyboard focusable"
    );
    render_stage(&ctx, &mut app, vec![key_event(egui::Key::Enter, true)]);
    render_stage(&ctx, &mut app, vec![key_event(egui::Key::Enter, false)]);
    finish_playing_read(&ctx, &mut app, requests + 2);
    click_text(&ctx, &mut app, "File actions");
    rendered(&ctx, &mut app, &["Save copy (disk)…"]);
}

#[test]
fn playing_tone_read_refuses_unavailable_route_staged_edits_and_pending_reply() {
    let ctx = egui::Context::default();
    let (mut app, _) = connected_fixture(&ctx);
    let live = &mut app.podxt_mut().live;
    live.initial_refresh = false;
    live.resume_live = false;
    assert!(!live.can_refresh_current());
    let requests = live.device_requests;
    click_text(&ctx, &mut app, "Read playing tone");
    assert_eq!(app.podxt().live.device_requests, requests);

    let live = &mut app.podxt_mut().live;
    live.editor.use_fake_get();
    assert!(live.can_refresh_current());
    live.editor.stage_test_target(podxt::LiveTarget::Basic(
        Control::Drive,
        podxt::Target::Value(podxt::Value::new(73).unwrap()),
    ));
    assert!(!live.can_refresh_current());
    click_text(&ctx, &mut app, "Read playing tone");
    let live = &mut app.podxt_mut().live;
    assert_eq!(live.device_requests, requests);
    assert!(live.has_staged_edits());
    live.editor.discard_staged();

    live.editor.reply_pending.store(true, Ordering::Release);
    assert!(!live.can_refresh_current());
    click_text(&ctx, &mut app, "Read playing tone");
    let live = &app.podxt().live;
    assert_eq!(live.device_requests, requests);
    assert!(!live.busy());
    assert_eq!(live.snapshot.tone.as_ref().unwrap().name(), "Stage Current");
}

#[test]
fn shell_open_keeps_a_dirty_podxt_document_when_the_prompt_is_cancelled() {
    let ctx = egui::Context::default();
    let mut app = startup_app(&ctx, None);
    app.new_tab(&super::super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    let directory = tempfile::tempdir().unwrap();
    let path = local_tone(directory.path());
    let bytes = std::fs::read(&path).unwrap();
    let next = directory.path().join("next.l6t");
    std::fs::write(&next, &bytes).unwrap();
    app.dialogs = Box::new(FakeDialogs {
        pod_open: [Some(path.clone()), Some(next)].into(),
        ..Default::default()
    });
    let log = EditorLog::attach(&ctx, &mut app);
    click_text(&ctx, &mut app, "Open…");
    let tab = app.tabs.active;
    let editor = app.podxt_mut();
    editor.pod_name = "Edited File".into();
    editor.apply_pod_name();
    assert!(editor.dirty());
    click_text(&ctx, &mut app, "Open…");
    assert!(app.podxt().stage_has_pending_document());
    stage_frame(&ctx, &mut app);
    click_text(&ctx, &mut app, "Cancel");

    assert!(!app.podxt().stage_has_pending_document());
    assert!(app.podxt().dirty());
    assert_eq!(app.podxt().source_path(), Some(path.as_path()));
    assert_eq!(app.tabs.active, tab);
    assert_eq!(app.tabs.entries.len(), 1);
    let private_path = path.to_str().unwrap().to_owned();
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    let rows = log.read(&[&private_path, "next.l6t", "Edited File"]);
    let cancel = rows
        .iter()
        .find(|row| {
            row["podxt_action"] == "cancel_open"
                && rows.iter().any(|open| {
                    open["podxt_action"] == "open_tone_file"
                        && open["operation"] == row["operation"]
                })
        })
        .unwrap();
    let facts: Vec<_> = rows
        .iter()
        .filter(|row| {
            row["operation"] == cancel["operation"] && row["podxt_action"] == "open_tone_file"
        })
        .map(|row| row["disposition"].as_str().unwrap())
        .collect();
    assert_eq!(facts, ["queued", "accepted", "queued", "cancelled"]);
    assert!(!rows.iter().any(|row| row["category"] == "transport"));
}

#[test]
fn named_podxt_ask_save_retains_a_draft_after_collision_and_keeps_the_source_on_rename() {
    let ctx = egui::Context::default();
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut app = startup_app(&ctx, None);
    app.new_tab(&super::super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    let directory = tempfile::tempdir().unwrap();
    let source = local_tone(directory.path());
    let original = std::fs::read(&source).unwrap();
    let next = directory.path().join("Next.l6t");
    let named = directory.path().join("Edited File.l6t");
    std::fs::write(&next, &original).unwrap();
    std::fs::write(&named, b"existing destination").unwrap();
    app.dialogs = Box::new(FakeDialogs {
        pod_open: [Some(source.clone()), Some(next.clone()), Some(next.clone())].into(),
        ..Default::default()
    });

    click_text(&ctx, &mut app, "Open…");
    app.podxt_mut().pod_name = "Edited File".into();
    assert_eq!(app.podxt_mut().apply_pod_name(), Disposition::Applied);
    click_text(&ctx, &mut app, "Open…");
    stage_frame(&ctx, &mut app);
    click_text(&ctx, &mut app, "Yes");
    stage_frame(&ctx, &mut app);
    click_text(&ctx, &mut app, "Rename");
    assert!(!app.podxt().stage_has_pending_document());
    assert!(app.podxt().dirty());
    assert!(app.podxt().pod_message.contains("changes were not saved"));
    assert_eq!(std::fs::read(&source).unwrap(), original);
    assert_eq!(std::fs::read(&named).unwrap(), b"existing destination");

    std::fs::remove_file(&named).unwrap();
    click_text(&ctx, &mut app, "Open…");
    stage_frame(&ctx, &mut app);
    click_text(&ctx, &mut app, "Yes");
    stage_frame(&ctx, &mut app);
    click_text(&ctx, &mut app, "Rename");
    assert!(!app.podxt().stage_has_pending_document());
    assert_eq!(app.podxt().source_path(), Some(next.as_path()));
    assert_eq!(std::fs::read(&source).unwrap(), original);
    let saved = pod_preset::PodTone::parse(std::fs::read(named).unwrap()).unwrap();
    assert_eq!(saved.name(), "Edited File");
}

#[test]
fn connected_file_and_device_library_previews_keep_the_playing_snapshot_until_disconnect() {
    let ctx = egui::Context::default();
    let (mut app, presence) = current_fixture(&ctx);
    // The displayed local path must fit without hiding the library row.
    let directory = tempfile::tempdir_in(".").unwrap();
    app.dialogs = Box::new(FakeDialogs {
        pod_open: [Some(local_tone(directory.path()))].into(),
        ..Default::default()
    });
    rendered(
        &ctx,
        &mut app,
        &["Connected", "Playing · 1A", "Playing Tone", "On PODxt Live"],
    );
    let before = app.podxt().live.snapshot.tone.clone();
    let requests = app.podxt().live.device_requests;

    // A library click in the playing view with Live editing off cannot recall.
    click_text(&ctx, &mut app, "2A  Saved Channel");
    assert!(app.podxt().stage_is_current());
    assert_eq!(app.podxt().live.device_requests, requests);

    click_text(&ctx, &mut app, "Open…");
    rendered(
        &ctx,
        &mut app,
        &["File editor", "Local Document", "Back to playing tone"],
    );
    assert!(!app.podxt().stage_is_current());
    let editor = app.podxt_mut();
    editor.pod_name = "Dirty Document".into();
    editor.apply_pod_name();
    click_text(&ctx, &mut app, "2A  Saved Channel");
    rendered(
        &ctx,
        &mut app,
        &["Save Changes?", "Dirty Document", "Playing · 1A"],
    );
    click_text(&ctx, &mut app, "Cancel");

    click_text(&ctx, &mut app, "Back to playing tone");
    assert!(app.podxt().stage_is_current());
    assert!(app.podxt().dirty());
    app.podxt_mut().show_file_stage();
    rendered(
        &ctx,
        &mut app,
        &["Dirty Document", "Unsaved", "Playing · 1A"],
    );
    click_text(&ctx, &mut app, "2A  Saved Channel");
    click_text(&ctx, &mut app, "No");
    rendered(&ctx, &mut app, &["Device library copy", "Saved Channel"]);
    assert_eq!(app.podxt().live.snapshot.tone, before);
    assert_eq!(
        app.podxt().live.playing_channel(),
        Location::tone_from_label("1A")
    );
    assert_eq!(app.podxt().live.device_requests, requests);

    click_text(&ctx, &mut app, "Back to playing tone");
    assert!(app.podxt().stage_is_current());
    rendered(&ctx, &mut app, &["Playing Tone", "Playing · 1A"]);

    presence.attached.set(false);
    app.next_detection = Instant::now();
    let visible = rendered(
        &ctx,
        &mut app,
        &["Disconnected", "Device library copy", "Saved Channel"],
    );
    assert!(!visible.contains("Playing Tone"), "{visible}");
    assert!(!visible.contains("Playing ·"), "{visible}");
    assert!(!visible.contains("Back to playing tone"), "{visible}");
    assert!(app.podxt().live.snapshot.tone.is_none());
    assert!(app.podxt().live.snapshot.library.is_empty());
    assert_eq!(app.podxt().live.historical_library.len(), 128);
    assert!(!app.podxt().live.connected());
    assert!(!app.podxt().live.live_editing);
    assert_eq!(app.podxt().live.device_requests, requests);
    assert!(!app.podxt().busy());
}

#[test]
fn modified_playing_channel_hover_keeps_the_click_hint() {
    let ctx = egui::Context::default();
    let (mut app, _) = connected_fixture(&ctx);
    ctx.style_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let slot = Location::tone_from_label("5B").unwrap();
    assert!(app.podxt().live.channel_modified(slot));
    let row = "5B !  Saved 5B";
    rendered(&ctx, &mut app, &[row, "Modified · not stored on device"]);
    let frame = render_stage(&ctx, &mut app, vec![]);
    let position = visible_text(&frame, row).unwrap();
    render_stage(&ctx, &mut app, vec![egui::Event::PointerMoved(position)]);
    let visible = rendered(
        &ctx,
        &mut app,
        &["Select a channel in Live to recall it, or right-click to open a file copy."],
    );
    assert!(!visible.contains("Cached saved slot compared"));
}

#[test]
fn playing_header_keeps_audio_in_toolbar_and_modified_notice_inline() {
    for width in [960.0, 1470.0] {
        let ctx = egui::Context::default();
        let (mut app, _) = connected_fixture(&ctx);
        let render = |app: &mut Workbench| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 900.0))),
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            )
        };
        render(&mut app);
        let frame = render(&mut app);
        let toolbar = visible_text(&frame, "File actions").unwrap();
        let audio = visible_text(&frame, "No live audio").unwrap();
        let name = visible_text(&frame, "Stage Current").unwrap();
        let modified = visible_text(&frame, "Modified · not stored on device").unwrap();
        assert!(
            audio.y < name.y,
            "audio must precede the tone header at {width}"
        );
        if width == 1470.0 {
            assert!((audio.y - toolbar.y).abs() < 10.0);
            assert!((modified.y - name.y).abs() < 10.0);
        }
    }
}

#[test]
fn ordinary_gui_tap_sends_only_tempo_and_updates_both_note_displays() {
    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let mut tone = valid_dump("Note-synced tone");
    // Both NOTE axes start at quarter notes and 120 BPM (2 Hz and 500 ms).
    for (cc, value) in [
        (51, 6),
        (31, 6),
        (89, 9),
        (90, 48),
        (29, 16),
        (61, 41),
        (30, 31),
        (62, 4),
    ] {
        tone.raw[39 + cc] = value;
    }

    let writes = Rc::new(Cell::new(0));
    let writes_for_link = Rc::clone(&writes);
    let requests: VecDeque<_> = LiveControl::Additional(Setting::Tempo)
        .messages(800)
        .map(|(_, _, request)| (request, vec![]))
        .collect();
    assert_eq!(
        requests
            .iter()
            .map(|(request, _)| request.bytes())
            .collect::<Vec<_>>(),
        [vec![0xb0, 89, 6], vec![0xb0, 90, 32]]
    );
    let script = RefCell::new(Some(requests));
    let panel = &mut app.podxt_mut().live;
    panel.advanced_edits = false;
    panel.live_editing = true;
    let before = podxt::EditorBuffer {
        channel: panel.snapshot.channel.unwrap(),
        tone,
        packs: Packs(15),
    };
    panel.editor.accept_follow(before.clone());
    panel.update_playing(before.clone());
    panel.test_direct_transport = Some(Box::new(move |transaction, amp_defaults| {
        let held = Cell::new(true);
        let time = Cell::new(Duration::ZERO);
        let mut quiet = Quiet;
        let mut session = MidiSession::new(
            FakeLink {
                held: &held,
                script: script
                    .borrow_mut()
                    .take()
                    .expect("one accepted Tap transaction"),
                reply: None,
                time: &time,
                writes: &writes_for_link,
            },
            &hardware_gates::PodxtEditorWrite,
            &mut quiet,
        );
        let buffer = transaction.send(&mut session, amp_defaults, &mut false)?;
        assert_eq!(writes_for_link.get(), 2);
        assert_eq!(time.get(), Duration::ZERO, "Tap must not read or wait");
        Ok(buffer)
    }));
    assert!(app.podxt().live.can_edit_directly());

    let start = Instant::now();
    for ms in [0, 0, 2400] {
        app.podxt_mut().stage.direct_tap_now = Some(start + Duration::from_millis(ms));
        click_text(&ctx, &mut app, "Tap");
        assert_eq!(writes.get(), 0);
        assert_eq!(app.podxt().live.snapshot.tone.as_ref(), Some(&before.tone));
    }
    app.podxt_mut().stage.direct_tap_now = Some(start + Duration::from_millis(3150));
    click_text(&ctx, &mut app, "Tap");
    assert_eq!(writes.get(), 2);
    rendered(&ctx, &mut app, &["80.0 BPM"]);

    let after = app.podxt().live.editor.direct_current().unwrap();
    assert_eq!(after.tone.cc(51), 6);
    assert_eq!(after.tone.cc(31), 6);
    for (block, label, value) in [
        ("pod-block-mod", "Mod Speed", "1.33Hz"),
        ("pod-block-delay", "Delay Time", "750ms"),
    ] {
        let position = app.podxt().pod_buttons[block].center();
        click_position(&ctx, &mut app, position);
        rendered(&ctx, &mut app, &[label, value]);
    }
    assert_eq!(writes.get(), 2);
}

#[test]
fn ordinary_direct_send_processes_buffered_undo_after_send_returns() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };
    use variax_workbench::{
        HistoryAction,
        podxt_live_actions::direct::{Intent, Transaction},
    };

    struct RecordingLink(Rc<RefCell<Vec<Vec<u8>>>>);
    impl Link for RecordingLink {
        fn path(&self) -> MidiPath {
            MidiPath::PodxtMidi
        }
        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.0.borrow_mut().push(bytes.to_vec());
            Ok(())
        }
        fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
            Ok(None)
        }
        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }
        fn pause(&mut self, _: Duration) {}
    }

    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let writes = Rc::new(RefCell::new(Vec::new()));
    let actions = Rc::new(RefCell::new(Vec::new()));
    let completed = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (gesture_tx, gesture_rx) = mpsc::channel();
    let finished_for_input = Arc::clone(&completed);
    let input = std::thread::spawn(move || {
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!finished_for_input.load(Ordering::Acquire));
        let modifiers = egui::Modifiers {
            command: true,
            ctrl: true,
            ..Default::default()
        };
        gesture_tx
            .send(egui::Event::Key {
                key: egui::Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            })
            .unwrap();
        release_tx.send(()).unwrap();
    });
    let panel = &mut app.podxt_mut().live;
    panel.advanced_edits = false;
    panel.live_editing = true;
    let before = podxt::EditorBuffer {
        channel: panel.snapshot.channel.unwrap(),
        tone: panel.snapshot.tone.clone().unwrap(),
        packs: Packs(4),
    };
    panel.editor.accept_follow(before.clone());
    panel.update_playing(before.clone());
    let output = Rc::clone(&writes);
    let trace = Rc::clone(&actions);
    panel.test_direct_transport = Some(Box::new(move |transaction, amp_defaults| {
        let mut actions = trace.borrow_mut();
        let kind = match &transaction {
            Transaction::Gesture(_) => "control",
            Transaction::Restore(_) => "restore",
        };
        actions.push(kind);
        let hold = actions.len() == 2;
        drop(actions);
        if hold {
            started_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        let mut link = RecordingLink(Rc::clone(&output));
        let mut quiet = Quiet;
        let mut session =
            MidiSession::new(&mut link, &hardware_gates::PodxtEditorWrite, &mut quiet);
        transaction.send(&mut session, amp_defaults, &mut false)
    }));
    let log = diagnostics::CommandLog::begin(&ctx, PodxtAction::DirectEdit);
    assert_eq!(
        panel.direct_edit(
            Intent::Parameters(vec![("DRIVE".to_owned(), 0.25_f32.to_bits())]),
            false,
            false,
            &log
        ),
        Disposition::Applied
    );
    let prior = panel.editor.direct_current().unwrap().clone();
    assert!(panel.editor.history_available(HistoryAction::Undo));
    assert_eq!(panel.editor.draft_counts(), (1, 0));
    let device_requests = panel.device_requests;

    let frame = render_stage(&ctx, &mut app, vec![]);
    assert!(visible_text(&frame, "Restore playing snapshot").is_none());
    assert!(visible_text(&frame, "Cancel pending Undo").is_none());
    let start = app.podxt().pod_buttons["pod-block-amp"].left_top() + egui::vec2(11.0, 15.0);
    click_position(&ctx, &mut app, start);
    completed.store(true, Ordering::Release);
    input.join().unwrap();
    // The harness buffers the key while the synchronous frame is held; it does
    // not claim that a native window system dispatches input in the same way.
    let undo_event = gesture_rx
        .try_recv()
        .expect("Undo gesture arrived while direct send was held");
    assert_eq!(&*actions.borrow(), &["control", "control"]);
    assert_ne!(
        app.podxt().live.editor.direct_current().unwrap().tone,
        prior.tone
    );
    assert!(
        app.podxt()
            .live
            .editor
            .history_available(HistoryAction::Undo)
    );
    assert_eq!(app.podxt().live.editor.draft_counts(), (1, 0));
    assert!(
        !app.podxt()
            .live
            .editor
            .status_text()
            .is_some_and(|status| status.contains("Undo pending"))
    );
    let modifiers = egui::Modifiers {
        command: true,
        ctrl: true,
        ..Default::default()
    };
    let _ = ctx.run(
        egui::RawInput {
            modifiers,
            events: vec![undo_event],
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 820.0))),
            ..Default::default()
        },
        |ctx| app.render(ctx),
    );
    assert_eq!(&*actions.borrow(), &["control", "control", "restore"]);
    assert_eq!(
        app.podxt().live.editor.direct_current().unwrap().tone,
        prior.tone
    );
    assert_eq!(app.podxt().live.editor.draft_counts(), (1, 0));
    assert!(
        app.podxt()
            .live
            .editor
            .history_available(HistoryAction::Undo)
    );
    assert!(
        app.podxt()
            .live
            .editor
            .history_available(HistoryAction::Redo)
    );
    assert!(!app.podxt().live.editor.busy());
    assert_eq!(app.podxt().live.device_requests, device_requests);
    assert_eq!(writes.borrow().len(), 3);
    assert!(writes.borrow().iter().all(|bytes| bytes.len() == 3
        && bytes[0] == 0xb0
        && [Control::Drive.cc(), Control::AmpEnable.cc()].contains(&bytes[1])));
}

#[test]
fn direct_drive_edit_marks_playing_channel_until_save_readback() {
    use variax_workbench::podxt_live_actions::direct::Edit;

    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let slot = Location::tone_from_label("1A").unwrap();
    let panel = &mut app.podxt_mut().live;
    let before = podxt::EditorBuffer {
        channel: slot,
        tone: panel.stored_tone(slot).unwrap().clone(),
        packs: Packs(4),
    };
    panel.editor.accept_follow(before.clone());
    panel.update_playing(before.clone());
    rendered(&ctx, &mut app, &["1A  Saved Channel"]);

    let edit = Edit::parameters(&before, &[("DRIVE", 1.0_f32.to_bits())]).unwrap();
    let affects_sync = edit.affects_sync();
    let held = Cell::new(true);
    let writes = Cell::new(0);
    let time = Cell::new(Duration::ZERO);
    let mut quiet = Quiet;
    let mut session = MidiSession::new(
        FakeLink {
            held: &held,
            writes: &writes,
            script: VecDeque::from([(
                PodxtRequest::Set(Control::Drive, podxt::Value::new(127).unwrap()),
                vec![],
            )]),
            reply: None,
            time: &time,
        },
        &hardware_gates::PodxtEditorWrite,
        &mut quiet,
    );
    let edited = edit.send(&mut session, false, &mut false).unwrap();
    assert_eq!(writes.get(), 1);
    let panel = &mut app.podxt_mut().live;
    panel
        .editor
        .accept_follow_edit(edited.clone(), affects_sync);
    panel.update_playing(edited.clone());
    assert!(panel.channel_draft(slot).is_some());
    rendered(&ctx, &mut app, &["1A !  Saved Channel"]);

    let panel = &mut app.podxt_mut().live;
    panel.apply_follow_update(
        ReadUpdate::Stored(StoredTone {
            location: slot,
            tone: edited.tone,
        }),
        Instant::now(),
    );
    assert!(panel.channel_draft(slot).is_none());
    let visible = rendered(&ctx, &mut app, &["1A  Saved Channel"]);
    assert!(!visible.contains("1A !"), "{visible}");
}

#[test]
fn every_named_unsaved_channel_has_a_marker_and_appears_in_the_close_warning() {
    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let panel = &mut app.podxt_mut().live;
    let entries = ["1A Amber", "1B Birch", "1C Cedar"];
    for item in entries {
        let (label, name) = item.split_once(' ').unwrap();
        let channel = Location::tone_from_label(label).unwrap();
        let before = podxt::EditorBuffer {
            channel,
            tone: valid_dump(name),
            packs: Packs(4),
        };
        let mut edited = before.clone();
        edited.tone.raw[39 + usize::from(Control::Drive.cc())] ^= 1;
        panel
            .editor
            .publish_test_edit(panel.device.as_ref().unwrap(), before, edited);
    }
    assert_eq!(app.podxt().pending_changes(), entries);
    rendered(
        &ctx,
        &mut app,
        &["1A !  Amber", "1B !  Birch", "1C !  Cedar"],
    );

    app.request_close(&ctx);
    rendered(
        &ctx,
        &mut app,
        &[
            "Closing discards these unsaved PODxt channel edits.",
            "1A Amber",
            "1B Birch",
            "1C Cedar",
        ],
    );
}

#[test]
fn retained_draft_status_survives_file_preview_and_warns_before_close() {
    let ctx = egui::Context::default();
    let (mut app, presence) = current_fixture(&ctx);
    let log = EditorLog::attach(&ctx, &mut app);
    let slot = Location::tone_from_label("1A").unwrap();
    let saved = app.podxt().live.stored_tone(slot).unwrap().clone();
    let before = podxt::EditorBuffer {
        channel: slot,
        tone: valid_dump("Playing Tone"),
        packs: Packs(4),
    };
    let mut draft = before.clone();
    draft.tone.raw[39 + usize::from(Control::Drive.cc())] ^= 0x3f;
    {
        let panel = &mut app.podxt_mut().live;
        panel.editor.publish_test_edit(
            panel.device.as_ref().unwrap(),
            before.clone(),
            draft.clone(),
        );
        panel.update_playing(draft.clone());
    }
    rendered(
        &ctx,
        &mut app,
        &["Modified · not stored on device", "1A !  Playing Tone"],
    );
    assert_eq!(app.podxt().live.stored_tone(slot), Some(&saved));
    assert!(app.podxt().dirty());

    let directory = tempfile::tempdir().unwrap();
    let path = local_tone(directory.path());
    app.podxt_mut()
        .open_stage_document(std::fs::read(path).unwrap());
    rendered(&ctx, &mut app, &["Local Document", "1A !"]);
    assert_eq!(app.podxt().live.snapshot.tone, Some(draft.tone));
    assert_eq!(app.podxt().live.draft_counts(), (1, 0));
    click_text(&ctx, &mut app, "Back to playing tone");
    assert!(app.podxt().stage_is_current());

    let requests = app.podxt().live.device_requests;
    presence.attached.set(false);
    app.next_detection = Instant::now();
    let visible = rendered(&ctx, &mut app, &["Drafts from a previous PODxt connection"]);
    assert!(visible.contains("1A !  Playing Tone"));
    assert_eq!(app.podxt().live.draft_counts(), (0, 1));

    app.request_close(&ctx);
    rendered(
        &ctx,
        &mut app,
        &[
            "Closing discards these unsaved PODxt channel edits.",
            "1A Playing Tone (previous connection)",
            "Save",
            "Keep editing",
            "Discard",
        ],
    );
    click_text(&ctx, &mut app, "Save");
    assert!(!app.permit_close);
    assert_eq!(app.podxt().live.draft_counts(), (0, 1));
    click_text(&ctx, &mut app, "Keep editing");
    assert!(!app.permit_close);
    assert_eq!(app.podxt().live.draft_counts(), (0, 1));
    assert_eq!(app.podxt().live.device_requests, requests);

    let podxt_tab = app.tabs.active.unwrap();
    app.new_tab(crate::editor::registry::LEGACY_STARTUP);
    let variax_tab = app.tabs.active.unwrap();
    app.variax_mut()
        .change(|preset| preset.rename("Pending edit"));

    app.request_close(&ctx);
    rendered(
        &ctx,
        &mut app,
        &[
            "1A Playing Tone (previous connection)",
            "Variax",
            "Position 1-2: Pending edit",
        ],
    );
    click_text(&ctx, &mut app, "Discard");
    click_text(&ctx, &mut app, "Keep editing");
    assert!(!app.permit_close);
    assert!(app.variax().dirty());
    assert_eq!(app.podxt().live.draft_counts(), (0, 1));

    app.request_close(&ctx);
    click_text(&ctx, &mut app, "Keep editing");
    assert!(!app.permit_close);
    app.close_tab(podxt_tab, &ctx);
    click_text(&ctx, &mut app, "Discard");
    assert!(app.tabs.index(podxt_tab).is_none());
    assert!(app.tabs.index(variax_tab).is_some());
    assert!(!app.permit_close);
    let rows = log.read(&["Playing Tone", "Saved Channel", "Pending edit"]);
    for (action, expected, count) in [
        ("keep_editing_on_close", "cancelled", 2),
        ("discard_drafts_on_close", "accepted", 2),
    ] {
        assert_eq!(
            rows.iter()
                .filter(|row| row["podxt_action"] == action
                    && row["disposition"] == expected
                    && row["action"]["input"] == "pointer")
                .count(),
            count
        );
    }
}

#[test]
fn playing_channel_update_reveals_the_row_and_live_click_uses_local_copy() {
    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let final_row = "32D  Saved Channel";
    let initial = render_stage(&ctx, &mut app, vec![]);
    assert!(visible_text(&initial, final_row).is_none());

    let panel = &mut app.podxt_mut().live;
    let slot = Location::tone_from_label("32D").unwrap();
    // Inject a completed physical program-change publication, without a device.
    panel.snapshot.channel = Some(slot);
    panel.snapshot.tone = panel.stored_tone(slot).cloned();
    panel.live_editing = true;
    panel.reveal_playing = true;

    let mut revealed = false;
    for _ in 0..24 {
        ctx.request_repaint();
        let frame = render_stage(&ctx, &mut app, vec![]);
        assert!(visible_text(&frame, "Playing · 32D").is_some());
        if visible_text(&frame, final_row).is_some() {
            revealed = true;
            break;
        }
    }
    assert!(
        revealed,
        "physical update should scroll to the playing channel"
    );

    let live = &mut app.podxt_mut().live;
    live.initial_refresh = false;
    live.editor.set_live(true);
    live.editor.use_fake_recall();
    let requests = live.device_requests;
    let log = EditorLog::attach(&ctx, &mut app);
    click_text(&ctx, &mut app, "31D  Saved Channel");
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.podxt().live.editor.busy() {
        assert!(
            Instant::now() < deadline,
            "fake channel recall did not finish"
        );
        std::thread::yield_now();
        render_stage(&ctx, &mut app, vec![]);
    }
    let panel = &app.podxt().live;
    assert_eq!(panel.device_requests, requests + 1);
    assert_eq!(panel.playing_channel(), Location::tone_from_label("31D"));
    assert_eq!(
        panel.snapshot.tone.as_ref().unwrap().name(),
        "Saved Channel"
    );
    let visible = rendered(&ctx, &mut app, &["Playing · 31D"]);
    assert!(!visible.contains("Read playing tone"));
    assert!(!visible.contains("Reconnect"));
    let target = Location::tone_from_label("31D").unwrap();
    let rows = operation_for(&log.read(&["Before recall", "Saved Channel"]), target);
    let checked = position(&rows, |row| row["evidence"] == "cached_slot");
    assert_eq!(rows[checked]["target"], 123);
    assert!(rows.iter().any(program_sent));
}

#[test]
fn offline_startup_imports_full_backup_and_browses_only_channels_in_stage() {
    let ctx = egui::Context::default();
    let directory = tempfile::tempdir().unwrap();
    let preferences = directory.path().join("preferences.json");
    let backup = complete_backup(directory.path(), "Backup Playing", "Backup Tone");
    let manifest = std::fs::read(backup.join("MANIFEST.sha256")).unwrap();
    let mut app = startup_app(&ctx, Some(preferences.clone()));
    app.new_tab(&super::super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    app.dialogs = Box::new(FakeDialogs {
        folder: [Some(backup.clone())].into(),
        pod_open: [Some(local_tone(directory.path()))].into(),
        ..Default::default()
    });

    // A complete backup on disk does not bypass explicit import.
    let visible = rendered(&ctx, &mut app, &["Default Tone", "offline", "Amp ·"]);
    assert!(!visible.contains("Backup Playing"), "{visible}");
    assert!(
        !visible.contains("Open a tone or create a new one"),
        "{visible}"
    );
    click_text(&ctx, &mut app, "File actions");
    rendered(&ctx, &mut app, &["Restore file tone…"]);
    click_text(&ctx, &mut app, "Use library backup…");
    rendered(
        &ctx,
        &mut app,
        &["Backup Playing", "Library backup", "1A  Backup Tone"],
    );
    assert_eq!(
        pod_preset::latest_podxt_backup(&preferences)
            .unwrap()
            .entries
            .len(),
        299
    );

    click_text(&ctx, &mut app, "1A  Backup Tone");
    rendered(&ctx, &mut app, &["Backup Tone", "Library backup · offline"]);
    assert!(!app.podxt().stage_is_current());
    click_text(&ctx, &mut app, "Open…");
    rendered(&ctx, &mut app, &["Local Document", "File editor"]);

    let visible = rendered(&ctx, &mut app, &["Tone channels", "1A  Backup Tone"]);
    for hidden in [
        "Amp Setups",
        "FX Setups",
        "Backup Amp",
        "Backup FX",
        "Playing ·",
        "Back to playing tone",
    ] {
        assert!(!visible.contains(hidden), "{visible}");
    }

    assert!(!app.podxt().busy());
    assert!(!app.podxt().dirty());
    assert!(app.podxt().live.snapshot.tone.is_none());
    assert_eq!(app.podxt().live.device_requests, 0);
    assert_eq!(
        std::fs::read(backup.join("MANIFEST.sha256")).unwrap(),
        manifest
    );
}

#[test]
fn offline_channel_copy_correlates_cancel_and_discard_without_device_requests() {
    let ctx = egui::Context::default();
    let directory = tempfile::tempdir().unwrap();
    let backup = complete_backup(directory.path(), "Private Playing", "Private Saved");
    let mut app = startup_app(&ctx, None);
    app.new_tab(&super::super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    app.dialogs = Box::new(FakeDialogs {
        folder: [Some(backup)].into(),
        ..Default::default()
    });
    let log = EditorLog::attach(&ctx, &mut app);
    click_text(&ctx, &mut app, "File actions");
    click_text(&ctx, &mut app, "Use library backup…");

    let editor = app.podxt_mut();
    editor.pod_name = "Private Edited".into();
    editor.apply_pod_name();
    assert!(editor.dirty());

    click_text(&ctx, &mut app, "1A  Private Saved");
    assert!(app.podxt().stage_has_pending_document());
    stage_frame(&ctx, &mut app);
    click_text(&ctx, &mut app, "Cancel");
    assert!(app.podxt().dirty());

    click_text(&ctx, &mut app, "1A  Private Saved");
    assert!(app.podxt().stage_has_pending_document());
    stage_frame(&ctx, &mut app);
    click_text(&ctx, &mut app, "No");
    assert!(!app.podxt().stage_has_pending_document());
    assert!(!app.podxt().dirty());
    assert_eq!(app.podxt().pod_name, "Private Saved");
    assert_eq!(app.podxt().live.device_requests, 0);
    stage_frame(&ctx, &mut app);

    let rows = log.read(&["Private Playing", "Private Saved", "Private Edited"]);
    let opens: Vec<_> = rows
        .iter()
        .filter(|row| {
            row["podxt_action"] == "view_channel_copy" && row["disposition"] == "accepted"
        })
        .collect();
    assert_eq!(opens.len(), 2);
    assert_ne!(opens[0]["operation"], opens[1]["operation"]);
    let records = |open: &LogRow| {
        rows.iter()
            .filter(|row| row["operation"] == open["operation"])
            .filter_map(|row| Some((row["podxt_action"].as_str()?, row["disposition"].as_str()?)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        records(opens[0]),
        [
            ("view_channel_copy", "accepted"),
            ("view_channel_copy", "queued"),
            ("cancel_open", "cancelled"),
            ("view_channel_copy", "cancelled"),
        ]
    );
    assert_eq!(
        records(opens[1]),
        [
            ("view_channel_copy", "accepted"),
            ("view_channel_copy", "queued"),
            ("discard_and_open", "accepted"),
            ("discard_and_open", "applied"),
            ("view_channel_copy", "applied"),
        ]
    );
    assert!(!rows.iter().any(|row| row["category"] == "transport"));
}

#[test]
fn follow_renders_tuner_and_fx_updates_without_replacing_an_edited_file_preview() {
    let ctx = egui::Context::default();
    let (mut app, _) = connected_fixture(&ctx);
    let playing_slot = Location::tone_from_label("5B").unwrap();
    let saved_fx = Location::new(BankKind::FxSetups, 11).unwrap();
    let neighbor_fx = Location::new(BankKind::FxSetups, 12).unwrap();
    let playing = valid_dump("Stage Current");
    let mut recalled = playing.clone();
    let delay_mix = Control::DelayMix.cc();
    recalled.raw[39 + usize::from(delay_mix)] = 82;

    let directory = tempfile::tempdir().unwrap();
    let path = local_tone(directory.path());
    let disk_bytes = fs::read(&path).unwrap();
    app.dialogs = Box::new(FakeDialogs {
        pod_open: [Some(path.clone())].into(),
        ..Default::default()
    });
    click_text(&ctx, &mut app, "Open…");
    let editor = app.podxt_mut();
    editor.pod_name = "Edited File".into();
    editor.apply_pod_name();
    let edited_bytes = editor.pod_library.tone(0).unwrap().as_bytes().to_vec();
    assert!(editor.dirty());
    assert_ne!(edited_bytes, disk_bytes);

    let panel = &mut editor.live;
    for (slot, name) in [(saved_fx, b"Old FX".as_slice()), (neighbor_fx, b"Other FX")] {
        panel.snapshot.apply(
            ReadUpdate::Stored(StoredTone {
                location: slot,
                tone: tone(name),
            }),
            Instant::now(),
        );
    }
    let library_before = panel.snapshot.library.clone();
    rendered(&ctx, &mut app, &["Edited File", "Unsaved", "Playing · 5B"]);
    click_text(&ctx, &mut app, "Back to playing tone");

    // Keep the worker present while each publication goes through the real
    // editor poll. The test drives its transaction synchronously for exact
    // assertions between notifications, without racing egui against a reader.
    let panel = &mut app.podxt_mut().live;
    let snapshot = Arc::new(Mutex::new(panel.snapshot.clone()));
    let stop = Arc::new(AtomicBool::new(false));
    let (finish, wait) = std::sync::mpsc::channel();
    panel.worker = Some(Worker {
        log: None,
        acquired: None,
        command: ReadCommand::Follow,
        device: panel.device.clone().unwrap(),
        stop: Arc::clone(&stop),
        snapshot: Arc::clone(&snapshot),
        thread: Some(std::thread::spawn(move || {
            wait.recv().map_err(|error| error.to_string())
        })),
    });
    let requests = panel.device_requests;

    let mut first_reply = playing.raw.clone();
    first_reply.extend([0xb4, 69, 127, 0xb4, 69, 0]);
    first_reply.extend([0xf0, 0, 1, 0x0c, 3, 0x10, 4, 19, 11, 0xf7]);
    first_reply.extend([0xf0, 0, 1, 0x0c, 3, 0x24, 3, 11, 0xf7]);
    let saved = valid_dump("New FX");
    let held = Cell::new(false);
    let writes = Cell::new(0);
    let clock = Cell::new(Duration::ZERO);
    let mut notice_time = None;
    let mut publications = VecDeque::from([
        "initial",
        "tuner on",
        "tuner off",
        "recall",
        "save notice",
        "save",
    ]);
    let result = transaction(
        ReadCommand::Follow,
        &stop,
        &AtomicBool::new(false),
        || {
            assert!(!held.replace(true));
            Ok(FakeLock(&held))
        },
        |_, run| {
            run(&mut FakeLink {
                held: &held,
                script: VecDeque::from([
                    (
                        PodxtRequest::Identity,
                        variax_workbench::identity_stage::bridge_reply(),
                    ),
                    (PodxtRequest::EditBuffer, first_reply),
                    (PodxtRequest::EditBuffer, recalled.raw.clone()),
                    (
                        PodxtRequest::Stored(saved_fx),
                        [saved.raw.clone(), vec![0xf0, 0, 1, 0x0c, 3, 0x72, 0xf7]].concat(),
                    ),
                ]),
                reply: None,
                time: &clock,
                writes: &writes,
            })
        },
        |update| {
            let phase = publications
                .pop_front()
                .expect("unexpected Follow publication");
            if phase == "save notice" {
                assert!(matches!(update, ReadUpdate::SaveNotice(slot) if slot == saved_fx));
            }
            snapshot.lock().unwrap().apply(update, Instant::now());
            match phase {
                "initial" => {
                    let visible = rendered(&ctx, &mut app, &["Stage Current", "Playing · 5B"]);
                    assert!(!visible.contains("Tuner active on POD"));
                }
                "tuner on" => {
                    rendered(&ctx, &mut app, &["Tuner active on POD", "Stage Current"]);
                    assert!(!app.podxt().live.tuner.is_open());
                    assert_eq!(app.podxt().live.snapshot.tone.as_ref(), Some(&playing));
                }
                "tuner off" => {
                    // Recall and save notifications follow in this same MIDI packet.
                    let visible = rendered(&ctx, &mut app, &["Stage Current"]);
                    assert!(!visible.contains("Tuner active on POD"));
                    assert_eq!(app.podxt().live.snapshot.tone.as_ref(), Some(&playing));
                    click_text(&ctx, &mut app, "File actions");
                    click_text(&ctx, &mut app, "Open file editor");
                }
                "save notice" => {
                    assert_eq!(snapshot.lock().unwrap().library, library_before);
                    notice_time = Some(clock.get());
                    assert_eq!(writes.get(), 3);
                }
                "recall" => {
                    rendered(&ctx, &mut app, &["Edited File", "Unsaved", "Playing · 5B"]);
                    assert!(!app.podxt().stage_is_current());
                    let panel = &app.podxt().live;
                    assert_eq!(panel.snapshot.tone.as_ref(), Some(&recalled));
                    assert_eq!(panel.snapshot.library, library_before);
                    assert_eq!(writes.get(), 3);
                }
                "save" => {
                    // The dump poll and the shared 100 ms marker window precede publication.
                    let request_time =
                        clock.get() - line6_devices::session::POLL - Duration::from_millis(100);
                    assert_eq!(
                        request_time - notice_time.unwrap(),
                        Duration::from_millis(2500)
                    );
                    let visible =
                        rendered(&ctx, &mut app, &["Edited File", "Unsaved", "Playing · 5B"]);
                    for hidden in ["FX Setups", "Old FX", "New FX", "Other FX"] {
                        assert!(!visible.contains(hidden), "{visible}");
                    }
                    let editor = app.podxt();
                    assert!(!editor.stage_is_current());
                    assert_eq!(editor.pod_library.tone(0).unwrap().as_bytes(), edited_bytes);
                    assert_eq!(editor.stage.path.as_ref(), Some(&path));
                    assert_eq!(editor.live.snapshot.tone.as_ref(), Some(&recalled));
                    let mut library_after = library_before.clone();
                    library_after.insert(saved_fx.address(), saved.clone());
                    assert_eq!(editor.live.snapshot.library, library_after);
                    stop.store(true, Ordering::Release);
                }
                _ => unreachable!(),
            }
            assert_eq!(app.podxt().live.playing_channel(), Some(playing_slot));
        },
        None,
    );
    assert_eq!(result, Err("PODxt read cancelled.".into()));
    assert!(publications.is_empty());
    assert_eq!(writes.get(), 4);
    assert!(!held.get());
    assert_eq!(fs::read(path).unwrap(), disk_bytes);

    click_text(&ctx, &mut app, "Back to playing tone");
    rendered(&ctx, &mut app, &["Stage Current", "Playing · 5B"]);
    let editor = app.podxt_mut();
    assert!(editor.stage_is_current());
    let (displayed, _) = editor.live.stage_tone().unwrap().unwrap();
    assert_eq!(
        displayed.to_podxt_payload().unwrap()[32 + usize::from(delay_mix)],
        82
    );
    assert!(editor.dirty());
    assert_eq!(editor.live.device_requests, requests);
    finish.send(()).unwrap();
    let mut worker = editor.live.worker.take().unwrap();
    worker.thread.take().unwrap().join().unwrap().unwrap();
}

#[test]
fn connection_sync_adopts_only_a_complete_released_result() {
    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let panel = &mut app.podxt_mut().live;
    let slot = Location::all(&[BankKind::Tones]).next().unwrap();

    for (count, result, stopped, expected) in [
        (19, Ok(()), false, "ended after 19 entries"),
        (
            128,
            Err("USB release failed".into()),
            false,
            "USB release failed",
        ),
        (128, Ok(()), true, "read cancelled"),
        (128, Ok(()), false, ""),
    ] {
        let mut snapshot = Snapshot::default();
        snapshot.apply(ReadUpdate::LibraryStarted, Instant::now());
        for location in Location::all(&[BankKind::Tones]).take(count) {
            snapshot
                .library
                .insert(location.address(), valid_dump("New snapshot"));
        }
        snapshot.library_count = Some(count);
        let thread = std::thread::spawn(move || result);
        while !thread.is_finished() {
            std::thread::yield_now();
        }
        panel.worker = Some(Worker {
            log: None,
            command: ReadCommand::ToneBank,
            device: panel.device.clone().unwrap(),
            stop: Arc::new(AtomicBool::new(stopped)),
            acquired: Some(Arc::new(AtomicBool::new(true))),
            snapshot: Arc::new(Mutex::new(snapshot)),
            thread: Some(thread),
        });
        panel.poll(&ctx);
        match panel.connection_sync_update().unwrap() {
            SyncUpdate::Finished(Ok(())) => {
                assert!(expected.is_empty());
                assert_eq!(panel.stored_tone(slot).unwrap().name(), "New snapshot");
            }
            SyncUpdate::Finished(Err(error)) => {
                assert!(!expected.is_empty() && error.contains(expected), "{error}");
                assert_eq!(panel.stored_tone(slot).unwrap().name(), "Saved Channel");
            }
            _ => panic!("worker should have finalized"),
        }
        assert_eq!(panel.snapshot.library.len(), 128);
        assert!(panel.connection_sync_update().is_none());
    }
}

#[test]
fn local_library_cleanup_failure_is_retained_for_tab_close() {
    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let panel = &mut app.podxt_mut().live;
    let snapshot = Snapshot {
        cleanup_failed: true,
        ..Default::default()
    };
    let thread = std::thread::spawn(|| Err("release failed".into()));
    while !thread.is_finished() {
        std::thread::yield_now();
    }
    panel.worker = Some(Worker {
        log: None,
        command: ReadCommand::ToneBank,
        device: panel.device.clone().unwrap(),
        stop: Arc::new(AtomicBool::new(true)),
        acquired: None,
        snapshot: Arc::new(Mutex::new(snapshot)),
        thread: Some(thread),
    });
    panel.poll(&ctx);
    assert!(panel.local_sync_cleanup_failed());
}

#[test]
fn same_verified_attachment_keeps_the_current_display_and_sends_no_refresh() {
    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let mut panel = std::mem::take(&mut app.podxt_mut().live);
    let device = app.tabs.entries[0].device.as_ref();
    let saved = panel.snapshot.library.clone();
    let tone = panel.snapshot.tone.clone();
    let selection = panel.playing_channel();
    assert!(tone.is_some());

    assert!(panel.has_session_library());
    assert!(!panel.set_device(None));
    assert!(panel.has_session_library());
    assert!(panel.snapshot.library.is_empty());
    assert_eq!(panel.historical_library, saved);
    assert!(panel.set_device(device));
    assert!(panel.has_session_library());
    assert_eq!(panel.snapshot.library, saved);
    assert!(panel.historical_library.is_empty());
    assert_eq!(panel.snapshot.tone, tone);
    assert_eq!(panel.playing_channel(), selection);
    assert!(panel.playing_unverified());

    let requests = panel.device_requests;
    panel.poll(&ctx);
    assert_eq!(panel.device_requests, requests);
    assert!(matches!(
        panel.connection_sync_admission(),
        SyncAdmission::Complete
    ));
    assert!(!panel.initial_refresh);
}

#[test]
fn home_reopen_reads_the_current_tone_then_selects_a_local_copy() {
    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    app.connections.dismiss();
    let tab = app.tabs.active.unwrap();
    let old_key = app.podxt().live.device.clone().unwrap();
    let requests = app.podxt().live.device_requests;
    app.podxt_mut().live.editor.use_fake_get();
    app.podxt_mut().live.editor.use_fake_recall();

    render_stage(&ctx, &mut app, vec![]);
    let close = ctx.data(|data| {
        data.get_temp::<egui::Rect>(egui::Id::new(("test-close-tab", tab)))
            .unwrap()
            .center()
    });
    for pressed in [true, false] {
        render_stage(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(close),
                egui::Event::PointerButton {
                    pos: close,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert!(app.tabs.entries.is_empty());
    click_text(&ctx, &mut app, "Open live editor");
    assert_eq!(app.tabs.active, Some(tab));
    render_stage(&ctx, &mut app, vec![]);
    assert_eq!(app.podxt().live.device_requests, requests);
    click_text(&ctx, &mut app, "Read playing tone");
    finish_playing_read(&ctx, &mut app, requests + 1);
    let panel = &app.podxt().live;
    assert!(panel.live_editing);
    assert_eq!(panel.device.as_ref(), Some(&old_key));
    assert_eq!(panel.snapshot.library_count, Some(128));
    assert!(matches!(
        panel.connection_sync_admission(),
        SyncAdmission::Complete
    ));

    click_text(&ctx, &mut app, "1B  Saved Channel");
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.podxt().live.editor.busy() {
        assert!(Instant::now() < deadline, "fake recall did not finish");
        std::thread::yield_now();
        render_stage(&ctx, &mut app, vec![]);
    }
    let panel = &app.podxt().live;
    assert_eq!(panel.device_requests, requests + 2);
    assert_eq!(panel.playing_channel(), Location::tone_from_label("1B"));
    assert_eq!(
        panel.snapshot.tone.as_ref().unwrap().name(),
        "Saved Channel"
    );
    assert_eq!(panel.snapshot.library_count, Some(128));
}

#[test]
fn unconfirmed_return_keeps_failed_and_cancelled_downloads_out_of_the_live_sidebar() {
    let ctx = egui::Context::default();
    let (mut app, presence) = current_fixture(&ctx);
    let tab = app.tabs.active.unwrap();
    let old = app.podxt().live.device.clone().unwrap();
    let slot = Location::new(BankKind::Tones, 0).unwrap();
    presence.attached.set(false);
    app.next_detection = Instant::now();
    stage_frame(&ctx, &mut app);
    presence.attached.set(true);
    app.next_detection = Instant::now();
    stage_frame(&ctx, &mut app);
    let replacement = app.podxt().live.device.clone().unwrap();
    assert_eq!(app.tabs.active, Some(tab));
    assert_eq!(replacement.attachment.path, old.attachment.path);
    assert_ne!(replacement, old);
    assert!(app.podxt().live.has_session_library());
    assert!(!matches!(
        app.podxt().live.connection_sync_admission(),
        SyncAdmission::Complete
    ));

    assert!(app.podxt().live.initial_refresh);

    for (result, cancelled) in [(Err("failed read".into()), false), (Ok(()), true)] {
        let panel = &mut app.podxt_mut().live;
        // Even a complete captured buffer needs a successful worker and release.
        let worker = std::thread::spawn(move || result);
        while !worker.is_finished() {
            std::thread::yield_now();
        }
        let mut captured = Snapshot::default();
        captured.apply(ReadUpdate::LibraryStarted, Instant::now());
        for location in Location::all(&[BankKind::Tones]) {
            captured.apply(
                ReadUpdate::Stored(StoredTone {
                    location,
                    tone: valid_dump("Replacement"),
                }),
                Instant::now(),
            );
        }
        panel.worker = Some(Worker {
            log: None,
            command: ReadCommand::ToneBank,
            device: replacement.clone(),
            acquired: Some(Arc::new(AtomicBool::new(true))),
            stop: Arc::new(AtomicBool::new(cancelled)),
            snapshot: Arc::new(Mutex::new(captured)),
            thread: Some(worker),
        });
        panel.snapshot.channel = Some(slot);
        panel.snapshot.tone = Some(valid_dump("Replacement current"));
        panel.live_editing = true;
        let visible = stage_frame(&ctx, &mut app);
        assert!(
            visible.contains("PODxt tone channels not loaded"),
            "{visible}"
        );
        assert!(!visible.contains("Saved Channel"), "{visible}");
        assert!(!app.podxt().live.has_historical_addresses());
        assert!(!visible.contains("On PODxt Live"), "{visible}");
        assert!(!app.podxt().live.has_library_bank(BankKind::Tones));
        assert!(app.podxt().live.stored_tone(slot).is_none());
        assert!(!app.podxt().live.channel_modified(slot));
        assert_eq!(
            app.podxt().live.historical_tone(slot).unwrap().name(),
            "Saved Channel"
        );
    }

    let frame = render_stage(&ctx, &mut app, vec![]);
    assert!(visible_text(&frame, "1A  Saved Channel").is_none());
    assert!(app.podxt().stage_is_current());
}

#[test]
fn known_podxt_return_reuses_addresses_and_checks_new_generation_by_sidebar() {
    let temp = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let (source, target) = recall_pair();
    let saved_a = valid_dump("Saved 2A");
    let (mut app, presence, steps, previous_b) = recall_fixture(&ctx, &saved_a, &saved_a);
    app.defaults.preferences = Some(temp.path().join("preferences"));
    let original = app.podxt().live.device.clone().unwrap();
    let id = app.tabs.active.unwrap();
    let index = app.tabs.index(id).unwrap();
    assert_eq!(app.podxt().live.stored_tone(target), Some(&previous_b));
    app.tabs.entries[index].remember_connection_library();
    #[cfg(target_os = "linux")]
    {
        app.podxt_mut().live.test_ordered_bank = true;
    }

    presence.attached.set(false);
    app.next_detection = Instant::now();
    render_stage(&ctx, &mut app, vec![]);
    let requests = app.podxt().live.device_requests;
    let mut read = recall_source(source, &saved_a);
    read.extend([recall_packs(), recall_channel(source)]);
    expect_action(&steps, None, read, || Ok(()));
    presence.attached.set(true);
    app.next_detection = Instant::now();
    render_stage(&ctx, &mut app, vec![]);

    finish_action(&ctx, &mut app, &steps);
    let panel = &app.podxt().live;
    assert_ne!(panel.device.as_ref(), Some(&original));
    assert_eq!(app.tabs.active, Some(id));
    assert_eq!(panel.device_requests, requests + 1, "one reconnect read");
    assert_eq!(panel.playing_channel(), Some(source));
    assert!(panel.has_historical_addresses());
    assert!(panel.snapshot.recall_bank.is_none());
    assert!(panel.stored_tone(target).is_none());
    rendered(&ctx, &mut app, &["Previous download"]);
    let actual_b = valid_dump("Different saved 2B");
    expect_action(
        &steps,
        Some(target),
        vec![
            (PodxtRequest::Program(target), vec![]),
            (PodxtRequest::Stored(target), actual_b.raw.clone()),
        ],
        || Ok(()),
    );
    click_text(&ctx, &mut app, "2B  Saved 2B");
    finish_action(&ctx, &mut app, &steps);
    assert_eq!(app.podxt().live.playing_channel(), Some(target));
    assert_eq!(app.podxt().live.snapshot.tone.as_ref(), Some(&actual_b));
    assert!(app.podxt().stage_is_current());
    assert_eq!(app.podxt().live.device_requests, requests + 2);

    // A verified device on an unknown route opens its own tab. The original
    // RAM names stay on the offline tab and are not offered by the new one.
    presence.attached.set(false);
    app.next_detection = Instant::now();
    render_stage(&ctx, &mut app, vec![]);
    presence.replacement_port.set(true);
    presence.attached.set(true);
    app.next_detection = Instant::now();
    render_stage(&ctx, &mut app, vec![]);
    let unknown = app
        .tabs
        .entries
        .iter()
        .find(|entry| {
            entry
                .device
                .as_ref()
                .is_some_and(|tab| tab.device.key.attachment.path == "8-3")
        })
        .expect("verified replacement gets its own tab")
        .id;
    app.tabs.active = Some(unknown);
    let visible = stage_frame(&ctx, &mut app);
    assert!(!visible.contains("Saved 2B"), "{visible}");
}

type RecallSteps = Arc<Mutex<VecDeque<super::super::edit::tests::ScriptedAction>>>;

fn recall_channel(slot: Location) -> (PodxtRequest, Vec<u8>) {
    let index = slot.index() as u8;
    (
        PodxtRequest::QueryGlobal(podxt::Global::CurrentChannel),
        vec![
            0xf0,
            0,
            1,
            0x0c,
            3,
            0x56,
            17,
            0,
            0,
            index >> 4,
            index & 15,
            0xf7,
        ],
    )
}

fn recall_source(slot: Location, tone: &EditBuffer) -> Vec<(PodxtRequest, Vec<u8>)> {
    vec![
        (
            PodxtRequest::Identity,
            variax_workbench::identity_stage::bridge_reply(),
        ),
        recall_channel(slot),
        (PodxtRequest::EditBuffer, tone.raw.clone()),
    ]
}

fn recall_packs() -> (PodxtRequest, Vec<u8>) {
    (
        PodxtRequest::InstalledPacks,
        vec![0xf0, 0, 1, 0x0c, 3, 0x0e, 0, 4, 0xf7],
    )
}

fn expect_action(
    steps: &RecallSteps,
    target: Option<Location>,
    requests: Vec<(PodxtRequest, Vec<u8>)>,
    release: impl FnOnce() -> Result<(), String> + Send + 'static,
) {
    steps.lock().unwrap().push_back(ScriptedAction {
        kind: target.map_or(ScriptedKind::Get, ScriptedKind::Recall),
        requests: requests.into(),
        release: Box::new(release),
    });
}

fn finish_action(ctx: &egui::Context, app: &mut Workbench, steps: &RecallSteps) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.podxt().live.editor.busy() {
        assert!(
            Instant::now() < deadline,
            "scripted editor action did not finish"
        );
        std::thread::yield_now();
        render_stage(ctx, app, vec![]);
    }
    assert!(steps.lock().unwrap().is_empty());
}

fn recall_pair() -> (Location, Location) {
    (
        Location::tone_from_label("2A").unwrap(),
        Location::tone_from_label("2B").unwrap(),
    )
}

fn recall_fixture(
    ctx: &egui::Context,
    playing: &EditBuffer,
    cached: &EditBuffer,
) -> (Workbench, Presence, RecallSteps, EditBuffer) {
    recall_fixture_with_observer(ctx, playing, cached, false)
}

fn recall_startup(ctx: &egui::Context, playing: &EditBuffer) -> (Workbench, Presence, RecallSteps) {
    let (mut app, presence) = connected_fixture(ctx);
    let (a, _) = recall_pair();
    let panel = &mut app.podxt_mut().live;
    panel.snapshot = Snapshot::default();
    let steps = RecallSteps::default();
    panel.editor.use_scripted_actions(Arc::clone(&steps));
    panel.initial_refresh = false;
    panel.resume_live = true;
    let mut requests = recall_source(a, playing);
    requests.extend([recall_packs(), recall_channel(a)]);
    expect_action(&steps, None, requests, || Ok(()));
    panel.refresh_current(ctx);
    render_stage(ctx, &mut app, vec![]);
    finish_action(ctx, &mut app, &steps);
    assert!(app.podxt().live.live_editing);
    assert_eq!(app.podxt().live.playing_channel(), Some(a));
    assert_eq!(app.podxt().live.snapshot.tone.as_ref(), Some(playing));
    assert!(app.podxt().live.snapshot.library.is_empty());
    assert!(app.podxt().live.channel_draft(a).is_none());

    (app, presence, steps)
}

fn recall_fixture_with_observer(
    ctx: &egui::Context,
    playing: &EditBuffer,
    cached: &EditBuffer,
    observed: bool,
) -> (Workbench, Presence, RecallSteps, EditBuffer) {
    let (mut app, presence, steps) = recall_startup(ctx, playing);
    let (a, b) = recall_pair();
    let saved_b = valid_dump("Saved 2B");

    // Seed the legacy tone-bank reader through the real managed worker completion path.
    let panel = &mut app.podxt_mut().live;
    assert!(!panel.initial_refresh);
    if observed {
        panel.recall_observer = Some(recall_cache::Observer {
            listener: Arc::new(panel.save_ingress.begin()),
            ingress: Arc::clone(&panel.save_ingress),
        });
    }
    let bank_read = panel.begin_recall_bank(ReadCommand::ToneBank);
    let mut captured = panel.snapshot.clone();
    let held = Cell::new(false);
    let writes = Cell::new(0);
    let default = valid_dump("Saved Channel");
    let script = std::iter::once((
        PodxtRequest::Identity,
        variax_workbench::identity_stage::bridge_reply(),
    ))
    .chain(Location::all(&[BankKind::Tones]).map(|slot| {
        let tone = if slot == a {
            cached
        } else if slot == b {
            &saved_b
        } else {
            &default
        };
        (PodxtRequest::Stored(slot), tone.raw.clone())
    }))
    .collect();
    let result = transaction(
        ReadCommand::ToneBank,
        &AtomicBool::new(false),
        &panel.editor.reply_pending,
        || {
            assert!(!held.replace(true));
            Ok(FakeLock(&held))
        },
        |_, run| {
            run(&mut FakeLink {
                held: &held,
                script,
                reply: None,
                time: &Cell::new(Duration::ZERO),
                writes: &writes,
            })
        },
        |update| captured.apply(update, Instant::now()),
        None,
    );
    assert_eq!(writes.get(), 129);
    assert!(!held.get());
    if let Some(bank_read) = bank_read.filter(|_| result.is_ok()) {
        captured.recall_bank = bank_read.finish(&captured);
    }
    let thread = std::thread::spawn(move || result);
    while !thread.is_finished() {
        std::thread::yield_now();
    }
    panel.worker = Some(Worker {
        log: None,
        command: ReadCommand::ToneBank,
        device: panel.device.clone().unwrap(),
        stop: Arc::default(),
        acquired: Some(Arc::new(AtomicBool::new(true))),
        snapshot: Arc::new(Mutex::new(captured)),
        thread: Some(thread),
    });
    panel.poll(ctx);
    assert!(matches!(
        panel.connection_sync_update(),
        Some(SyncUpdate::Finished(Ok(())))
    ));
    assert_eq!(panel.snapshot.library_count, Some(128));
    assert_eq!(panel.snapshot.tone.as_ref(), Some(playing));
    assert_eq!(panel.stored_tone(a), Some(cached));
    (app, presence, steps, saved_b)
}

pub(super) struct EditorLog {
    _folder: tempfile::TempDir,
    guard: SessionGuard,
    sink: SessionLog,
}

impl EditorLog {
    pub(super) fn attach(ctx: &egui::Context, app: &mut Workbench) -> Self {
        Self::attach_with_level(ctx, app, Severity::Trace)
    }

    pub(super) fn attach_with_level(
        ctx: &egui::Context,
        app: &mut Workbench,
        level: Severity,
    ) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (sink, guard) =
            SessionLog::open_lossless_for_test(Some(folder.path().join("logs")), level);
        app.podxt_mut().live.editor.use_session_log(sink.clone());
        app.podxt().live.save_ingress.use_session_log(&sink);
        crate::editor::podxt_panel::diagnostics::use_log(ctx, sink.clone());
        Self {
            _folder: folder,
            guard,
            sink,
        }
    }

    pub(super) fn read(self, private_values: &[&str]) -> Vec<LogRow> {
        drop(self.guard);
        let log = std::fs::read_to_string(self.sink.status().path.unwrap()).unwrap();
        for value in private_values {
            assert!(!log.contains(value), "private value recorded");
        }
        log.lines()
            .map(|line| serde_json::from_str::<LogRow>(line).unwrap())
            .filter(|row| row["endpoint"] == "podxt")
            .collect()
    }
}

fn position(rows: &[LogRow], predicate: impl Fn(&LogRow) -> bool) -> usize {
    rows.iter().position(predicate).expect("expected log fact")
}

fn operation_for(rows: &[LogRow], target: Location) -> Vec<LogRow> {
    let click = position(rows, |row| {
        row["reason"] == "requested" && row["target"] == target.index()
    });
    let id = rows[click]["operation"].as_u64().unwrap();
    let operation: Vec<_> = rows
        .iter()
        .filter(|row| row["operation"] == id)
        .cloned()
        .collect();
    assert_eq!(operation[0]["control"], "podxt_channel");
    assert_eq!(operation[0]["action"]["kind"], "button");
    operation
}

fn program_sent(row: &LogRow) -> bool {
    row["observation"]["stage"] == "Send"
        && row["observation"]["request"] == "PodxtChannelSwitch"
        && row["observation"]["outcome"] == "Sent"
}

#[test]
fn connected_sidebar_follows_latest_physical_notice_across_recall_release() {
    let ctx = egui::Context::default();
    let (a, b) = recall_pair();
    let c = Location::tone_from_label("2C").unwrap();
    let d = Location::tone_from_label("2D").unwrap();
    let saved_a = valid_dump("Saved 2A");
    let (mut app, presence, steps, _) = recall_fixture(&ctx, &saved_a, &saved_a);
    let log = EditorLog::attach(&ctx, &mut app);
    let requests = cached_recall::fast_requests(b);
    let (read_back, ready) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    expect_action(&steps, Some(b), requests, move || {
        read_back.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        Ok(())
    });
    click_text(&ctx, &mut app, "2B  Saved 2B");
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    let now = Instant::now();
    app.podxt_mut().live.live_since = Some(now - Duration::from_secs(1));
    for (index, slot) in [c, d].into_iter().enumerate() {
        let observed_at = now - Duration::from_millis(200 - index as u64);
        presence
            .notices
            .borrow_mut()
            .push(detection::SimulatedNotice::PodxtProgram(
                detection::SimulatedPodxtProgram {
                    channel: slot.index() as u8,
                    observed_at,
                },
            ));
        app.next_detection = Instant::now();
        render_stage(&ctx, &mut app, vec![]);
    }
    assert_eq!(app.podxt().live.playing_channel(), Some(a));

    let latest = valid_dump("Physical 2D");
    app.podxt_mut()
        .live
        .snapshot
        .library
        .insert(d.address(), latest.clone());
    release.send(()).unwrap();
    finish_action(&ctx, &mut app, &steps);
    render_stage(&ctx, &mut app, vec![]);
    rendered(&ctx, &mut app, &["Playing · 2D", "Physical 2D"]);
    assert_eq!(app.podxt().live.snapshot.tone.as_ref(), Some(&latest));

    let rows = log.read(&["Physical 2D", "Saved 2A", "Saved 2B"]);
    let follow: Vec<_> = rows
        .iter()
        .filter(|row| row["podxt_action"] == "follow_playing_tone")
        .collect();
    assert!(follow.iter().any(|row| row["disposition"] == "applied"));
    assert!(!rows.iter().any(|row| {
        follow
            .iter()
            .any(|event| event["operation"] == row["operation"])
            && row["observation"]["stage"] == "Send"
    }));
}

#[test]
fn fresh_startup_can_show_a_hardware_buffer_difference_without_any_app_edit() {
    let ctx = egui::Context::default();
    let (a, b) = recall_pair();
    let saved = valid_dump("Bridge of Sighs");
    let mut playing = saved.clone();
    playing.raw[39 + usize::from(Control::Drive.cc())] = 42;
    let (mut app, _, steps, _) = recall_fixture(&ctx, &playing, &saved);
    rendered(&ctx, &mut app, &["Playing · 2A", "2A !"]);
    assert!(!app.podxt().dirty());
    assert!(app.podxt().live.channel_draft(a).is_none());
    assert!(!app.podxt().live.has_staged_edits());

    expect_action(&steps, Some(b), cached_recall::fast_requests(b), || Ok(()));
    click_text(&ctx, &mut app, "2B  Saved 2B");
    finish_action(&ctx, &mut app, &steps);
    rendered(&ctx, &mut app, &["Playing · 2B"]);
    assert!(app.podxt().live.channel_draft(a).is_none());
    assert_eq!(app.podxt().live.stored_tone(a), Some(&saved));
}

#[test]
fn podxt_live_send_keeps_device_menu_available_and_defers_tuner_io() {
    let ctx = egui::Context::default();
    let (slot, _) = recall_pair();
    let before = valid_dump("Playing Tone");
    let (mut app, _, steps, _) = recall_fixture(&ctx, &before, &before);
    let value = podxt::Value::new(45).unwrap();
    let mut after = before.clone();
    after.raw[39 + usize::from(Control::Drive.cc())] = value.get();
    let mut requests = recall_source(slot, &before);
    requests.extend([
        recall_channel(slot),
        (PodxtRequest::Set(Control::Drive, value), vec![]),
        (PodxtRequest::EditBuffer, after.raw.clone()),
        recall_channel(slot),
    ]);
    let (release, held) = std::sync::mpsc::channel();
    steps.lock().unwrap().push_back(ScriptedAction {
        kind: ScriptedKind::Controls,
        requests: requests.into(),
        release: Box::new(move || held.recv().map_err(|error| error.to_string())),
    });
    let live = &mut app.podxt_mut().live;
    live.test_tuner = Some(TunerScript(VecDeque::new()));
    assert!(live.can_open_tuner());
    live.queue_stage_target(
        podxt::LiveTarget::Basic(Control::Drive, podxt::Target::Value(value)),
        &ctx,
        PodxtGesture::Dial(diagnostics::PodxtInput::Other),
    );
    render_stage(&ctx, &mut app, vec![]);
    let live = &app.podxt().live;
    assert!(live.busy() && !live.menu_busy());
    assert!(live.can_open_tuner());

    click_text(&ctx, &mut app, "Tuner");
    assert_eq!(
        app.podxt().live.waiting_status(),
        Some("Waiting for the PODxt Live…")
    );
    assert!(!app.podxt().live.tuner.is_open());
    assert!(app.podxt().live.worker.is_none());
    release.send(()).unwrap();
    finish_action(&ctx, &mut app, &steps);
    assert_eq!(app.podxt().live.waiting_status(), None);
    assert_eq!(app.podxt().live.snapshot.tone.as_ref(), Some(&after));
}

#[test]
fn normal_live_drive_drag_and_amp_switch_log_one_coalesced_checked_batch() {
    let ctx = egui::Context::default();
    let (slot, _) = recall_pair();
    let mut before = valid_dump("Private knob tone");
    before.raw[39 + usize::from(Control::Drive.cc())] = 20;
    before.raw[39 + usize::from(Control::AmpEnable.cc())] = Control::AmpEnable.switch_value(true);
    let (mut app, _, steps, _) = recall_fixture(&ctx, &before, &before);
    let log = EditorLog::attach(&ctx, &mut app);
    rendered(&ctx, &mut app, &["Drive"]);
    let start = app.podxt().pod_buttons["stage-drive"].center();
    let amp = app.podxt().pod_buttons["pod-block-amp"].left_top() + egui::vec2(11.0, 15.0);

    // Hold the existing rate limiter while egui sends both drag changes and
    // the switch click. The production queue still decides what is dispatched.
    app.podxt_mut()
        .live
        .editor
        .set_test_last_dispatch(Some(Instant::now() + Duration::from_secs(5)));
    render_stage(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(start), pointer(start, true)],
    );
    let first = start - egui::vec2(0.0, 18.0);
    let last = start - egui::vec2(0.0, 36.0);
    for pos in [first, last] {
        render_stage(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)]);
    }
    render_stage(&ctx, &mut app, vec![pointer(last, false)]);
    click_position(&ctx, &mut app, amp);
    assert!(app.podxt().live.editor.has_pending());

    let value = 58;
    let disabled = Control::AmpEnable.switch_value(false);
    let mut after = before.clone();
    after.raw[39 + usize::from(Control::Drive.cc())] = value;
    after.raw[39 + usize::from(Control::AmpEnable.cc())] = disabled;
    let mut requests = recall_source(slot, &before);
    requests.extend([
        recall_channel(slot),
        (
            PodxtRequest::Set(Control::Drive, podxt::Value::new(value).unwrap()),
            vec![],
        ),
        (
            PodxtRequest::Set(Control::AmpEnable, podxt::Value::new(disabled).unwrap()),
            vec![],
        ),
        (PodxtRequest::EditBuffer, after.raw.clone()),
        recall_channel(slot),
    ]);
    steps.lock().unwrap().push_back(ScriptedAction {
        kind: ScriptedKind::Controls,
        requests: requests.into(),
        release: Box::new(|| Ok(())),
    });
    app.podxt_mut().live.editor.set_test_last_dispatch(None);
    finish_action(&ctx, &mut app, &steps);
    assert_eq!(app.podxt().live.snapshot.tone.as_ref(), Some(&after));

    assert!(
        app.podxt()
            .pending_changes()
            .iter()
            .any(|item| item == &format!("{} {}", slot.slot_name(), after.name()))
    );
    let rows = log.read(&["Private knob tone"]);
    let operation = rows[0]["operation"].as_u64().unwrap();
    assert!(rows.iter().all(|row| row["operation"] == operation));
    let release = position(&rows, |row| row["category"] == "checked_release");
    let finish = position(&rows, |row| row["category"] == "operation_finished");
    assert_eq!(rows[release]["success"], true);
    assert_eq!(rows[finish]["success"], true);
    assert!(release < finish);
    let events: Vec<_> = rows
        .iter()
        .filter(|row| row["control"] == "podxt_control")
        .map(|row| (row["disposition"].as_str().unwrap(), row["action"].clone()))
        .collect();
    let expected = [
        (
            "queued",
            serde_json::json!({"kind": "dial", "old": 20, "new": 39}),
        ),
        (
            "queued",
            serde_json::json!({"kind": "dial", "old": 39, "new": value}),
        ),
        (
            "coalesced",
            serde_json::json!({"kind": "dial", "old": 20, "new": 39}),
        ),
        (
            "queued",
            serde_json::json!({"kind": "switch", "old": true, "new": false}),
        ),
        (
            "accepted",
            serde_json::json!({"kind": "dial", "old": 39, "new": value}),
        ),
        (
            "accepted",
            serde_json::json!({"kind": "switch", "old": true, "new": false}),
        ),
        (
            "applied",
            serde_json::json!({"kind": "dial", "old": 39, "new": value}),
        ),
        (
            "applied",
            serde_json::json!({"kind": "switch", "old": true, "new": false}),
        ),
    ];
    assert_eq!(events, expected);
    for row in rows.iter().filter(|row| row["control"] == "podxt_control") {
        let control = match row["action"]["kind"].as_str() {
            Some("dial") => Control::Drive,
            Some("switch") => Control::AmpEnable,
            other => panic!("unexpected control kind {other:?}"),
        };
        assert_eq!(
            row["podxt_control"],
            serde_json::json!({"id": control.name(), "cc": control.cc()})
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn file_actions_explain_route_availability_and_label_staging() {
    use variax_workbench::podxt_patch_transfer as transfer;

    for (action, tooltip, enabled) in [
        (
            transfer::Action::Get,
            String::from("Wait for the PODxt Live and its Tone Locker bank to be ready."),
            false,
        ),
        (
            transfer::Action::SaveAmp,
            String::from("Wait for the PODxt Live and its Tone Locker bank to be ready."),
            false,
        ),
        (
            transfer::Action::Send,
            String::from("Stages the change in Tone Locker without writing to the PODxt Live."),
            true,
        ),
        (
            transfer::Action::SaveFx,
            String::from("Stages the change in Tone Locker without writing to the PODxt Live."),
            true,
        ),
    ] {
        let ctx = egui::Context::default();
        let playing = valid_dump("Playing tone");
        let (mut app, _, steps, _) = recall_fixture(&ctx, &playing, &playing);
        ctx.style_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        let fx_slot = Location::new(BankKind::FxSetups, 0).unwrap();
        app.podxt_mut()
            .live
            .snapshot
            .library
            .insert(fx_slot.address(), valid_dump("Saved FX"));
        let requests = app.podxt().live.device_requests;

        click_text(&ctx, &mut app, "File actions");
        assert!(!stage_frame(&ctx, &mut app).contains("Practice"));
        // Menu activation suppresses tooltips until a later pointer movement.
        for _ in 0..8 {
            render_stage(&ctx, &mut app, vec![]);
        }
        let frame = render_stage(&ctx, &mut app, vec![]);
        let pos = visible_text(&frame, action.label()).expect("visible transfer command");
        render_stage(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)]);
        rendered(&ctx, &mut app, &[&tooltip]);
        click_position(&ctx, &mut app, pos);
        assert_eq!(
            app.podxt().targeted_transfers.pending(),
            enabled,
            "{}",
            action.label()
        );
        if enabled {
            click_text(&ctx, &mut app, "OK");
            assert!(!app.podxt().targeted_transfers.pending());
            assert!(app.podxt().live.locker_dirty());
        }
        assert_eq!(app.podxt().live.device_requests, requests);
        assert!(steps.lock().unwrap().is_empty());
    }
}

#[test]
fn empty_file_swap_buffer_does_not_log_a_paste() {
    use super::super::super::sample_amp_effects_tone;

    let ctx = egui::Context::default();
    let playing = valid_dump("Playing tone");
    let (mut app, _, steps, _) = recall_fixture(&ctx, &playing, &playing);
    let requests = app.podxt().live.device_requests;
    let editor = app.podxt_mut();
    editor.import_pod_document(sample_amp_effects_tone(b"L6PA"));
    editor.show_file_stage();

    let log = EditorLog::attach(&ctx, &mut app);
    click_text(&ctx, &mut app, "Tone settings");
    click_text(&ctx, &mut app, "Paste Swap Buffer");
    let rows = log.read(&[]);
    assert!(
        rows.iter()
            .any(|row| row["podxt_action"] == "open_tone_settings")
    );
    assert!(
        !rows
            .iter()
            .any(|row| row["podxt_action"] == "paste_swap_settings")
    );
    assert!(!app.podxt().pod_dirty());
    assert_eq!(app.podxt().live.device_requests, requests);
    assert!(steps.lock().unwrap().is_empty());
}

#[test]
fn local_swap_buffer_frames_preserve_tone_metadata_and_position_history() {
    use super::super::super::{sample_amp_effects_tone, tests::fixed_pod_banks};
    use pod_preset::{PodMetadata, PodTone};

    let ctx = egui::Context::default();
    let playing = valid_dump("Playing tone untouched");
    let (mut app, _, steps, _) = recall_fixture(&ctx, &playing, &playing);
    rendered(&ctx, &mut app, &["Restore playing snapshot"]);
    assert!(visible_text(&render_stage(&ctx, &mut app, vec![]), "Swap Buffer").is_none());
    let requests = app.podxt().live.device_requests;

    let tone = |name, tag, drive| {
        let mut tone = PodTone::parse(sample_amp_effects_tone(b"L6PA")).unwrap();
        tone.rename(name).unwrap();
        tone.set_amp_drive_fraction(drive).unwrap();
        tone.set_metadata(PodMetadata::Song, tag).unwrap();
        tone
    };
    let a = tone("Private first tone", "Private first tag", 0.25);
    let b = tone("Private second tone", "Private second tag", 0.75);
    let editor = app.podxt_mut();
    editor
        .load_pod_bundle_bytes(fixed_pod_banks(&[vec![
            a.as_bytes().to_vec(),
            b.as_bytes().to_vec(),
        ]]))
        .unwrap();
    editor.show_file_stage();

    click_text(&ctx, &mut app, "File actions");
    rendered(&ctx, &mut app, &["Restore imported library…"]);
    render_stage(&ctx, &mut app, vec![key_event(egui::Key::Escape, true)]);
    render_stage(&ctx, &mut app, vec![key_event(egui::Key::Escape, false)]);

    let log = EditorLog::attach(&ctx, &mut app);
    let button = "Swap Buffer";
    click_text(&ctx, &mut app, button);
    assert_eq!(
        app.podxt().pod_message,
        "Captured settings in the Swap Buffer."
    );
    let captured = app
        .podxt()
        .parameter_panel
        .history
        .swap_buffer
        .clone()
        .unwrap();
    assert!(!app.podxt().pod_dirty());
    assert!(
        !app.podxt()
            .file_history_available_at(Some(0), variax_workbench::HistoryAction::Undo)
    );
    click_text(&ctx, &mut app, button);
    assert!(
        !app.podxt()
            .file_history_available_at(Some(0), variax_workbench::HistoryAction::Undo)
    );

    render_stage(&ctx, &mut app, vec![]);
    let pos = app.podxt().pod_rows[&1].center();
    click_position(&ctx, &mut app, pos);
    assert_eq!(app.podxt().pod_selected, Some(1));
    render_stage(&ctx, &mut app, vec![]);
    let swap_button = app.podxt().pod_buttons["swap-pod-settings"];
    assert!((0..60).any(|_| {
        render_stage(&ctx, &mut app, vec![key_event(egui::Key::Tab, true)]);
        render_stage(&ctx, &mut app, vec![key_event(egui::Key::Tab, false)]);
        ctx.memory(|m| m.focused())
            .and_then(|id| ctx.read_response(id))
            .is_some_and(|response| response.rect == swap_button)
    }));
    render_stage(&ctx, &mut app, vec![key_event(egui::Key::Enter, true)]);
    render_stage(&ctx, &mut app, vec![key_event(egui::Key::Enter, false)]);
    assert_eq!(app.podxt().pod_message, "Swapped tone settings locally.");
    let swapped = app
        .podxt()
        .parameter_panel
        .history
        .swap_buffer
        .clone()
        .unwrap();

    let assert_tone = |app: &Workbench, index, expected: &PodTone, drive| {
        let tone = app.podxt().pod_library.tone(index).unwrap();
        assert_eq!(tone.name(), expected.name());
        assert_eq!(
            tone.metadata(PodMetadata::Song),
            expected.metadata(PodMetadata::Song)
        );
        assert_eq!(tone.amp_drive_fraction().unwrap(), drive);
    };
    assert_tone(&app, 0, &a, 0.25);
    assert_tone(&app, 1, &b, 0.25);
    assert!(app.podxt().pod_library.is_dirty(1));
    assert!(
        app.podxt()
            .file_history_available_at(Some(1), variax_workbench::HistoryAction::Undo)
    );
    assert!(
        !app.podxt()
            .file_history_available_at(Some(0), variax_workbench::HistoryAction::Undo)
    );

    click_text(&ctx, &mut app, "Undo");
    let opened_b = PodTone::import_editor_tone(b.as_bytes().to_vec())
        .unwrap()
        .0;
    assert_eq!(app.podxt().pod_library.tone(1), Some(&opened_b));
    let buffer = |app: &Workbench| {
        app.podxt()
            .parameter_panel
            .history
            .swap_buffer
            .clone()
            .unwrap()
    };
    assert!(Arc::ptr_eq(&buffer(&app), &captured));
    assert!(!app.podxt().pod_dirty());
    assert!(
        !app.podxt()
            .file_history_available_at(Some(1), variax_workbench::HistoryAction::Undo)
    );
    assert!(
        app.podxt()
            .file_history_available_at(Some(1), variax_workbench::HistoryAction::Redo)
    );
    render_stage(
        &ctx,
        &mut app,
        vec![
            egui::Event::PointerMoved(Pos2::new(900.0, 300.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, 1000.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    click_text(&ctx, &mut app, "Redo");
    assert!(Arc::ptr_eq(&buffer(&app), &swapped));
    assert_tone(&app, 1, &b, 0.25);
    assert!(
        !app.podxt()
            .file_history_available_at(Some(1), variax_workbench::HistoryAction::Redo)
    );

    render_stage(&ctx, &mut app, vec![]);
    let pos = app.podxt().pod_rows[&0].center();
    click_position(&ctx, &mut app, pos);
    assert_eq!(app.podxt().pod_selected, Some(0));
    click_text(&ctx, &mut app, button);
    assert_tone(&app, 0, &a, 0.75);
    assert_tone(&app, 1, &b, 0.25);

    assert_eq!(app.podxt().live.snapshot.tone.as_ref(), Some(&playing));
    assert_eq!(app.podxt().live.device_requests, requests);
    assert!(steps.lock().unwrap().is_empty());

    let rows = log.read(&["Private first", "Private second", "Playing tone untouched"]);
    assert!(!rows.iter().any(|row| row["category"] == "transport"));
    let events: Vec<_> = rows
        .iter()
        .filter(|row| {
            matches!(
                row["podxt_action"].as_str(),
                Some(
                    "capture_swap_buffer"
                        | "swap_tone_settings"
                        | "undo_file_edit"
                        | "redo_file_edit"
                )
            )
        })
        .collect();
    let expected = [
        ("capture_swap_buffer", "pointer", "applied"),
        ("swap_tone_settings", "pointer", "no_op"),
        ("swap_tone_settings", "keyboard", "applied"),
        ("undo_file_edit", "pointer", "applied"),
        ("redo_file_edit", "pointer", "applied"),
        ("swap_tone_settings", "pointer", "applied"),
    ];
    assert_eq!(events.len(), expected.len() * 2);
    for (pair, (action, input, result)) in events.as_chunks::<2>().0.iter().zip(expected) {
        assert_eq!(pair[0]["operation"], pair[1]["operation"]);
        for row in pair {
            assert_eq!(row["control"], "podxt_command");
            assert_eq!(row["podxt_action"], action);
            assert_eq!(row["action"]["kind"], "podxt_command");
            assert_eq!(row["action"]["input"], input);
        }
        assert_eq!(pair[0]["disposition"], "accepted");
        assert_eq!(pair[1]["disposition"], result);
    }
}

#[test]
fn normal_editor_buttons_log_picker_cancellation_and_one_checked_read() {
    let ctx = egui::Context::default();
    let (slot, _) = recall_pair();
    let playing = valid_dump("Private editor tone");
    let (mut app, _, steps, _) = recall_fixture(&ctx, &playing, &playing);
    app.dialogs = Box::new(FakeDialogs {
        folder: [None].into(),
        ..Default::default()
    });
    let log = EditorLog::attach(&ctx, &mut app);
    let before = app.podxt().live.device_requests;

    click_diagnostic_edit(&ctx, &mut app);
    click_text(&ctx, &mut app, "Edit a file copy");
    click_text(&ctx, &mut app, "File actions");
    click_text(&ctx, &mut app, "Use library backup…");
    render_stage(&ctx, &mut app, vec![]);
    click_text(&ctx, &mut app, "Back to playing tone");
    assert_eq!(app.podxt().live.device_requests, before);
    assert!(steps.lock().unwrap().is_empty());

    let mut requests = recall_source(slot, &playing);
    requests.extend([recall_packs(), recall_channel(slot)]);
    expect_action(&steps, None, requests, || Ok(()));
    click_text(&ctx, &mut app, "Read playing tone");
    finish_action(&ctx, &mut app, &steps);
    assert_eq!(app.podxt().live.device_requests, before + 1);

    for _ in 0..3 {
        render_stage(&ctx, &mut app, vec![]);
    }
    let rows = log.read(&["Private editor tone", "Private editor t", "Saved 2B"]);
    let buttons: Vec<_> = rows
        .iter()
        .filter(|row| row["control"] == "podxt_command")
        .map(|row| {
            assert_eq!(row["severity"], "TRACE");
            if row["action"]["kind"] == "podxt_command" {
                assert_eq!(row["action"]["input"], "pointer");
            } else {
                assert_eq!(row["action"]["kind"], "button");
            }
            (
                row["podxt_action"].as_str().unwrap(),
                row["disposition"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        buttons,
        [
            ("enter_edit", "accepted"),
            ("edit_playing_copy", "accepted"),
            ("edit_playing_copy", "applied"),
            ("file_actions", "accepted"),
            ("import_library_backup", "queued"),
            ("import_library_backup", "cancelled"),
            ("back_to_playing_tone", "accepted"),
            ("read_playing_tone", "accepted"),
            ("read_playing_tone", "applied"),
        ]
    );
    let queued = position(&rows, |row| row["disposition"] == "queued");
    assert_eq!(rows[queued]["operation"], rows[queued + 1]["operation"]);

    let accepted = position(&rows, |row| row["podxt_action"] == "read_playing_tone");
    let first_send = position(&rows, |row| row["observation"]["outcome"] == "Sent");
    let release = position(&rows, |row| row["category"] == "checked_release");
    let applied = position(&rows, |row| {
        row["podxt_action"] == "read_playing_tone" && row["disposition"] == "applied"
    });
    assert!(accepted < first_send && first_send < release && release < applied);
    assert!(
        rows[accepted..]
            .iter()
            .all(|row| row["operation"] == rows[accepted]["operation"])
    );
}

#[test]
fn normal_editor_save_copy_logs_the_outcome_without_file_or_tone_names() {
    let ctx = egui::Context::default();
    let mut app = startup_app(&ctx, None);
    app.new_tab(&super::super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    let log = EditorLog::attach(&ctx, &mut app);
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("private-editor-copy.l6t");
    app.dialogs = Box::new(FakeDialogs {
        pod_save: [Some(destination.clone())].into(),
        ..Default::default()
    });

    click_text(&ctx, &mut app, "File actions");
    click_text(&ctx, &mut app, "Save copy (disk)…");
    assert!(destination.is_file());
    assert_eq!(app.podxt().live.device_requests, 0);

    let rows = log.read(&["Default Tone", "private-editor-copy.l6t"]);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["podxt_action"], "file_actions");
    assert_eq!(rows[1]["podxt_action"], "save_copy");
    assert_eq!(rows[1]["disposition"], "accepted");
    assert_eq!(rows[2]["podxt_action"], "save_copy");
    assert_eq!(rows[2]["disposition"], "applied");
    assert_eq!(rows[1]["operation"], rows[2]["operation"]);
}

#[test]
fn staged_widgets_log_each_queued_value_without_device_io() {
    use serde_json::json;

    let ctx = egui::Context::default();
    let mut before = valid_dump("Private staged");
    before.raw[39 + usize::from(Control::Drive.cc())] = 20;
    before.raw[39 + usize::from(Control::AmpEnable.cc())] = Control::AmpEnable.switch_value(true);
    let (mut app, _, steps, _) = recall_fixture(&ctx, &before, &before);
    let requests = app.podxt().live.device_requests;
    let log = EditorLog::attach(&ctx, &mut app);
    click_diagnostic_edit(&ctx, &mut app);
    assert!(!app.podxt().live.live_editing);
    let start = app.podxt().pod_buttons["stage-drive"].center();

    click_position(&ctx, &mut app, start);
    render_stage(
        &ctx,
        &mut app,
        vec![
            key_event(egui::Key::Enter, true),
            key_event(egui::Key::Enter, false),
        ],
    );
    render_stage(&ctx, &mut app, vec![egui::Event::Text("70".into())]);
    render_stage(
        &ctx,
        &mut app,
        vec![
            key_event(egui::Key::Escape, true),
            key_event(egui::Key::Escape, false),
        ],
    );
    assert!(!app.podxt().live.editor.has_pending());

    let finish = start - egui::vec2(0.0, 36.0);
    render_stage(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(start), pointer(start, true)],
    );
    render_stage(&ctx, &mut app, vec![egui::Event::PointerMoved(finish)]);
    assert!(!app.podxt().live.editor.has_pending());
    render_stage(&ctx, &mut app, vec![pointer(finish, false)]);
    assert!(app.podxt().live.editor.has_pending());

    click_position(&ctx, &mut app, start);
    let enter = || {
        vec![
            key_event(egui::Key::Enter, true),
            key_event(egui::Key::Enter, false),
        ]
    };
    render_stage(&ctx, &mut app, enter());
    render_stage(&ctx, &mut app, vec![egui::Event::Text("70".into())]);
    render_stage(&ctx, &mut app, enter());

    // The centered window overlaps the right side of the Amp bypass hit area.
    let amp = app.podxt().pod_buttons["pod-block-amp"].left_top() + egui::vec2(5.0, 15.0);
    click_position(&ctx, &mut app, amp);
    render_stage(
        &ctx,
        &mut app,
        vec![
            egui::Event::PointerMoved(egui::pos2(1220.0, 380.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 1000.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    for _ in 0..14 {
        render_stage(&ctx, &mut app, vec![]);
    }
    rendered(&ctx, &mut app, &["Discard staged edits"]);
    click_text(&ctx, &mut app, "Discard staged edits");
    assert!(!app.podxt().live.editor.has_pending());
    assert!(!app.podxt().live.editor.busy());
    assert_eq!(app.podxt().live.snapshot.tone.as_ref(), Some(&before));
    assert_eq!(app.podxt().live.device_requests, requests);
    assert!(steps.lock().unwrap().is_empty());

    let rows = log.read(&["Private staged"]);
    let edits: Vec<_> = rows
        .iter()
        .filter(|row| row["action"]["kind"] == "podxt_edit" && row["disposition"] == "queued")
        .collect();
    assert_eq!(edits.len(), 3, "{edits:#?}");
    let discard = rows
        .iter()
        .find(|row| row["podxt_action"] == "discard_staged_edits")
        .unwrap();
    assert!(
        edits
            .iter()
            .all(|row| row["operation"] == discard["operation"])
    );
    let staged: Vec<_> = rows
        .iter()
        .filter(|row| {
            row["operation"] == discard["operation"]
                && row["action"]["scope"] == "staged"
                && row["disposition"] == "cancelled"
        })
        .collect();
    assert_eq!(staged.len(), 2);
    for edit in &edits {
        assert_eq!(edit["action"]["scope"], "staged");
        assert_eq!(edit["disposition"], "queued");
    }
    assert_eq!(edits[0]["podxt_control"]["id"], "drive");
    assert_eq!(
        edits[0]["action"]["gesture"],
        json!({"widget": "dial", "input": "pointer"})
    );
    assert_eq!(
        edits[0]["action"]["old"],
        json!({"encoding": "controller", "value": 20})
    );
    assert_eq!(
        edits[0]["action"]["new"],
        json!({"encoding": "controller", "value": 58})
    );
    assert_eq!(edits[1]["podxt_control"]["id"], "drive");
    assert_eq!(
        edits[1]["action"]["gesture"],
        json!({"widget": "dial", "input": "keyboard"})
    );
    assert_eq!(edits[1]["action"]["old"]["value"], 58);
    assert_eq!(edits[1]["action"]["new"]["value"], 89);
    assert_eq!(edits[2]["podxt_control"]["cc"], 111);
    assert_eq!(
        edits[2]["action"]["gesture"],
        json!({"widget": "switch", "input": "pointer"})
    );
    assert_eq!(
        edits[2]["action"]["old"]["value"],
        Control::AmpEnable.switch_value(true)
    );
    assert_eq!(
        edits[2]["action"]["new"]["value"],
        Control::AmpEnable.switch_value(false)
    );
    assert!(!rows.iter().any(|row| matches!(
        row["category"].as_str(),
        Some("transport" | "checked_release")
    )));
}

#[test]
fn normal_tuner_button_correlates_scripted_queries_off_and_dismissal() {
    for input in ["toolbar", "keyboard"] {
        tuner_entry_correlates_scripted_queries_off_and_dismissal(input);
    }
}

fn tuner_entry_correlates_scripted_queries_off_and_dismissal(input: &str) {
    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let log = EditorLog::attach(&ctx, &mut app);
    let global = |field: podxt::Global| {
        (
            PodxtRequest::QueryGlobal(field),
            vec![0xf0, 0, 1, 0x0c, 3, 0x56, field.id(), 0, 0, 0, 1, 0xf7],
        )
    };
    app.podxt_mut().live.test_tuner = Some(TunerScript(VecDeque::from([
        (
            PodxtRequest::Identity,
            variax_workbench::identity_stage::bridge_reply(),
        ),
        (PodxtRequest::TunerMode(true), vec![]),
        global(podxt::Global::TunerNote),
        global(podxt::Global::TunerDeviation),
        (PodxtRequest::TunerMode(false), vec![]),
    ])));
    let requests = app.podxt().live.device_requests;
    let shortcut = ctx.format_shortcut(&tuner::SHORTCUT);
    let visible = rendered(&ctx, &mut app, &["Tuner", &shortcut]);
    assert!(!visible.lines().any(|label| label == "Editor"), "{visible}");
    match input {
        "toolbar" => click_text(&ctx, &mut app, "Tuner"),
        "keyboard" => {
            render_stage(
                &ctx,
                &mut app,
                vec![egui::Event::Key {
                    key: egui::Key::T,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
                }],
            );
        }
        _ => unreachable!(),
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.podxt().live.worker.is_some() {
        render_stage(&ctx, &mut app, vec![]);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    rendered(&ctx, &mut app, &["Tuner stopped"]);
    render_stage(&ctx, &mut app, vec![key_event(egui::Key::Escape, true)]);
    assert_eq!(app.podxt().live.device_requests, requests + 1);

    let rows = log.read(&["Playing Tone", "Saved Channel"]);
    let accepted = position(&rows, |row| {
        row["podxt_action"] == "open_tuner" && row["disposition"] == "accepted"
    });
    let expected_input = if input == "keyboard" {
        "keyboard"
    } else {
        "pointer"
    };
    assert_eq!(rows[accepted]["action"]["input"], expected_input);
    let dismissed = position(&rows, |row| row["podxt_action"] == "dismiss_tuner");
    assert_eq!(rows[dismissed]["action"]["input"], "keyboard");
    let flow = &rows[accepted..=dismissed];
    assert!(
        flow.iter()
            .all(|row| row["operation"] == rows[accepted]["operation"])
    );
    let sends: Vec<_> = flow
        .iter()
        .filter(|row| row["observation"]["outcome"] == "Sent")
        .map(|row| row["observation"]["request"].as_str().unwrap())
        .collect();
    assert_eq!(
        sends,
        [
            "PodxtIdentity",
            "PodxtTunerMode",
            "PodxtGlobalRead",
            "PodxtGlobalRead",
            "PodxtTunerMode"
        ]
    );
    assert!(
        flow.iter()
            .any(|row| row["podxt_action"] == "open_tuner" && row["disposition"] == "cancelled")
    );
}

#[test]
fn context_menu_copy_and_save_then_open_keep_the_document_operation() {
    let ctx = egui::Context::default();
    let directory = tempfile::tempdir().unwrap();
    let backup = complete_backup(directory.path(), "Private Playing", "Private Saved");
    let copy = directory.path().join("private-close-copy.l6t");
    let mut app = startup_app(&ctx, None);
    app.new_tab(&super::super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    app.dialogs = Box::new(FakeDialogs {
        folder: [Some(backup)].into(),
        pod_save: [Some(copy.clone())].into(),
        ..Default::default()
    });
    let log = EditorLog::attach(&ctx, &mut app);
    click_text(&ctx, &mut app, "File actions");
    click_text(&ctx, &mut app, "Use library backup…");
    let editor = app.podxt_mut();
    editor.pod_name = "Private Edited".into();
    assert_eq!(editor.apply_pod_name(), Disposition::Applied);

    let frame = render_stage(&ctx, &mut app, vec![]);
    let pos = visible_text(&frame, "1A  Private Saved").unwrap();
    for pressed in [true, false] {
        render_stage(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    click_text(&ctx, &mut app, "Open as file copy");
    assert!(app.podxt().stage_has_pending_document());
    click_text(&ctx, &mut app, "Yes");
    assert!(copy.is_file());
    assert!(!app.podxt().stage_has_pending_document());
    assert_eq!(app.podxt().pod_name, "Private Saved");
    assert_eq!(app.podxt().live.device_requests, 0);

    let rows = log.read(&[
        "Private Playing",
        "Private Saved",
        "Private Edited",
        "private-close-copy",
    ]);
    let context = position(&rows, |row| row["podxt_action"] == "open_channel_copy");
    let operation = &rows[context]["operation"];
    let document: Vec<_> = rows
        .iter()
        .filter(|row| &row["operation"] == operation)
        .filter_map(|row| Some((row["podxt_action"].as_str()?, row["disposition"].as_str()?)))
        .collect();
    assert_eq!(
        document,
        [
            ("open_channel_copy", "accepted"),
            ("open_channel_copy", "queued"),
            ("save_copy_and_open", "applied"),
            ("open_channel_copy", "applied"),
        ]
    );
    let save = position(&rows, |row| {
        row["podxt_action"] == "save_copy_and_open" && row["disposition"] == "accepted"
    });
    assert_ne!(&rows[save]["operation"], operation);
    assert!(
        rows.iter()
            .any(|row| row["operation"] == rows[save]["operation"]
                && row["podxt_action"] == "save_copy_and_open"
                && row["disposition"] == "applied")
    );
    assert!(!rows.iter().any(|row| row["category"] == "transport"));
}

#[cfg(target_os = "linux")]
#[test]
fn locker_sync_checklist_cancels_without_dispatching_the_selected_block() {
    use crate::editor::podxt_panel::locker::tests::HeadlessLocker;

    let ctx = egui::Context::default();
    let folder = tempfile::tempdir().unwrap();
    let (mut app, _) = connected_fixture(&ctx);
    app.podxt_mut().live.test_ordered_bank = true;
    let log = EditorLog::attach(&ctx, &mut app);
    let locker = HeadlessLocker::new(&ctx);
    locker.set_height(1000.0);
    let slots = ["5B", "5C"].map(|label| Location::tone_from_label(label).unwrap());
    let original = valid_dump("Saved 5B");
    app.podxt_mut()
        .live
        .snapshot
        .library
        .insert(slots[1].address(), original.clone());

    locker.click(&ctx, &mut app, false, "Tone Locker");
    locker.click(&ctx, &mut app, true, "Tones · 2/128 loaded");
    for slot in slots {
        let prefix = format!("{} · Saved 5B", slot.slot_name());
        let labels = locker.labels();
        let row = labels
            .iter()
            .find(|label| label.starts_with(&prefix))
            .unwrap();
        locker.click(&ctx, &mut app, true, row);
        locker.click(
            &ctx,
            &mut app,
            true,
            &format!("Stage file editor tone → {}", slot.slot_name()),
        );
    }
    locker.click(&ctx, &mut app, true, "Sync…");
    assert!(app.podxt().live.locker.syncing());
    locker.click(&ctx, &mut app, true, "Cancel");
    assert!(app.podxt().live.locker_dirty());
    assert!(!app.podxt().live.locker.syncing());
    for slot in slots {
        assert_eq!(app.podxt().live.stored_tone(slot), Some(&original));
    }

    let rows = log.read(&[
        "Private Active",
        "Saved 5B",
        folder.path().to_str().unwrap(),
    ]);
    assert!(
        rows.iter()
            .any(|r| r["podxt_action"] == "queue_sync" && r["disposition"] == "cancelled")
    );
    assert!(!rows.iter().any(|r| r["podxt_action"] == "store_sync_slot"));
}

#[test]
fn dropping_bundle_file_on_device_row_asks_before_replacement() {
    use crate::editor::podxt_panel::locker::tests::HeadlessLocker;
    let ctx = egui::Context::default();
    let folder = tempfile::tempdir().unwrap();
    pod_preset::new_empty_podxt_collection()
        .unwrap()
        .save_copy(&folder.path().join("drag.l6c"))
        .unwrap();
    let (mut app, _) = connected_fixture(&ctx);
    let locker = HeadlessLocker::new(&ctx);
    app.dialogs = Box::new(FakeDialogs {
        folder: [Some(folder.path().to_path_buf())].into(),
        ..Default::default()
    });
    let requests = app.podxt().live.device_requests;
    locker.click(&ctx, &mut app, false, "Tone Locker");
    locker.click(&ctx, &mut app, true, "Choose folder…");
    locker.click(&ctx, &mut app, true, "Tones · 1/128 loaded");
    let source = locker.child_position("drag.l6c");
    let row = locker
        .labels()
        .into_iter()
        .find(|label| label.starts_with("5B · Saved 5B"))
        .unwrap();
    let target = locker.child_position(&row);
    locker.child_input(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(source), pointer(source, true)],
    );
    locker.child_input(&ctx, &mut app, vec![egui::Event::PointerMoved(target)]);
    locker.child_input(&ctx, &mut app, vec![pointer(target, false)]);
    locker.render(&ctx, &mut app, vec![]);
    assert!(
        locker
            .labels()
            .iter()
            .any(|label| label == "Replace bundle?")
    );
    locker.click(&ctx, &mut app, true, "No");
    assert_eq!(app.podxt().live.device_requests, requests);
    assert!(!app.podxt().live.locker_dirty());
}

#[test]
fn locker_picker_and_drops_report_only_provenance_direction_and_outcome() {
    use crate::editor::podxt_panel::locker::tests::HeadlessLocker;

    let ctx = egui::Context::default();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("private-drag.l6t");
    std::fs::write(
        &path,
        pod_preset::PodTone::new_podxt_tone("Private Drop Tone")
            .unwrap()
            .as_bytes(),
    )
    .unwrap();
    let (mut app, _) = connected_fixture(&ctx);
    let log = EditorLog::attach(&ctx, &mut app);
    let locker = HeadlessLocker::new(&ctx);
    app.dialogs = Box::new(FakeDialogs {
        folder: [None, Some(folder.path().to_path_buf())].into(),
        ..Default::default()
    });
    let requests = app.podxt().live.device_requests;

    locker.click(&ctx, &mut app, false, "Tone Locker");
    locker.click(&ctx, &mut app, true, "Choose folder…");
    locker.click(&ctx, &mut app, true, "Choose folder…");
    locker.click(&ctx, &mut app, true, "Tones · 1/128 loaded");
    locker.click(&ctx, &mut app, true, "private-drag.l6t");
    let filename = locker.child_position("private-drag.l6t");
    let device_label = locker
        .labels()
        .into_iter()
        .find(|label| label.starts_with("5B · Saved 5B"))
        .unwrap();
    let device = locker.child_position(&device_label);
    let drop_area = locker.child_position("Drop a PODxt Live entry here to save a new file.");
    let drag = |app: &mut Workbench, from, to| {
        locker.child_input(
            &ctx,
            app,
            vec![egui::Event::PointerMoved(from), pointer(from, true)],
        );
        locker.child_input(&ctx, app, vec![egui::Event::PointerMoved(to)]);
    };
    drag(&mut app, filename, drop_area);
    locker.child_input(&ctx, &mut app, vec![pointer(drop_area, false)]);
    drag(&mut app, filename, device);
    locker.child_input(&ctx, &mut app, vec![key_event(egui::Key::Escape, true)]);
    locker.child_input(
        &ctx,
        &mut app,
        vec![pointer(device, false), key_event(egui::Key::Escape, false)],
    );
    drag(&mut app, device, drop_area);
    locker.child_input(&ctx, &mut app, vec![pointer(drop_area, false)]);
    assert!(folder.path().join("5B.l6t").is_file());
    assert_eq!(app.podxt().live.device_requests, requests);

    let rows = log.read(&[
        "private-drag",
        "Private Drop Tone",
        "Saved 5B",
        folder.path().to_str().unwrap(),
    ]);
    let picker: Vec<_> = rows
        .iter()
        .filter(|row| row["podxt_action"] == "choose_file_folder")
        .collect();
    assert_eq!(
        picker
            .iter()
            .map(|r| r["disposition"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["queued", "cancelled", "queued", "accepted", "applied"]
    );
    assert_eq!(picker[0]["operation"], picker[1]["operation"]);
    assert_eq!(picker[2]["operation"], picker[4]["operation"]);
    assert!(picker.iter().all(|row| row["action"]["input"] == "pointer"));
    let selection = &rows[position(&rows, |row| row["podxt_action"] == "select_locker_file")];
    assert_eq!(
        selection["action"],
        serde_json::json!({"kind":"podxt_selection","input":"pointer","id":"locker_file","old":null,"new":0})
    );
    let drops: Vec<_> = rows
        .iter()
        .filter(|row| row["action"]["kind"] == "podxt_drop")
        .collect();
    let facts: Vec<_> = drops
        .iter()
        .map(|r| {
            (
                r["action"]["direction"].as_str().unwrap(),
                r["action"]["input"].as_str().unwrap(),
                r["disposition"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        facts,
        [
            ("file_to_files", "pointer", "blocked"),
            ("file_outside", "keyboard", "cancelled"),
            ("device_to_files", "pointer", "accepted"),
            ("device_to_files", "pointer", "applied"),
        ]
    );
    assert_eq!(drops[2]["operation"], drops[3]["operation"]);
    assert!(!rows.iter().any(|row| row["category"] == "transport"));
}

#[test]
fn close_prompt_logs_locker_and_staged_tone_discard_without_device_io() {
    use crate::editor::podxt_panel::locker::tests::HeadlessLocker;

    let ctx = egui::Context::default();
    let (mut app, _) = connected_fixture(&ctx);
    let log = EditorLog::attach(&ctx, &mut app);
    let requests = app.podxt().live.device_requests;
    let locker = HeadlessLocker::new(&ctx);
    locker.click(&ctx, &mut app, false, "Tone Locker");
    locker.click(&ctx, &mut app, true, "Tones · 1/128 loaded");
    let labels = locker.labels();
    let row = labels
        .iter()
        .find(|label| label.starts_with("5B · Saved 5B"))
        .unwrap();
    locker.click(&ctx, &mut app, true, row);
    locker.click(&ctx, &mut app, true, "Stage file editor tone → 5B");
    locker.click(&ctx, &mut app, true, "Close");
    assert!(app.podxt().live.locker_dirty());

    let (mut app, _, steps, _) = {
        let tone = valid_dump("Private Closing");
        // Reuse the working Locker state in the first app until its prompt is resolved.
        app.request_close(&ctx);
        stage_frame(&ctx, &mut app);
        crate::editor::tests::click_prompt(&ctx, &mut app, "pod-close-discard-locker");
        assert!(app.permit_close && !app.podxt().live.locker_dirty());
        assert_eq!(app.podxt().live.device_requests, requests);
        recall_fixture(&ctx, &tone, &tone)
    };
    click_diagnostic_edit(&ctx, &mut app);
    let requests = app.podxt().live.device_requests;
    let drive = app.podxt().pod_buttons["stage-drive"].center();
    let target = drive - egui::vec2(0.0, 24.0);
    render_stage(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(drive), pointer(drive, true)],
    );
    render_stage(&ctx, &mut app, vec![egui::Event::PointerMoved(target)]);
    render_stage(&ctx, &mut app, vec![pointer(target, false)]);
    assert!(app.podxt().live.has_staged_edits());
    app.request_close(&ctx);
    stage_frame(&ctx, &mut app);
    crate::editor::tests::click_prompt(&ctx, &mut app, "pod-close-discard-staged");
    assert!(app.permit_close && !app.podxt().live.has_staged_edits());
    assert_eq!(app.podxt().live.device_requests, requests);
    assert!(steps.lock().unwrap().is_empty());

    let rows = log.read(&["Saved 5B", "Private Closing"]);
    for action in [
        "discard_locker_changes_on_close",
        "discard_staged_edits_on_close",
    ] {
        let accepted = position(&rows, |row| {
            row["podxt_action"] == action && row["disposition"] == "accepted"
        });
        let applied = position(&rows, |row| {
            row["podxt_action"] == action && row["disposition"] == "applied"
        });
        assert_eq!(rows[accepted]["operation"], rows[applied]["operation"]);
        assert_eq!(rows[applied]["action"]["input"], "pointer");
    }
    assert!(!rows.iter().any(|row| row["category"] == "transport"));
}

#[cfg(target_os = "linux")]
#[test]
fn locker_setup_apply_is_available_and_logs_the_attempt() {
    use crate::editor::podxt_panel::locker::tests::HeadlessLocker;

    let ctx = egui::Context::default();
    let (mut app, _) = connected_fixture(&ctx);
    let log = EditorLog::attach(&ctx, &mut app);
    let locker = HeadlessLocker::new(&ctx);
    locker.set_height(1000.0);
    for bank in [BankKind::AmpSetups, BankKind::FxSetups] {
        let slot = Location::new(bank, 0).unwrap();
        app.podxt_mut()
            .live
            .snapshot
            .library
            .insert(slot.address(), valid_dump("Private setup"));
    }
    locker.click(&ctx, &mut app, false, "Tone Locker");
    for bank in [BankKind::AmpSetups, BankKind::FxSetups] {
        let slot = Location::new(bank, 0).unwrap();
        let group = format!("{} · 1/{} loaded", bank.name(), bank.size());
        locker.click(&ctx, &mut app, true, &group);
        let label = locker
            .labels()
            .into_iter()
            .find(|label| label.starts_with(&format!("{} · Private setup", slot.slot_name())))
            .unwrap();
        locker.click(&ctx, &mut app, true, &label);
        locker.click(&ctx, &mut app, true, "Apply setup to current tone");
    }
    assert_eq!(app.podxt().live.device_requests, 0);
    let rows = log.read(&["Private setup"]);
    assert_eq!(
        rows.iter()
            .filter(|row| row["podxt_action"] == "apply_locker_setup"
                && row["disposition"] == "accepted")
            .count(),
        2
    );
    assert!(!rows.iter().any(|row| row["category"] == "transport"));
}

#[test]
fn mixed_live_and_offline_quit_defers_discard_until_the_file_choice_succeeds() {
    use crate::editor::{registry, tests::click_prompt};
    use variax_workbench::document::EditorDocument;

    let ctx = egui::Context::default();
    ctx.style_mut(|style| style.animation_time = 0.0);
    let (mut app, _) = current_fixture(&ctx);
    let panel = &mut app.podxt_mut().live;
    let channel = Location::tone_from_label("1A").unwrap();
    let before = podxt::EditorBuffer {
        channel,
        tone: valid_dump("Pending PODxt"),
        packs: Packs(4),
    };
    let mut edited = before.clone();
    edited.tone.raw[39 + usize::from(Control::Drive.cc())] ^= 1;
    let draft = podxt::TonePayload::from_dump(&edited.tone).unwrap();
    let stored = panel.stored_tone(channel).unwrap().clone();
    panel
        .editor
        .publish_test_edit(panel.device.as_ref().unwrap(), before, edited);
    let requests = panel.device_requests;

    app.new_tab(registry::LEGACY_STARTUP);
    app.variax_mut().open_example();
    app.variax_mut()
        .change(|preset| preset.rename("Pending Variax"));
    assert!(app.variax().dirty());
    // The example bundle opens on Spank example in Custom 1, position 2.
    let (bank, slot) = (0, 1);
    let offline_changes = app.variax().pending_changes();
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("backup")).unwrap();
    let occupied = folder.path().join("backup/occupied.vwb");
    let saved = folder.path().join("saved.vwb");
    std::fs::write(&occupied, b"keep").unwrap();
    app.dialogs = Box::new(FakeDialogs {
        save: [Some(occupied.clone()), Some(saved.clone())].into(),
        ..Default::default()
    });
    let audit = EditorLog::attach(&ctx, &mut app);
    app.session_log_panel.use_log(audit.sink.clone());
    let pending_position = format!("• Position {}-{}: Pending Variax", bank + 1, slot + 1);
    let assert_drafts_preserved = |app: &Workbench| {
        assert_eq!(app.podxt().live.channel_draft(channel), Some(&draft));
        assert_eq!(app.variax().pending_changes(), offline_changes);
    };
    let defer_pod = |app: &mut Workbench| {
        app.request_close(&ctx);
        rendered(
            &ctx,
            app,
            &[
                "Now resolving (1 of 2): PODxt Live",
                "• 1A Pending PODxt",
                &pending_position,
                "Live channel edits cannot be saved to a file here. Store them on the POD before closing to keep them.",
            ],
        );
        stage_frame(&ctx, app);
        click_text(&ctx, app, "Discard");
        assert_eq!(app.closing_tab, Some(app.tabs.entries[1].id));
        assert_drafts_preserved(app);
    };

    defer_pod(&mut app);
    click_prompt(&ctx, &mut app, "save");
    click_prompt(&ctx, &mut app, "replace-existing-file");
    assert!(!app.permit_close && app.close_request.is_none());
    assert_eq!(std::fs::read(&occupied).unwrap(), b"keep");
    assert_drafts_preserved(&app);

    defer_pod(&mut app);
    click_prompt(&ctx, &mut app, "cancel");
    assert!(!app.permit_close && app.close_request.is_none());
    assert_drafts_preserved(&app);

    defer_pod(&mut app);
    click_prompt(&ctx, &mut app, "save");
    assert!(app.permit_close);
    assert!(app.podxt().pending_changes().is_empty());
    assert!(app.podxt().live.channel_draft(channel).is_none());
    assert_eq!(app.podxt().live.stored_tone(channel), Some(&stored));
    assert!(!app.variax().dirty());
    let reopened = EditorDocument::open(&saved).unwrap();
    assert_eq!(
        reopened.banks().unwrap()[bank].presets()[slot].name(),
        "Pending Variax"
    );
    assert_eq!(std::fs::read(&occupied).unwrap(), b"keep");
    assert_eq!(app.podxt().live.device_requests, requests);
    drop(audit.guard);
    let text = std::fs::read_to_string(audit.sink.status().path.unwrap()).unwrap();
    assert!(!text.contains("Pending PODxt") && !text.contains("Pending Variax"));
    let records: Vec<LogRow> = text
        .lines()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    let accepted_quits: Vec<_> = records
        .iter()
        .filter(|r| r["action"]["id"] == "quit" && r["disposition"] == "accepted")
        .collect();
    assert_eq!(accepted_quits.len(), 3);
    for (quit, decisions) in accepted_quits.into_iter().zip([
        [("save_close", "failed"), ("discard_close", "cancelled")],
        [
            ("cancel_close", "cancelled"),
            ("discard_close", "cancelled"),
        ],
        [("save_close", "applied"), ("discard_close", "applied")],
    ]) {
        for (action, disposition) in decisions {
            assert!(
                records.iter().any(|r| {
                    r["parent_operation"] == quit["operation"]
                        && r["action"]["id"] == action
                        && r["disposition"] == disposition
                }),
                "{action} {disposition}: {records:?}"
            );
        }
    }
    assert!(!records.iter().any(|r| r["category"] == "transport"));
}

#[cfg(target_os = "linux")]
#[test]
fn queued_direct_edits_wait_for_completion_and_cancel_stale_work() {
    use variax_workbench::podxt_live_actions::direct::{Intent, Transaction};

    struct RecordingLink(Rc<RefCell<Vec<Vec<u8>>>>);
    impl Link for RecordingLink {
        fn path(&self) -> MidiPath {
            MidiPath::PodxtMidi
        }
        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.0.borrow_mut().push(bytes.to_vec());
            Ok(())
        }
        fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
            Ok(None)
        }
        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }
        fn pause(&mut self, _: Duration) {}
    }

    for mode in [
        "success",
        "failure",
        "generation",
        "route",
        "cancel",
        "before_dispatch",
        "unproven",
        "disconnected",
    ] {
        let ctx = egui::Context::default();
        let (mut app, _) = current_fixture(&ctx);
        let panel = &mut app.podxt_mut().live;
        panel.advanced_edits = false;
        panel.live_editing = true;
        let before = podxt::EditorBuffer {
            channel: panel.snapshot.channel.unwrap(),
            tone: panel.snapshot.tone.clone().unwrap(),
            packs: Packs(4),
        };
        panel.editor.accept_follow(before.clone());
        panel.update_playing(before.clone());
        let device = panel.device.clone().unwrap();
        let generation =
            detection::ordered::ChannelGeneration::for_test(device.attachment.clone(), 1);
        panel.test_direct_generation = Some(generation.clone());
        panel.direct_binding = Some(DirectBinding {
            device: device.clone(),
            buffer: before.clone(),
            generation,
        });
        panel.test_direct_transport = Some(Box::new(|_, _| panic!("synchronous direct path")));
        let writes = Rc::new(RefCell::new(Vec::new()));
        let waiting = Rc::new(RefCell::new(VecDeque::new()));
        let sent = Rc::clone(&writes);
        let completions = Rc::clone(&waiting);
        panel.test_async_direct = Some(Box::new(move |transaction: Transaction, amp_defaults| {
            let mut link = RecordingLink(Rc::clone(&sent));
            let mut quiet = Quiet;
            let mut session =
                MidiSession::new(&mut link, &hardware_gates::PodxtEditorWrite, &mut quiet);
            let result = transaction.send(&mut session, amp_defaults, &mut false);
            let (ticket, complete) = detection::ordered::RetainedCompletion::for_test();
            completions.borrow_mut().push_back((complete, result));
            Ok(ticket)
        }));
        let log = CommandLog::begin(&ctx, PodxtAction::DirectEdit);
        if mode == "unproven" {
            panel.test_direct_generation = None;
            let sync_writes = Rc::clone(&writes);
            panel.test_direct_transport = Some(Box::new(move |transaction, amp_defaults| {
                let mut link = RecordingLink(Rc::clone(&sync_writes));
                let mut quiet = Quiet;
                let mut session =
                    MidiSession::new(&mut link, &hardware_gates::PodxtEditorWrite, &mut quiet);
                transaction.send(&mut session, amp_defaults, &mut false)
            }));
            assert_eq!(
                panel.direct_edit(
                    Intent::Parameters(vec![("DRIVE".into(), 0.25_f32.to_bits())]),
                    false,
                    false,
                    &log
                ),
                Disposition::Applied
            );
            assert_eq!(
                writes.borrow().len(),
                1,
                "unproven snapshot uses synchronous send"
            );
            assert!(waiting.borrow().is_empty());
            continue;
        }
        assert_eq!(
            panel.direct_edit(
                Intent::Parameters(vec![("DRIVE".into(), 0.25_f32.to_bits())]),
                false,
                true,
                &log
            ),
            Disposition::Queued
        );
        if mode == "before_dispatch" {
            panel.test_direct_generation = Some(detection::ordered::ChannelGeneration::for_test(
                device.attachment.clone(),
                2,
            ));
            panel.poll_direct(&ctx);
            assert!(
                writes.borrow().is_empty(),
                "stale pending edit must not be sent"
            );
            assert!(!panel.direct_busy());
            continue;
        }
        panel.poll(&ctx);
        assert_eq!(waiting.borrow().len(), 1, "{mode}");
        assert_eq!(writes.borrow().len(), 1, "{mode}");
        assert!(panel.busy_for_close(), "close waits for the held send");
        assert!(
            panel.wait_for_live_send(),
            "other operations wait for the held send"
        );
        for (key, value) in [("BASS", 0.5_f32), ("TREBLE", 0.75_f32)] {
            assert_eq!(
                panel.direct_edit(
                    Intent::Parameters(vec![(key.into(), value.to_bits())]),
                    false,
                    true,
                    &log
                ),
                Disposition::Queued
            );
        }
        panel.finish_history_gesture();
        panel.poll_direct(&ctx);
        assert_eq!(writes.borrow().len(), 1, "held send must not be overtaken");
        let (finish, result) = waiting.borrow_mut().pop_front().unwrap();
        match mode {
            "failure" => finish.send(Some(Err("fake send failed".into()))).unwrap(),
            "disconnected" => {
                drop(finish);
                drop(result);
            }
            "generation" => {
                panel.test_direct_generation = Some(
                    detection::ordered::ChannelGeneration::for_test(device.attachment.clone(), 2),
                );
                finish.send(Some(result)).unwrap();
            }
            "route" => {
                panel.device = None;
                finish.send(Some(result)).unwrap();
            }
            "cancel" => {
                panel.cancel();
                finish.send(Some(result)).unwrap();
            }
            _ => finish.send(Some(result)).unwrap(),
        }
        panel.poll_direct(&ctx);
        if mode == "success" {
            for expected in [2, 3] {
                assert_eq!(writes.borrow().len(), expected);
                let (finish, result) = waiting.borrow_mut().pop_front().unwrap();
                finish.send(Some(result)).unwrap();
                panel.poll_direct(&ctx);
            }
            assert!(!panel.direct_busy());
            assert_eq!(
                panel.editor.draft_counts().0,
                1,
                "one grouped history gesture"
            );
            assert_eq!(
                writes
                    .borrow()
                    .iter()
                    .map(|packet| packet[1])
                    .collect::<Vec<_>>(),
                [13, 14, 16],
                "wire order follows the queued intents"
            );
            let tone = &panel.editor.direct_current().unwrap().tone;
            assert_ne!(
                tone.cc(13),
                before.tone.cc(13),
                "first projection is retained"
            );
            assert_ne!(
                tone.cc(14),
                before.tone.cc(14),
                "second projection is retained"
            );
            assert_ne!(
                tone.cc(16),
                before.tone.cc(16),
                "last projection is applied"
            );
        } else {
            assert_eq!(writes.borrow().len(), 1, "{mode} sent stale work");
            assert!(!panel.direct_busy());
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn ordinary_undo_is_available_during_held_send_and_cancel_keeps_the_completed_edit() {
    use variax_workbench::{
        HistoryAction,
        podxt_live_actions::direct::{Intent, Transaction},
    };
    struct Wire(Rc<RefCell<Vec<Vec<u8>>>>);
    impl Link for Wire {
        fn path(&self) -> MidiPath {
            MidiPath::PodxtMidi
        }
        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.0.borrow_mut().push(bytes.to_vec());
            Ok(())
        }
        fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
            Ok(None)
        }
        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }
        fn pause(&mut self, _: Duration) {}
    }
    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let writes = Rc::new(RefCell::new(Vec::new()));
    let waiting = Rc::new(RefCell::new(VecDeque::new()));
    {
        let panel = &mut app.podxt_mut().live;
        panel.advanced_edits = false;
        panel.live_editing = true;
        let before = podxt::EditorBuffer {
            channel: panel.snapshot.channel.unwrap(),
            tone: panel.snapshot.tone.clone().unwrap(),
            packs: Packs(4),
        };
        panel.editor.accept_follow(before.clone());
        panel.update_playing(before);
        let device = panel.device.clone().unwrap();
        let generation =
            detection::ordered::ChannelGeneration::for_test(device.attachment.clone(), 1);
        panel.test_direct_generation = Some(generation);
        panel.test_direct_transport =
            Some(Box::new(|_, _| panic!("no synchronous restore should run")));
        let sent = Rc::clone(&writes);
        let pending = Rc::clone(&waiting);
        panel.test_async_direct = Some(Box::new(move |transaction: Transaction, amp_defaults| {
            let mut wire = Wire(Rc::clone(&sent));
            let mut quiet = Quiet;
            let mut session =
                MidiSession::new(&mut wire, &hardware_gates::PodxtEditorWrite, &mut quiet);
            let result = transaction.send(&mut session, amp_defaults, &mut false);
            let (ticket, finish) = detection::ordered::RetainedCompletion::for_test();
            pending.borrow_mut().push_back((finish, result));
            Ok(ticket)
        }));
        let log = CommandLog::begin(&ctx, PodxtAction::DirectEdit);
        assert_eq!(
            panel.direct_edit(
                Intent::Parameters(vec![("DRIVE".into(), 0.25_f32.to_bits())]),
                false,
                true,
                &log
            ),
            Disposition::Queued
        );
        panel.poll(&ctx);
        assert_eq!(writes.borrow().len(), 1);
        assert_eq!(
            panel.direct_edit(
                Intent::Parameters(vec![("BASS".into(), 0.5_f32.to_bits())]),
                false,
                true,
                &log
            ),
            Disposition::Queued
        );
    }
    let audit = EditorLog::attach(&ctx, &mut app);
    app.session_log_panel.use_log(audit.sink.clone());
    assert!(app.podxt().history_while_busy(HistoryAction::Undo));
    assert!(!app.podxt().history_while_busy(HistoryAction::Redo));
    let shortcut = egui::Modifiers {
        command: true,
        ctrl: true,
        ..Default::default()
    };
    let key = |pressed| egui::Event::Key {
        key: egui::Key::Z,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: shortcut,
    };
    for pressed in [true, false] {
        let _ = ctx.run(
            egui::RawInput {
                modifiers: shortcut,
                events: vec![key(pressed)],
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 820.0))),
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
    }
    assert!(app.podxt().live.pending_direct_undo().is_some());
    for pressed in [true, false] {
        let _ = ctx.run(
            egui::RawInput {
                modifiers: shortcut,
                events: vec![key(pressed)],
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 820.0))),
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
    }
    assert!(app.podxt().live.pending_direct_undo().is_some());
    assert_eq!(
        waiting.borrow().len(),
        1,
        "duplicate Undo cannot start another operation"
    );
    assert!(
        !app.podxt()
            .live
            .direct_queue
            .iter()
            .any(|item| matches!(item, QueuedDirect::Edit { .. })),
        "unsent controls were discarded"
    );
    assert!(
        !app.podxt().history_while_busy(HistoryAction::Undo),
        "only one Undo may be queued"
    );
    let frame = render_stage(&ctx, &mut app, vec![]);
    assert!(visible_text(&frame, "Cancel pending Undo").is_some());
    click_text(&ctx, &mut app, "Cancel pending Undo");
    assert!(app.podxt().live.pending_direct_undo().is_none());
    let (finish, result) = waiting.borrow_mut().pop_front().unwrap();
    finish.send(Some(result)).unwrap();
    app.podxt_mut().live.poll(&ctx);
    assert_eq!(
        writes.borrow().len(),
        1,
        "cancel does not restore or send queued edits"
    );
    assert_ne!(
        app.podxt()
            .live
            .editor
            .direct_current()
            .unwrap()
            .tone
            .cc(13),
        0
    );
    let rows = audit.read(&["Playing Tone"]);
    assert!(
        rows.iter()
            .any(|row| row["podxt_action"] == "undo_stage_edit" && row["disposition"] == "queued")
    );
    assert!(
        rows.iter()
            .any(|row| row["podxt_action"] == "cancel_live_undo"
                && row["disposition"] == "cancelled")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn ordinary_undo_discards_unsent_direct_intents_without_sending() {
    use variax_workbench::{HistoryAction, podxt_live_actions::direct::Intent};
    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let panel = &mut app.podxt_mut().live;
    panel.advanced_edits = false;
    panel.live_editing = true;
    let before = podxt::EditorBuffer {
        channel: panel.snapshot.channel.unwrap(),
        tone: panel.snapshot.tone.clone().unwrap(),
        packs: Packs(4),
    };
    panel.editor.accept_follow(before.clone());
    panel.update_playing(before.clone());
    let device = panel.device.clone().unwrap();
    panel.test_direct_generation = Some(detection::ordered::ChannelGeneration::for_test(
        device.attachment,
        1,
    ));
    panel.test_direct_transport = Some(Box::new(|_, _| panic!("must not run synchronous send")));
    panel.test_async_direct = Some(Box::new(|_, _| panic!("must not dispatch an unsent edit")));
    let log = CommandLog::begin(&ctx, PodxtAction::DirectEdit);
    assert_eq!(
        panel.direct_edit(
            Intent::Parameters(vec![("DRIVE".into(), 0.25_f32.to_bits())]),
            false,
            true,
            &log
        ),
        Disposition::Queued
    );
    assert!(panel.history_available(HistoryAction::Undo));
    let undo = CommandLog::begin(&ctx, PodxtAction::UndoStageEdit);
    panel.restore_history(HistoryAction::Undo, &undo);
    assert!(panel.pending_direct_undo().is_none());
    assert!(!panel.direct_busy());
    assert_eq!(panel.editor.direct_current().unwrap().tone, before.tone);
    assert_eq!(
        panel.message.as_deref(),
        Some("Pending live edits discarded.")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn ordinary_pending_undo_is_cancelled_when_the_held_send_loses_proof() {
    use variax_workbench::{
        HistoryAction,
        podxt_live_actions::direct::{Intent, Transaction},
    };
    struct Wire(Rc<RefCell<Vec<Vec<u8>>>>);
    impl Link for Wire {
        fn path(&self) -> MidiPath {
            MidiPath::PodxtMidi
        }
        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.0.borrow_mut().push(bytes.to_vec());
            Ok(())
        }
        fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
            Ok(None)
        }
        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }
        fn pause(&mut self, _: Duration) {}
    }
    for mode in [
        "failed",
        "physical",
        "disconnect",
        "reply_uncertain",
        "reply_pending",
        "restore_failed",
        "restore_stale",
        "history_changed",
        "same_snapshot",
    ] {
        let ctx = egui::Context::default();
        let (mut app, _) = current_fixture(&ctx);
        let panel = &mut app.podxt_mut().live;
        panel.advanced_edits = false;
        panel.live_editing = true;
        let before = podxt::EditorBuffer {
            channel: panel.snapshot.channel.unwrap(),
            tone: panel.snapshot.tone.clone().unwrap(),
            packs: Packs(4),
        };
        panel.editor.accept_follow(before.clone());
        panel.update_playing(before);
        let device = panel.device.clone().unwrap();
        panel.test_direct_generation = Some(detection::ordered::ChannelGeneration::for_test(
            device.attachment.clone(),
            1,
        ));
        panel.test_direct_transport = Some(Box::new(|_, _| panic!("stale Undo must not restore")));
        let writes = Rc::new(RefCell::new(Vec::new()));
        let pending = Rc::new(RefCell::new(VecDeque::new()));
        let sent = Rc::clone(&writes);
        let completions = Rc::clone(&pending);
        panel.test_async_direct = Some(Box::new(move |transaction: Transaction, amp_defaults| {
            let mut wire = Wire(Rc::clone(&sent));
            let mut quiet = Quiet;
            let mut session =
                MidiSession::new(&mut wire, &hardware_gates::PodxtEditorWrite, &mut quiet);
            let result = transaction.send(&mut session, amp_defaults, &mut false);
            let (ticket, finish) = detection::ordered::RetainedCompletion::for_test();
            completions.borrow_mut().push_back((finish, result));
            Ok(ticket)
        }));
        let log = CommandLog::begin(&ctx, PodxtAction::DirectEdit);
        assert_eq!(
            panel.direct_edit(
                Intent::Parameters(vec![("DRIVE".into(), 0.25_f32.to_bits())]),
                false,
                true,
                &log
            ),
            Disposition::Queued
        );
        panel.poll(&ctx);
        let undo = CommandLog::begin(&ctx, PodxtAction::UndoStageEdit);
        panel.restore_history(HistoryAction::Undo, &undo);
        assert!(panel.pending_direct_undo().is_some(), "{mode}");
        let (finish, result) = pending.borrow_mut().pop_front().unwrap();
        if mode.starts_with("restore_") {
            finish.send(Some(result)).unwrap();
            panel.poll_direct(&ctx);
            assert!(panel.direct_restoring(), "{mode}");
            let (finish, result) = pending.borrow_mut().pop_front().unwrap();
            if mode == "restore_failed" {
                finish
                    .send(Some(Err("fake restore failure".into())))
                    .unwrap();
            } else {
                panel.test_direct_generation = Some(
                    detection::ordered::ChannelGeneration::for_test(device.attachment.clone(), 3),
                );
                finish.send(Some(result)).unwrap();
            }
            panel.poll_direct(&ctx);
            assert!(!panel.direct_busy(), "{mode}");
            assert!(panel.editor.playing_unverified(), "{mode}");
            assert_eq!(
                writes.borrow().len(),
                2,
                "{mode} must not retry the restore"
            );
            assert!(
                panel
                    .message
                    .as_deref()
                    .is_some_and(|text| text.contains("Undo cancelled")),
                "{mode}"
            );
            continue;
        }
        match mode {
            "failed" => finish.send(Some(Err("fake failure".into()))).unwrap(),
            "physical" => {
                panel.test_direct_generation = Some(
                    detection::ordered::ChannelGeneration::for_test(device.attachment, 2),
                );
                finish.send(Some(result)).unwrap();
            }
            "disconnect" => {
                panel.device = None;
                finish.send(Some(result)).unwrap();
            }
            "reply_uncertain" => finish.send(None).unwrap(),
            "reply_pending" => {
                panel.editor.reply_pending.store(true, Ordering::Release);
                finish.send(Some(result)).unwrap();
            }
            "history_changed" => {
                let mut altered = panel.editor.direct_current().unwrap().clone();
                altered.tone.raw[52] ^= 1;
                panel.editor.record_direct_history(&altered, false);
                finish.send(Some(result)).unwrap();
            }
            "same_snapshot" => {
                let current = panel.editor.direct_current().unwrap().clone();
                panel.editor.accept_follow(current);
                finish.send(Some(result)).unwrap();
            }
            _ => unreachable!(),
        }
        panel.poll_direct(&ctx);
        assert!(panel.pending_direct_undo().is_none(), "{mode}");
        assert_eq!(writes.borrow().len(), 1, "{mode} sent a stale restore");
        assert!(
            panel
                .message
                .as_deref()
                .is_some_and(|text| text.contains("Undo cancelled")),
            "{mode}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn queued_ordinary_undo_restores_the_whole_drag_and_keeps_earlier_history() {
    use variax_workbench::{
        HistoryAction,
        podxt_live_actions::direct::{Intent, Transaction},
    };
    struct Wire(Rc<RefCell<Vec<Vec<u8>>>>);
    impl Link for Wire {
        fn path(&self) -> MidiPath {
            MidiPath::PodxtMidi
        }
        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.0.borrow_mut().push(bytes.to_vec());
            Ok(())
        }
        fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
            Ok(None)
        }
        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }
        fn pause(&mut self, _: Duration) {}
    }
    let ctx = egui::Context::default();
    let (mut app, _) = current_fixture(&ctx);
    let writes = Rc::new(RefCell::new(Vec::new()));
    let waiting = Rc::new(RefCell::new(VecDeque::new()));
    let prior;
    {
        let panel = &mut app.podxt_mut().live;
        panel.advanced_edits = false;
        panel.live_editing = true;
        let before = podxt::EditorBuffer {
            channel: panel.snapshot.channel.unwrap(),
            tone: panel.snapshot.tone.clone().unwrap(),
            packs: Packs(4),
        };
        panel.editor.accept_follow(before.clone());
        panel.update_playing(before);
        let sent = Rc::clone(&writes);
        panel.test_direct_transport =
            Some(Box::new(move |transaction: Transaction, amp_defaults| {
                let mut wire = Wire(Rc::clone(&sent));
                let mut quiet = Quiet;
                let mut session =
                    MidiSession::new(&mut wire, &hardware_gates::PodxtEditorWrite, &mut quiet);
                transaction.send(&mut session, amp_defaults, &mut false)
            }));
        let log = CommandLog::begin(&ctx, PodxtAction::DirectEdit);
        assert_eq!(
            panel.direct_edit(
                Intent::Parameters(vec![("BASS".into(), 0.5_f32.to_bits())]),
                false,
                false,
                &log
            ),
            Disposition::Applied
        );
        prior = panel.editor.direct_current().unwrap().clone();
        assert!(panel.editor.history_available(HistoryAction::Undo));
        assert_eq!(
            panel.direct_edit(
                Intent::Parameters(vec![("DRIVE".into(), 0.125_f32.to_bits())]),
                false,
                true,
                &log
            ),
            Disposition::Applied
        );
        let device = panel.device.clone().unwrap();
        panel.test_direct_generation = Some(detection::ordered::ChannelGeneration::for_test(
            device.attachment,
            1,
        ));
        let sent = Rc::clone(&writes);
        let completions = Rc::clone(&waiting);
        panel.test_async_direct = Some(Box::new(move |transaction: Transaction, amp_defaults| {
            let mut wire = Wire(Rc::clone(&sent));
            let mut quiet = Quiet;
            let mut session =
                MidiSession::new(&mut wire, &hardware_gates::PodxtEditorWrite, &mut quiet);
            let result = transaction.send(&mut session, amp_defaults, &mut false);
            let (ticket, finish) = detection::ordered::RetainedCompletion::for_test();
            completions.borrow_mut().push_back((finish, result));
            Ok(ticket)
        }));
        assert_eq!(
            panel.direct_edit(
                Intent::Parameters(vec![("DRIVE".into(), 0.25_f32.to_bits())]),
                false,
                true,
                &log
            ),
            Disposition::Queued
        );
        panel.poll(&ctx);
        assert_eq!(writes.borrow().len(), 3, "the last drag event is held");
        assert_eq!(
            panel.direct_edit(
                Intent::Parameters(vec![("TREBLE".into(), 0.75_f32.to_bits())]),
                false,
                true,
                &log
            ),
            Disposition::Queued
        );
    }
    let modifiers = egui::Modifiers {
        command: true,
        ctrl: true,
        ..Default::default()
    };
    for pressed in [true, false] {
        let _ = ctx.run(
            egui::RawInput {
                modifiers,
                events: vec![egui::Event::Key {
                    key: egui::Key::Z,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                }],
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 820.0))),
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
    }
    assert!(app.podxt().live.pending_direct_undo().is_some());
    assert_eq!(
        writes.borrow().len(),
        3,
        "no restore runs while the edit is held"
    );
    let (finish, result) = waiting.borrow_mut().pop_front().unwrap();
    finish.send(Some(result)).unwrap();
    app.podxt_mut().live.poll(&ctx);
    assert!(app.podxt().live.direct_restoring());
    assert!(
        !app.podxt().history_while_busy(HistoryAction::Undo),
        "Undo cannot be queued twice"
    );
    assert_eq!(writes.borrow().len(), 4, "exactly one restore is sent");
    let (finish, result) = waiting.borrow_mut().pop_front().unwrap();
    finish.send(Some(result)).unwrap();
    app.podxt_mut().live.poll(&ctx);
    assert_eq!(
        app.podxt().live.editor.direct_current().unwrap().tone,
        prior.tone,
        "Undo restores the entire drag"
    );
    assert!(
        app.podxt()
            .live
            .editor
            .history_available(HistoryAction::Undo),
        "the older edit remains undoable"
    );
    assert!(
        app.podxt()
            .live
            .editor
            .history_available(HistoryAction::Redo)
    );
    assert_eq!(
        writes
            .borrow()
            .iter()
            .map(|packet| packet[0] & 0xf0)
            .collect::<Vec<_>>(),
        [0xb0, 0xb0, 0xb0, 0xb0],
        "no Store or channel switch"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn pending_undo_after_noop_send_uses_existing_history_or_stays_noop() {
    use variax_workbench::{HistoryAction, podxt_live_actions::direct::Transaction};
    struct Wire(Rc<RefCell<Vec<Vec<u8>>>>);
    impl Link for Wire {
        fn path(&self) -> MidiPath {
            MidiPath::PodxtMidi
        }
        fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
            self.0.borrow_mut().push(bytes.to_vec());
            Ok(())
        }
        fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, String> {
            Ok(None)
        }
        fn elapsed(&self) -> Duration {
            Duration::ZERO
        }
        fn pause(&mut self, _: Duration) {}
    }
    for earlier in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _) = current_fixture(&ctx);
        let panel = &mut app.podxt_mut().live;
        panel.advanced_edits = false;
        panel.live_editing = true;
        let original = podxt::EditorBuffer {
            channel: panel.snapshot.channel.unwrap(),
            tone: panel.snapshot.tone.clone().unwrap(),
            packs: Packs(4),
        };
        panel.editor.accept_follow(original.clone());
        panel.update_playing(original.clone());
        if earlier {
            let mut changed = original.clone();
            changed.tone.raw[52] = if original.tone.raw[52] == 32 { 64 } else { 32 };
            panel.editor.record_direct_history(&changed, false);
            panel.editor.accept_follow_edit(changed.clone(), true);
            panel.update_playing(changed);
        }
        let device = panel.device.clone().unwrap();
        let generation =
            detection::ordered::ChannelGeneration::for_test(device.attachment.clone(), 1);
        panel.test_direct_generation = Some(generation.clone());
        panel.test_direct_transport = Some(Box::new(|_, _| panic!("must use retained receiver")));
        let writes = Rc::new(RefCell::new(Vec::new()));
        let waiting = Rc::new(RefCell::new(VecDeque::new()));
        let sent = Rc::clone(&writes);
        let completions = Rc::clone(&waiting);
        panel.test_async_direct = Some(Box::new(move |transaction: Transaction, amp_defaults| {
            let mut wire = Wire(Rc::clone(&sent));
            let mut quiet = Quiet;
            let mut session =
                MidiSession::new(&mut wire, &hardware_gates::PodxtEditorWrite, &mut quiet);
            let result = transaction.send(&mut session, amp_defaults, &mut false);
            let (ticket, finish) = detection::ordered::RetainedCompletion::for_test();
            completions.borrow_mut().push_back((finish, result));
            Ok(ticket)
        }));
        let current = panel.editor.direct_current().unwrap().clone();
        let (target, previous_target) = panel.editor.direct_undo_targets(false).unwrap();
        let binding = DirectBinding {
            device,
            buffer: current,
            generation,
        };
        panel.direct_binding = Some(binding.clone());
        panel
            .direct_queue
            .push_back(QueuedDirect::Undo(Box::new(PendingDirectUndo {
                binding,
                target,
                previous_target,
                history_revision: panel.editor.history_revision(),
                log: CommandLog::begin(&ctx, PodxtAction::UndoStageEdit),
            })));
        panel.poll_direct(&ctx);
        if earlier {
            assert!(
                panel.direct_restoring(),
                "the earlier real edit remains the next Undo"
            );
            assert_eq!(writes.borrow().len(), 1);
            let (finish, result) = waiting.borrow_mut().pop_front().unwrap();
            finish.send(Some(result)).unwrap();
            panel.poll_direct(&ctx);
            assert_eq!(panel.editor.direct_current().unwrap().tone, original.tone);
            assert!(panel.editor.history_available(HistoryAction::Redo));
        } else {
            assert!(!panel.direct_busy());
            assert!(writes.borrow().is_empty());
            assert_eq!(
                panel.message.as_deref(),
                Some("Nothing to undo after the control change.")
            );
        }
    }
}
