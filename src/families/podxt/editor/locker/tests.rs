use super::*;
use crate::editor::FakeDialogs;
use std::{cell::RefCell, rc::Rc};

#[test]
fn file_selection_supports_toggle_and_ordered_ranges() {
    let order: Vec<PathBuf> = ["a", "b", "c", "d"]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let mut selected = std::collections::BTreeSet::new();
    let mut anchor = None;
    select_file(
        &mut selected,
        &mut anchor,
        &order[1],
        &order,
        egui::Modifiers::NONE,
    );
    select_file(
        &mut selected,
        &mut anchor,
        &order[3],
        &order,
        egui::Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    assert_eq!(
        selected.iter().cloned().collect::<Vec<_>>(),
        order[1..].to_vec()
    );
    select_file(
        &mut selected,
        &mut anchor,
        &order[2],
        &order,
        egui::Modifiers {
            command: true,
            ..Default::default()
        },
    );
    assert_eq!(
        selected.iter().cloned().collect::<Vec<_>>(),
        [order[1].clone(), order[3].clone()]
    );
    select_file(
        &mut selected,
        &mut anchor,
        &order[0],
        &order,
        egui::Modifiers::NONE,
    );
    assert_eq!(
        selected.iter().cloned().collect::<Vec<_>>(),
        [order[0].clone()]
    );
}

#[test]
fn file_browser_refresh_preserves_selected_sort_mode() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["z.l6c", "A.vwb", "b.L6C"] {
        std::fs::write(dir.path().join(name), b"synthetic").unwrap();
    }
    let mut browser = FileBrowser {
        directory: Some(dir.path().to_path_buf()),
        ..Default::default()
    };
    browser.refresh_files().unwrap();
    let names = || {
        browser
            .files
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(), ["A.vwb", "b.L6C", "z.l6c"]);
    browser.sort_by_type = true;
    browser.refresh_files().unwrap();
    let names = browser
        .files
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(names, ["b.L6C", "z.l6c", "A.vwb"]);
}

#[derive(Default)]
struct Child {
    events: Vec<egui::Event>,
    dropped_files: Vec<egui::DroppedFile>,
    modifiers: egui::Modifiers,
    closing: bool,
    size: Option<[f32; 2]>,
    frame: Option<(egui::ViewportId, egui::ViewportBuilder, egui::FullOutput)>,
}

pub(in crate::editor) struct HeadlessLocker {
    child: Rc<RefCell<Child>>,
}

impl HeadlessLocker {
    pub(in crate::editor) fn new(ctx: &egui::Context) -> Self {
        let child = Rc::new(RefCell::new(Child::default()));
        let render_child = Rc::clone(&child);
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let (events, dropped_files, closing, size, modifiers) = {
                let mut child = render_child.borrow_mut();
                (
                    std::mem::take(&mut child.events),
                    std::mem::take(&mut child.dropped_files),
                    std::mem::take(&mut child.closing),
                    child.size.unwrap_or(INITIAL_SIZE),
                    child.modifiers,
                )
            };
            let mut input = input(size, events);
            input.dropped_files = dropped_files;
            input.modifiers = modifiers;
            input.viewport_id = viewport.ids.this;
            let info = input.viewports.entry(viewport.ids.this).or_default();
            info.parent = Some(viewport.ids.parent);
            info.focused = Some(true);
            if closing {
                info.events.push(egui::ViewportEvent::Close);
            }
            let output = ctx.run(input, |ctx| (viewport.viewport_ui_cb)(ctx));
            render_child.borrow_mut().frame = Some((viewport.ids.this, viewport.builder, output));
        });
        Self { child }
    }

    pub(in crate::editor) fn render(
        &self,
        ctx: &egui::Context,
        app: &mut Workbench,
        root_events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        self.child.borrow_mut().frame = None;
        ctx.run(input([1280.0, 820.0], root_events), |ctx| app.render(ctx))
    }

    pub(in crate::editor) fn labels(&self) -> Vec<String> {
        let child = self.child.borrow();
        let (_, _, output) = child.frame.as_ref().expect("Tone Locker viewport");
        visible_text(output)
            .into_iter()
            .map(|(label, _)| label)
            .collect()
    }

    #[cfg(feature = "usb")]
    pub(in crate::editor) fn child_input(
        &self,
        ctx: &egui::Context,
        app: &mut Workbench,
        events: Vec<egui::Event>,
    ) {
        self.child.borrow_mut().events = events;
        self.render(ctx, app, vec![]);
    }

    #[cfg(feature = "usb")]
    pub(in crate::editor) fn child_position(&self, label: &str) -> egui::Pos2 {
        let child = self.child.borrow();
        let (_, _, output) = child.frame.as_ref().expect("Tone Locker viewport");
        label_position(output, label)
    }

    #[cfg(feature = "usb")]
    pub(in crate::editor) fn set_height(&self, height: f32) {
        self.child.borrow_mut().size = Some([840.0, height]);
    }

    pub(in crate::editor) fn click(
        &self,
        ctx: &egui::Context,
        app: &mut Workbench,
        child: bool,
        label: &str,
    ) {
        let output = self.render(ctx, app, vec![]);
        let pos = if child {
            let child = self.child.borrow();
            let (_, _, output) = child.frame.as_ref().expect("Tone Locker viewport");
            label_position(output, label)
        } else {
            label_position(&output, label)
        };
        for pressed in [true, false] {
            let events = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            if child {
                self.child.borrow_mut().events = events;
                self.render(ctx, app, vec![]);
            } else {
                self.render(ctx, app, events);
            }
        }
        self.render(ctx, app, vec![]);
    }

    #[cfg(feature = "usb")]
    pub(in crate::editor) fn command_click(
        &self,
        ctx: &egui::Context,
        app: &mut Workbench,
        label: &str,
    ) {
        self.render(ctx, app, vec![]);
        let pos = self.child_position(label);
        for pressed in [true, false] {
            let mut child = self.child.borrow_mut();
            child.modifiers = egui::Modifiers::COMMAND;
            child.events = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::COMMAND,
                },
            ];
            drop(child);
            self.render(ctx, app, vec![]);
        }
        self.child.borrow_mut().modifiers = egui::Modifiers::NONE;
        self.render(ctx, app, vec![]);
    }
}

