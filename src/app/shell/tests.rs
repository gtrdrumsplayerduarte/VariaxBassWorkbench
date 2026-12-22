use super::podxt_panel::tests::sample_pod_tone;
use super::tests::{click_prompt, prompt_frame};
use super::*;

use super::workbench_hd_panel::tests::EMPTY_PRESET;

const GUITAR: &[u8] = include_bytes!("../../../tests/fixtures/editor-preset.vwm");
const HD: &[u8] = include_bytes!("../../../tests/fixtures/type12-source.h5ep");

#[test]
fn offline_pod_tab_uses_its_tone_or_file_name_instead_of_the_device_name() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let family = registry::FAMILIES
        .iter()
        .copied()
        .find(|family| family.info().id == "podxt")
        .unwrap();
    app.new_tab(family);
    let id = app.tabs.active.unwrap();
    app.with_tab(id, |entry, _| {
        let editor = (entry.editor.as_mut() as &mut dyn std::any::Any)
            .downcast_mut::<PodxtEditor>()
            .unwrap();
        let index = editor.pod_library.import_bytes(sample_pod_tone()).unwrap();
        editor.pod_selected = Some(index);
        let name = editor.pod_library.tone(index).unwrap().name().to_owned();
        assert_eq!(entry.title(), format!("Offline · {name}"));
        assert!(!entry.title().contains("PODxt Live"));
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Named Tone.l6t");
    fs::write(&path, sample_pod_tone()).unwrap();
    app.dialogs = Box::new(FakeDialogs {
        open: [Some(path)].into(),
        ..Default::default()
    });
    app.request_open_file(&ctx);
    app.poll_picker(&ctx);
    assert!(app.shell_error.is_none());
    let entry = &app.tabs.entries[app.tabs.index(app.tabs.active.unwrap()).unwrap()];
    assert_eq!(entry.title(), "Offline · Named Tone.l6t");
}

fn empty_shell(ctx: &egui::Context) -> Workbench {
    let mut app = Workbench::new(
        ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    app
}

fn guitar_editor(app: &mut Workbench, id: TabId, name: &str) {
    app.with_tab(id, |entry, _| {
        let editor = entry.editor.as_mut() as &mut dyn std::any::Any;
        editor
            .downcast_mut::<VariaxEditor>()
            .unwrap()
            .change(|preset| preset.rename(name));
    });
}

#[test]
fn default_startup_renders_an_empty_shell_with_offline_entry_points() {
    fn text(shape: &egui::Shape, labels: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(shape) => labels.push(shape.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| text(shape, labels)),
            _ => {}
        }
    }

    let ctx = egui::Context::default();
    let directory = tempfile::tempdir().unwrap();
    let options = parse_options(
        [
            "--data-dir".to_owned(),
            directory.path().display().to_string(),
        ],
        directory.path(),
    )
    .unwrap();
    let mut app = Workbench::from_options(&ctx, options);
    app.theme_polled = Instant::now();
    let first = ctx.run(egui::RawInput::default(), |ctx| app.render(ctx));
    let mut first_labels = Vec::new();
    for shape in &first.shapes {
        text(&shape.shape, &mut first_labels);
    }
    assert!(
        first_labels
            .iter()
            .any(|label| label == "Device connections")
    );
    assert!(!first_labels.iter().any(|label| label == "Home"));
    assert!(!first_labels.iter().any(|label| label == "Open file…"));
    app.startup_connection = false;
    app.connections.dismiss();
    let output = ctx.run(egui::RawInput::default(), |ctx| app.render(ctx));
    let mut labels = Vec::new();
    output
        .shapes
        .iter()
        .for_each(|shape| text(&shape.shape, &mut labels));
    for required in [
        "Open file…",
        "Detect devices",
        "Tools",
        "Help",
        "Home",
        "Supported devices",
        "No file open",
        "No device",
    ] {
        assert!(
            labels.iter().any(|label| label == required),
            "missing {required}"
        );
    }
    assert!(labels.iter().all(|label| label != "Milestone & Help"));
    assert!(
        labels
            .iter()
            .all(|label| !label.starts_with("New offline tab · "))
    );
    assert!(labels.iter().all(|label| !label.starts_with("build ")));
    assert!(
        labels
            .iter()
            .any(|label| label == &format!("Build {}", crate::BUILD_NUMBER)),
        "missing build number"
    );
    for family in registry::FAMILIES {
        let name = super::shell::home_families()
            .into_iter()
            .find(|card| card.id == family.info().id)
            .unwrap()
            .name;
        assert!(labels.iter().any(|label| label == name));
    }
    assert!(app.tabs.active.is_none());
    assert!(app.tabs.entries.is_empty());
}

#[test]
fn app_open_routes_files_by_content_and_ignores_misleading_suffixes() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let directory = tempfile::tempdir().unwrap();
    for (name, bytes, family) in [
        ("guitar.5xe", GUITAR.to_vec(), "variax"),
        ("pod.vwm", sample_pod_tone(), "podxt"),
        ("hd.vwb", EMPTY_PRESET.to_vec(), "workbench-hd"),
    ] {
        let path = directory.path().join(name);
        fs::write(&path, bytes).unwrap();
        app.dialogs = Box::new(FakeDialogs {
            open: [Some(path)].into(),
            ..Default::default()
        });
        app.request_open_file(&ctx);
        app.poll_picker(&ctx);
        assert!(app.shell_error.is_none());
        let active = app.tabs.active.unwrap();
        let index = app.tabs.index(active).unwrap();
        assert_eq!(app.tabs.entries[index].family.info().id, family);
        assert!(app.tabs.entries[index].title().ends_with(name));
        assert!(!app.tabs.entries[index].editor.dirty());
    }
    let previous = app.tabs.active;
    let bad = directory.path().join("hd500x.whd");
    fs::write(&bad, HD).unwrap();
    app.dialogs = Box::new(FakeDialogs {
        open: [Some(bad)].into(),
        ..Default::default()
    });
    app.request_open_file(&ctx);
    app.poll_picker(&ctx);
    assert!(app.shell_error.is_some());
    assert_eq!(app.tabs.active, previous);
    assert_eq!(app.tabs.entries.len(), 3);
}

#[test]
fn pending_picker_keeps_rendering_and_routes_an_editor_result_to_its_origin() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    app.new_tab(registry::LEGACY_STARTUP);
    let origin = app.tabs.active.unwrap();
    let result = std::rc::Rc::new(std::cell::Cell::new(false));
    let finish = result.clone();
    app.dialogs = Box::new(FakeDialogs {
        next_picker: Some(Box::pin(std::future::poll_fn(move |_| {
            if finish.get() {
                std::task::Poll::Ready(Some(PathBuf::from("selected.vwm")))
            } else {
                std::task::Poll::Pending
            }
        }))),
        ..Default::default()
    });
    let routed = std::rc::Rc::new(std::cell::Cell::new(false));
    let completed = routed.clone();
    app.with_tab(origin, |_, services| {
        assert!(services.request_picker_with_discard::<VariaxEditor>(
            &ctx,
            PickRequest::SaveWorkbenchFile {
                name: "suggested.vwm".into(),
                extension: "vwm".into()
            },
            move |editor, path, _| {
                assert_eq!(path, Some(PathBuf::from("selected.vwm")));
                editor.change(|preset| preset.rename("Picker result"));
                completed.set(true);
            },
            || panic!("the originating editor is still available")
        ));
    });
    app.new_tab(registry::LEGACY_STARTUP);
    let other = app.tabs.active;
    app.request_open_file(&ctx); // No fake result was supplied for a second picker.
    let before = app.frame_count;
    for _ in 0..3 {
        let _ = ctx.run(egui::RawInput::default(), |ctx| app.render(ctx));
    }
    assert!(app.frame_count >= before + 3);
    assert!(app.picker.is_open());
    assert!(!routed.get());

    result.set(true);
    let _ = ctx.run(egui::RawInput::default(), |ctx| app.render(ctx));
    assert!(!app.picker.is_open());
    assert!(routed.get());
    assert_eq!(app.tabs.active, other);
    assert!(
        app.tabs.entries[app.tabs.index(origin).unwrap()]
            .editor
            .dirty()
    );
    assert!(
        !app.tabs.entries[app.tabs.index(other.unwrap()).unwrap()]
            .editor
            .dirty()
    );
}

#[test]
fn cli_startup_routes_wb2_files_and_keeps_the_explicit_variax_view_option() {
    let ctx = egui::Context::default();
    let directory = tempfile::tempdir().unwrap();
    let hd = directory.path().join("direct.whd");
    fs::write(&hd, EMPTY_PRESET).unwrap();
    let data_root = directory.path().display().to_string();
    let options = parse_options(
        [
            hd.display().to_string(),
            "--data-dir".into(),
            data_root.clone(),
        ],
        directory.path(),
    )
    .unwrap();
    let app = Workbench::from_options(&ctx, options);
    assert_eq!(app.tabs.entries.len(), 1);
    assert_eq!(app.tabs.entries[0].family.info().id, "workbench-hd");

    let options = parse_options(
        [
            "--tab".into(),
            "controls".into(),
            "--data-dir".into(),
            data_root,
        ],
        directory.path(),
    )
    .unwrap();
    let app = Workbench::from_options(&ctx, options);
    assert_eq!(app.tabs.entries.len(), 1);
    assert_eq!(app.variax().tab, Tab::Controls);
    assert!(!app.variax().has_document());
}

