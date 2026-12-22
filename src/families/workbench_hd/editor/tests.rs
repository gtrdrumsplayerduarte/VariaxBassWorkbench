use super::*;
use crate::editor::{Workbench, parse_options, tabs::Tabs};
use std::{fs, path::PathBuf};
use variax_workbench::{
    workbench_hd_bank_bundle::{
        BANKS_PER_BUNDLE, PRESETS_PER_BANK, Wb2Bank, Wb2Bundle, Wb2PresetRecord,
    },
    workbench_hd_editor::PresetSlot,
};

#[path = "../../../../tests/common/workbench_hd_link.rs"]
mod workbench_hd_link;

#[path = "../../../../tests/common/workbench_hd_download.rs"]
#[allow(clippy::duplicate_mod)] // Shared fake is also used by the controller tests.
mod workbench_hd_download_fake;

#[test]
fn download_action_shows_progress_and_cancels_with_checked_release() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::{Duration, Instant};
    let reads = Arc::new(AtomicUsize::new(0));
    let releases = Arc::new(AtomicUsize::new(0));
    let worker_reads = Arc::clone(&reads);
    let worker_releases = Arc::clone(&releases);
    let mut editor = WorkbenchHdTab::new(None, Drafts::default());
    editor.download_factory = Some(Box::new(move || {
        workbench_hd_download_fake::worker_with_state(worker_reads, worker_releases, Some(5), false)
    }));
    let ctx = egui::Context::default();
    let draw = |editor: &mut WorkbenchHdTab, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| layout::show(ui, editor, None));
            },
        )
        .shapes
    };
    let click = |editor: &mut WorkbenchHdTab, text: &str| {
        let shapes = draw(editor, vec![]);
        let pos = shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text_shape) if text_shape.galley.text() == text => {
                    let pos = text_shape.galley.rect.center() + text_shape.pos.to_vec2();
                    shape.clip_rect.contains(pos).then_some(pos)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {text}"));
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        draw(editor, vec![egui::Event::PointerMoved(pos), pointer(true)]);
        draw(editor, vec![pointer(false)]);
    };
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    click(&mut editor, "Download all");
    let deadline = Instant::now() + Duration::from_secs(5);
    while reads.load(Ordering::SeqCst) < 5 {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(editor.download.as_ref().unwrap().running());
    let shapes = draw(&mut editor, vec![]);
    assert!(shapes.iter().any(
        |shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "1 of 60")
    ));
    click(&mut editor, "Cancel download");
    while editor.download.as_ref().unwrap().running() {
        assert!(Instant::now() < deadline);
        draw(&mut editor, vec![]);
        std::thread::yield_now();
    }
    assert!(
        editor
            .download
            .as_ref()
            .unwrap()
            .outcome()
            .unwrap()
            .is_err()
    );
    assert_eq!(releases.load(Ordering::SeqCst), 1);
}