fn input(size: [f32; 2], events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
        events,
        ..Default::default()
    }
}

#[test]
fn operating_system_file_drop_opens_tone_and_library_without_a_device_target() {
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    app.podxt_mut().locker.set_visible(true);
    let temp = tempfile::tempdir().unwrap();
    let tone = temp.path().join("source.l6t");
    PodTone::new_podxt_tone("Dropped")
        .unwrap()
        .save_copy(&tone)
        .unwrap();
    let library = temp.path().join("source.l6c");
    pod_preset::new_empty_podxt_collection()
        .unwrap()
        .save_copy(&library)
        .unwrap();
    let headless = HeadlessLocker::new(&ctx);
    headless.render(&ctx, &mut app, vec![]);
    headless
        .child
        .borrow_mut()
        .dropped_files
        .push(egui::DroppedFile {
            path: Some(tone),
            ..Default::default()
        });
    headless.render(&ctx, &mut app, vec![]);
    assert_eq!(app.podxt().pod_name, "Dropped");
    headless
        .child
        .borrow_mut()
        .dropped_files
        .push(egui::DroppedFile {
            path: Some(library),
            ..Default::default()
        });
    headless.render(&ctx, &mut app, vec![]);
    assert!(app.podxt().locker.files.browser.is_some());
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn visible_text(output: &egui::FullOutput) -> Vec<(String, egui::Pos2)> {
    fn visit(shape: &egui::Shape, clip: egui::Rect, labels: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(text) => {
                let position = text.pos + text.galley.rect.center().to_vec2();
                if clip.contains(position) {
                    labels.push((text.galley.text().to_owned(), position));
                }
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    visit(shape, clip, labels);
                }
            }
            _ => {}
        }
    }
    let mut labels = Vec::new();
    for shape in &output.shapes {
        visit(&shape.shape, shape.clip_rect, &mut labels);
    }
    labels
}

pub(in crate::editor) fn label_position(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
    let labels = visible_text(output);
    labels
        .iter()
        .find_map(|(text, pos)| (text == label).then_some(*pos))
        .unwrap_or_else(|| panic!("missing {label:?} from {labels:?}"))
}

fn backup_fixture() -> LoadedPodxt {
    use line6_devices::family::podxt::{EDIT_BUFFER_LEN, EditBuffer, StoredTone};
    let entries = BankKind::ALL
        .into_iter()
        .zip(["Saved tone", "Saved amp", "Saved FX"])
        .map(|(bank, name)| {
            let mut raw = vec![0; EDIT_BUFFER_LEN];
            raw[..7].copy_from_slice(&[0xf0, 0, 1, 0x0c, 3, 0x74, 0x0a]);
            raw[7..39].fill(b' ');
            raw[7..7 + name.len()].copy_from_slice(name.as_bytes());
            raw[EDIT_BUFFER_LEN - 1] = 0xf7;
            StoredTone {
                location: Location::new(bank, 0).unwrap(),
                tone: EditBuffer::parse(raw).unwrap(),
            }
        })
        .collect();
    LoadedPodxt {
        before: None,
        after: None,
        entries,
    }
}