#[test]
fn same_family_tabs_keep_separate_documents_and_dirty_close_resolves_one_tab() {
    let ctx = egui::Context::default();
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut app = empty_shell(&ctx);
    app.new_tab(registry::LEGACY_STARTUP);
    let first = app.tabs.active.unwrap();
    app.new_tab(registry::LEGACY_STARTUP);
    let second = app.tabs.active.unwrap();
    assert_ne!(first, second);
    guitar_editor(&mut app, first, "First tab");
    assert!(app.tabs.entries[0].editor.dirty());
    assert!(!app.tabs.entries[1].editor.dirty());
    guitar_editor(&mut app, second, "Second tab");

    let directory = tempfile::tempdir().unwrap();
    let collision = directory.path().join("existing.vwb");
    fs::write(&collision, b"keep").unwrap();
    app.dialogs = Box::new(FakeDialogs {
        save: [Some(collision.clone())].into(),
        ..Default::default()
    });

    app.close_tab(first, &ctx);
    assert_eq!(app.tabs.active, Some(first));
    click_prompt(&ctx, &mut app, "save");
    click_prompt(&ctx, &mut app, "cancel-file-replacement");
    assert_eq!(app.closing_tab, None);
    assert_eq!(fs::read(collision).unwrap(), b"keep");
    assert!(app.tabs.entries[0].editor.dirty());
    assert!(app.close_request.is_none());
    assert_eq!(app.tabs.entries.len(), 2);

    app.close_tab(first, &ctx);
    click_prompt(&ctx, &mut app, "discard");
    assert_eq!(app.tabs.active, Some(second));
    assert_eq!(app.tabs.entries.len(), 1);
    assert!(app.tabs.entries[0].editor.dirty());
    assert_eq!(
        app.variax().document.as_ref().unwrap().preset().name(),
        "Second tab"
    );
}

#[test]
fn app_quit_checks_every_dirty_tab_and_keeps_all_tabs_when_cancelled() {
    let ctx = egui::Context::default();
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut app = empty_shell(&ctx);
    app.new_tab(registry::LEGACY_STARTUP);
    let first = app.tabs.active.unwrap();
    app.new_tab(registry::LEGACY_STARTUP);
    let second = app.tabs.active.unwrap();
    guitar_editor(&mut app, first, "First");
    guitar_editor(&mut app, second, "Second");

    app.request_close(&ctx);
    assert_eq!(app.closing_tab, Some(first));
    click_prompt(&ctx, &mut app, "discard");
    assert_eq!(app.closing_tab, Some(second));
    click_prompt(&ctx, &mut app, "cancel");
    assert!(!app.permit_close);
    assert_eq!(app.tabs.entries.len(), 2);
    assert!(app.tabs.entries.iter().all(|entry| entry.editor.dirty()));

    app.request_close(&ctx);
    assert_eq!(app.closing_tab, Some(first));
    click_prompt(&ctx, &mut app, "discard");
    prompt_frame(&ctx, &mut app, vec![]);
    click_prompt(&ctx, &mut app, "discard");
    assert!(app.permit_close);
}

#[test]
fn startup_keeps_help_closed_for_first_run_current_and_older_preferences() {
    use variax_workbench::variax_preferences::EditorFamily;

    let directory = tempfile::tempdir().unwrap();
    for family in [EditorFamily::Variax, EditorFamily::Podxt] {
        for legacy in [
            None,
            Some((true, variax_workbench::APP_VERSION)),
            Some((false, "0.1.0")),
        ] {
            let root = tempfile::tempdir_in(directory.path()).unwrap();
            let ctx = egui::Context::default();
            let options = parse_options(
                ["--data-dir".into(), root.path().display().to_string()],
                root.path(),
            )
            .unwrap();
            if let Some((startup_help, version)) = legacy {
                fs::write(
                    family.settings_path(&options.preferences),
                    serde_json::to_vec(&serde_json::json!({
                        "show_help_on_startup": startup_help,
                        "last_help_version": version,
                    }))
                    .unwrap(),
                )
                .unwrap();
            }

            let mut app = Workbench::from_options(&ctx, options);
            app.theme_polled = Instant::now();
            app.startup_connection = false;
            let factory = registry::FAMILIES
                .iter()
                .copied()
                .find(|factory| factory.info().id == family.id())
                .unwrap();
            app.new_tab(factory);
            for _ in 0..2 {
                let _ = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
                assert!(!app.help, "{family:?} startup with {legacy:?}");
            }
        }
    }
}

#[test]
fn question_mark_opens_help_without_blocking_the_frame() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let _ = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
    assert!(!app.help);
    let frame_before = app.frame_count;
    let output = ctx.run(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Questionmark,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..layout_input(1120.0, 760.0, 1.0)
        },
        |ctx| app.render(ctx),
    );
    assert!(
        app.frame_count > frame_before,
        "Help input must complete a frame"
    );
    assert!(app.help, "the completed frame must open Help");
    assert!(!output.shapes.is_empty(), "the completed frame must render");
}

#[test]
fn control_q_uses_the_existing_quit_prompt_and_plain_q_does_nothing() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    app.new_tab(registry::LEGACY_STARTUP);
    let id = app.tabs.active.unwrap();
    guitar_editor(&mut app, id, "Unsaved");

    for (pressed, modifiers) in [
        (true, egui::Modifiers::NONE),
        (false, egui::Modifiers::NONE),
        (true, egui::Modifiers::CTRL),
    ] {
        let _ = ctx.run(
            egui::RawInput {
                modifiers,
                events: vec![egui::Event::Key {
                    key: egui::Key::Q,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
        if modifiers == egui::Modifiers::NONE {
            assert!(app.close_request.is_none());
        }
    }

    assert_eq!(app.closing_tab, Some(id));
    assert!(!app.permit_close);
    assert!(app.tabs.entries[0].editor.dirty());
}

#[test]
fn build_number_stays_bottom_right_with_status_error_and_a_long_name() {
    let caption = format!("Build {}", crate::BUILD_NUMBER);
    let long_name = format!(
        "Saved in /{}New Collection.l6c.",
        "project-directory/".repeat(9)
    );
    for editor in [false, true] {
        for &(width, height) in &[(1120.0_f32, 760.0_f32), (720.0, 640.0)] {
            for pixels_per_point in [1.0_f32, 2.0] {
                let where_ = format!("editor={editor} {width}x{height} ppp={pixels_per_point}");
                let ctx = egui::Context::default();
                let mut app = empty_shell(&ctx);
                if editor {
                    app.new_tab(registry::LEGACY_STARTUP);
                }
                app.shell_status = long_name.clone();
                app.shell_error = Some("Could not write the file.".into());
                app.detection_status = Some("Guitar offline".into());
                let input = layout_input(width, height, pixels_per_point);
                let _ = ctx.run(input.clone(), |ctx| app.render(ctx));
                let output = ctx.run(input, |ctx| app.render(ctx));
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
                let footer =
                    egui::containers::panel::PanelState::load(&ctx, egui::Id::new("status"))
                        .expect("footer")
                        .rect;
                let texts = painted_text(&output);
                for required in [
                    long_name.as_str(),
                    "Could not write the file.",
                    "Guitar offline",
                ] {
                    let rect = texts
                        .iter()
                        .filter(|(text, _)| text == required)
                        .map(|(_, rect)| *rect)
                        .find(|rect| footer.contains(rect.center()))
                        .unwrap_or_else(|| panic!("{where_} missing {required} in the footer"));
                    assert!(
                        text_inside(screen, rect),
                        "{where_} {required} at {rect:?} leaves {screen:?}"
                    );
                }
                assert_build_number(&where_, screen, footer, &texts);
                assert!(
                    texts.iter().any(|(text, _)| text == &caption),
                    "{where_} missing {caption}"
                );
                // The long name, device line, and error wrap to a few rows.
                // The bound is high enough for 720 points and still rejects a
                // footer that grows without limit.
                assert!(
                    footer.height() <= 120.0,
                    "{where_} footer {}",
                    footer.height()
                );
            }
        }
    }
}

#[test]
fn wrapped_status_does_not_grow_over_successive_frames() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    app.new_tab(registry::LEGACY_STARTUP);
    app.shell_status = format!(
        "Saved in /{}New Collection.l6c.",
        "project-directory/".repeat(9)
    );
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1120.0, 760.0));
    let mut heights = Vec::new();
    let mut editor_heights = Vec::new();

    for _ in 0..24 {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
        let footer = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("status"))
            .expect("shell footer");
        heights.push(footer.rect.height());
        editor_heights.push(ctx.available_rect().height());
    }

    assert!(heights[0] > 29.0, "the status should wrap: {heights:?}");
    // The build number keeps the right side, and the long filename is on
    // its own row so it cannot slide off the window. The height stays put.
    assert!(
        heights.iter().all(|height| *height <= 58.0),
        "footer heights: {heights:?}"
    );
    assert!(
        editor_heights.iter().all(|height| *height >= 560.0),
        "editor heights: {editor_heights:?}"
    );
}