#[test]
fn upload_actions_start_fake_workers_and_wait_for_release() {
    use line6_devices::family::workbench_hd::{
        PresetSlot as Slot,
        upload::{PROGRAM_WORDS, Transfer, fake::Wire},
        upload_worker::{Mode, UploadWorker},
    };
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::{Duration, Instant},
    };
    use variax_workbench::workbench_hd_upload::Kind;
    for (label, expected) in [
        ("Send to guitar", Kind::Edit),
        ("Write to slot", Kind::Store),
        ("Upload all", Kind::All),
    ] {
        let releases = Arc::new(AtomicUsize::new(0));
        let worker_releases = Arc::clone(&releases);
        let mut editor = WorkbenchHdTab::new(None, Drafts::default());
        editor.upload_factory = Some(Box::new(move |kind| {
            assert_eq!(kind, expected);
            let transfers = (0..if kind == Kind::All { 60 } else { 1 })
                .map(|index| match kind {
                    Kind::Edit => Transfer::edit(&[0; PROGRAM_WORDS]).unwrap(),
                    _ => Transfer::store(
                        &[0; PROGRAM_WORDS],
                        Slot::new(index / 5, index % 5).unwrap(),
                        0x0200_006a,
                    )
                    .unwrap(),
                })
                .collect::<Vec<_>>();
            let mut packets = Vec::new();
            for index in 0..transfers.len() {
                let ack = vec![(Duration::ZERO, vec![0xf0, 0, 1, 0x0c, 7, 5, 0x71, 0xf7])];
                packets.push(ack.clone());
                if kind != Kind::Edit {
                    packets.push(ack);
                    let mut checksum = vec![0; 35];
                    checksum[..20].copy_from_slice(&[
                        0xf0,
                        0,
                        1,
                        0x0c,
                        7,
                        5,
                        0x21,
                        index as u8,
                        9,
                        12,
                        12,
                        0,
                        0,
                        0,
                        11,
                        12,
                        12,
                        0,
                        0,
                        0,
                    ]);
                    checksum[34] = 0xf7;
                    packets.push(vec![(Duration::ZERO, checksum)]);
                }
            }
            let backup = (kind == Kind::All)
                .then(|| Box::new(|| Ok(())) as Box<dyn FnOnce() -> Result<(), String> + Send>);
            UploadWorker::start(
                match kind {
                    Kind::Edit => Mode::Edit,
                    Kind::Store => Mode::Store,
                    Kind::All => Mode::All,
                },
                transfers,
                Wire {
                    packets: Some(packets.into()),
                    ..Wire::default()
                },
                backup,
                move || {
                    worker_releases.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
        }));
        let ctx = egui::Context::default();
        let draw = |editor: &mut WorkbenchHdTab, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| layout::show(ui, editor, None));
                },
            )
            .shapes
        };
        let click = |editor: &mut WorkbenchHdTab, text: &str| {
            let shapes = draw(editor, vec![]);
            let pos = shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text_shape) if text_shape.galley.text() == text => {
                        let pos = text_shape.galley.rect.center() + text_shape.pos.to_vec2();
                        shape.clip_rect.contains(pos).then_some(pos)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {text}"));
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            draw(editor, vec![egui::Event::PointerMoved(pos), pointer(true)]);
            draw(editor, vec![pointer(false)]);
        };
        click(&mut editor, label);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            draw(&mut editor, vec![]);
            if let Some(upload) = &editor.upload
                && !upload.running()
            {
                assert!(upload.outcome().unwrap().is_ok());
                assert_eq!(
                    upload.completed(),
                    if expected == Kind::All { 60 } else { 1 }
                );
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(releases.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn download_gui_retains_checked_release_failure() {
    use std::time::{Duration, Instant};
    let (worker, _, _) = workbench_hd_download_fake::worker_after(None, true);
    let mut editor = WorkbenchHdTab::new(None, Drafts::default());
    editor.download = Some(variax_workbench::workbench_hd_download::Download::start(
        worker,
        Operation::begin(Endpoint::WorkbenchHd),
        WidgetInput::Other,
    ));
    let deadline = Instant::now() + Duration::from_secs(5);
    while editor.download.as_ref().unwrap().running() {
        assert!(Instant::now() < deadline);
        editor.download.as_mut().unwrap().poll();
        std::thread::yield_now();
    }
    assert!(matches!(
        editor.poll_close(),
        std::task::Poll::Ready(CloseRelease::Checked(Err(_)))
    ));
}

#[test]
fn device_info_renders_fake_verified_fields_and_exact_interface_art() {
    use variax_workbench::{workbench_hd_device_info::Interface, workbench_hd_model::Wb2ModelByte};
    let mut tab = FAMILY
        .open(
            &EditorDefaults {
                artwork: PathBuf::new(),
                preferences: None,
                startup_panel: None,
            },
            TabSource::New,
        )
        .unwrap();
    let tab = (&mut *tab as &mut dyn std::any::Any)
        .downcast_mut::<WorkbenchHdTab>()
        .unwrap();
    tab.device_info = Observation {
        product: Some("James Tyler Variax".into()),
        model: Some(Wb2ModelByte::from_byte(1)),
        firmware: Some("2.23".into()),
        interface: Some(Interface::PodHdPro),
    };
    tab.device_info_open = true;
    let ctx = egui::Context::default();
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1120.0, 760.0),
        )),
        ..Default::default()
    };
    let _ = ctx.run(input(), |ctx| tab.show_device_info(ctx, None));
    let output = ctx.run(input(), |ctx| tab.show_device_info(ctx, None));
    let strings: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    for expected in [
        "Device: James Tyler Variax (JTV-69)",
        "Version: 2.23",
        "Interface: POD HD Pro",
        "Unavailable",
    ] {
        assert!(
            strings.iter().any(|text| text == expected),
            "missing {expected}: {strings:?}"
        );
    }
}

#[test]
fn offline_strings_and_dialogs_render_without_a_guitar() {
    use super::dialogs::{self, ViewAction};
    let mut editor = WorkbenchHdTab {
        drafts: Drafts::default(),
        file: None,
        factory_names: Vec::new(),
        gesture: None,
        error: None,
        device_info: Observation::default(),
        device_info_open: false,
        rescan_requested: false,
        strings_visible: false,
        dialog: None,
        fake_pitch_fx: None,
        pitch_rects: Default::default(),
        fake_levels: None,
        fake_level_link: None,
        close_release: None,
        upload: None,
        upload_factory: None,
        download: None,
        download_factory: None,
        user_tuning_collection: None,
        fake_tuning_link: None,
        fake_tunings: None,
        tuning_rename: None,
        tuning_error: None,
        volume_rect: None,
        level_rects: Default::default(),
        tuning_rects: Default::default(),
    };
    let ctx = egui::Context::default();
    editor.device_info_open = true;
    dialogs::navigate(&mut editor, ViewAction::Strings, WidgetInput::Other);
    assert!(editor.strings_visible);
    assert!(editor.device_info_open);
    for (action, expected) in [
        (ViewAction::Levels, "String Levels"),
        (ViewAction::Tunings, "Alternate Tunings"),
    ] {
        dialogs::navigate(&mut editor, action, WidgetInput::Other);
        let draw = |editor: &mut WorkbenchHdTab| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1024.0, 768.0),
                    )),
                    ..Default::default()
                },
                |ctx| dialogs::show(ctx, editor),
            )
        };
        let _ = draw(&mut editor);
        let output = draw(&mut editor);
        assert!(output.shapes.iter().any(|shape| match &shape.shape {
            egui::Shape::Text(text) => text.galley.text().contains(expected),
            _ => false,
        }));
        dialogs::navigate(&mut editor, ViewAction::Close, WidgetInput::Other);
        assert!(editor.dialog.is_none());
        assert!(editor.device_info_open);
    }
}