#[test]
fn tone_locker_opens_by_keyboard_and_keeps_file_and_editor_state_across_close_routes() {
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("local.l6t");
    let bytes = PodTone::new_podxt_tone("Local file").unwrap().into_bytes();
    fs::write(&path, &bytes).unwrap();
    app.dialogs = Box::new(FakeDialogs {
        folder: [Some(folder.path().to_path_buf())].into(),
        ..Default::default()
    });

    let locker = HeadlessLocker::new(&ctx);
    locker.child.borrow_mut().size = Some(MIN_SIZE);
    locker.render(&ctx, &mut app, vec![]);
    assert!(locker.child.borrow().frame.is_none());
    let toolbar = app.podxt().locker.toolbar_id.unwrap();
    ctx.memory_mut(|memory| memory.request_focus(toolbar));
    let root = locker.render(&ctx, &mut app, vec![key(egui::Key::Enter)]);
    label_position(&root, "Default Tone");
    assert!(
        !visible_text(&root)
            .iter()
            .any(|(text, _)| text == "Choose folder…")
    );

    let first_id = {
        let child = locker.child.borrow();
        let (id, builder, content) = child.frame.as_ref().expect("opens on the activation frame");
        assert_eq!(builder.resizable, Some(true));
        assert_eq!(builder.min_inner_size, Some(MIN_SIZE.into()));
        let files = label_position(content, "Files");
        let pod = label_position(content, "PODxt Live");
        assert!(files.x < pod.x);
        assert!((files.y - pod.y).abs() < 1.0, "{files:?} and {pod:?}");
        label_position(content, "Amp Setups · Not loaded");
        label_position(content, "FX Setups · Not loaded");
        *id
    };
    locker.child.borrow_mut().size = Some(INITIAL_SIZE);
    locker.click(&ctx, &mut app, true, "Read full library");
    assert!(locker.labels().contains(&"FX Setups · Not loaded".into()));
    locker.click(&ctx, &mut app, true, "Choose folder…");
    locker.click(&ctx, &mut app, true, "local.l6t");
    locker.click(&ctx, &mut app, true, "Copy file tone");
    locker.click(&ctx, &mut app, true, "Open in editor");
    assert_eq!(app.podxt().source_path(), Some(path.as_path()));
    app.podxt_mut().pod_name = "Unsaved edit".into();
    app.podxt_mut().apply_pod_name();
    let edited = app.podxt().pod_library.tone(0).unwrap().as_bytes().to_vec();
    assert_ne!(edited, bytes);

    locker.click(&ctx, &mut app, true, "Close");
    assert!(!app.podxt().locker.open);
    locker.render(&ctx, &mut app, vec![]);
    assert!(locker.child.borrow().frame.is_none());
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(toolbar));

    let root = locker.render(&ctx, &mut app, vec![key(egui::Key::Space)]);
    label_position(&root, "Unsaved edit");
    assert!(locker.labels().contains(&"Clipboard: Local file".into()));
    assert!(locker.labels().contains(&"Open in editor".into()));
    assert_eq!(locker.child.borrow().frame.as_ref().unwrap().0, first_id);

    locker.child.borrow_mut().events = vec![key(egui::Key::Escape)];
    locker.render(&ctx, &mut app, vec![]);
    assert!(!app.podxt().locker.open);
    locker.render(&ctx, &mut app, vec![key(egui::Key::Enter)]);
    locker.child.borrow_mut().closing = true;
    locker.render(&ctx, &mut app, vec![]);
    assert!(!app.podxt().locker.open);
    assert_eq!(app.podxt().pod_library.tone(0).unwrap().as_bytes(), edited);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn multi_folder_dialog_offers_individual_and_all_decisions() {
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    let folder = tempfile::tempdir().unwrap();
    let first = folder.path().join("First");
    let second = folder.path().join("Second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    app.dialogs = Box::new(FakeDialogs {
        folder: [Some(folder.path().to_path_buf())].into(),
        ..Default::default()
    });
    let locker = HeadlessLocker::new(&ctx);
    locker.click(&ctx, &mut app, false, "Tone Locker");
    locker.click(&ctx, &mut app, true, "Choose folder…");
    app.podxt_mut().locker.files.selected_files = [first.clone(), second.clone()].into();
    locker.click(&ctx, &mut app, true, "Delete…");
    locker.click(&ctx, &mut app, true, "Yes");
    assert!(locker.labels().contains(&"Yes to all".into()));
    assert!(locker.labels().contains(&"No to all".into()));
    locker.click(&ctx, &mut app, true, "No");
    assert!(locker.labels().iter().any(|label| label.contains("Second")));
    locker.click(&ctx, &mut app, true, "No to all");
    assert!(first.is_dir() && second.is_dir());
}