fn shortcut_input(ctx: &egui::Context, key: egui::Key, shift: bool) -> egui::RawInput {
    let mac = ctx.os().is_mac();
    let modifiers = egui::Modifiers {
        command: true,
        ctrl: !mac,
        mac_cmd: mac,
        shift,
        ..Default::default()
    };
    egui::RawInput {
        modifiers,
        events: [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            })
            .collect(),
        ..layout_input(1120.0, 760.0, 1.0)
    }
}

fn shortcut(ctx: &egui::Context, app: &mut Workbench, key: egui::Key, shift: bool) {
    let _ = ctx.run(shortcut_input(ctx, key, shift), |ctx| app.render(ctx));
}

const TEXT_ENTRY_ID: &str = "shell-test-text";

fn text_entry_frame(
    ctx: &egui::Context,
    app: &mut Workbench,
    input: egui::RawInput,
    text: &mut String,
) {
    let _ = ctx.run(input, |ctx| {
        app.render(ctx);
        egui::Window::new("Text entry").show(ctx, |ui| {
            ui.add(egui::TextEdit::singleline(text).id(egui::Id::new(TEXT_ENTRY_ID)));
        });
    });
}

fn shortcut_with_text_focus(ctx: &egui::Context, app: &mut Workbench, key: egui::Key, shift: bool) {
    let mut text = String::new();
    text_entry_frame(ctx, app, layout_input(1120.0, 760.0, 1.0), &mut text);
    let id = egui::Id::new(TEXT_ENTRY_ID);
    assert!(egui::TextEdit::load_state(ctx, id).is_some());
    ctx.memory_mut(|memory| memory.request_focus(id));
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(id));
    text_entry_frame(ctx, app, shortcut_input(ctx, key, shift), &mut text);
}

#[test]
fn variax_file_commands_keep_the_active_tab_and_use_save_as_destination_afterward() {
    let ctx = egui::Context::default();
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut app = empty_shell(&ctx);
    // The fixture needs to allow in-place Save even if TMPDIR is inside
    // backups or logs, where the editor correctly refuses replacement.
    let directory = tempfile::tempdir_in(".").unwrap();
    let first = directory.path().join("first.vwm");
    let other = directory.path().join("next.vwm");
    let copy = directory.path().join("copy.vwm");
    for path in [&first, &other] {
        variax_workbench::document::save_new(path, GUITAR).unwrap();
    }
    app.dialogs = Box::new(FakeDialogs {
        open: [Some(first.clone())].into(),
        ..Default::default()
    });
    app.request_open_file(&ctx);
    app.poll_picker(&ctx);
    let id = app.tabs.active.unwrap();
    guitar_editor(&mut app, id, "Saved before open");
    fs::write(&copy, b"existing copy").unwrap();
    app.dialogs = Box::new(FakeDialogs {
        open: [Some(other.clone())].into(),
        save: [Some(copy.clone())].into(),
        ..Default::default()
    });

    shortcut_with_text_focus(&ctx, &mut app, egui::Key::O, false);
    assert!(app.has_prompt());
    prompt_frame(&ctx, &mut app, vec![]);
    click_prompt(&ctx, &mut app, "save");
    click_prompt(&ctx, &mut app, "keep-name");
    assert_eq!(
        EditorDocument::open(&first).unwrap().preset().name(),
        "Saved before open"
    );
    assert!(!app.has_prompt());
    assert_eq!(app.tabs.active, Some(id));
    assert_eq!(app.tabs.entries.len(), 1);
    assert!(app.tabs.entries[0].title().ends_with("next.vwm"));
    assert_eq!(fs::read(&other).unwrap(), GUITAR);

    guitar_editor(&mut app, id, "Saved as copy");
    shortcut(&ctx, &mut app, egui::Key::S, true);
    assert_eq!(fs::read(&copy).unwrap(), b"existing copy");
    click_prompt(&ctx, &mut app, "replace-existing-file");
    assert!(app.tabs.entries[0].title().ends_with("copy.vwm"));
    assert_eq!(
        EditorDocument::open(&copy).unwrap().preset().name(),
        "Saved as copy"
    );
    assert_eq!(fs::read(&other).unwrap(), GUITAR);
    guitar_editor(&mut app, id, "Saved to copy");
    shortcut_with_text_focus(&ctx, &mut app, egui::Key::S, false);
    click_prompt(&ctx, &mut app, "keep-name");
    assert_eq!(
        EditorDocument::open(&copy).unwrap().preset().name(),
        "Saved to copy"
    );
    assert!(!app.tabs.entries[0].editor.dirty());
}

fn shell_command_positions(ctx: &egui::Context, app: &mut Workbench) -> Vec<(String, egui::Rect)> {
    let mut output = egui::FullOutput::default();
    for _ in 0..2 {
        output = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
    }
    let header = egui::containers::panel::PanelState::load(ctx, egui::Id::new("header"))
        .unwrap()
        .rect;
    painted_text(&output)
        .into_iter()
        .filter(|(_, rect)| header.contains(rect.center()))
        .collect()
}

fn click_shell_command(ctx: &egui::Context, app: &mut Workbench, label: &str) {
    let pos = shell_command_positions(ctx, app)
        .into_iter()
        .find(|(text, _)| text == label)
        .unwrap_or_else(|| panic!("missing shell command {label}"))
        .1
        .center();
    click_shell_at(ctx, app, pos);
}

fn click_family_command(ctx: &egui::Context, app: &mut Workbench, label: &str) {
    let mut output = egui::FullOutput::default();
    for _ in 0..2 {
        output = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
    }
    let header = egui::containers::panel::PanelState::load(ctx, egui::Id::new("header"))
        .unwrap()
        .rect;
    let pos = painted_text(&output)
        .into_iter()
        .find(|(text, rect)| text == label && !header.contains(rect.center()))
        .unwrap_or_else(|| panic!("missing family command {label}"))
        .1
        .center();
    click_shell_at(ctx, app, pos);
}

fn click_shell_at(ctx: &egui::Context, app: &mut Workbench, pos: egui::Pos2) {
    for pressed in [true, false] {
        let mut input = layout_input(1120.0, 760.0, 1.0);
        input.events = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ];
        let _ = ctx.run(input, |ctx| app.render(ctx));
    }
}

#[test]
fn podxt_visible_open_and_shortcut_share_the_editor_and_new_tab_is_separate() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    app.new_tab(&super::podxt_panel::FAMILY);
    let original = app.tabs.active;
    let directory = tempfile::tempdir().unwrap();
    let visible = directory.path().join("Visible.l6t");
    let keyboard = directory.path().join("Keyboard.l6t");
    let new_tab = directory.path().join("Another.vwm");
    for path in [&visible, &keyboard] {
        fs::write(path, sample_pod_tone()).unwrap();
    }
    fs::write(&new_tab, GUITAR).unwrap();
    app.dialogs = Box::new(FakeDialogs {
        pod_open: [Some(visible.clone()), Some(keyboard.clone())].into(),
        open: [Some(new_tab.clone())].into(),
        ..Default::default()
    });
    let commands = shell_command_positions(&ctx, &mut app);
    assert!(commands.iter().all(|(text, _)| text != "Save copy…"));

    click_shell_command(&ctx, &mut app, "Open…");
    assert_eq!(app.tabs.active, original);
    assert_eq!(app.tabs.entries.len(), 1);
    assert_eq!(
        app.tabs.entries[0].editor.source_path(),
        Some(visible.as_path())
    );

    ctx.set_os(egui::os::OperatingSystem::Mac);
    shortcut_with_text_focus(&ctx, &mut app, egui::Key::O, false);
    assert_eq!(app.tabs.active, original);
    assert_eq!(app.tabs.entries.len(), 1);
    assert_eq!(
        app.tabs.entries[0].editor.source_path(),
        Some(keyboard.as_path())
    );

    click_shell_command(&ctx, &mut app, "Open in new tab…");
    assert_eq!(app.tabs.entries.len(), 2);
    assert_ne!(app.tabs.active, original);
    assert_eq!(
        app.tabs.entries[0].editor.source_path(),
        Some(keyboard.as_path())
    );
    assert_eq!(
        app.tabs.entries[1].editor.source_path(),
        Some(new_tab.as_path())
    );
}