#[test]
fn device_info_renders_fake_passive_interface_without_guitar_identity() {
    let mut tab = FAMILY
        .open(
            &EditorDefaults {
                artwork: PathBuf::new(),
                preferences: None,
                startup_panel: None,
            },
            TabSource::New,
        )
        .unwrap();
    let tab = (&mut *tab as &mut dyn std::any::Any)
        .downcast_mut::<WorkbenchHdTab>()
        .unwrap();
    tab.set_device_info(
        variax_workbench::workbench_hd_device_info::from_passive_usb([(0x0e41, 0x4159)]),
    );
    tab.device_info_open = true;
    let ctx = egui::Context::default();
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1120.0, 760.0),
        )),
        ..Default::default()
    };
    let _ = ctx.run(input(), |ctx| tab.show_device_info(ctx, None));
    let output = ctx.run(input(), |ctx| tab.show_device_info(ctx, None));
    let strings: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    for expected in [
        "Device: Unavailable",
        "Version: Unavailable",
        "Interface: POD HD500X",
    ] {
        assert!(
            strings.iter().any(|label| label == expected),
            "missing {expected}: {strings:?}"
        );
    }
}

#[test]
fn device_info_interface_art_loads_from_approved_assets() {
    use variax_workbench::workbench_hd_device_info::Interface;
    let ctx = egui::Context::default();
    for interface in [
        Interface::VariaxUsb,
        Interface::PodHd500,
        Interface::PodHd500x,
        Interface::PodHdProX,
        Interface::Helix,
        Interface::HelixLt,
        Interface::HelixRack,
    ] {
        let path = interface.artwork().unwrap();
        let art = variax_workbench::ui::assets::load(
            &ctx,
            &variax_workbench::ui::assets::workspace_root(),
            path,
        );
        assert!(!art.missing, "missing {path}");
    }
    assert!(Interface::PodHdPro.artwork().is_none());
}

#[test]
fn synthetic_level_dialog_drives_preview_cancel_store_and_checked_release() {
    use super::dialogs::{self, ViewAction};
    use line6_devices::family::workbench_hd::dialog_frames;
    use variax_workbench::workbench_hd_dialogs::FakeLevelLink;
    for (store, fail_release) in [(false, false), (true, false), (true, true)] {
        let mut reply = dialog_frames::set_levels([0x7fffff; 6]).unwrap();
        reply[6] = 0x57;
        let mut editor = WorkbenchHdTab {
            drafts: Drafts::default(),
            file: None,
            factory_names: Vec::new(),
            gesture: None,
            error: None,
            device_info: Observation::default(),
            device_info_open: false,
            rescan_requested: false,
            strings_visible: true,
            dialog: None,
            fake_pitch_fx: None,
            pitch_rects: Default::default(),
            fake_levels: None,
            fake_level_link: Some(FakeLevelLink::new(reply, None, fail_release)),
            close_release: None,
            upload: None,
            upload_factory: None,
            download: None,
            download_factory: None,
            user_tuning_collection: None,
            fake_tuning_link: None,
            fake_tunings: None,
            tuning_rename: None,
            tuning_error: None,
            volume_rect: None,
            level_rects: Default::default(),
            tuning_rects: Default::default(),
        };
        let ctx = egui::Context::default();
        let draw = |editor: &mut WorkbenchHdTab, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1024.0, 768.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| dialogs::show(ctx, editor),
            );
        };
        let click = |editor: &mut WorkbenchHdTab, pos| {
            let pointer = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            draw(editor, vec![egui::Event::PointerMoved(pos), pointer(true)]);
            draw(editor, vec![pointer(false)]);
        };
        dialogs::navigate(&mut editor, ViewAction::Levels, WidgetInput::Other);
        assert_eq!(
            editor.fake_levels.as_ref().unwrap().link().writes(),
            &[dialog_frames::read_levels()]
        );
        draw(&mut editor, vec![]);
        draw(&mut editor, vec![]);
        let slider = editor.level_rects["slider"].center();
        click(&mut editor, slider);
        assert_eq!(
            editor.fake_levels.as_ref().unwrap().link().writes().len(),
            2
        );
        let button = editor.level_rects[if store { "ok" } else { "cancel" }].center();
        click(&mut editor, button);
        let fake = editor.fake_levels.as_ref().unwrap();
        assert!(fake.link().release_attempted());
        assert_eq!(fake.link().released(), !fail_release);
        assert_eq!(fake.link().writes().len(), 3);
        assert_eq!(fake.link().writes()[2][6], if store { 0x56 } else { 0x54 });
        assert_eq!(editor.dialog.is_some(), fail_release);
        assert_eq!(fake.error().is_some(), fail_release);
    }
}

#[test]
fn synthetic_level_read_failure_releases_and_keeps_controls_unavailable() {
    use super::dialogs::{self, ViewAction};
    use variax_workbench::workbench_hd_dialogs::FakeLevelLink;
    let mut editor = WorkbenchHdTab {
        drafts: Drafts::default(),
        file: None,
        factory_names: Vec::new(),
        gesture: None,
        error: None,
        device_info: Observation::default(),
        device_info_open: false,
        rescan_requested: false,
        strings_visible: true,
        dialog: None,
        fake_pitch_fx: None,
        pitch_rects: Default::default(),
        fake_levels: None,
        fake_level_link: Some(FakeLevelLink::new(vec![], None, true)),
        close_release: None,
        upload: None,
        upload_factory: None,
        download: None,
        download_factory: None,
        user_tuning_collection: None,
        fake_tuning_link: None,
        fake_tunings: None,
        tuning_rename: None,
        tuning_error: None,
        volume_rect: None,
        level_rects: Default::default(),
        tuning_rects: Default::default(),
    };
    dialogs::navigate(&mut editor, ViewAction::Levels, WidgetInput::Other);
    let fake = editor.fake_levels.as_ref().unwrap();
    assert!(fake.link().release_attempted());
    assert!(!fake.link().released());
    assert_eq!(fake.link().writes().len(), 1);
    assert!(fake.values().is_none());
    assert!(fake.error().unwrap().contains("synthetic release failed"));
    let ctx = egui::Context::default();
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        dialogs::show(ctx, &mut editor)
    });
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        dialogs::show(ctx, &mut editor)
    });
    assert!(editor.dialog.is_some());
    assert_eq!(
        editor.fake_levels.as_ref().unwrap().link().writes().len(),
        1
    );
}