#[test]
fn file_browser_new_folder_dialog_creates_and_refuses_collisions() {
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    let folder = tempfile::tempdir().unwrap();
    app.dialogs = Box::new(FakeDialogs {
        folder: [Some(folder.path().to_path_buf())].into(),
        ..Default::default()
    });
    let locker = HeadlessLocker::new(&ctx);
    locker.click(&ctx, &mut app, false, "Tone Locker");
    locker.click(&ctx, &mut app, true, "Choose folder…");
    locker.click(&ctx, &mut app, true, "New folder…");
    assert!(
        locker
            .labels()
            .contains(&"Enter a name for the new folder:".into())
    );
    locker.click(&ctx, &mut app, true, "OK");
    assert!(folder.path().join("New Folder").is_dir());
    locker.click(&ctx, &mut app, true, "New folder…");
    locker.click(&ctx, &mut app, true, "OK");
    assert!(folder.path().join("New Folder").is_dir());
    assert!(locker.labels().iter().any(|label| label.contains("exists")));
    locker.click(&ctx, &mut app, true, "Cancel");
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    locker.click(&ctx, &mut app, true, "New Folder/");
    locker.click(&ctx, &mut app, true, "Delete…");
    assert!(
        locker
            .labels()
            .contains(&"Are you sure you want to delete the selected files?".into())
    );
    locker.click(&ctx, &mut app, true, "Yes");
    assert!(
        locker
            .labels()
            .iter()
            .any(|label| label.contains("all contents will be erased"))
    );
    locker.click(&ctx, &mut app, true, "No");
    assert!(folder.path().join("New Folder").is_dir());
}

#[test]
fn tone_locker_browses_imported_amp_and_fx_setups_offline() {
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    app.podxt_mut().stage.backup = Some(backup_fixture());
    let locker = HeadlessLocker::new(&ctx);

    locker.click(&ctx, &mut app, false, "Tone Locker");
    let labels = locker.labels();
    assert!(labels.contains(&"Source: imported library backup".into()));
    #[cfg(not(feature = "usb"))]
    assert!(labels.contains(&"Device actions are unavailable in this build.".into()));
    assert!(labels.contains(&"Tones · 1/128 loaded".into()));
    locker.click(&ctx, &mut app, true, "Amp Setups · 1/107 loaded");
    let labels = locker.labels();
    assert!(
        labels.iter().any(|label| label.ends_with("· Saved amp")),
        "{labels:?}"
    );
    locker.click(&ctx, &mut app, true, "Amp Setups · 1/107 loaded");
    locker.click(&ctx, &mut app, true, "FX Setups · 1/64 loaded");
    let slot = Location::new(BankKind::FxSetups, 0).unwrap();
    locker.click(
        &ctx,
        &mut app,
        true,
        &format!("{} · Saved FX", slot.slot_name()),
    );
    locker.click(&ctx, &mut app, true, "Open backup copy in editor");
    let editor = app.podxt();
    let tone = editor.pod_library.tone(0).unwrap();
    assert_eq!(tone.container(), ContainerKind::L6fs);
    assert_eq!(tone.name(), "Saved FX");
    assert!(editor.source_path().is_none());
}

#[test]
fn double_click_loads_a_file_with_either_editor_focus_preference() {
    use variax_workbench::variax_preferences::{EditorFamily, GeneralChanges, save_general};

    for raises_editor in [true, false] {
        let folder = tempfile::tempdir().unwrap();
        let preferences = folder.path().join("editor-preferences.txt");
        save_general(
            &preferences,
            EditorFamily::Podxt,
            GeneralChanges {
                double_click_opens_editor: Some(raises_editor),
                library_home: Some(folder.path().to_owned()),
                ..GeneralChanges::default()
            },
        )
        .unwrap();
        fs::write(
            folder.path().join("audition.l6t"),
            PodTone::new_podxt_tone("Audition target")
                .unwrap()
                .as_bytes(),
        )
        .unwrap();

        let ctx = egui::Context::default();
        let mut app = Workbench::new(
            &ctx,
            EditorDefaults {
                artwork: PathBuf::new(),
                preferences: Some(preferences),
                startup_panel: None,
            },
        );
        app.theme_polled = Instant::now();
        #[cfg(feature = "usb")]
        {
            app.detection = None;
        }
        app.new_tab(&super::super::FAMILY);
        app.podxt_mut().table_view_in_test = true;
        app.podxt_mut().locker.set_visible(true);
        let locker = HeadlessLocker::new(&ctx);
        locker.render(&ctx, &mut app, vec![]);
        let pos = {
            let child = locker.child.borrow();
            let (_, _, output) = child.frame.as_ref().unwrap();
            label_position(output, "audition.l6t")
        };
        for press in [true, false, true] {
            locker.child.borrow_mut().events = pointer_events(pos, press);
            locker.render(&ctx, &mut app, vec![]);
        }
        assert_ne!(app.podxt().pod_name, "Audition target");
        locker.child.borrow_mut().events = pointer_events(pos, false);
        let output = locker.render(&ctx, &mut app, vec![]);
        assert_eq!(app.podxt().pod_name, "Audition target");
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        assert_eq!(
            commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::Focus)),
            raises_editor
        );
    }
}