#[test]
fn podxt_save_shortcuts_keep_a_matching_source_and_adopt_save_as() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    let directory = tempfile::tempdir().unwrap();
    let bytes = sample_pod_tone();
    let tone = variax_workbench::pod_preset::PodTone::parse(bytes.clone()).unwrap();
    let original = directory.path().join(format!("{}.l6t", tone.name()));
    fs::write(&original, &bytes).unwrap();
    app.dialogs = Box::new(FakeDialogs {
        open: [Some(original.clone())].into(),
        ..Default::default()
    });
    app.open_file_dialog();

    let copy = directory.path().join("Copy.l6t");
    app.dialogs = Box::new(FakeDialogs {
        pod_save: [Some(copy.clone())].into(),
        ..Default::default()
    });
    shortcut_with_text_focus(&ctx, &mut app, egui::Key::S, false);
    assert!(!copy.exists());
    shortcut_with_text_focus(&ctx, &mut app, egui::Key::S, true);
    let expected = variax_workbench::pod_preset::PodTone::import_editor_tone(bytes.clone())
        .unwrap()
        .0
        .into_bytes();
    assert_eq!(fs::read(&original).unwrap(), expected);
    let saved = fs::read(&copy).unwrap();
    assert_eq!(saved, expected);
    let saved = variax_workbench::pod_preset::PodTone::parse(saved).unwrap();
    assert_eq!(
        saved.creator_metadata().unwrap(),
        (Some("Line 6 Edit".into()), Some("3.06.00".into()))
    );
    assert_eq!(
        app.tabs.entries[0].editor.source_path(),
        Some(copy.as_path())
    );
}

#[test]
fn edit_menu_reverts_the_active_variax_tab_and_keeps_other_tab_history() {
    let ctx = egui::Context::default();
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut app = empty_shell(&ctx);
    app.new_tab(registry::LEGACY_STARTUP);
    let first = app.tabs.active.unwrap();
    guitar_editor(&mut app, first, "First tab draft");

    app.new_tab(registry::LEGACY_STARTUP);
    let second = app.tabs.active.unwrap();
    assert_ne!(first, second);
    guitar_editor(&mut app, second, "Second tab draft");
    click_shell_command(&ctx, &mut app, "Edit");
    let output = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
    let revert = painted_text(&output)
        .into_iter()
        .find(|(label, _)| label == "Revert to original")
        .expect("Edit menu restore action")
        .1
        .center();
    click_shell_at(&ctx, &mut app, revert);
    assert!(app.tabs.entries[0].editor.dirty());
    assert!(!app.tabs.entries[1].editor.dirty());
    let _ = ctx.run(shortcut_input(&ctx, egui::Key::Z, false), |ctx| {
        app.render(ctx)
    });
    assert!(app.tabs.entries[1].editor.dirty());
    let _ = ctx.run(shortcut_input(&ctx, egui::Key::Z, true), |ctx| {
        app.render(ctx)
    });
    assert!(!app.tabs.entries[1].editor.dirty());
}

#[test]
fn focused_text_undo_and_redo_leave_document_edits_alone() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    app.new_tab(registry::LEGACY_STARTUP);
    let tab = app.tabs.active.unwrap();
    guitar_editor(&mut app, tab, "Document edit");
    let title = app.tabs.entries[0].title();
    app.dialogs = Box::new(FakeDialogs::default());
    let id = egui::Id::new(TEXT_ENTRY_ID);
    let mut text = String::new();
    text_entry_frame(&ctx, &mut app, layout_input(1120.0, 760.0, 1.0), &mut text);
    ctx.memory_mut(|memory| memory.request_focus(id));
    let mut typed = layout_input(1120.0, 760.0, 1.0);
    typed.events.push(egui::Event::Text("Typed text".into()));
    text_entry_frame(&ctx, &mut app, typed, &mut text);
    assert_eq!(text, "Typed text");
    for (shift, expected) in [(false, ""), (true, "Typed text")] {
        text_entry_frame(
            &ctx,
            &mut app,
            shortcut_input(&ctx, egui::Key::Z, shift),
            &mut text,
        );
        assert_eq!(text, expected);
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(id));
        assert!(app.tabs.entries[0].editor.dirty());
        assert_eq!(app.tabs.entries[0].title(), title);
    }
}

#[test]
fn shortcut_help_tracks_the_active_editor_and_platform() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    app.new_tab(registry::LEGACY_STARTUP);
    let variax = app.tabs.active;
    app.new_tab(&super::podxt_panel::FAMILY);
    let podxt = app.tabs.active;
    app.help = true;
    for (tab, platform, expected, excluded) in [
        (
            variax,
            egui::os::OperatingSystem::Nix,
            [
                "Ctrl+O",
                "Open a file in the active Variax editor",
                "Save the active Variax file as a new copy",
            ],
            "Save a new copy of the PODxt file selection",
        ),
        (
            podxt,
            egui::os::OperatingSystem::Mac,
            [
                "Cmd+O",
                "Open a tone or bank in the active PODxt editor",
                "Save a new copy of the PODxt file selection",
            ],
            "Save the active Variax file as a new copy",
        ),
    ] {
        app.tabs.active = tab;
        ctx.set_os(platform);
        // The first frame measures the window before settling its size.
        let _ = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
        let output = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
        let texts = painted_text(&output);
        for label in expected {
            assert!(
                texts.iter().any(|(text, _)| text == label),
                "missing {label}"
            );
        }
        assert!(texts.iter().all(|(text, _)| text != excluded));
    }
}

const SHELL_COMMANDS: &[&str] = &[
    "Open file…",
    "Open…",
    "Open in new tab…",
    "Save",
    "Save As…",
    "Save copy…",
    "New offline tab",
    "Detect devices",
    "Device check…",
    "Test recording…",
    "Help",
    "New Variax file",
    "Tools",
];

fn layout_input(width: f32, height: f32, pixels_per_point: f32) -> egui::RawInput {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, height),
        )),
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .native_pixels_per_point = Some(pixels_per_point);
    input
}

fn glyph_rect(text: &egui::epaint::TextShape) -> egui::Rect {
    let bounds = text.galley.mesh_bounds;
    if bounds.width() > 0.0 && bounds.height() > 0.0 {
        bounds.translate(text.pos.to_vec2())
    } else {
        text.galley.rect.translate(text.pos.to_vec2())
    }
}

/// Glyph bounds that survive `clip`. A scroll area records the whole galley
/// and clips it at tessellation, so the unclipped rect can reach the footer
/// after the glyphs have been cut off.
fn visible_glyph_rect(text: &egui::epaint::TextShape, clip: egui::Rect) -> Option<egui::Rect> {
    let visible = glyph_rect(text).intersect(clip);
    (visible.width() > 0.5 && visible.height() > 0.5).then_some(visible)
}

fn painted_text(output: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, clip: egui::Rect, found: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                if let Some(visible) = visible_glyph_rect(text, clip) {
                    found.push((text.galley.text().to_owned(), visible));
                }
            }
            egui::Shape::Vec(shapes) => {
                shapes.iter().for_each(|shape| walk(shape, clip, found));
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, clipped.clip_rect, &mut found);
    }
    found
}

#[path = "session_log_tests.rs"]
pub(super) mod session_log;

fn text_overlaps(left: egui::Rect, right: egui::Rect) -> bool {
    let shared = left.intersect(right);
    shared.width() > 1.0 && shared.height() > 1.0
}

fn assert_build_number(
    where_: &str,
    screen: egui::Rect,
    footer: egui::Rect,
    texts: &[(String, egui::Rect)],
) {
    let caption = format!("Build {}", crate::BUILD_NUMBER);
    let rect = texts
        .iter()
        .find(|(text, _)| text == &caption)
        .unwrap_or_else(|| panic!("{where_} missing {caption}"))
        .1;
    assert!(
        text_inside(screen, rect),
        "{where_} build {rect:?} leaves {screen:?}"
    );
    assert!(
        footer.contains(rect.center()),
        "{where_} build {rect:?} is outside footer {footer:?}"
    );
    assert!(
        (footer.bottom() - rect.bottom()).abs() < 14.0,
        "{where_} build bottom {} footer {}",
        rect.bottom(),
        footer.bottom()
    );
    assert!(
        rect.right() > footer.right() - 28.0 && rect.right() <= footer.right() - 8.0,
        "{where_} build right {} footer {}",
        rect.right(),
        footer.right()
    );
    if let Some(text) = footer_overlap(&caption, rect, footer, texts) {
        panic!("{where_} build overlaps {text}");
    }
}

fn footer_overlap<'a>(
    caption: &str,
    build: egui::Rect,
    footer: egui::Rect,
    texts: &'a [(String, egui::Rect)],
) -> Option<&'a str> {
    texts.iter().find_map(|(text, other)| {
        if text == caption || !footer.contains(other.center()) {
            return None;
        }
        text_overlaps(build, *other).then_some(text.as_str())
    })
}

fn text_inside(screen: egui::Rect, rect: egui::Rect) -> bool {
    rect.left() >= screen.left() - 0.5
        && rect.right() <= screen.right() + 0.5
        && rect.top() >= screen.top() - 0.5
        && rect.bottom() <= screen.bottom() + 0.5
}