#[test]
fn closing_editor_restores_and_reports_fake_release() {
    use super::dialogs::{self, ViewAction};
    use line6_devices::family::workbench_hd::dialog_frames;
    use variax_workbench::workbench_hd_dialogs::{FakeLevelLink, LevelAction};
    for fail_release in [false, true] {
        let mut reply = dialog_frames::set_levels([0x7fffff; 6]).unwrap();
        reply[6] = 0x57;
        let mut editor = WorkbenchHdTab {
            drafts: Drafts::default(),
            file: None,
            factory_names: Vec::new(),
            gesture: None,
            error: None,
            device_info: Observation::default(),
            device_info_open: false,
            rescan_requested: false,
            strings_visible: true,
            dialog: None,
            fake_pitch_fx: None,
            pitch_rects: Default::default(),
            fake_levels: None,
            fake_level_link: Some(FakeLevelLink::new(reply, None, fail_release)),
            close_release: None,
            upload: None,
            upload_factory: None,
            download: None,
            download_factory: None,
            user_tuning_collection: None,
            fake_tuning_link: None,
            fake_tunings: None,
            tuning_rename: None,
            tuning_error: None,
            volume_rect: None,
            level_rects: Default::default(),
            tuning_rects: Default::default(),
        };
        dialogs::navigate(&mut editor, ViewAction::Levels, WidgetInput::Other);
        editor
            .fake_levels
            .as_mut()
            .unwrap()
            .apply(
                LevelAction::Set {
                    string: 0,
                    db: -6.0,
                },
                WidgetInput::Other,
                &Operation::begin(Endpoint::WorkbenchHd),
            )
            .unwrap();
        editor.begin_close();
        let std::task::Poll::Ready(CloseRelease::Checked(result)) = editor.poll_close() else {
            panic!("expected checked fake release");
        };
        assert_eq!(result.is_err(), fail_release);
        let link = editor.fake_levels.as_ref().unwrap().link();
        assert!(link.release_attempted());
        assert_eq!(link.released(), !fail_release);
        assert_eq!(link.writes().len(), 3);
        assert_eq!(link.writes()[2][6], 0x54);
    }
}

#[test]
fn synthetic_tuning_dialog_multiselect_copy_rename_delete_and_close() {
    use super::dialogs::{self, ViewAction};
    use line6_devices::family::workbench_hd::dialog_frames;
    use variax_workbench::workbench_hd_tuning::FakeTuningLink;
    let mut tab = FAMILY
        .open(
            &EditorDefaults {
                artwork: PathBuf::new(),
                preferences: None,
                startup_panel: None,
            },
            TabSource::New,
        )
        .unwrap();
    let editor = (&mut *tab as &mut dyn std::any::Any)
        .downcast_mut::<WorkbenchHdTab>()
        .unwrap();
    let shared = std::sync::Arc::new(std::sync::Mutex::new(
        variax_workbench::workbench_hd_tuning::UserTuningCollection::default(),
    ));
    editor.set_user_tuning_collection(shared.clone());
    let mut other_tab = FAMILY
        .open(
            &EditorDefaults {
                artwork: PathBuf::new(),
                preferences: None,
                startup_panel: None,
            },
            TabSource::New,
        )
        .unwrap();
    let other = (&mut *other_tab as &mut dyn std::any::Any)
        .downcast_mut::<WorkbenchHdTab>()
        .unwrap();
    other.set_user_tuning_collection(shared.clone());
    dialogs::navigate(other, ViewAction::Tunings, WidgetInput::Other);
    let replies = [b"Drop D".as_slice(), b"Open G"]
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let mut bytes = dialog_frames::write_tuning(index as u8, [0; 6], name).unwrap();
            bytes[6] = 0x1b;
            Some(bytes)
        })
        .collect();
    editor.fake_tuning_link = Some((FakeTuningLink::new(replies, None, false), vec![]));
    dialogs::navigate(editor, ViewAction::Tunings, WidgetInput::Other);
    assert_eq!(
        editor.fake_tunings.as_ref().unwrap().link().writes().len(),
        2
    );
    let ctx = egui::Context::default();
    let draw = |editor: &mut WorkbenchHdTab, events, modifiers| {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1024.0, 768.0),
                )),
                events,
                modifiers,
                ..Default::default()
            },
            |ctx| dialogs::show(ctx, editor),
        );
    };
    let click = |editor: &mut WorkbenchHdTab, key: &str, ctrl: bool| {
        let pos = editor
            .tuning_rects
            .get(key)
            .unwrap_or_else(|| panic!("missing tuning widget {key}"))
            .center();
        let modifiers = egui::Modifiers {
            ctrl,
            ..Default::default()
        };
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        draw(
            editor,
            vec![egui::Event::PointerMoved(pos), pointer(true)],
            modifiers,
        );
        draw(editor, vec![pointer(false)], modifiers);
        draw(editor, vec![], egui::Modifiers::default());
    };
    draw(editor, vec![], egui::Modifiers::default());
    draw(editor, vec![], egui::Modifiers::default());
    click(editor, "guitar0", false);
    click(editor, "guitar1", true);
    click(editor, "copy", false);
    assert_eq!(
        editor.fake_tunings.as_ref().unwrap().lists().user().len(),
        2
    );
    click(editor, "user0", false);
    click(editor, "rename", false);
    assert!(editor.tuning_rename.is_some());
    editor.tuning_rename = Some("Custom".into());
    draw(editor, vec![], egui::Modifiers::default());
    click(editor, "save", false);
    assert_eq!(
        editor.fake_tunings.as_ref().unwrap().lists().user()[0].name,
        b"Custom"
    );
    draw(other, vec![], egui::Modifiers::default());
    assert_eq!(
        other.fake_tunings.as_ref().unwrap().lists().user()[0].name,
        b"Custom"
    );
    draw(editor, vec![], egui::Modifiers::default());
    click(editor, "user1", true);
    click(editor, "delete", false);
    assert!(
        editor
            .fake_tunings
            .as_ref()
            .unwrap()
            .lists()
            .user()
            .is_empty()
    );
    click(editor, "close", false);
    let session = editor.fake_tunings.as_ref().unwrap();
    assert!(session.link().released());
    assert_eq!(session.link().writes().len(), 2);
    assert!(session.link().writes().iter().all(|frame| frame[6] == 0x1b));
    assert!(editor.dialog.is_none());
}