fn pointer_events(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

#[test]
fn new_folder_dialog_uses_its_own_name_and_requires_confirmation() {
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    let editor = app.podxt_mut();
    editor.table_view_in_test = true;
    editor.locker.set_visible(true);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("test.l6c");
    let mut library = pod_preset::new_empty_podxt_collection().unwrap();
    library.rename_folder(0, "Existing").unwrap();
    library.save_copy(&path).unwrap();
    editor.locker.files.open_library(
        Some(path),
        diagnostics::CommandLog::begin(&ctx, PodxtAction::OpenLibraryBrowser),
    );
    let headless = HeadlessLocker::new(&ctx);
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    headless.click(&ctx, &mut app, true, "Existing");
    headless.click(&ctx, &mut app, true, "New folder");
    assert!(headless.labels().contains(&"New Folder".into()));
    headless.click(&ctx, &mut app, true, "Cancel");
    assert_eq!(
        app.podxt()
            .locker
            .files
            .browser
            .as_ref()
            .unwrap()
            .library
            .bank_count(),
        1
    );
    headless.click(&ctx, &mut app, true, "New folder");
    headless.child.borrow_mut().events =
        vec![egui::Event::Text("".into()), key(egui::Key::Backspace)];
    headless.render(&ctx, &mut app, vec![]);
    headless.click(&ctx, &mut app, true, "OK");
    assert!(headless.labels().contains(&"You must enter a name!".into()));
    assert_eq!(
        app.podxt()
            .locker
            .files
            .browser
            .as_ref()
            .unwrap()
            .library
            .bank_count(),
        1
    );
    headless.click(&ctx, &mut app, true, "Cancel");
    headless.click(&ctx, &mut app, true, "New folder");
    headless.child.borrow_mut().events = vec![egui::Event::Text("Fresh".into())];
    headless.render(&ctx, &mut app, vec![]);
    headless.click(&ctx, &mut app, true, "OK");
    let library = &app.podxt().locker.files.browser.as_ref().unwrap().library;
    assert_eq!(library.bank_count(), 2);
    assert_eq!(library.bank_name(1), Some("Fresh"));
    headless.click(&ctx, &mut app, true, "New folder");
    headless.child.borrow_mut().events = vec![egui::Event::Text("a".repeat(40))];
    headless.render(&ctx, &mut app, vec![]);
    headless.click(&ctx, &mut app, true, "OK");
    let library = &app.podxt().locker.files.browser.as_ref().unwrap().library;
    assert_eq!(
        library.bank_name(2),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
    headless.click(&ctx, &mut app, true, "Fresh");
    headless.click(&ctx, &mut app, true, "Delete selected…");
    assert!(
        headless
            .labels()
            .contains(&"Are you sure you want to delete the selected items?".into())
    );
    headless.click(&ctx, &mut app, true, "Cancel");
    assert_eq!(
        app.podxt()
            .locker
            .files
            .browser
            .as_ref()
            .unwrap()
            .library
            .bank_count(),
        3
    );
    headless.click(&ctx, &mut app, true, "Delete selected…");
    headless.click(&ctx, &mut app, true, "Yes");
    let library = &app.podxt().locker.files.browser.as_ref().unwrap().library;
    assert_eq!(library.bank_count(), 2);
    assert_eq!(library.bank_name(0), Some("Existing"));
    assert_eq!(
        library.bank_name(1),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
}

#[test]
fn editor_new_collection_opens_empty_locker_and_saves_after_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("new.l6c");
    let existing = dir.path().join("existing.l6c");
    fs::write(&existing, b"keep").unwrap();
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.dialogs = Box::new(FakeDialogs {
        save: [None, Some(existing.clone()), Some(output.clone())].into(),
        ..Default::default()
    });
    app.new_tab(&super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    let headless = HeadlessLocker::new(&ctx);
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    headless.click(&ctx, &mut app, false, "File actions");
    headless.click(&ctx, &mut app, false, "New collection");
    let browser = app.podxt().locker.files.browser.as_ref().unwrap();
    assert!(app.podxt().locker.open);
    assert_eq!(browser.library.bank_count(), 1);
    assert_eq!(browser.library.bank_name(0), Some("New Folder"));
    assert_eq!(browser.library.preset_count(0), Some(0));
    assert!(browser.source.is_none());
    headless.click(&ctx, &mut app, true, "Save As…");
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    assert!(!output.exists());
    assert!(
        app.podxt()
            .locker
            .files
            .browser
            .as_ref()
            .unwrap()
            .source
            .is_none()
    );
    headless.click(&ctx, &mut app, true, "Save As…");
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    crate::editor::tests::click_prompt(&ctx, &mut app, "cancel-file-replacement");
    assert_eq!(fs::read(existing).unwrap(), b"keep");
    assert!(
        app.podxt()
            .locker
            .files
            .browser
            .as_ref()
            .unwrap()
            .source
            .is_none()
    );
    headless.click(&ctx, &mut app, true, "Save As…");
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    let saved = pod_preset::PodBundleLibrary::parse(fs::read(output).unwrap()).unwrap();
    assert_eq!(saved.bank_name(0), Some("New Folder"));
    assert_eq!(saved.preset_count(0), Some(0));
}

#[test]
fn editor_starter_collection_remains_a_separate_populated_action() {
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    let headless = HeadlessLocker::new(&ctx);
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    headless.click(&ctx, &mut app, false, "File actions");
    headless.click(&ctx, &mut app, false, "New starter collection");
    let bundle = app.podxt().pod_bundle.as_ref().unwrap();
    assert_eq!(bundle.bank_name(0), Some("Tones"));
    assert_eq!(bundle.preset_count(0), Some(1));
}

#[test]
fn collection_folder_spaces_survive_gui_save_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.l6c");
    let copy = dir.path().join("copy.l6c");
    pod_preset::new_empty_podxt_collection()
        .unwrap()
        .save_copy(&source)
        .unwrap();
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.dialogs = Box::new(FakeDialogs {
        save: [Some(copy.clone())].into(),
        ..Default::default()
    });
    app.new_tab(&super::super::FAMILY);
    let editor = app.podxt_mut();
    editor.table_view_in_test = true;
    editor.locker.set_visible(true);
    editor.locker.files.open_library(
        Some(source),
        diagnostics::CommandLog::begin(&ctx, PodxtAction::OpenLibraryBrowser),
    );
    let headless = HeadlessLocker::new(&ctx);
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    headless.click(&ctx, &mut app, true, "New folder");
    headless.child.borrow_mut().events = vec![egui::Event::Text("   ".into())];
    headless.render(&ctx, &mut app, vec![]);
    headless.click(&ctx, &mut app, true, "Cancel");
    assert_eq!(
        app.podxt()
            .locker
            .files
            .browser
            .as_ref()
            .unwrap()
            .library
            .bank_count(),
        1
    );
    headless.click(&ctx, &mut app, true, "New folder");
    headless.child.borrow_mut().events = vec![egui::Event::Text("   ".into())];
    headless.render(&ctx, &mut app, vec![]);
    headless.click(&ctx, &mut app, true, "OK");
    headless.click(&ctx, &mut app, true, "Save As…");
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    let bytes = fs::read(copy).unwrap();
    let info = bytes.windows(4).rposition(|part| part == b"BINF").unwrap();
    assert_eq!(&bytes[info + 12..info + 20], &[0, 32, 0, 32, 0, 32, 0, 0]);
    let reopened = pod_preset::PodBundleLibrary::parse(bytes).unwrap();
    assert_eq!(reopened.bank_name(1), Some(" "));
}

#[test]
fn library_browsers_open_independently_and_detach_from_the_locker() {
    let folder = tempfile::tempdir().unwrap();
    let make_file = |name: &str| {
        let file = folder.path().join(name);
        pod_preset::new_empty_podxt_collection()
            .unwrap()
            .save_copy(&file)
            .unwrap();
        file
    };
    let first = make_file("First.l6c");
    let second = make_file("Second.l6c");
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    let editor = app.podxt_mut();
    editor.table_view_in_test = true;
    editor.locker.set_visible(true);
    let open = |path, files: &mut FileBrowser| {
        files.open_library(
            Some(path),
            diagnostics::CommandLog::begin(&ctx, PodxtAction::OpenLibraryBrowser),
        );
    };
    open(first.clone(), &mut editor.locker.files);
    open(second, &mut editor.locker.files);
    open(first, &mut editor.locker.files);
    assert_eq!(editor.locker.files.browsers().count(), 2);
    assert_eq!(editor.locker.files.detached.len(), 1);
    let headless = HeadlessLocker::new(&ctx);
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    assert!(headless.labels().iter().any(|label| label == "First.l6c"));
    assert!(headless.labels().iter().any(|label| label == "Second.l6c"));
    headless.click(&ctx, &mut app, true, "Move To Window");
    assert!(app.podxt().locker.files.browser.is_none());
    assert_eq!(app.podxt().locker.files.detached.len(), 2);
    app.podxt_mut().locker.set_visible(false);
    for _ in 0..2 {
        headless.render(&ctx, &mut app, vec![]);
    }
    let root = headless.render(&ctx, &mut app, vec![]);
    let labels = visible_text(&root);
    assert!(labels.iter().any(|(label, _)| label == "First.l6c"));
    assert!(labels.iter().any(|(label, _)| label == "Second.l6c"));
}

#[test]
fn mixed_podxt_collection_opens_as_isolated_read_only_view() {
    let original =
        include_bytes!("../../../../../tests/fixtures/podxt-mixed-readonly-synthetic.l6c");
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("mixed.l6c");
    std::fs::write(&source, original).unwrap();
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    let editor = app.podxt_mut();
    editor.table_view_in_test = true;
    editor.locker.set_visible(true);
    editor.locker.files.file = Some(source.clone());
    let headless = HeadlessLocker::new(&ctx);
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    headless.click(&ctx, &mut app, true, "Browse library");
    assert!(app.podxt().locker.files.mixed_view.is_some());
    assert!(app.podxt().locker.files.browser.is_none());
    assert!(app.podxt().locker.files.detached.is_empty());
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    let labels = headless.labels();
    assert!(
        labels
            .iter()
            .any(|label| label.contains("Read-only collection")),
        "{labels:?}"
    );
    for token in [
        "PODxt Live",
        "PODxt Pro",
        "FORM/L6PA",
        "FORM/L6FS",
        "FORM/L6AS",
    ] {
        assert!(
            labels.iter().any(|label| label.contains(token)),
            "{token}: {labels:?}"
        );
    }
    assert!(!labels.iter().any(|label| matches!(
        label.as_str(),
        "Save" | "Save As" | "Edit" | "Preview" | "Delete selected…"
    )));
    assert_eq!(std::fs::read(source).unwrap(), original);
}

#[test]
fn mixed_podxt_startup_open_keeps_editable_state_isolated() {
    let original =
        include_bytes!("../../../../../tests/fixtures/podxt-mixed-readonly-synthetic.l6c");
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    let editor = app.podxt_mut();
    let previous_count = editor.pod_library.len();
    let previous_selection = editor.pod_selected;
    assert!(pod_preset::PodBundleLibrary::parse(original.to_vec()).is_err());
    editor
        .open_stage_startup_file(PathBuf::from("mixed.l6c"), original.to_vec())
        .unwrap();
    assert!(editor.locker.files.mixed_view.is_some());
    assert!(editor.pod_bundle.is_none());
    assert_eq!(editor.pod_library.len(), previous_count);
    assert_eq!(editor.pod_selected, previous_selection);
}

#[test]
fn mixed_podxt_large_collection_scrolls_to_last_entry() {
    fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
        if !data.len().is_multiple_of(2) {
            out.push(0xa5);
        }
        out
    }
    let fixture =
        include_bytes!("../../../../../tests/fixtures/podxt-mixed-readonly-synthetic.l6c");
    let extract = |kind: &[u8; 4]| {
        let offset = fixture.windows(4).position(|word| word == kind).unwrap() - 8;
        let size = u32::from_be_bytes(fixture[offset + 4..offset + 8].try_into().unwrap()) as usize;
        fixture[offset..offset + 8 + size + (size & 1)].to_vec()
    };
    let live = extract(b"L6PA");
    let pro = extract(b"L6FS");
    let mut folder_data = b"FLDR".to_vec();
    folder_data.extend(chunk(b"BINF", &[0; 68]));
    for index in 0..150 {
        folder_data.extend_from_slice(if index % 2 == 0 { &live } else { &pro });
    }
    let mut root = b"L6CO".to_vec();
    root.extend(chunk(b"LIST", &folder_data));
    let bytes = chunk(b"FORM", &root);
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("long.l6c");
    std::fs::write(&source, &bytes).unwrap();
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    app.theme_polled = Instant::now();
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    let editor = app.podxt_mut();
    editor.table_view_in_test = true;
    editor.locker.set_visible(true);
    editor.locker.files.file = Some(source.clone());
    let headless = HeadlessLocker::new(&ctx);
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    headless.click(&ctx, &mut app, true, "Browse library");
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    let (first, last_visible) = {
        let child = headless.child.borrow();
        let (_, _, frame) = child.frame.as_ref().unwrap();
        let labels = visible_text(frame);
        let first = labels
            .iter()
            .find(|(text, _)| text.starts_with("1:1 ·"))
            .expect("first entry visible")
            .1;
        let last = labels.iter().any(|(text, _)| text.starts_with("1:150 ·"));
        (first, last)
    };
    assert!(!last_visible, "fixture must exceed viewport");
    for _ in 0..30 {
        headless.child.borrow_mut().events = vec![
            egui::Event::PointerMoved(first),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -500.0),
                modifiers: egui::Modifiers::NONE,
            },
        ];
        headless.render(&ctx, &mut app, vec![]);
    }
    let labels = headless.labels();
    assert!(
        labels.iter().any(|text| text.starts_with("1:150 ·")
            && text.contains("PODxt Pro")
            && text.contains("FORM/L6FS")),
        "{labels:?}"
    );
    assert!(app.podxt().locker.files.browser.is_none());
    assert_eq!(std::fs::read(source).unwrap(), bytes);
}