fn shell_at(
    editor: bool,
    missing_art: bool,
    clear_window_controls: bool,
    width: f32,
    height: f32,
    pixels_per_point: f32,
) -> (egui::Context, egui::FullOutput) {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    if editor {
        app.new_tab(registry::LEGACY_STARTUP);
    }
    app.clear_window_controls = clear_window_controls;
    if missing_art {
        super::shell::force_missing_shell_art(&ctx, true);
    }
    let mut output = ctx.run(layout_input(width, height, pixels_per_point), |ctx| {
        app.render(ctx)
    });
    if !editor
        && !painted_text(&output)
            .iter()
            .any(|(label, _)| label == "Workbench HD")
    {
        let mut input = layout_input(width, height, pixels_per_point);
        input.events = vec![
            egui::Event::PointerMoved(egui::pos2(width - 40.0, height / 2.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -800.0),
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let _ = ctx.run(input, |ctx| app.render(ctx));
        output = ctx.run(layout_input(width, height, pixels_per_point), |ctx| {
            app.render(ctx)
        });
    }
    (ctx, output)
}

#[test]
fn workbench_hd_device_info_shows_unavailable_without_a_detection_route() {
    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    app.new_tab(&workbench_hd_panel::FAMILY);
    click_family_command(&ctx, &mut app, "Device Info…");
    let output = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
    let labels = painted_text(&output);
    for label in [
        "Device Info",
        "Device: Unavailable",
        "Version: Unavailable",
        "Interface: Unavailable",
        "Rescan",
        "Close",
    ] {
        assert!(
            labels.iter().any(|(text, _)| text == label),
            "missing {label}: {labels:?}"
        );
    }
    let close = labels
        .iter()
        .find(|(text, _)| text == "Close")
        .unwrap()
        .1
        .center();
    click_shell_at(&ctx, &mut app, close);
    let output = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
    assert!(
        !painted_text(&output)
            .iter()
            .any(|(text, _)| text == "Device: Unavailable")
    );
}

#[test]
fn workbench_hd_regions_follow_the_wireframe_and_reflow() {
    let regions = |width, height| {
        let ctx = egui::Context::default();
        let mut app = empty_shell(&ctx);
        app.new_tab(&workbench_hd_panel::FAMILY);
        ctx.run(layout_input(width, height, 1.0), |ctx| app.render(ctx))
    };

    for (width, height) in [(1120.0, 760.0), (960.0, 680.0)] {
        let output = regions(width, height);
        let labels = painted_text(&output);
        let at = |name| {
            labels
                .iter()
                .find(|(label, _)| label == name)
                .unwrap_or_else(|| panic!("{width}×{height}: missing {name}; {labels:?}"))
                .1
        };

        assert!(at("Retry guitar connection").right() < at("Link").left());
        assert!(at("Link").right() < at("Neck").left());
        assert!(at("Bridge").right() < at("Undo").left());
        assert!(at("Undo").right() < at("Redo").left());
        assert!(at("Model list").bottom() < at("Download selected").top());
        assert!(at("Upload all").bottom() < at("Bank 1").top());
        assert!(at("Model list").right() < at("Body").left());
        assert!(at("Body").bottom() < at("Body artwork unavailable").top());
        assert!(at("Body artwork unavailable").right() < at("Pickups").left());
        assert!(at("Pickups").right() < at("Strings").left());
        assert!(at("Strings").right() < at("Pots").left());
        assert!(at("Body artwork unavailable").bottom() < at("Body carousel").top());
        assert!(at("Body carousel").bottom() < at("Preset volume  —").top());
        assert!(at("Preset volume  —").right() < at("Magnetics blend  —").left());
        assert!(
            at("Preset volume  —").bottom()
                < at("Open a Workbench HD preset, bank, or bundle").top()
        );
    }

    let labels = painted_text(&regions(480.0, 720.0));
    let at = |name| labels.iter().find(|(label, _)| label == name).unwrap().1;
    assert!(at("Retry guitar connection").bottom() < at("Link").top());
    assert!(at("Link").bottom() < at("Model list").top());
    assert!(at("Model list").bottom() < at("Body").top());
    assert!(at("Body").bottom() < at("Body artwork unavailable").top());
}

#[test]
fn shell_menu_buttons_align_and_wrap_at_each_tab_and_width() {
    let labels = [
        "Open…",
        "Open in new tab…",
        "New offline tab",
        "Detect devices",
        "Tools",
        "Preferences…",
        "Edit",
        "Window",
        "Help",
    ];
    for width in [1280.0, 1120.0, 960.0, 720.0, 400.0] {
        for (inset, scale, modal) in [(false, 1.0, false), (true, 2.0, false), (true, 2.0, true)] {
            let mut home_rects = Vec::new();
            let mut home_tab_top = None;
            for family in [None, Some("podxt"), Some("variax"), Some("workbench-hd")] {
                let ctx = egui::Context::default();
                let mut app = empty_shell(&ctx);
                let data = tempfile::tempdir().unwrap();
                app.defaults.preferences = Some(data.path().join("preferences.json"));
                if let Some(id) = family {
                    app.new_tab(
                        *registry::FAMILIES
                            .iter()
                            .find(|f| f.info().id == id)
                            .unwrap(),
                    );
                }
                app.clear_window_controls = inset;
                if modal {
                    app.detect_confirmation = Some(super::shell::DetectConfirmation::Start);
                }
                let output = ctx.run(layout_input(width, 760.0, scale), |ctx| app.render(ctx));
                let header =
                    egui::containers::panel::PanelState::load(&ctx, egui::Id::new("header"))
                        .unwrap()
                        .rect;
                let tab_top =
                    egui::containers::panel::PanelState::load(&ctx, egui::Id::new("tabs"))
                        .unwrap()
                        .rect
                        .top();
                let buttons = output
                    .shapes
                    .windows(2)
                    .filter_map(|pair| {
                        let [frame, caption] = pair else { return None };
                        let (egui::Shape::Rect(frame), egui::Shape::Text(caption)) =
                            (&frame.shape, &caption.shape)
                        else {
                            return None;
                        };
                        let rect = frame.rect;
                        (header.contains_rect(rect) && rect.contains(glyph_rect(caption).center()))
                            .then_some((caption.galley.text(), rect, caption.pos.y))
                    })
                    .collect::<Vec<_>>();
                let case = format!("{family:?} at {width}, traffic inset={inset}, modal={modal}");
                for family_action in [
                    "Save",
                    "Save As…",
                    "New Variax file",
                    "Sync",
                    "Guitar actions",
                    "Device Info…",
                    "Open Preset…",
                    "Open Bank…",
                    "Open Bundle…",
                ] {
                    assert!(
                        buttons.iter().all(|(label, _, _)| *label != family_action),
                        "{case}: {family_action} leaked into the shared header"
                    );
                }
                let title = painted_text(&output)
                    .into_iter()
                    .find(|(label, rect)| {
                        label == "Variax Workbench" && header.contains_rect(*rect)
                    })
                    .expect("header title missing");
                let mut shared_rects = vec![title.1];
                let left = if inset { 78.0 } else { 16.0 };
                let mut row_count = 1;
                let mut previous: Option<(egui::Rect, f32)> = None;
                for label in labels {
                    let &(_, rect, baseline) = buttons
                        .iter()
                        .find(|(text, _, _)| *text == label)
                        .unwrap_or_else(|| panic!("{case}: missing {label}: {buttons:?}"));
                    shared_rects.push(rect);
                    assert!(rect.right() <= width - 16.0, "{case}: {label} outside menu");
                    if let Some((last, last_baseline)) = previous {
                        assert_eq!(last.height(), rect.height(), "{case}: {label} height");
                        if rect.left() > last.left() {
                            assert_eq!(rect.top(), last.top(), "{case}: {label} row");
                            assert_eq!(baseline, last_baseline, "{case}: {label} baseline");
                            assert_eq!(
                                rect.left() - last.right(),
                                theme::SPACE_4,
                                "{case}: {label} gap"
                            );
                        } else {
                            assert_eq!(rect.left(), left, "{case}: {label} wrap start");
                            assert_eq!(
                                rect.top() - last.bottom(),
                                theme::SPACE_4,
                                "{case}: {label} wrap gap"
                            );
                            assert!(
                                last.right() + theme::SPACE_4 + rect.width() > width - 16.0,
                                "{case}: {label} wrapped while there was room",
                            );
                            row_count += 1;
                        }
                    }
                    previous = Some((rect, baseline));
                }
                if family.is_none() {
                    home_rects = shared_rects;
                    home_tab_top = Some(tab_top);
                } else {
                    assert_eq!(home_tab_top, Some(tab_top), "{case}: tab row moved");
                    for (label, (expected, actual)) in std::iter::once("Variax Workbench")
                        .chain(labels)
                        .zip(home_rects.iter().zip(shared_rects))
                    {
                        assert_eq!(*expected, actual, "{case}: {label} differs from Home");
                    }
                }
                if width == 1280.0 || width == 960.0 {
                    assert_eq!(row_count, 1, "{case}: {buttons:?}; title={title:?}");
                    let first = buttons
                        .iter()
                        .find(|(text, _, _)| *text == "Open…")
                        .unwrap()
                        .1;
                    assert!(
                        (title.1.center().y - first.center().y).abs() < 10.0,
                        "{case}: title and commands are on different rows"
                    );
                } else if width == 400.0 {
                    assert!(row_count > 1, "{case}");
                }
            }
        }
    }
}

#[test]
fn switching_tabs_at_960_keeps_the_shared_header_and_tab_row_in_place() {
    for inset in [false, true] {
        let ctx = egui::Context::default();
        let mut app = empty_shell(&ctx);
        app.clear_window_controls = inset;
        for _ in 0..2 {
            let _ = ctx.run(layout_input(960.0, 760.0, 1.0), |ctx| app.render(ctx));
        }
        let original_top = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("tabs"))
            .unwrap()
            .rect
            .top();
        let mut targets = vec![None];
        for family in ["podxt", "variax", "workbench-hd"] {
            app.new_tab(
                *registry::FAMILIES
                    .iter()
                    .find(|item| item.info().id == family)
                    .unwrap(),
            );
            targets.push(app.tabs.active);
        }
        targets.push(None);
        for active in targets {
            app.tabs.active = active;
            for _ in 0..2 {
                let _ = ctx.run(layout_input(960.0, 760.0, 1.0), |ctx| app.render(ctx));
                let top = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("tabs"))
                    .unwrap()
                    .rect
                    .top();
                assert_eq!(
                    top, original_top,
                    "tab row moved with active={active:?}, inset={inset}"
                );
            }
        }
    }
}