#[test]
fn closing_editor_reports_synthetic_tuning_release_failure() {
    use super::dialogs::{self, ViewAction};
    use line6_devices::family::workbench_hd::dialog_frames;
    use variax_workbench::workbench_hd_tuning::FakeTuningLink;
    let mut tab = FAMILY
        .open(
            &EditorDefaults {
                artwork: PathBuf::new(),
                preferences: None,
                startup_panel: None,
            },
            TabSource::New,
        )
        .unwrap();
    let editor = (&mut *tab as &mut dyn std::any::Any)
        .downcast_mut::<WorkbenchHdTab>()
        .unwrap();
    let mut reply = dialog_frames::write_tuning(0, [0; 6], b"A").unwrap();
    reply[6] = 0x1b;
    editor.fake_tuning_link = Some((FakeTuningLink::new(vec![Some(reply)], None, true), vec![]));
    dialogs::navigate(editor, ViewAction::Tunings, WidgetInput::Other);
    editor.begin_close();
    let std::task::Poll::Ready(CloseRelease::Checked(result)) = editor.poll_close() else {
        panic!("expected checked fake release");
    };
    assert!(
        result
            .unwrap_err()
            .contains("synthetic tuning release failed")
    );
    let link = editor.fake_tunings.as_ref().unwrap().link();
    assert!(link.release_attempted());
    assert!(!link.released());
    assert_eq!(link.writes().len(), 1);
}

#[test]
fn librarian_row_uses_the_verified_guitar_before_painting_selection() {
    use line6_devices::{
        family::workbench_hd::Guitar,
        session::{Link, Quiet, RouteClass, Session},
    };
    use std::time::Duration;
    use workbench_hd_link::{Fake, FakePolicy, IDENTITY, MODEL, SETUP, Step};

    let (_, bank, _) = synthetic_files(0.0);
    let mut editor = WorkbenchHdTab {
        drafts: Drafts::parse(&bank).unwrap(),
        file: None,
        factory_names: Vec::new(),
        gesture: None,
        error: None,
        device_info: Observation::default(),
        device_info_open: false,
        rescan_requested: false,
        strings_visible: false,
        dialog: None,
        fake_pitch_fx: None,
        pitch_rects: Default::default(),
        fake_levels: None,
        fake_level_link: None,
        close_release: None,
        upload: None,
        upload_factory: None,
        download: None,
        download_factory: None,
        user_tuning_collection: None,
        fake_tuning_link: None,
        fake_tunings: None,
        tuning_rename: None,
        tuning_error: None,
        volume_rect: None,
        level_rects: Default::default(),
        tuning_rects: Default::default(),
    };
    let mut fake = Fake::new(RouteClass::HelixVdi);
    fake.fail_program = Some(2);
    let steps = fake.steps.clone();
    let mut log = Quiet;
    let mut session = Session::new(&mut fake as &mut dyn Link, &FakePolicy, &mut log);
    let mut guitar = Guitar::identify(&mut session).unwrap();
    let ctx = egui::Context::default();
    let draw = |editor: &mut WorkbenchHdTab, guitar: &mut VerifiedGuitar<'_, '_, '_>, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1024.0, 680.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .show(ctx, |ui| layout::show(ui, editor, Some(guitar)));
            },
        )
        .shapes
    };
    let first = PresetSlot::new(0, 0).unwrap();
    let second = PresetSlot::new(0, 1).unwrap();
    for (row, prior) in [("2  Fixture 2", first), ("3  Fixture 3", second)] {
        let pos = draw(&mut editor, &mut guitar, vec![])
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == row => {
                    let pos = text.galley.rect.center() + text.pos.to_vec2();
                    shape.clip_rect.contains(pos).then_some(pos)
                }
                _ => None,
            })
            .expect("visible Workbench HD row");
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        draw(
            &mut editor,
            &mut guitar,
            vec![egui::Event::PointerMoved(pos), pointer(true)],
        );
        assert_eq!(editor.drafts.selected(), Some(prior));
        draw(&mut editor, &mut guitar, vec![pointer(false)]);
        assert_eq!(editor.drafts.selected(), Some(second));
    }
    assert!(editor.drafts.is_selected(second));
    assert_eq!(editor.status().1, Some("Synthetic program send failed."));
    assert_eq!(
        *steps.borrow(),
        [
            Step::Write(IDENTITY.to_vec()),
            Step::Write(SETUP.to_vec()),
            Step::Write(MODEL.to_vec()),
            Step::Write(vec![0xcf, 1]),
            Step::Pause(Duration::from_millis(500)),
            Step::Write(vec![0xcf, 2]),
        ]
    );
}