#[test]
fn bass_collection_selection_shows_both_warnings_before_opening_copy() {
    let tone = PodTone::new_podxt_tone("Bass source").unwrap();
    let bundle = pod_preset::pod_bundle_from_tones(false, &[("Set", vec![tone])]).unwrap();
    let mut original = bundle.as_bytes().to_vec();
    let target = original.windows(4).position(|w| w == b"PINF").unwrap() + 12;
    original[target..target + 4].copy_from_slice(&0x3000bu32.to_be_bytes());
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("bass.l6c");
    std::fs::write(&source, &original).unwrap();
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    app.podxt_mut().locker.set_visible(true);
    app.podxt_mut().locker.files.file = Some(source.clone());
    let headless = HeadlessLocker::new(&ctx);
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    headless.click(&ctx, &mut app, true, "Browse library");
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    headless.click(&ctx, &mut app, true, "1:1 · Bass source");
    let output = headless.render(&ctx, &mut app, vec![]);
    assert!(
        visible_text(&output)
            .iter()
            .any(|(s, _)| s.contains("not the original collection"))
    );
    assert!(
        !visible_text(&output)
            .iter()
            .any(|(s, _)| s.contains("Some models in this tone"))
    );
    headless.click(&ctx, &mut app, false, "OK");
    let output = headless.render(&ctx, &mut app, vec![]);
    assert!(
        visible_text(&output)
            .iter()
            .any(|(s, _)| s.contains("Some models in this tone"))
    );
    headless.click(&ctx, &mut app, false, "OK");
    assert_eq!(
        app.podxt().pod_library.tone(0).unwrap().device_id(),
        0x3000a
    );
    assert!(app.podxt().stage.path.is_none());
    assert_eq!(std::fs::read(source).unwrap(), original);
}