#[test]
fn shell_layout_stays_readable_at_laptop_and_narrow_widths() {
    let screens = [(1120.0_f32, 760.0_f32), (960.0, 680.0), (720.0, 640.0)];
    for editor in [false, true] {
        for missing_art in [false, true] {
            for &(width, height) in &screens {
                for clear_window_controls in [false, true] {
                    let mut title_height: Option<f32> = None;
                    for pixels_per_point in [1.0_f32, 2.0] {
                        let where_ = format!(
                            "editor={editor} missing={missing_art} inset={clear_window_controls} {width}x{height} ppp={pixels_per_point}"
                        );
                        let (ctx, output) = shell_at(
                            editor,
                            missing_art,
                            clear_window_controls,
                            width,
                            height,
                            pixels_per_point,
                        );
                        assert!(
                            (output.pixels_per_point - pixels_per_point).abs() < 0.01,
                            "{where_} density {}",
                            output.pixels_per_point
                        );
                        let screen =
                            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
                        let texts = painted_text(&output);
                        assert!(
                            texts.iter().all(|(text, _)| !text.contains("shell/")),
                            "{where_} painted an asset path"
                        );
                        let header = egui::containers::panel::PanelState::load(
                            &ctx,
                            egui::Id::new("header"),
                        )
                        .expect("header")
                        .rect;
                        let footer = egui::containers::panel::PanelState::load(
                            &ctx,
                            egui::Id::new("status"),
                        )
                        .expect("footer")
                        .rect;
                        for (text, rect) in &texts {
                            if matches!(
                                text.as_str(),
                                "Show sync progress"
                                    | "Cancel read"
                                    | "Retry guitar connection"
                                    | "Open guitar editor"
                                    | "USB details"
                            ) {
                                assert!(
                                    !footer.contains(rect.center()),
                                    "{where_} action {text} remained in footer"
                                );
                            }
                        }
                        let title = texts
                            .iter()
                            .filter(|(text, _)| text == "Variax Workbench")
                            .min_by(|left, right| left.1.top().total_cmp(&right.1.top()))
                            .unwrap_or_else(|| panic!("missing title at {where_}"))
                            .1;
                        assert!(text_inside(screen, title), "{where_} title {title:?}");
                        if clear_window_controls {
                            assert!(
                                title.left() >= 78.0 - 0.5,
                                "{where_} title starts at {}",
                                title.left()
                            );
                        }
                        if let Some(previous) = title_height {
                            assert!(
                                (previous - title.height()).abs() < 1.0,
                                "{where_} title height {previous} vs {}",
                                title.height()
                            );
                        }
                        title_height = Some(title.height());

                        let required: &[&str] = if editor {
                            &[
                                "Open…",
                                "Open in new tab…",
                                "Save",
                                "Save As…",
                                "New offline tab",
                                "Detect devices",
                                "New Variax file",
                                "Guitar offline",
                                "Tools",
                                "Help",
                            ]
                        } else {
                            &[
                                "Open file…",
                                "New offline tab",
                                "Detect devices",
                                "Tools",
                                "Help",
                                "Home",
                                "Supported devices",
                            ]
                        };
                        for label in required {
                            assert!(
                                texts.iter().any(|(text, _)| text == label),
                                "{where_} missing {label}"
                            );
                        }

                        let mut commands = Vec::new();
                        for (text, rect) in &texts {
                            if !header.contains(rect.center()) {
                                continue;
                            }
                            assert!(
                                text_inside(screen, *rect),
                                "{where_} header text {text:?} at {rect:?}"
                            );
                            if clear_window_controls {
                                assert!(
                                    rect.left() >= 78.0 - 0.5,
                                    "{where_} {text:?} starts at {}",
                                    rect.left()
                                );
                            }
                            if SHELL_COMMANDS.contains(&text.as_str()) {
                                assert!(
                                    !text_overlaps(*rect, title),
                                    "{where_} {text:?} overlaps the title"
                                );
                                commands.push((text.clone(), *rect));
                            }
                        }
                        for (index, (left_text, left_rect)) in commands.iter().enumerate() {
                            for (right_text, right_rect) in commands.iter().skip(index + 1) {
                                assert!(
                                    !text_overlaps(*left_rect, *right_rect),
                                    "{where_} {left_text:?} {left_rect:?} overlaps {right_text:?} {right_rect:?}"
                                );
                            }
                        }
                        if !editor {
                            let mut family_titles = Vec::new();
                            for family in registry::FAMILIES {
                                let label = super::shell::home_families()
                                    .into_iter()
                                    .find(|card| card.id == family.info().id)
                                    .unwrap()
                                    .name;
                                let rect = texts
                                    .iter()
                                    .filter(|(text, _)| text == label)
                                    .map(|(_, rect)| *rect)
                                    .max_by(|left, right| left.top().total_cmp(&right.top()))
                                    .unwrap_or_else(|| panic!("{where_} missing {label}"));
                                assert!(text_inside(screen, rect), "{where_} {label} {rect:?}");
                                family_titles.push(rect);
                            }
                            for (index, left) in family_titles.iter().enumerate() {
                                for right in family_titles.iter().skip(index + 1) {
                                    assert!(
                                        !text_overlaps(*left, *right),
                                        "{where_} family titles overlap"
                                    );
                                }
                            }
                            let min_top = family_titles
                                .iter()
                                .map(|rect| rect.top())
                                .fold(f32::MAX, f32::min);
                            let max_top = family_titles
                                .iter()
                                .map(|rect| rect.top())
                                .fold(f32::MIN, f32::max);
                            if width >= 1100.0 {
                                assert!(
                                    max_top - min_top < 4.0,
                                    "{where_} family cards wrapped ({min_top}..{max_top})"
                                );
                            } else {
                                assert!(
                                    max_top - min_top > 40.0,
                                    "{where_} family cards stayed on one row"
                                );
                            }
                        }

                        if missing_art {
                            let mark = texts
                                .iter()
                                .find(|(text, _)| text == "WB")
                                .unwrap_or_else(|| panic!("{where_} missing product mark"));
                            assert!(mark.1.width() <= 28.0 && mark.1.height() <= 28.0);
                            if !editor {
                                assert!(texts.iter().any(|(text, _)| text == "PODxt"));
                                assert!(texts.iter().any(|(text, _)| text == "HD"));
                            }
                        } else {
                            assert!(texts.iter().all(|(text, _)| text != "WB"));
                        }
                        assert_build_number(&where_, screen, footer, &texts);
                    }
                }
            }
        }
    }
}