pub(in crate::editor) const EMPTY_PRESET: &[u8] =
    b"FORM\0\0\0\x24WB2PPINF\0\0\0\x0c\0\0\0\x03\0\0\0\0\0\0\0\0LIST\0\0\0\x04PRST";

pub(in crate::editor) fn editable_preset(name: &str) -> Vec<u8> {
    preset_with_parameters(name, &[(9, 0.0), (10, 0.5)])
}

fn preset_with_parameters(name: &str, parameters: &[(u32, f32)]) -> Vec<u8> {
    fn chunk(bytes: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
        bytes.extend_from_slice(id);
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload);
        if !payload.len().is_multiple_of(2) {
            bytes.push(0);
        }
    }

    let mut body = EMPTY_PRESET[8..32].to_vec();
    let mut prst = b"PRST".to_vec();
    let mut group = b"BODY".to_vec();
    for &(index, value) in parameters {
        let record: Vec<_> = [index, 1, value.to_bits()]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect();
        chunk(&mut group, b"PARM", &record);
    }
    chunk(&mut prst, b"LIST", &group);
    chunk(&mut body, b"LIST", &prst);
    let mut meta = b"META".to_vec();
    let mut name = name.as_bytes().to_vec();
    name.push(0);
    chunk(&mut meta, b"INAM", &name);
    chunk(&mut body, b"LIST", &meta);
    let mut bytes = Vec::new();
    chunk(&mut bytes, b"FORM", &body);
    bytes
}

#[test]
fn claims_require_the_wb2_form_type() {
    assert_eq!(FAMILY.info().extensions, ["whd", "bnk", "bun"]);
    for bytes in [
        b"FORM\0\0\0\x04WB2P",
        b"FORM\0\0\0\x04WB2K",
        b"FORM\0\0\0\x04WB2B",
    ] {
        assert!(FAMILY.claims(bytes));
    }
    for bytes in [
        &b"H5EP"[..],
        b"FORM\0\0\0\x04H5EP",
        b"LIST\0\0\0\x04WB2P",
        b"FORM\0\0\0\x04WB2",
        b"FORM\0\0\0\x04WB2A",
    ] {
        assert!(!FAMILY.claims(bytes));
    }
}

fn synthetic_files(first_volume: f32) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let presets: Vec<_> = (1..=BANKS_PER_BUNDLE * PRESETS_PER_BANK)
        .map(|index| {
            let name = format!("Fixture {index}");
            if index == 1 {
                preset_with_parameters(&name, &[(9, first_volume), (10, 0.5)])
            } else {
                editable_preset(&name)
            }
        })
        .collect();
    let head = [0; 12];
    let banks = std::array::from_fn(|bank| {
        let records = std::array::from_fn(|slot| {
            Wb2PresetRecord::parse(&presets[bank * PRESETS_PER_BANK + slot]).unwrap()
        });
        Wb2Bank::new(&head, records).unwrap()
    });
    let bank = banks[0].to_bytes().unwrap();
    let bundle = Wb2Bundle::new(&head, banks).unwrap().to_bytes().unwrap();
    (presets[0].clone(), bank, bundle)
}

#[test]
fn synthetic_preset_bank_and_bundle_open_with_names_in_file_order() {
    let (preset, bank, bundle) = synthetic_files(0.0);
    let mut tabs = Tabs::default();
    let defaults = EditorDefaults {
        artwork: PathBuf::new(),
        preferences: None,
        startup_panel: None,
    };
    for (bytes, count) in [(preset, 1), (bank, 5), (bundle, 60)] {
        let tab = tabs
            .open(
                &FAMILY,
                &defaults,
                TabSource::File("fixture.unknown".into(), bytes),
            )
            .unwrap();
        let editor = &*tabs.entries[tabs.index(tab).unwrap()].editor;
        let preview = workbench_tab(editor);
        let expected: Vec<_> = (1..=count)
            .map(|index| format!("Fixture {index}"))
            .collect();
        assert_eq!(preview.file.as_ref().unwrap().names(), expected);
        let names: Vec<_> = (0..count)
            .map(|index| {
                let address =
                    PresetSlot::new(index / PRESETS_PER_BANK, index % PRESETS_PER_BANK).unwrap();
                preview.drafts.entry(address).unwrap().0
            })
            .collect();
        assert_eq!(names, expected);
        assert!(!editor.dirty());
        assert!(editor.can_save());
    }
}