#[test]
fn library_browser_save_replaces_opened_file_and_close_cancel_keeps_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("browser.l6c");
    let tone = PodTone::new_podxt_tone("Original").unwrap();
    let bundle = pod_preset::pod_bundle_from_tones(false, &[("Set", vec![tone])]).unwrap();
    bundle.save_copy(&path).unwrap();
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    app.podxt_mut().locker.set_visible(true);
    app.podxt_mut().locker.files.browser =
        Some(browser::Browser::new(1, bundle, Some(path.clone())));
    app.podxt_mut()
        .locker
        .files
        .browser
        .as_mut()
        .unwrap()
        .library
        .rename_library_tone(0, 0, "Saved")
        .unwrap();
    let headless = HeadlessLocker::new(&ctx);
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    headless.click(&ctx, &mut app, true, "Save");
    assert_eq!(
        pod_preset::PodBundleLibrary::parse(std::fs::read(&path).unwrap())
            .unwrap()
            .tone(0, 0)
            .unwrap()
            .name(),
        "Saved"
    );
    app.podxt_mut()
        .locker
        .files
        .browser
        .as_mut()
        .unwrap()
        .library
        .rename_library_tone(0, 0, "Pending")
        .unwrap();
    headless.click(&ctx, &mut app, true, "Close browser");
    headless.click(&ctx, &mut app, true, "Cancel");
    assert!(
        app.podxt()
            .locker
            .files
            .browser
            .as_ref()
            .unwrap()
            .library
            .is_dirty()
    );
    assert_eq!(
        pod_preset::PodBundleLibrary::parse(std::fs::read(&path).unwrap())
            .unwrap()
            .tone(0, 0)
            .unwrap()
            .name(),
        "Saved"
    );
    std::fs::write(&path, b"changed outside editor").unwrap();
    headless.click(&ctx, &mut app, true, "Close browser");
    headless.click(&ctx, &mut app, true, "Yes");
    assert_eq!(std::fs::read(&path).unwrap(), b"changed outside editor");
    assert!(
        app.podxt()
            .locker
            .files
            .browser
            .as_ref()
            .unwrap()
            .library
            .is_dirty()
    );
}

#[test]
fn untouched_unnamed_collection_browser_closes_without_save_prompt() {
    let ctx = egui::Context::default();
    let mut app = Workbench::new(
        &ctx,
        EditorDefaults {
            artwork: PathBuf::new(),
            preferences: None,
            startup_panel: None,
        },
    );
    #[cfg(feature = "usb")]
    {
        app.detection = None;
    }
    app.new_tab(&super::super::FAMILY);
    app.podxt_mut().table_view_in_test = true;
    app.podxt_mut().locker.set_visible(true);
    let library = pod_preset::new_empty_podxt_collection().unwrap();
    app.podxt_mut().locker.files.browser = Some(browser::Browser::new(1, library, None));
    let headless = HeadlessLocker::new(&ctx);
    for _ in 0..3 {
        headless.render(&ctx, &mut app, vec![]);
    }
    headless.click(&ctx, &mut app, true, "Close browser");
    assert!(app.podxt().locker.files.browser.is_none());
}