#[test]
fn clipped_tuning_scale_does_not_count_as_a_footer_overlap() {
    let (ctx, mut output) = shell_at(true, false, false, 1120.0, 760.0, 1.0);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1120.0, 760.0));
    let footer = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("status"))
        .expect("footer")
        .rect;
    let visible = painted_text(&output);
    assert_build_number("1120x760 ppp=1", screen, footer, &visible);

    let caption = format!("Build {}", crate::BUILD_NUMBER);
    let build = visible
        .iter()
        .find(|(text, _)| text == &caption)
        .expect("build caption")
        .1;
    let galley = ctx.fonts_mut(|fonts| {
        fonts.layout_no_wrap(
            "+12".into(),
            egui::FontId::proportional(12.0),
            egui::Color32::WHITE,
        )
    });
    let mut scale = egui::epaint::TextShape::new(egui::Pos2::ZERO, galley, egui::Color32::WHITE);
    scale.pos = build.center() - glyph_rect(&scale).center().to_vec2();
    assert!(text_overlaps(build, glyph_rect(&scale)));
    output.shapes.push(egui::epaint::ClippedShape {
        clip_rect: egui::Rect::from_min_max(screen.min, egui::pos2(screen.right(), footer.top())),
        shape: egui::Shape::Text(scale),
    });
    let clipped = painted_text(&output);
    assert_build_number("clipped +12", screen, footer, &clipped);
    assert_eq!(footer_overlap(&caption, build, footer, &clipped), None);

    // The identical glyph must count as a collision when its clip is removed.
    output.shapes.last_mut().unwrap().clip_rect = screen;
    let unclipped = painted_text(&output);
    assert_eq!(
        footer_overlap(&caption, build, footer, &unclipped),
        Some("+12")
    );
}

#[test]
fn shell_icon_keeps_aspect_and_a_missing_file_stays_in_its_slot() {
    let ctx = egui::Context::default();
    let texture = ctx.load_texture(
        "wide-shell-mark",
        egui::ColorImage::filled([80, 40], egui::Color32::WHITE),
        egui::TextureOptions::LINEAR,
    );
    let loaded = variax_workbench::ui::assets::UiImage {
        name: "shell/wide.png".into(),
        pixels: [80, 40],
        texture: Some(texture),
        missing: false,
    };
    let mut slot = egui::Rect::NOTHING;
    let output = ctx.run(layout_input(200.0, 160.0, 2.0), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(64.0, 64.0), egui::Sense::hover());
            slot = rect;
            super::shell::paint_shell_icon(ui, &loaded, rect, "WB");
        });
    });
    let mut meshes = Vec::new();
    fn walk(shape: &egui::Shape, meshes: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Mesh(mesh) => {
                let mut rect = egui::Rect::NOTHING;
                for vertex in &mesh.vertices {
                    rect.extend_with(vertex.pos);
                }
                if rect.width() > 0.0 && rect.height() > 0.0 {
                    meshes.push(rect);
                }
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, meshes)),
            _ => {}
        }
    }
    output
        .shapes
        .iter()
        .for_each(|shape| walk(&shape.shape, &mut meshes));
    assert_eq!(meshes.len(), 1, "{meshes:?}");
    let image = meshes[0];
    assert!((image.width() / image.height() - 2.0).abs() < 0.05);
    assert!(
        image.left() >= slot.left() - 0.5
            && image.right() <= slot.right() + 0.5
            && image.top() >= slot.top() - 0.5
            && image.bottom() <= slot.bottom() + 0.5,
        "{image:?} outside {slot:?}"
    );
    assert!((output.pixels_per_point - 2.0).abs() < 0.01);

    let missing = variax_workbench::ui::assets::UiImage::missing("shell/variax.png");
    let mut missing_slot = egui::Rect::NOTHING;
    let output = ctx.run(layout_input(200.0, 160.0, 1.0), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(64.0, 64.0), egui::Sense::hover());
            missing_slot = rect;
            super::shell::paint_shell_icon(ui, &missing, rect, "Variax");
        });
    });
    let texts = painted_text(&output);
    assert!(texts.iter().all(|(text, _)| !text.contains("shell/")));
    let mark = texts
        .iter()
        .find(|(text, _)| text == "Variax")
        .expect("missing mark");
    assert!(
        mark.1.left() >= missing_slot.left() - 0.5
            && mark.1.right() <= missing_slot.right() + 0.5
            && mark.1.top() >= missing_slot.top() - 0.5
            && mark.1.bottom() <= missing_slot.bottom() + 0.5,
        "{:?} outside {missing_slot:?}",
        mark.1
    );
}

#[test]
fn home_and_editor_tabs_keep_keyboard_focus_and_unsaved_edits_during_connection_updates() {
    use variax_workbench::ui::connections::{Attachment, Detection, Device, Verification};

    let ctx = egui::Context::default();
    let mut app = empty_shell(&ctx);
    app.new_tab(registry::LEGACY_STARTUP);
    let editor = app.tabs.active.unwrap();
    guitar_editor(&mut app, editor, "Unsaved edit");
    assert!(app.tabs.entries[0].editor.dirty());

    fn draw(app: &mut Workbench, ctx: &egui::Context, events: Vec<egui::Event>) {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1120.0, 760.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
    }

    fn key(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        }
    }

    draw(&mut app, &ctx, vec![]);
    draw(&mut app, &ctx, vec![]);
    let pos = app.tab_buttons["home"].center();
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    draw(
        &mut app,
        &ctx,
        vec![egui::Event::PointerMoved(pos), pointer(true)],
    );
    draw(&mut app, &ctx, vec![pointer(false)]);
    assert!(app.tabs.active.is_none());
    let home_focus = (0..20)
        .find_map(|_| {
            draw(&mut app, &ctx, vec![key(egui::Key::Tab, true)]);
            draw(&mut app, &ctx, vec![key(egui::Key::Tab, false)]);
            let focused = ctx.memory(|memory| memory.focused())?;
            let response = ctx.read_response(focused)?;
            (response.rect == app.tab_buttons["home"]).then_some(focused)
        })
        .expect("Home is keyboard focusable");

    let pod = Attachment {
        device: 1,
        generation: 1,
    };
    app.connections.detection(Detection::Checking);
    app.connections.arrived(
        pod,
        Device {
            name: "PODxt Live".into(),
            artwork: Some("shell/podxt-live.png"),
            offline_editor: Some("podxt"),
            upstream: None,
        },
    );
    app.connections.verified(pod, Verification::Verified);
    app.connections.detection(Detection::Complete);
    let read = app
        .connections
        .started(pod, 299.try_into().unwrap())
        .unwrap();
    draw(&mut app, &ctx, vec![]);
    draw(&mut app, &ctx, vec![]);
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(home_focus));
    assert!(app.tabs.active.is_none());

    app.connections.progress(read, 128);
    draw(&mut app, &ctx, vec![key(egui::Key::Tab, true)]);
    draw(
        &mut app,
        &ctx,
        vec![key(egui::Key::Tab, false), key(egui::Key::Enter, true)],
    );
    assert_eq!(app.tabs.active, Some(editor));
    assert_eq!(app.tabs.entries.len(), 1);
    assert!(app.tabs.entries[0].editor.dirty());
    app.with_tab(editor, |entry, _| {
        let editor = (&mut *entry.editor as &mut dyn std::any::Any)
            .downcast_mut::<VariaxEditor>()
            .unwrap();
        assert_eq!(
            editor.document.as_ref().unwrap().preset().name(),
            "Unsaved edit"
        );
    });
}