#[test]
fn new_tab_previews_factory_bundle_and_explicit_open_keeps_it_editable() {
    let (_, _, bundle) = synthetic_files(0.0);
    let root = tempfile::tempdir().unwrap();
    let factory = variax_workbench::workbench_hd_factory::path(root.path());
    fs::create_dir(factory.parent().unwrap()).unwrap();
    fs::write(&factory, &bundle).unwrap();
    let options = parse_options(
        [
            "--data-dir".into(),
            root.path().display().to_string(),
            factory.display().to_string(),
        ],
        root.path(),
    )
    .unwrap();
    let mut app = Workbench::from_options(&egui::Context::default(), options);
    app.new_tab(&FAMILY);
    let [opened, new] = app.tabs.entries.as_mut_slice() else {
        panic!("expected both the opened bundle and the new tab");
    };

    let preview = workbench_tab(new.editor.as_ref());
    assert!(new.file.is_none());
    assert!(preview.source_path().is_none());
    assert!(preview.drafts.active().is_none());
    assert!(!preview.can_save());
    assert!(!preview.dirty());
    assert!(!preview.history_available(HistoryAction::Undo));
    assert_eq!(preview.status().0, "Read-only Workbench HD factory preview");
    for bank in 0..BANKS_PER_BUNDLE {
        for slot in 0..PRESETS_PER_BANK {
            let name = format!("Fixture {}", bank * PRESETS_PER_BANK + slot + 1);
            assert_eq!(preview.factory_name(bank, slot), Some(name.as_str()));
        }
    }

    let editor = (opened.editor.as_mut() as &mut dyn std::any::Any)
        .downcast_mut::<WorkbenchHdTab>()
        .unwrap();
    assert_eq!(opened.file.as_deref(), Some(factory.as_path()));
    assert_eq!(editor.file_kind(), Some(FileKind::Bundle));
    assert!(editor.can_save());
    assert!(editor.factory_names.is_empty());
    editor.apply(
        Action::SetParameter {
            key: ParameterKey::new("BODY", 9).unwrap(),
            value: ParameterValue::Float(-5.0),
        },
        WidgetInput::Other,
        &Operation::begin(Endpoint::WorkbenchHd),
    );
    assert!(editor.dirty());
    assert!(editor.history_available(HistoryAction::Undo));
    assert_eq!(
        editor.finish_save_as(factory.clone(), false),
        Disposition::Failed
    );
    assert!(editor.dirty());
    let copy = root.path().join("edited.bun");
    assert_eq!(
        editor.finish_save_as(copy.clone(), false),
        Disposition::Applied
    );
    assert!(!editor.dirty());
    assert_eq!(fs::read(copy).unwrap(), synthetic_files(-5.0).2);
    assert_eq!(fs::read(factory).unwrap(), bundle);
}

fn workbench_tab(editor: &dyn FamilyTab) -> &WorkbenchHdTab {
    (editor as &dyn std::any::Any).downcast_ref().unwrap()
}

pub(in crate::editor) fn volume(editor: &dyn FamilyTab) -> f32 {
    let key = ParameterKey::new("BODY", 9).unwrap();
    let Some(ParameterValue::Float(value)) =
        workbench_tab(editor).drafts.active().unwrap().value(key)
    else {
        panic!("missing fixture volume");
    };
    value
}

pub(in crate::editor) fn volume_rect(editor: &dyn FamilyTab) -> egui::Rect {
    workbench_tab(editor).volume_rect.unwrap()
}

#[test]
fn save_notification_tracks_the_published_state_and_keeps_original_and_history() {
    let mut drafts = Drafts::parse(&editable_preset("Fixture")).unwrap();
    let key = ParameterKey::new("BODY", 9).unwrap();
    let trace = Operation::begin(Endpoint::WorkbenchHd);
    let apply = |drafts: &mut Drafts, action| {
        drafts
            .active_mut()
            .unwrap()
            .apply(action, WidgetInput::Other, &trace)
            .unwrap()
    };
    let edit = |value| Action::SetParameter {
        key,
        value: ParameterValue::Float(value),
    };
    apply(&mut drafts, edit(-5.0));
    apply(&mut drafts, edit(-10.0));
    apply(&mut drafts, Action::History(HistoryAction::Undo));
    let patches: Vec<_> = drafts.parameter_edits().collect();
    assert_eq!(patches.len(), 1);
    assert_eq!((patches[0].0, patches[0].1), (0, 0));
    assert_eq!(patches[0].2.len(), 2);
    assert_eq!(patches[0].2[0].value_bits, (-5.0_f32).to_bits());
    drafts.mark_saved();
    assert!(drafts.parameter_edits().next().is_none());
    apply(&mut drafts, Action::History(HistoryAction::Redo));
    assert_eq!(
        drafts.parameter_edits().next().unwrap().2[0].value_bits,
        (-10.0_f32).to_bits()
    );
    apply(
        &mut drafts,
        Action::History(HistoryAction::RevertToOriginal),
    );
    assert_eq!(
        drafts.parameter_edits().next().unwrap().2[0].value_bits,
        0.0_f32.to_bits()
    );
    apply(&mut drafts, Action::History(HistoryAction::Undo));
    assert_eq!(
        drafts.active().unwrap().value(key),
        Some(ParameterValue::Float(-10.0))
    );
}

#[test]
fn librarian_buttons_copy_a_retained_draft_and_paint_the_shared_status() {
    let presets = [
        editable_preset("Source"),
        editable_preset("Destination"),
        preset_with_parameters("Other", &[]),
    ];
    let bank = Wb2Bank::new(
        &[0; 12],
        std::array::from_fn(|index| Wb2PresetRecord::parse(&presets[index.min(2)]).unwrap()),
    )
    .unwrap()
    .to_bytes()
    .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let original = temp.path().join("original.bnk");
    std::fs::write(&original, &bank).unwrap();
    let mut editor = WorkbenchHdTab {
        drafts: Drafts::parse(&bank).unwrap(),
        file: Some(Document::parse(original.clone(), bank.clone(), None).unwrap()),
        factory_names: Vec::new(),
        gesture: None,
        error: None,
        device_info: Observation::default(),
        device_info_open: false,
        rescan_requested: false,
        strings_visible: false,
        dialog: None,
        fake_pitch_fx: None,
        pitch_rects: Default::default(),
        fake_levels: None,
        fake_level_link: None,
        close_release: None,
        upload: None,
        upload_factory: None,
        download: None,
        download_factory: None,
        user_tuning_collection: None,
        fake_tuning_link: None,
        fake_tunings: None,
        tuning_rename: None,
        tuning_error: None,
        volume_rect: None,
        level_rects: Default::default(),
        tuning_rects: Default::default(),
    };
    let ctx = egui::Context::default();
    let draw = |editor: &mut WorkbenchHdTab, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1024.0, 680.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| layout::show(ui, editor, None));
            },
        )
        .shapes
    };
    fn label(shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<egui::Pos2> {
        shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(placed) if placed.galley.text() == text => {
                let pos = placed.galley.rect.center() + placed.pos.to_vec2();
                shape.clip_rect.contains(pos).then_some(pos)
            }
            _ => None,
        })
    }
    let click = |editor: &mut WorkbenchHdTab, text| {
        let pos = label(&draw(editor, vec![]), text).unwrap_or_else(|| panic!("missing {text}"));
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        draw(editor, vec![egui::Event::PointerMoved(pos), pointer(true)]);
        draw(editor, vec![pointer(false)]);
    };
    let assert_status = |editor: &mut WorkbenchHdTab, modified: bool, unsaved: bool| {
        let shapes = draw(editor, vec![]);
        assert_eq!(label(&shapes, "Modified from original").is_some(), modified);
        assert_eq!(label(&shapes, "Unsaved").is_some(), unsaved);
        assert!(label(&shapes, "Modified · not stored on device").is_none());
    };

    assert_status(&mut editor, false, false);
    click(&mut editor, "Select All");
    for slot in 0..PRESETS_PER_BANK {
        assert!(editor.drafts.is_selected(PresetSlot::new(0, slot).unwrap()));
    }
    click(&mut editor, "1  Source");
    assert!(!editor.drafts.is_selected(PresetSlot::new(0, 1).unwrap()));
    click(&mut editor, "Copy");
    click(&mut editor, "2  Destination");
    click(&mut editor, "Paste");
    let destination = PresetSlot::new(0, 1).unwrap();
    assert_eq!(editor.drafts.selected(), Some(destination));
    assert_eq!(editor.drafts.entry(destination), Some(("Source", true)));
    assert_status(&mut editor, true, true);
    click(&mut editor, "Undo");
    assert_eq!(
        editor.drafts.entry(destination),
        Some(("Destination", false))
    );
    assert_status(&mut editor, false, false);
    click(&mut editor, "Redo");
    assert_eq!(editor.drafts.entry(destination), Some(("Source", true)));

    let saved = temp.path().join("saved.bnk");
    assert_eq!(editor.finish_save_as(saved, false), Disposition::Applied);
    assert!(!editor.dirty());
    assert_eq!(editor.file.as_ref().unwrap().names()[1], "Source");
    assert_eq!(std::fs::read(original).unwrap(), bank);
    assert!(editor.drafts.is_modified(destination));
    assert_status(&mut editor, true, false);
    click(&mut editor, "Undo");
    assert_eq!(
        editor.drafts.entry(destination),
        Some(("Destination", true))
    );
    assert!(!editor.drafts.is_modified(destination));
    assert_status(&mut editor, false, true);
    click(&mut editor, "Redo");
    assert_eq!(editor.drafts.entry(destination), Some(("Source", false)));
    assert_status(&mut editor, true, false);
}

#[test]
fn synthetic_pitch_fx_gui_octave_and_lock_use_shared_actions() {
    use variax_workbench::workbench_hd_pitch_fx::{PitchFx, SyntheticSend, pitch_display};
    let mut tab = FAMILY
        .open(
            &EditorDefaults {
                artwork: PathBuf::new(),
                preferences: None,
                startup_panel: None,
            },
            TabSource::New,
        )
        .unwrap();
    let editor = (&mut *tab as &mut dyn std::any::Any)
        .downcast_mut::<WorkbenchHdTab>()
        .unwrap();
    editor.fake_pitch_fx = Some(PitchFx::new([-0.2; 6], [0.5; 6]).unwrap());
    let ctx = egui::Context::default();
    let draw = |editor: &mut WorkbenchHdTab, events| {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1024.0, 768.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| super::dialogs::strings(ui, editor));
            },
        );
    };
    let click = |editor: &mut WorkbenchHdTab, key: &str| {
        let pos = editor.pitch_rects[key].center();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        draw(editor, vec![egui::Event::PointerMoved(pos), button(true)]);
        draw(editor, vec![button(false)]);
        draw(editor, vec![]);
    };
    draw(editor, vec![]);
    draw(editor, vec![]);
    click(editor, "octave0");
    click(editor, "Cents Lock");
    let model = editor.fake_pitch_fx.as_ref().unwrap();
    assert_eq!(pitch_display(model.pitch()[0]).cents, -20);
    assert!(pitch_display(model.pitch()[0]).octave);
    assert!(model.cents_lock());
    assert!(matches!(model.sends(), [SyntheticSend::Pitch { .. }]));
}