#[test]
fn workbench_hd_real_tab_edits_coalesces_history_and_prompts_before_close() {
    use super::workbench_hd_panel::tests::{editable_preset, volume, volume_rect};
    use variax_workbench::HistoryAction;

    let ctx = egui::Context::default();
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut app = empty_shell(&ctx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private.whd");
    let bytes = editable_preset("Private preset");
    fs::write(&path, &bytes).unwrap();
    app.dialogs = Box::new(FakeDialogs {
        open: [Some(path.clone())].into(),
        ..Default::default()
    });
    app.open_file_dialog();
    let tab = app.tabs.active.unwrap();
    let current = |app: &Workbench| volume(app.tabs.entries[0].editor.as_ref());
    assert_eq!(current(&app), 0.0);
    let frame =
        |app: &mut Workbench| ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
    let _ = frame(&mut app);
    let slider = volume_rect(app.tabs.entries[0].editor.as_ref());
    let pointer = |app: &mut Workbench, x: f32, pressed| {
        let pos = egui::pos2(slider.left() + x, slider.center().y);
        let mut input = layout_input(1120.0, 760.0, 1.0);
        input.events.push(egui::Event::PointerMoved(pos));
        if let Some(pressed) = pressed {
            input.events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
        }
        let _ = ctx.run(input, |ctx| app.render(ctx));
    };
    pointer(&mut app, 12.0, Some(true));
    let first = current(&app);
    pointer(&mut app, 40.0, None);
    let middle = current(&app);
    pointer(&mut app, 62.0, Some(false));
    let edited = current(&app);
    assert_ne!(first, 0.0);
    assert_ne!(middle, first);
    assert_ne!(edited, middle);
    assert!(app.tabs.entries[0].editor.dirty());

    let button = |app: &mut Workbench, label| {
        let position = painted_text(&frame(app))
            .into_iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("missing visible command {label}"))
            .1
            .center();
        click_shell_at(&ctx, app, position);
    };
    button(&mut app, "Undo");
    assert_eq!(current(&app), 0.0);
    assert!(!app.tabs.entries[0].editor.dirty());
    assert!(
        !app.tabs.entries[0]
            .editor
            .history_available(HistoryAction::Undo)
    );
    button(&mut app, "Redo");
    assert_eq!(current(&app), edited);
    click_shell_command(&ctx, &mut app, "Edit");
    button(&mut app, "Revert to original");
    assert_eq!(current(&app), 0.0);
    let _ = ctx.run(shortcut_input(&ctx, egui::Key::Z, false), |ctx| {
        app.render(ctx)
    });
    assert_eq!(current(&app), edited);

    let _ = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| {
        app.close_tab(tab, ctx)
    });
    assert!(app.has_prompt());
    click_prompt(&ctx, &mut app, "cancel");
    assert_eq!(current(&app), edited);
    assert!(app.tabs.entries[0].editor.dirty());
    let _ = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| {
        app.close_tab(tab, ctx)
    });
    click_prompt(&ctx, &mut app, "discard");
    assert!(app.tabs.entries.is_empty());
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn workbench_hd_dirty_preset_save_as_changes_only_the_edited_value() {
    use super::workbench_hd_panel::tests::{editable_preset, volume, volume_rect};

    let ctx = egui::Context::default();
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut app = empty_shell(&ctx);
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original.whd");
    let destination = dir.path().join("copy.whd");
    let original = editable_preset("Standalone preset");
    fs::write(&source, &original).unwrap();
    app.dialogs = Box::new(FakeDialogs {
        open: [Some(source.clone())].into(),
        save: [Some(destination.clone())].into(),
        ..Default::default()
    });

    app.open_file_dialog();
    let _ = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
    let slider = volume_rect(app.tabs.entries[0].editor.as_ref());
    click_shell_at(
        &ctx,
        &mut app,
        egui::pos2(slider.left() + 42.0, slider.center().y),
    );
    let editor = app.tabs.entries[0].editor.as_ref();
    let edited = volume(editor);
    assert_ne!(edited, 0.0);
    assert!(editor.dirty());

    click_family_command(&ctx, &mut app, "Save As…");

    // BODY volume is PARM index 9, type 1, and starts at 0.0 in the fixture.
    let record = b"PARM\0\0\0\x0c\0\0\0\x09\0\0\0\x01\0\0\0\0";
    let value = original
        .windows(record.len())
        .position(|span| span == record)
        .unwrap()
        + record.len()
        - 4;
    let mut expected = original.clone();
    expected[value..value + 4].copy_from_slice(&edited.to_bits().to_be_bytes());
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(fs::read(&destination).unwrap(), expected);
}

#[test]
fn workbench_hd_dirty_bank_save_as_keeps_selection_and_history_through_failures() {
    use super::workbench_hd_panel::tests::{editable_preset, volume, volume_rect};
    use variax_workbench::workbench_hd_bank_bundle::{Wb2Bank, Wb2PresetRecord};

    let ctx = egui::Context::default();
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut app = empty_shell(&ctx);
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("original.bnk");
    let collision = dir.path().join("collision.bnk");
    let missing = dir.path().join("missing").join("staging.bnk");
    let saved = dir.path().join("saved.bnk");
    let reverted = dir.path().join("reverted.bnk");

    let presets: [_; 5] = std::array::from_fn(|i| editable_preset(&format!("Slot {}", i + 1)));
    let records = std::array::from_fn(|i| Wb2PresetRecord::parse(&presets[i]).unwrap());
    let original = Wb2Bank::new(&[7; 13], records).unwrap().to_bytes().unwrap();
    fs::write(&source, &original).unwrap();
    fs::write(&collision, b"existing").unwrap();
    app.dialogs = Box::new(FakeDialogs {
        open: [Some(source.clone())].into(),
        save: [
            None,
            Some(collision.clone()),
            Some(missing.clone()),
            Some(saved.clone()),
            Some(reverted.clone()),
        ]
        .into(),
        ..Default::default()
    });
    app.open_file_dialog();
    let tab = app.tabs.active.unwrap();
    let current = |app: &Workbench| volume(app.tabs.entries[0].editor.as_ref());
    let click = |app: &mut Workbench, label| {
        let _ = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
        let output = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
        let labels = painted_text(&output);
        let pos = labels
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("missing command {label}; {labels:?}"))
            .1
            .center();
        click_shell_at(&ctx, app, pos);
    };
    click(&mut app, "2  Slot 2");
    let _ = ctx.run(layout_input(1120.0, 760.0, 1.0), |ctx| app.render(ctx));
    let slider = volume_rect(app.tabs.entries[0].editor.as_ref());
    click_shell_at(
        &ctx,
        &mut app,
        egui::pos2(slider.left() + 42.0, slider.center().y),
    );
    let edited = current(&app);
    assert_ne!(edited, 0.0);
    assert!(app.tabs.entries[0].editor.dirty());

    for (cancel_replace, failure) in [(false, false), (true, false), (false, true)] {
        click_family_command(&ctx, &mut app, "Save Bank As…");
        if cancel_replace {
            click_prompt(&ctx, &mut app, "cancel-file-replacement");
        }
        let editor = app.tabs.entries[0].editor.as_ref();
        assert_eq!(editor.source_path(), Some(source.as_path()));
        assert!(editor.dirty());
        assert_eq!(editor.status().1.is_some(), failure);
        assert_eq!(current(&app), edited);
    }
    assert_eq!(fs::read(&collision).unwrap(), b"existing");
    assert!(!missing.exists());

    click_family_command(&ctx, &mut app, "Save Bank As…");
    assert_eq!(
        app.tabs.entries[0].editor.source_path(),
        Some(saved.as_path())
    );
    assert!(app.tabs.entries[0].title().ends_with("saved.bnk"));
    assert!(!app.tabs.entries[0].editor.dirty());
    let slot = original
        .windows(presets[1].len())
        .position(|span| span == presets[1])
        .unwrap();
    let value = presets[1]
        .windows(12)
        .position(|span| span == [0, 0, 0, 9, 0, 0, 0, 1, 0, 0, 0, 0])
        .unwrap()
        + 8;
    let mut expected = original.clone();
    expected[slot + value..slot + value + 4].copy_from_slice(&edited.to_bits().to_be_bytes());
    assert_eq!(fs::read(saved).unwrap(), expected);
    assert_eq!(fs::read(&source).unwrap(), original);

    click(&mut app, "Undo");
    assert_eq!(current(&app), 0.0);
    assert!(app.tabs.entries[0].editor.dirty());
    click(&mut app, "Redo");
    assert_eq!(current(&app), edited);
    assert!(!app.tabs.entries[0].editor.dirty());
    click_shell_command(&ctx, &mut app, "Edit");
    click(&mut app, "Revert to original");
    assert_eq!(current(&app), 0.0);
    assert!(app.tabs.entries[0].editor.dirty());

    app.close_tab(tab, &ctx);
    click_prompt(&ctx, &mut app, "save");
    assert!(app.tabs.entries.is_empty());
    assert_eq!(fs::read(reverted).unwrap(), original);
}

#[test]
fn workbench_hd_quit_consent_controls_the_session_write_and_allows_close() {
    use variax_workbench::workbench_hd_quit::TUNINGS;
    let tuning = b"FORM\0\0\0\x18WBATTINF\0\0\0\x0c\0\0\0\x02\x81\x23\x45\x67\xfe\xdc\xba\x98";
    for answer in ["wb2-quit-decline", "wb2-quit-save"] {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("workbench-hd");
        let path = directory.join(TUNINGS);
        fs::create_dir(directory).unwrap();
        fs::write(&path, tuning).unwrap();
        let preferences = root.path().join("editor-preferences.txt");
        fs::write(&preferences, b"DontAsk=1\n").unwrap();
        let ctx = egui::Context::default();
        let options = parse_options(
            ["--data-dir".into(), root.path().display().to_string()],
            root.path(),
        )
        .unwrap();
        let mut app = Workbench::from_options(&ctx, options);
        fs::copy(&path, root.path().join("retained.dat")).unwrap();
        app.request_close(&ctx);
        assert!(!app.permit_close);
        assert_eq!(fs::read(&path).unwrap(), tuning);
        click_prompt(&ctx, &mut app, answer);
        if answer == "wb2-quit-save" {
            assert!(!app.permit_close);
            let Some(CloseRequest::Wb2QuitResults { outcomes, .. }) = &app.close_request else {
                panic!("expected both session results");
            };
            assert!(outcomes[0].to_string().contains("no session source"));
            assert!(outcomes[1].to_string().ends_with("Saved"));
            let written = fs::read(&path).unwrap();
            assert_eq!(
                variax_workbench::workbench_hd_tuning::UserTuningCollection::parse(&written)
                    .unwrap()
                    .tunings,
                []
            );
            click_prompt(&ctx, &mut app, "wb2-quit-continue");
        } else {
            assert_eq!(fs::read(&path).unwrap(), tuning);
        }
        assert!(app.permit_close);
        assert_eq!(fs::read(&preferences).unwrap(), b"DontAsk=1\n");
        assert_eq!(fs::read(root.path().join("retained.dat")).unwrap(), tuning);
    }
}
